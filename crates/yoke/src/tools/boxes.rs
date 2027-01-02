//! Toolboxes: named sets of tools. A model has the tools of those that are
//! open, and can open those that are on offer.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use yoke_llm::{Call, Tool};

use super::servers::{Served, ServerTool};
use super::{Failure, Outcome, time, tool, workspace_tools};
use crate::words::names;

const OPEN: &str = "open_toolbox";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toolbox {
    Workspace,
    Time,
}

/// In the order in which a model sees them.
const ALL: [Toolbox; 2] = [Toolbox::Workspace, Toolbox::Time];

/// A box of a tool server. yoke explains a slip in its name too, as in those of
/// its own.
const EXTERNAL: &str = "external-llm";

impl Toolbox {
    pub fn named(name: &str) -> Option<Self> {
        ALL.into_iter().find(|toolbox| toolbox.name() == name)
    }

    /// What a name that is not there was probably meant to be.
    pub fn meant(name: &str) -> Option<&'static str> {
        // Otherwise it would be taken for the box of a tool server, and
        // `project = "off"` would leave the files open to a model.
        if name == "project" {
            return Some(Self::Workspace.name());
        }
        let near = |known: &&str| {
            let slips = if known.len() > 5 { 2 } else { 1 };
            *known != name && distance(known, name) <= slips
        };
        ALL.map(Self::name).into_iter().chain([EXTERNAL]).find(near)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::Time => "time",
        }
    }

    /// What it is for, as the model sees it.
    fn purpose(self) -> &'static str {
        match self {
            Self::Workspace => {
                "List, read, search, change, create, replace, move and delete files in the user's \
                 workspace"
            }
            Self::Time => "The current date and time, and sums with dates",
        }
    }

    fn tools(self, edits: bool) -> Vec<Tool> {
        match self {
            Self::Workspace => workspace_tools(edits),
            Self::Time => time::tools(),
        }
    }
}

/// How many letters have to be added, left out or changed.
fn distance(a: &str, b: &str) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.bytes().enumerate() {
        let mut before = i;
        row[0] = i + 1;
        for (j, y) in b.bytes().enumerate() {
            let changed = before + usize::from(x != y);
            before = row[j + 1];
            row[j + 1] = changed.min(before + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// The model does not know of it.
    #[default]
    Off,
    /// The model can open it.
    Offer,
    Open,
}

names! { State { Off: "off", Offer: "offer", Open: "open" } }

/// The state of each toolbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Boxes {
    own: [State; ALL.len()],
    /// Those of tool servers, by name, unless they are off.
    others: BTreeMap<String, State>,
}

impl Default for Boxes {
    /// Unless the user has said something else.
    fn default() -> Self {
        let mut boxes = Self::NONE;
        boxes.set(Toolbox::Workspace, State::Open);
        boxes.set(Toolbox::Time, State::Offer);
        boxes
    }
}

impl Boxes {
    pub const NONE: Self = Self {
        own: [State::Off; ALL.len()],
        others: BTreeMap::new(),
    };

    pub fn state(&self, toolbox: Toolbox) -> State {
        self.own[toolbox as usize]
    }

    pub fn set(&mut self, toolbox: Toolbox, state: State) {
        self.own[toolbox as usize] = state;
    }

    /// By a name that can be of a server's box. Nobody knows here whether there
    /// is one.
    pub fn set_named(&mut self, name: &str, state: State) {
        if let Some(toolbox) = Toolbox::named(name) {
            self.set(toolbox, state);
        } else if state == State::Off {
            self.others.remove(name);
        } else {
            self.others.insert(name.to_owned(), state);
        }
    }

    pub fn state_named(&self, name: &str) -> State {
        match Toolbox::named(name) {
            Some(toolbox) => self.state(toolbox),
            None => self.others.get(name).copied().unwrap_or_default(),
        }
    }

    /// The boxes of servers that are not off.
    pub fn others(&self) -> impl Iterator<Item = (&str, State)> {
        let others = self.others.iter();
        others.map(|(name, state)| (name.as_str(), *state))
    }

    /// Those of yoke's own that are off are on offer, but not the one for the
    /// workspace if none is open. One of a server stays off: it can be a
    /// stranger's program.
    pub fn offer_all(&mut self, workspace: bool) {
        for toolbox in ALL {
            if self.state(toolbox) == State::Off && (workspace || toolbox != Toolbox::Workspace) {
                self.set(toolbox, State::Offer);
            }
        }
    }

    /// Those that the model has opened in these calls are open.
    pub fn open_as_in<'a>(&mut self, calls: impl IntoIterator<Item = &'a (Call, Outcome)>) {
        let opened = calls
            .into_iter()
            .filter(|(call, o)| is_opening(call) && !o.failed);
        for (call, _) in opened {
            if let Some(name) = named_in(call) {
                self.set_named(&name, State::Open);
            }
        }
    }

    pub fn open(&self) -> impl Iterator<Item = Toolbox> {
        ALL.into_iter()
            .filter(|toolbox| self.state(*toolbox) == State::Open)
    }

    /// For the file of a dialog.
    pub fn to_json(&self) -> Value {
        let own = ALL.map(|toolbox| (toolbox.name(), self.state(toolbox)));
        let states = own.into_iter().chain(self.others());
        let states = states.map(|(name, state)| (name.to_owned(), state.name().into()));
        Value::Object(states.collect())
    }

    /// What is not in the file is off.
    pub fn from_json(value: &Value) -> Self {
        let mut boxes = Self::NONE;
        for (name, state) in value.as_object().into_iter().flatten() {
            let state = state.as_str().and_then(State::parse);
            boxes.set_named(name, state.unwrap_or_default());
        }
        boxes
    }
}

