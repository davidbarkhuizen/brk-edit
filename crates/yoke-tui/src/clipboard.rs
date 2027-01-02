//! The desktop clipboard can be slow to answer, so it has its own thread.

mod x11;

use std::env;
use std::io::{self, Read, stdout};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use crossterm::clipboard::CopyToClipboard;
use crossterm::execute;
use wl_clipboard_rs::utils::is_primary_selection_supported;
use yoke_core::{join, with_line_ends};

use self::x11::Offer;

/// More than this could hold up a slow connection for a long time.
const LARGEST_FOR_TERMINAL: usize = 1 << 20;

/// How long tmux may take to say what was pasted.
const TMUX_WAIT: Duration = Duration::from_secs(1);

/// The line ends of text that is copied for other programs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LineEnds {
    #[default]
    Linux,
    Windows,
}

impl LineEnds {
    /// The text with only this kind. A lone CR is not a line end.
    fn of(self, text: &str) -> String {
        with_line_ends(text, self == Self::Windows)
    }
}

/// Whether two texts are the same, whatever their kinds of line end.
fn same_text(one: &str, other: &str) -> bool {
    let lines = |text| str::split(text, '\n').map(|line| line.trim_end_matches('\r'));
    lines(one).eq(lines(other))
}

/// The editor's own clipboard, shared with the desktop where possible.
pub struct Clipboard {
    pieces: Vec<String>,
    requests: Sender<Request>,
    finished: Receiver<()>,
    in_tmux: bool,
}

enum Request {
    Copy(String),
    Paste,
    /// The same for a message box. The reply has this number.
    Take(u64),
    /// Text that tmux may have pasted.
    Original(String),
}

pub enum ClipboardReply {
    /// A message about the copy.
    Copied(String),
    /// Pass this to `send_to_terminal`. Only one thread may write there.
    SendToTerminal(String),
    /// What the desktop has, if it could be read.
    Desktop(Option<String>),
    /// The same for a message box, and for the question with this number.
    Taken(u64, Taken),
    /// What tmux has pasted, before it changed the line ends. None if the paste
    /// was not one of its buffers.
    Original(Option<String>),
}

/// What there is for a message box.
#[derive(Debug, PartialEq, Eq)]
pub enum Taken {
    /// Such as those copied in a file manager.
    Files(Vec<PathBuf>),
    Text(String),
    Image {
        width: usize,
        height: usize,
        /// For each pixel red, green, blue, and how solid it is.
        pixels: Vec<u8>,
    },
    /// An image that cannot be read.
    BadImage,
    /// The desktop has something else, or nothing.
    Nothing,
    /// There is no desktop to ask. `remote` is so over SSH.
    Unreachable {
        remote: bool,
    },
    /// There is one, but it gave no proper answer.
    Failed,
}

impl Clipboard {
    pub fn start(reply: impl Fn(ClipboardReply) + Send + 'static) -> Self {
        let (requests, receiver) = channel();
        let (done, finished) = channel();
        thread::spawn(move || {
            serve(&receiver, reply);
            let _ = done.send(());
        });
        Self {
            pieces: Vec::new(),
            requests,
            finished,
            in_tmux: env::var_os("TMUX").is_some(),
        }
    }

    /// Not connected to the desktop.
    pub fn internal() -> Self {
        let (requests, _) = channel();
        let (_, finished) = channel();
        Self {
            pieces: Vec::new(),
            requests,
            finished,
            in_tmux: false,
        }
    }

    /// Other programs get the text with these line ends. Copying nothing keeps
    /// what is there, and returns false.
    pub fn copy(&mut self, pieces: Vec<String>, ends: LineEnds) -> bool {
        if pieces.iter().all(String::is_empty) {
            return false;
        }
        let text = ends.of(&join(&pieces, "\n"));
        let _ = self.requests.send(Request::Copy(text));
        self.pieces = pieces;
        true
    }

    /// Asks for a `Desktop` reply. Returns false if none will come.
    pub fn ask(&self) -> bool {
        self.requests.send(Request::Paste).is_ok()
    }

    /// Asks for a `Taken` reply with this number. Returns false if none will
    /// come.
    pub fn take(&self, number: u64) -> bool {
        self.requests.send(Request::Take(number)).is_ok()
    }

    /// Asks for an `Original` reply about text that the terminal has pasted.
    /// Returns false if none will come.
    ///
    /// tmux replaces each LF with CR, so CRLF arrives as two of them, just as
    /// an empty line does. Only tmux knows which it was.
    pub fn ask_for_original(&self, pasted: &str) -> bool {
        self.in_tmux
            && may_be_doubled(pasted)
            && self.requests.send(Request::Original(pasted.into())).is_ok()
    }

