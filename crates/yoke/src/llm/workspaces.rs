//! Settings that can be different for single workspaces: the toolboxes, and the
//! user's own instructions.

use std::path::{Path, PathBuf};

use toml::{Table, Value};

use crate::config;
use crate::tools::servers::is_name;
use crate::tools::{Boxes, State, Toolbox};

/// The most characters of instructions, general ones and those of a workspace
/// together.
const LONGEST: usize = 8_000;

/// Something in general, and for the workspaces in some folders.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Scoped<T> {
    general: T,
    workspaces: Vec<(PathBuf, T)>,
}

impl<T: Default> Default for Scoped<T> {
    fn default() -> Self {
        Self {
            general: T::default(),
            workspaces: Vec::new(),
        }
    }
}

const AS_TABLES: &str = "workspaces must be written as [[….workspaces]]";

impl<T> Scoped<T> {
    /// Reads a section. `one` reads what can be there in general and for each
    /// workspace.
    fn read(mut values: Table, one: impl Fn(Table) -> Result<T, String>) -> Result<Self, String> {
        let workspaces = match values.remove("workspaces") {
            None => Vec::new(),
            Some(Value::Array(workspaces)) => workspaces,
            Some(_) => return Err(AS_TABLES.into()),
        };
        let workspace = |value| {
            let Value::Table(mut values) = value else {
                return Err(AS_TABLES.to_owned());
            };
            let folder = values.remove("folder");
            let folder = folder.as_ref().and_then(Value::as_str);
            let folder = folder.ok_or("each workspace needs a folder, as text")?;
            Ok((real(absolute(folder)?), one(values)?))
        };
        Ok(Self {
            workspaces: workspaces
                .into_iter()
                .map(workspace)
                .collect::<Result<_, _>>()?,
            general: one(values)?,
        })
    }

    /// What is said for the nearest folder that the workspace is in.
    fn nearest(&self, workspace: &Path) -> Option<&T> {
        if self.workspaces.is_empty() {
            return None;
        }
        let workspace = real(workspace.to_owned());
        let fit = self.workspaces.iter();
        let fit = fit.filter(|(folder, _)| workspace.starts_with(folder));
        let nearest = fit.max_by_key(|(folder, _)| folder.components().count());
        nearest.map(|(_, one)| one)
    }
}

/// Without links, if it is there.
fn real(path: PathBuf) -> PathBuf {
    path.canonicalize().unwrap_or(path)
}

/// `~/` is the user's own folder.
fn absolute(folder: &str) -> Result<PathBuf, String> {
    let path = config::expand(folder);
    if path.is_absolute() {
        Ok(path)
    } else {
        Err(format!("the folder {folder} must begin with / or ~/"))
    }
}

/// The states of some toolboxes. The others are as they would be otherwise.
type States = Vec<(String, State)>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Toolboxes(Scoped<States>);

impl Toolboxes {
    pub fn read(values: Table) -> Result<Self, String> {
        let one = |values: Table| {
            let states = values.into_iter().map(|(name, state)| {
                // It can be one of a tool server that does not run now.
                if !is_name(&name) {
                    return Err(format!("\"{name}\" cannot be the name of a toolbox"));
                }
                // Otherwise a slip in `workspace = "off"` would leave it open.
                if let Some(meant) = Toolbox::meant(&name) {
                    return Err(format!("there is no toolbox \"{name}\": write {meant}"));
                }
                let state = state.as_str().and_then(State::parse);
                let state = state.ok_or_else(|| format!("{name} must be off, offer or open"))?;
                Ok((name, state))
            });
            states.collect::<Result<_, String>>()
        };
        Scoped::read(values, one).map(Self)
    }

    /// For a dialog that begins now, in this workspace if one is open.
    pub fn boxes(&self, workspace: Option<&Path>) -> Boxes {
        let mut boxes = Boxes::default();
        let nearest = workspace.and_then(|workspace| self.0.nearest(workspace));
        for (toolbox, state) in self.0.general.iter().chain(nearest.into_iter().flatten()) {
            boxes.set_named(toolbox, *state);
        }
        boxes
    }
}

/// What the user tells every model, or every model in a workspace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Instructions(Scoped<String>);

impl Instructions {
    pub fn read(values: Table) -> Result<Self, String> {
        let one = |values: Table| {
            let mut text = String::new();
            for (name, value) in values {
                if name != "instructions" {
                    return Err(super::unknown(&name));
                }
                let given = value.as_str().ok_or("instructions must be text")?;
                given.trim().clone_into(&mut text);
            }
            Ok(text)
        };
        let read = Scoped::read(values, one)?;
        let length = |text: &String| text.chars().count();
        let longest = read.workspaces.iter().map(|(_, text)| length(text)).max();
        if length(&read.general) + longest.unwrap_or(0) > LONGEST {
            return Err(format!(
                "instructions can have {LONGEST} characters, together with those of a workspace"
            ));
        }
        Ok(Self(read))
    }