/// The toolbox that a call wants to open.
fn named_in(call: &Call) -> Option<String> {
    let arguments: Value = serde_json::from_str(&call.arguments).ok()?;
    arguments["name"].as_str().map(str::to_owned)
}

/// What a model may use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allowed {
    pub boxes: Boxes,
    /// The model may propose changes, if the box for the workspace is open.
    pub edits: bool,
    /// What tool servers have. Without that, the state of their boxes means
    /// nothing.
    pub served: Served,
}

impl Default for Allowed {
    /// Nothing.
    fn default() -> Self {
        Self {
            boxes: Boxes::NONE,
            edits: false,
            served: Served::default(),
        }
    }
}

impl Allowed {
    /// The files of the workspace, and nothing else.
    pub fn workspace(edits: bool) -> Self {
        let mut allowed = Self {
            edits,
            ..Self::default()
        };
        allowed.set(Toolbox::Workspace, State::Open);
        allowed
    }

    #[cfg(test)]
    pub fn state(&self, toolbox: Toolbox) -> State {
        self.boxes.state(toolbox)
    }

    pub fn set(&mut self, toolbox: Toolbox, state: State) {
        self.boxes.set(toolbox, state);
    }

    /// Whether there is anything that a model could use.
    pub fn any(&self) -> bool {
        self.boxes != Boxes::NONE
    }

    /// Whether the model has heard of toolboxes. If it has opened the last one,
    /// it may still ask for one again.
    pub(super) fn has_boxes(&self) -> bool {
        self.boxes != Self::workspace(self.edits).boxes
    }

    /// The name and purpose of each box in a state, first yoke's own.
    fn with(&self, state: State) -> Vec<(&str, &str)> {
        let own = ALL
            .iter()
            .map(|toolbox| (toolbox.name(), toolbox.purpose()));
        let all = own.chain(self.served.boxes());
        let all = all.filter(|(name, _)| self.boxes.state_named(name) == state);
        all.collect()
    }

    fn tools_in(&self, toolbox: &str) -> Vec<Tool> {
        match Toolbox::named(toolbox) {
            Some(toolbox) => toolbox.tools(self.edits),
            None => self.served.tools(toolbox),
        }
    }