    /// What to paste, one piece per cursor if it was copied that way.
    pub fn paste(&self, desktop: Option<String>) -> Vec<String> {
        match desktop {
            // Another program has copied something since.
            Some(text) if !same_text(&text, &join(&self.pieces, "\n")) => vec![text],
            _ => self.pieces.clone(),
        }
    }

    /// Lets the desktop keep the text after the program ends.
    pub fn close(self) {
        drop(self.requests);
        let _ = self.finished.recv_timeout(Duration::from_secs(1));
    }
}

fn serve(requests: &Receiver<Request>, reply: impl Fn(ClipboardReply)) {
    let mut desktop = Desktop::default();
    while let Ok(request) = requests.recv() {
        reply(match request {
            Request::Copy(text) if is_remote() => {
                if text.len() > LARGEST_FOR_TERMINAL {
                    ClipboardReply::Copied("copied inside yoke only: too large to send".into())
                } else {
                    ClipboardReply::SendToTerminal(text)
                }
            }
            Request::Copy(text) => ClipboardReply::Copied(match desktop.set(text) {
                Ok(()) => "copied".into(),
                Err(e) => format!("copied inside yoke only: {e}"),
            }),
            Request::Paste if is_remote() => ClipboardReply::Desktop(None),
            Request::Paste => {
                ClipboardReply::Desktop(desktop.other().and_then(|d| d.get_text()).ok())
            }
            Request::Take(number) => ClipboardReply::Taken(
                number,
                if is_remote() {
                    Taken::Unreachable { remote: true }
                } else {
                    match desktop.other() {
                        // First, as file managers offer files as text too.
                        Ok(other) => match local_files(other.get().file_list()) {
                            Some(files) => Taken::Files(files),
                            None => match taken(other.get_text()) {
                                // Last, as spreadsheets offer a picture of
                                // their cells too.
                                Taken::Nothing => image(|| other.get_image()),
                                taken => taken,
                            },
                        },
                        Err(_) => Taken::Unreachable { remote: false },
                    }
                },
            ),
            Request::Original(pasted) => {
                ClipboardReply::Original(original(&|| Command::new("tmux"), &pasted, TMUX_WAIT))
            }
        });
    }
}

/// The files in a list that are on this machine, if there are any.
fn local_files(list: Result<Vec<PathBuf>, arboard::Error>) -> Option<Vec<PathBuf>> {
    let mut files = list.ok()?;
    // The name of another machine would come first.
    files.retain(|file| file.is_absolute());
    (!files.is_empty()).then_some(files)
}

fn taken(text: Result<String, arboard::Error>) -> Taken {
    match text {
        Ok(text) if text.is_empty() => Taken::Nothing,
        Ok(text) => Taken::Text(text),
        Err(arboard::Error::ContentNotAvailable) => Taken::Nothing,
        Err(_) => Taken::Failed,
    }
}

/// Reading an image also decodes it. An error there must not end this thread.
fn image(read: impl FnOnce() -> Result<arboard::ImageData<'static>, arboard::Error>) -> Taken {
    match catch_unwind(AssertUnwindSafe(read)) {
        Ok(Ok(image)) => Taken::Image {
            width: image.width,
            height: image.height,
            pixels: image.bytes.into_owned(),
        },
        Ok(Err(arboard::Error::ContentNotAvailable)) => Taken::Nothing,
        Ok(Err(arboard::Error::ConversionFailure)) | Err(_) => Taken::BadImage,
        Ok(Err(_)) => Taken::Failed,
    }
}

fn may_be_doubled(pasted: &str) -> bool {
    pasted.contains("\r\r") && !pasted.contains('\n')
}

/// The newest of tmux's buffers that it would paste as this text. The buffers
/// may hold passwords, so nothing else is done with them.
fn original(tmux: &dyn Fn() -> Command, pasted: &str, limit: Duration) -> Option<String> {
    let end = Instant::now() + limit;
    let ask = |args: &[&str]| {
        let mut command = tmux();
        command.args(args);
        output(command, end)
    };
    let list = ask(&["list-buffers", "-F", "#{buffer_size} #{buffer_name}"])?;
    // tmux lists the newest first.
    for line in String::from_utf8_lossy(&list).lines() {
        let Some((size, name)) = line.split_once(' ') else {
            continue;
        };
        if size.parse() != Ok(pasted.len()) {
            continue;
        }
        // It may have been deleted since.
        let text = ask(&["show-buffer", "-b", name]);
        if let Some(text) = text.and_then(|text| String::from_utf8(text).ok())
            && text.replace('\n', "\r") == pasted
        {
            return Some(text);
        }
    }
    None
}