    /// The general ones first. Empty if there are none.
    pub fn text(&self, workspace: Option<&Path>) -> String {
        let nearest = workspace.and_then(|workspace| self.0.nearest(workspace));
        let texts = [Some(&self.0.general), nearest].into_iter().flatten();
        let texts: Vec<_> = texts.filter(|text| !text.is_empty()).cloned().collect();
        texts.join("\n\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    fn table(text: &str) -> Table {
        text.parse().unwrap()
    }

    #[test]
    fn the_nearest_folder_counts() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        for name in ["code/boot/loader", "code/bootleg", "other"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        symlink(root.join("code/boot"), root.join("link")).unwrap();
        let at = |name: &str| root.join(name);
        let text = format!(
            "time = \"off\"\n\
             [[workspaces]]\nfolder = \"{0}/link\"\ntime = \"open\"\n\
             [[workspaces]]\nfolder = \"{0}/code\"\nworkspace = \"offer\"\n",
            root.display()
        );
        let toolboxes = Toolboxes::read(table(&text)).unwrap();
        let states = |workspace: Option<&Path>| {
            let boxes = toolboxes.boxes(workspace);
            (boxes.state(Toolbox::Workspace), boxes.state(Toolbox::Time))
        };
        assert_eq!(states(None), (State::Open, State::Off));
        assert_eq!(states(Some(&at("other"))), (State::Open, State::Off));
        assert_eq!(states(Some(&at("code"))), (State::Offer, State::Off));
        // Not below code/boot, although it begins with the same letters.
        assert_eq!(
            states(Some(&at("code/bootleg"))),
            (State::Offer, State::Off)
        );
        // By a link, and nearer than code, whose settings do not count then.
        for name in ["code/boot", "code/boot/loader", "link/loader"] {
            assert_eq!(states(Some(&at(name))), (State::Open, State::Open));
        }
        // What is said when nothing is.
        let boxes = Toolboxes::default().boxes(None);
        assert_eq!(boxes.state(Toolbox::Workspace), State::Open);
        assert_eq!(boxes.state(Toolbox::Time), State::Offer);
    }

    #[test]
    fn a_box_can_be_of_a_server() {
        let text = "web = \"offer\"\npdf = \"open\"\n\
                    [[workspaces]]\nfolder = \"/a\"\nweb = \"off\"\n";
        let toolboxes = Toolboxes::read(table(text)).unwrap();
        let others = |workspace: Option<&Path>| {
            let boxes = toolboxes.boxes(workspace);
            let others = boxes.others().map(|(name, state)| (name.to_owned(), state));
            others.collect::<Vec<_>>()
        };
        let (web, pdf) = (("web".into(), State::Offer), ("pdf".into(), State::Open));
        assert_eq!(others(None), [pdf.clone(), web]);
        assert_eq!(others(Some(Path::new("/a/b"))), [pdf]);
    }

    #[test]
    fn instructions_are_joined() {
        let text = "instructions = \" Be brief. \"\n\
                    [[workspaces]]\nfolder = \"/a\"\ninstructions = \"Intel syntax.\"\n";
        let instructions = Instructions::read(table(text)).unwrap();
        assert_eq!(instructions.text(None), "Be brief.");
        assert_eq!(instructions.text(Some(Path::new("/b"))), "Be brief.");
        assert_eq!(
            instructions.text(Some(Path::new("/a/c"))),
            "Be brief.\n\nIntel syntax."
        );
        assert_eq!(Instructions::default().text(None), "");
    }

    #[test]
    fn mistakes_are_explained() {
        let boxes = |text| Toolboxes::read(table(text)).unwrap_err();
        assert_eq!(
            boxes("\"my box\" = \"open\""),
            "\"my box\" cannot be the name of a toolbox"
        );
        for (wrong, right) in [
            ("workspce", "workspace"),
            ("worskpace", "workspace"),
            ("workspace2", "workspace"),
            // Not a slip, but it must not leave the workspace open.
            ("project", "workspace"),
            ("tme", "time"),
            ("times", "time"),
            ("external_llm", "external-llm"),
        ] {
            let error = format!("there is no toolbox \"{wrong}\": write {right}");
            let text = format!("{wrong} = \"off\"");
            assert_eq!(Toolboxes::read(table(&text)).unwrap_err(), error);
        }
        assert_eq!(boxes("time = true"), "time must be off, offer or open");
        assert_eq!(
            boxes("[[workspaces]]\ntime = \"open\""),
            "each workspace needs a folder, as text"
        );
        assert_eq!(
            boxes("[[workspaces]]\nfolder = \"code\""),
            "the folder code must begin with / or ~/"
        );
        assert!(boxes("workspaces = 1").starts_with("workspaces must be written as"));
        let prompt = |text: &str| Instructions::read(table(text)).unwrap_err();
        assert_eq!(prompt("text = \"a\""), "there is no setting \"text\" there");
        let long = "é".repeat(LONGEST / 2 + 1);
        let text = format!(
            "instructions = \"{long}\"\n[[workspaces]]\nfolder = \"/a\"\ninstructions = \"{long}\""
        );
        assert!(prompt(&text).starts_with("instructions can have 8000 characters"));
    }
}