    /// The tools as the model sees them. The same as long as nothing changes,
    /// for the server's cache.
    pub fn tools(&self) -> Vec<Tool> {
        let open = self.with(State::Open).into_iter();
        let mut tools: Vec<_> = open.flat_map(|(name, _)| self.tools_in(name)).collect();
        let offered = self.with(State::Offer);
        if !offered.is_empty() {
            tools.push(opener(&offered));
        }
        tools
    }

    /// A tool of a server, if its box is open.
    pub(super) fn server_tool(&self, name: &str) -> Option<ServerTool> {
        let open = self.with(State::Open);
        let mut open = open
            .iter()
            .filter(|(name, _)| Toolbox::named(name).is_none());
        let has = open.any(|(toolbox, _)| self.has(toolbox, name));
        has.then(|| self.served.tool(name)).flatten()
    }

    /// The servers that run programs in these calls. A box that one of them
    /// opens is open for the ones after it.
    pub fn that_run(&self, calls: &[Call]) -> BTreeSet<String> {
        let mut then = self.clone();
        let mut servers = BTreeSet::new();
        for call in calls {
            if is_opening(call) {
                let _ = named_in(call).map(|name| then.open(&name));
            } else if let Some(tool) = then.server_tool(&call.name) {
                servers.extend(tool.runs().map(str::to_owned));
            }
        }
        servers
    }

    fn has(&self, toolbox: &str, tool: &str) -> bool {
        self.tools_in(toolbox).iter().any(|t| t.name == tool)
    }

    /// Why the model cannot use a tool that is not in its list.
    pub(super) fn missing(&self, name: &str) -> String {
        let offered = self.with(State::Offer);
        if let Some((toolbox, _)) = offered.iter().find(|(toolbox, _)| self.has(toolbox, name)) {
            return format!("open the toolbox {toolbox} first");
        }
        let tools = self.tools();
        let names: Vec<_> = tools.iter().map(|tool| &*tool.name).collect();
        format!("no tool named {name}; available: {}", names.join(", "))
    }

    /// Opens a box for the model, and says what is in it.
    pub(super) fn open(&mut self, name: &str) -> Result<String, Failure> {
        let is = |state| self.with(state).iter().any(|(known, _)| *known == name);
        let (open, offered) = (is(State::Open), is(State::Offer));
        if !open && !offered {
            let offered = self.with(State::Offer);
            let offered: Vec<_> = offered.into_iter().map(|(name, _)| name).collect();
            let offered = offered.join(", ");
            return Err(format!("no toolbox named {name}; on offer: {offered}").into());
        }
        let tools = self.tools_in(name);
        let tools: Vec<_> = tools.iter().map(|tool| &*tool.name).collect();
        let tools = tools.join(", ");
        if open {
            return Ok(format!("{name} is open already. Its tools: {tools}"));
        }
        self.boxes.set_named(name, State::Open);
        Ok(format!("Opened {name}. New tools: {tools}"))
    }
}

/// Every tool that there is, whatever a model may use, but without those of
/// tool servers.
pub(super) fn every() -> Vec<Tool> {
    let tools = ALL.into_iter().flat_map(|toolbox| toolbox.tools(true));
    let all = ALL.map(|toolbox| (toolbox.name(), toolbox.purpose()));
    tools.chain([opener(&all)]).collect()
}

pub fn is_opening(call: &Call) -> bool {
    call.name == OPEN
}

fn opener(offered: &[(&str, &str)]) -> Tool {
    let mut description = "Open a set of further tools. Look here first when the task needs \
                           something that your tools cannot do. Open what you need as early as \
                           you can. Toolboxes:"
        .to_owned();
    for (name, purpose) in offered {
        description += &format!("\n- {name}: {purpose}");
    }
    let names: Vec<_> = offered.iter().map(|(name, _)| name).collect();
    let name = json!({ "type": "string", "enum": names });
    tool(OPEN, &description, json!({ "name": name }), &["name"])
}