/// What a program writes, if it succeeds in time.
fn output(mut command: Command, end: Instant) -> Option<Vec<u8>> {
    let left = end.checked_duration_since(Instant::now())?;
    command.stdin(Stdio::null()).stderr(Stdio::null());
    let mut child = command.stdout(Stdio::piped()).spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = stdout.read_to_end(&mut bytes);
        let _ = sender.send(read.map(|_| bytes));
    });
    let read = receiver.recv_timeout(left);
    if read.is_err() {
        let _ = child.kill();
    }
    let succeeded = child.wait().is_ok_and(|status| status.success());
    read.ok()?.ok().filter(|_| succeeded)
}

/// The clipboard of the desktop. Connections are made when they are needed.
#[derive(Default)]
struct Desktop {
    /// Reads everywhere, and writes where Wayland has an interface for it.
    other: Option<arboard::Clipboard>,
    x11: Option<Offer>,
    /// Whether to write by X11, once that is known.
    by_x11: Option<bool>,
}

impl Desktop {
    fn other(&mut self) -> Result<&mut arboard::Clipboard, arboard::Error> {
        if self.other.is_none() {
            self.other = Some(arboard::Clipboard::new()?);
        }
        Ok(self.other.as_mut().expect("just set"))
    }

    fn set(&mut self, text: String) -> Result<(), String> {
        let by_x11 = *self.by_x11.get_or_insert_with(|| {
            // Any answer means that the interface is there. GNOME has none.
            env::var_os("WAYLAND_DISPLAY").is_none() || is_primary_selection_supported().is_err()
        });
        if !by_x11 {
            let set = self.other().and_then(|other| other.set_text(text));
            return set.map_err(|error| error.to_string());
        }
        // The X server may have been started again.
        if self.x11.as_ref().is_none_or(|offer| !offer.works()) {
            self.x11 = Some(Offer::new(None)?);
        }
        self.x11.as_mut().expect("just set").set(text)
    }
}

/// Sends a copy with the OSC 52 sequence, which the terminal never confirms.
pub fn send_to_terminal(text: &str) -> io::Result<()> {
    execute!(stdout(), CopyToClipboard::to_clipboard_from(text))
}

