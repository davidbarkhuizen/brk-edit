mod app;
mod approval;
mod attach;
mod command;
mod config;
mod dialogs;
mod disk;
mod document;
mod draw;
mod export;
mod last;
mod launcher;
mod llm;
mod notes;
mod prompt;
mod round;
mod system;
mod themes;
mod tools;
mod tries;
mod words;

use std::collections::HashMap;
use std::env;
use std::ffi::OsString;
use std::io::{self, IsTerminal};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::time::Instant;

use app::{App, Message, Setup};
use config::Files;
use tools::{Allowed, State, Toolbox};
use yoke_core::{Query, find_all};
use yoke_tui::{Clipboard, Session, start_input};
use yoke_workspace::{Search, SearchEvent, Store};

const USAGE: &str = "\
An LLM-integrated work environment for the terminal.

  yoke FILE...                 open files
  yoke FOLDER                  open a workspace
  yoke                         open the last file or workspace again
  yoke --check                 check this terminal's keys, mouse and clipboard
  yoke --search PATTERN PATH   time a regular expression search of a file or folder
  yoke --ask SERVER [FOLDER]   ask ollama or deepseek each line of the input. It
                               may read the files in the folder. After that:
       --edits                 it may also change them, but only in memory: the
                               changes are shown and not saved
       --boxes NAME,...        open these toolboxes: workspace, time, or one of
                               a tool server, such as external-llm. You agree
                               in the terminal to whatever goes to others. A
                               box that runs programs of the model runs them
                               without a question
       --offer NAME,...        let the model open these itself
       --prompt FILE           replace the system prompt by the text of a file
  yoke --install-desktop       add an icon among your apps, and to Open With
  yoke --remove-desktop        take it away again
  yoke --version

Use -- before a file name that starts with a dash.";

fn main() -> ExitCode {
    let args: Vec<OsString> = env::args_os().skip(1).collect();
    let words: Vec<&str> = args.iter().map(|a| a.to_str().unwrap_or("")).collect();
    let result = match words[..] {
        ["--help" | "-h"] => {
            println!("{USAGE}");
            Ok(())
        }
        ["--version" | "-V"] => {
            println!("yoke {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ["--install-desktop"] => launcher::install(),
        ["--remove-desktop"] => launcher::remove(),
        ["--check"] => require_terminal().and_then(|()| {
            let keys: Vec<_> = command::default_keys().map(command::Key::event).collect();
            yoke_tui::check(&keys)
        }),
        ["--search", pattern, _] => search(pattern, Path::new(&args[2])),
        ["--ask", server, ..] => {
            let folder = words.get(2).is_some_and(|word| !word.starts_with("--"));
            let folder = folder.then(|| Path::new(&args[2]));
            let options = &words[2 + usize::from(folder.is_some())..];
            allowed(folder.is_some(), options)
                .map_err(io::Error::other)
                .and_then(|(allowed, prompt)| {
                    let system = prompt.map(std::fs::read_to_string).transpose()?;
                    llm::ask_each_line(server, folder, allowed, system)
                })
        }
        ["--", ..] => edit(args[1..].iter().map(PathBuf::from).collect()),
        _ if words.iter().any(|w| w.starts_with('-')) => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
        _ => edit(args.iter().map(PathBuf::from).collect()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("yoke: {error}");
            ExitCode::FAILURE
        }
    }
}

/// What a model may use with `--ask`, and the file with the system prompt.
fn allowed<'a>(folder: bool, options: &[&'a str]) -> Result<(Allowed, Option<&'a str>), String> {
    let mut allowed = Allowed::default();
    if folder {
        allowed.set(Toolbox::Workspace, State::Open);
    }
    let mut prompt = None;
    let mut options = options.iter();
    while let Some(option) = options.next() {
        let state = match *option {
            "--edits" if folder => {
                allowed.edits = true;
                continue;
            }
            "--edits" => return Err("--edits needs a folder".into()),
            "--prompt" => {
                prompt = Some(*options.next().ok_or("--prompt needs a file")?);
                continue;
            }
            "--boxes" => State::Open,
            "--offer" => State::Offer,
            other => return Err(format!("{other} is not known here")),
        };
        let names = options.next();
        let names = names.ok_or_else(|| format!("{option} needs the names of toolboxes"))?;
        for name in names.split(',') {
            if Toolbox::named(name) == Some(Toolbox::Workspace) && !folder {
                return Err("the toolbox workspace needs a folder".into());
            }
            allowed.boxes.set_named(name, state);
        }
    }
    Ok((allowed, prompt))
}

fn require_terminal() -> io::Result<()> {
    if io::stdin().is_terminal() && io::stdout().is_terminal() {
        return Ok(());
    }
    Err(io::Error::other("needs a terminal"))
}

fn edit(paths: Vec<PathBuf>) -> io::Result<()> {
    require_terminal()?;
    let mut files = Files::find();
    if let Some(path) = &mut files.settings {
        config::create_settings(path);
        // It may be a link, and changes are reported for the file itself.
        if let Ok(real) = yoke_workspace::resolve(path) {
            *path = real;
        }
    }
    let read = |file: &Option<PathBuf>| file.as_deref().map_or(Ok(None), config::read);
    let setup = Setup {
        paths,
        settings_text: read(&files.settings),
        keys_text: read(&files.keys),
        files,
        store: Store::open(),
        temporary: last::temporary_folders(),
    };
    let (sender, messages) = channel();
    let mut session = Session::start()?;
    let input = sender.clone();
    start_input(move |event| input.send(Message::Input(event)).is_ok())?;
    let replies = sender.clone();
    let clipboard = Clipboard::start(move |reply| {
        let _ = replies.send(Message::Clipboard(reply));
    });
    let mut app = App::new(setup, clipboard, sender);
    let result = catch_unwind(AssertUnwindSafe(|| app.run(&mut session, &messages)));
    drop(session);
    match result {
        Ok(Ok(())) => {
            app.close();
            Ok(())
        }
        // The terminal has gone, or the program has a bug. Save what we can.
        Ok(Err(error)) => {
            app.keep_all();
            Err(error)
        }
        Err(panic) => {
            app.keep_all();
            eprintln!("yoke has failed. Unsaved text was kept: open the file again to restore it.");
            resume_unwind(panic)
        }
    }
}

fn search(pattern: &str, path: &Path) -> io::Result<()> {
    let query = Query::new(pattern, true, true, false).map_err(io::Error::other)?;
    let start = Instant::now();
    if path.is_dir() {
        let count = AtomicUsize::new(0);
        let search = Search {
            folder: path,
            query: &query,
            template: None,
            open: HashMap::new(),
            cancel: &AtomicBool::new(false),
        };
        search.run(|event| {
            if let SearchEvent::File(found) = event {
                count.fetch_add(found.matches.len(), Ordering::Relaxed);
            }
        });
        let count = count.into_inner();
        println!("search: {:?}, {count} matches", start.elapsed());
        return Ok(());
    }
    let text = yoke_workspace::load(path)
        .map_err(|error| io::Error::other(error.to_string()))?
        .text;
    println!("load:   {:?}", start.elapsed());
    let start = Instant::now();
    let found = find_all(&text, &query, &AtomicBool::new(false)).unwrap_or_default();
    println!("search: {:?}, {} matches", start.elapsed(), found.len());
    Ok(())
}