/// Whether the user's terminal is on another machine.
pub fn is_remote() -> bool {
    // A tmux session can be left on one machine and joined from another, so
    // the variables it started with say nothing. tmux updates its own.
    if env::var_os("TMUX").is_some() {
        let asked = Command::new("tmux")
            .args(["show-environment", "SSH_CONNECTION"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        if let Ok(answer) = asked {
            return answer.stdout.starts_with(b"SSH_CONNECTION=");
        }
    }
    env::var_os("SSH_CONNECTION").is_some() || env::var_os("SSH_TTY").is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(10);

    /// Asks a shell script in place of tmux. `$3` is the buffer to show.
    fn ask(list: &str, show: &str, pasted: &str) -> Option<String> {
        let script = format!("case $1 in list-buffers) {list};; show-buffer) {show};; esac");
        let tmux = || {
            let mut command = Command::new("sh");
            command.args(["-c", &script, "tmux"]);
            command
        };
        original(&tmux, pasted, LONG)
    }

    #[test]
    fn a_desktop_without_text_is_not_one_that_fails() {
        assert_eq!(taken(Ok("a".into())), Taken::Text("a".into()));
        assert_eq!(taken(Ok(String::new())), Taken::Nothing);
        // Such as a picture.
        let other = arboard::Error::ContentNotAvailable;
        assert_eq!(taken(Err(other)), Taken::Nothing);
        let busy = arboard::Error::ClipboardOccupied;
        assert_eq!(taken(Err(busy)), Taken::Failed);
    }

    #[test]
    fn an_image_that_cannot_be_read_is_not_a_clipboard_that_fails() {
        let found = || {
            let bytes = vec![1, 2, 3, 255].into();
            Ok(arboard::ImageData {
                width: 1,
                height: 1,
                bytes,
            })
        };
        let expected = Taken::Image {
            width: 1,
            height: 1,
            pixels: vec![1, 2, 3, 255],
        };
        assert_eq!(image(found), expected);
        for (error, expected) in [
            (arboard::Error::ContentNotAvailable, Taken::Nothing),
            (arboard::Error::ConversionFailure, Taken::BadImage),
            (arboard::Error::ClipboardOccupied, Taken::Failed),
        ] {
            assert_eq!(image(|| Err(error)), expected);
        }
        assert_eq!(image(|| panic!("in a decoder")), Taken::BadImage);
    }

    #[test]
    fn only_files_of_this_machine_count() {
        let files = |all: &[&str]| all.iter().map(PathBuf::from).collect::<Vec<_>>();
        let list = files(&["/a b.txt", "other/c.txt"]);
        assert_eq!(local_files(Ok(list)), Some(files(&["/a b.txt"])));
        assert_eq!(local_files(Ok(files(&["other/c.txt"]))), None);
        assert_eq!(local_files(Ok(Vec::new())), None);
        assert_eq!(local_files(Err(arboard::Error::ContentNotAvailable)), None);
    }

    #[test]
    fn tmux_knows_what_it_has_pasted() {
        let crlf = "printf 'a\\r\\n\\r\\nb'";
        let found = Some("a\r\n\r\nb".to_owned());
        assert_eq!(ask("echo '6 buffer0'", crlf, "a\r\r\r\rb"), found);
        // Empty lines stay what they are.
        let lf = "printf 'a\\n\\nb'";
        let found = Some("a\n\nb".to_owned());
        assert_eq!(ask("echo '4 a name'", lf, "a\r\rb"), found);
        // The size is in bytes.
        let text = "printf 'ä€\\r\\n'";
        let found = Some("ä€\r\n".to_owned());
        assert_eq!(ask("echo '7 b'", text, "ä€\r\r"), found);
    }

    #[test]
    fn the_newest_buffer_that_fits_is_taken() {
        let list = "printf '9 long\\n4 other\\n4 gone\\n4 crlf\\n4 lf\\n'";
        let show = "case $3 in \
            other) printf 'wxyz';; \
            crlf) printf 'a\\r\\nb';; \
            lf) printf 'a\\n\\nb';; \
            long) printf 'a\\n\\nb';; \
            *) exit 1;; esac";
        assert_eq!(ask(list, show, "a\r\rb"), Some("a\r\nb".into()));
        // A size that is wrong is never looked at.
        assert_eq!(ask("echo '9 long'", show, "a\r\rb"), None);
        assert_eq!(ask("echo '4 other'", show, "a\r\rb"), None);
    }

    #[test]
    fn a_tmux_that_fails_or_hangs_is_given_up() {
        for list in ["exit 1", "echo '4 lf'; exit 1", "echo nonsense", ":"] {
            assert_eq!(ask(list, "printf 'a\\n\\nb'", "a\r\rb"), None, "{list}");
        }
        let missing = || Command::new("/nowhere/tmux");
        assert_eq!(original(&missing, "a\r\rb", LONG), None);
        let hangs = || {
            let mut command = Command::new("sh");
            command.args(["-c", "exec sleep 60"]);
            command
        };
        let start = Instant::now();
        assert_eq!(original(&hangs, "a\r\rb", Duration::from_millis(50)), None);
        assert!(start.elapsed() < LONG);
    }

    #[test]
    fn tmux_is_asked_only_if_line_ends_may_be_doubled() {
        for (pasted, expected) in [
            ("a\r\rb", true),
            ("a\rb\r", false),
            ("a\r\n\r\nb", false),
            ("a\r\rb\n", false),
            ("", false),
        ] {
            assert_eq!(may_be_doubled(pasted), expected, "{pasted:?}");
        }
        let (requests, receiver) = channel();
        let mut clipboard = Clipboard::internal();
        clipboard.requests = requests;
        assert!(!clipboard.ask_for_original("a\r\rb"));
        clipboard.in_tmux = true;
        assert!(!clipboard.ask_for_original("a\rb"));
        assert!(clipboard.ask_for_original("a\r\rb"));
        let asked: Vec<_> = receiver.try_iter().collect();
        assert!(matches!(&asked[..], [Request::Original(text)] if text == "a\r\rb"));
    }

    #[test]
    fn other_programs_get_one_kind_of_line_end() {
        let (requests, receiver) = channel();
        let mut clipboard = Clipboard::internal();
        clipboard.requests = requests;
        let pieces = |all: &[&str]| all.iter().map(|&p| p.to_owned()).collect::<Vec<_>>();
        for copied in [
            pieces(&["a\n\nb", "c\n"]),
            pieces(&["a\r\n\r\nb", "c\r\n"]),
            pieces(&["a\n\r\nb", "c\r\n"]),
        ] {
            for (ends, expected) in [
                (LineEnds::Linux, "a\n\nb\nc\n"),
                (LineEnds::Windows, "a\r\n\r\nb\r\nc\r\n"),
            ] {
                assert!(clipboard.copy(copied.clone(), ends));
                let Ok(Request::Copy(sent)) = receiver.try_recv() else {
                    panic!("nothing was sent");
                };
                assert_eq!(sent, expected);
                // The pieces are known again, whatever the desktop did to them.
                for ends in [LineEnds::Linux, LineEnds::Windows] {
                    let desktop = Some(ends.of(&sent));
                    assert_eq!(clipboard.paste(desktop), copied);
                }
            }
        }
        // A lone CR is part of a line.
        assert_eq!(LineEnds::Windows.of("a\rb\n"), "a\rb\r\n");
        assert_eq!(clipboard.paste(Some("a\nb\nc\n".into())), ["a\nb\nc\n"]);
        assert!(!clipboard.copy(pieces(&["", ""]), LineEnds::Linux));
        assert!(receiver.try_recv().is_err());
    }
}
