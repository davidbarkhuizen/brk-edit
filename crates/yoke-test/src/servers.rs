//! Tool servers in the place of real ones, by docs/spec-tool-servers.md.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;

use serde_json::{Value, json};

use crate::{Request, WAIT, closed, respond};

pub const SECRET: &str = "0123456789abcdef0123456789abcdef";

/// A tool that takes one text.
pub fn tool(name: &str, toolbox: &str, argument: &str, uses: Value) -> Value {
    json!({
        "name": name,
        "box": toolbox,
        "description": format!("What {name} does"),
        "parameters": {
            "type": "object",
            "properties": {
                argument: { "type": "string", "description": "What it takes" },
                "count": { "type": "integer", "description": "How many", "minimum": 1 },
            },
            "required": [argument],
        },
        "uses": uses,
        "seconds": 20,
    })
}

pub fn server(name: &str, boxes: &[&str], tools: Value) -> Value {
    let boxes = boxes.iter();
    let boxes = boxes.map(|name| json!({ "name": name, "purpose": format!("For {name}") }));
    json!({
        "interface": 1,
        "name": name,
        "boxes": boxes.collect::<Vec<_>>(),
        "tools": tools,
        "problems": [],
    })
}

/// Something like web-tool-service.
pub fn web() -> Value {
    let fetch = json!({ "sends_to": "any site", "returns": "stranger" });
    let read = json!({ "files": ["path"], "returns": "private" });
    server(
        "web-tool-service",
        &["web", "pdf"],
        json!([
            tool("fetch_url", "web", "url", fetch),
            tool("read_pdf", "pdf", "path", read.clone()),
            tool("read_html", "pdf", "path", read),
        ]),
    )
}

/// Something like yoke-query-proxy.
pub fn external() -> Value {
    let uses = json!({ "sends_to": "brave.ai", "returns": "stranger" });
    let mut query = tool("query_external_llm", "external-llm", "question", uses);
    let properties = query["parameters"]["properties"].as_object_mut();
    properties.unwrap().remove("count");
    server("yoke-query-proxy", &["external-llm"], json!([query]))
}

/// Something that keeps a state for each dialog.
pub fn bench() -> Value {
    let uses = json!({ "returns": "public" });
    let mut info = server(
        "bench",
        &["bench"],
        json!([tool("work", "bench", "text", uses)]),
    );
    info["context"] = true.into();
    info
}

/// The same, with a tool that runs programs of a model.
pub fn lab() -> Value {
    let mut info = bench();
    info["name"] = "lab".into();
    let uses = json!({ "returns": "public", "runs": true });
    let tools = info["tools"].as_array_mut().unwrap();
    tools.push(tool("run", "bench", "text", uses));
    info
}

/// Says that a server is there, with these fields instead of the right ones.
fn announce(file: &Path, port: u16, secret: &str, other: &Value) {
    let mut text = json!({
        "interface": 1,
        "name": file.file_stem().unwrap().to_str().unwrap(),
        "address": format!("http://127.0.0.1:{port}"),
        "secret": secret,
    });
    for (name, value) in other.as_object().unwrap() {
        text[name] = value.clone();
    }
    let new = file.with_extension("new");
    fs::write(&new, text.to_string()).unwrap();
    fs::set_permissions(&new, fs::Permissions::from_mode(0o600)).unwrap();
    fs::rename(&new, file).unwrap();
}

/// Makes the folder in which servers say that they are there.
fn file_in(folder: &Path, info: &Value) -> PathBuf {
    fs::create_dir_all(folder).unwrap();
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).unwrap();
    folder.join(format!("{}.json", info["name"].as_str().unwrap()))
}

fn listen() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, port)
}

/// A call that arrived at a server.
pub struct Put {
    pub tool: String,
    pub body: Value,
    stream: TcpStream,
}

impl Put {
    pub fn answer(self, answer: &Value) {
        self.respond("200 OK", answer);
    }

    pub fn text(self, text: &str) {
        self.answer(&json!({ "text": text }));
    }

    pub fn respond(mut self, status: &str, body: &Value) {
        let _ = respond(&mut self.stream, status, &body.to_string());
    }

    pub fn closed(self) {
        closed(self.stream);
    }
}

/// A server that has announced itself. The test answers its calls.
pub struct Fake {
    pub info: Arc<Mutex<Value>>,
    pub calls: Receiver<Put>,
    pub file: PathBuf,
    port: u16,
}

impl Fake {
    /// In a folder that is made for it.
    pub fn new(folder: &Path, info: Value) -> Self {
        let file = file_in(folder, &info);
        let (listener, port) = listen();
        let info = Arc::new(Mutex::new(info));
        let (send, calls) = channel();
        let known = Arc::clone(&info);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let request = Request::read(&stream);
                let secret = format!("Bearer {SECRET}");
                assert_eq!(request.header("authorization"), Some(&*secret));
                if request.line() == "GET /v1/info HTTP/1.1" {
                    let info = known.lock().unwrap().to_string();
                    let _ = respond(&mut stream, "200 OK", &info);
                    continue;
                }
                let tool = request.line().strip_prefix("POST /v1/tools/").unwrap();
                let tool = tool.strip_suffix(" HTTP/1.1").unwrap().to_owned();
                let body = request.json();
                if send.send(Put { tool, body, stream }).is_err() {
                    return;
                }
            }
        });
        let fake = Self {
            info,
            calls,
            file,
            port,
        };
        fake.announce(&json!({}));
        fake
    }

    pub fn announce(&self, other: &Value) {
        announce(&self.file, self.port, SECRET, other);
    }

    #[track_caller]
    pub fn next(&self) -> Put {
        self.calls.recv_timeout(WAIT).unwrap()
    }
}

/// A server that keeps a state for each dialog, and does what section 7 says.
pub struct Keeper {
    file: PathBuf,
    port: Mutex<u16>,
    state: Arc<(Mutex<Bench>, Condvar)>,
}

/// What it knows, and what it is to do.
#[derive(Default)]
pub struct Bench {
    info: Value,
    secret: String,
    pub contexts: HashMap<String, Context>,
    /// Each request but those for `info`, such as `PUT context`.
    pub requests: Vec<String>,
    /// The texts of the calls that were carried out.
    pub done: Vec<String>,
    /// So many of the next calls lose their connection. The work goes on.
    pub cut: usize,
    /// So many of the next calls lose it before they begin.
    pub drop: usize,
    /// It does not keep answers, only that the calls came.
    pub forgets: bool,
    /// The name of its machine, if it says one.
    pub machine: Option<String>,
    /// Calls do not end until this is false, or they are stopped.
    pub hold: bool,
}

#[derive(Default)]
pub struct Context {
    /// By their `request_id`: what they were, and the answer once it is there.
    calls: HashMap<String, (Value, Option<(u16, Value)>)>,
    running: Option<String>,
    pub stopped: HashSet<String>,
}

fn error(status: u16, code: &str) -> (u16, Value) {
    let error = json!({ "code": code, "message": code.replace('_', " ") });
    (status, json!({ "error": error }))
}

impl Keeper {
    pub fn new(folder: &Path, info: Value) -> Self {
        let keeper = Self {
            file: file_in(folder, &info),
            port: Mutex::new(0),
            state: Arc::default(),
        };
        keeper.now().info = info;
        keeper.start();
        keeper
    }

    pub fn now(&self) -> MutexGuard<'_, Bench> {
        self.state.0.lock().unwrap()
    }

    /// Changes something, and lets calls that wait see it.
    pub fn set(&self, change: impl FnOnce(&mut Bench)) {
        change(&mut self.now());
        self.state.1.notify_all();
    }

    #[track_caller]
    pub fn until(&self, what: &str, done: impl Fn(&Bench) -> bool) {
        let waits = self
            .state
            .1
            .wait_timeout_while(self.now(), WAIT, |b| !done(b));
        let (now, late) = waits.unwrap();
        assert!(!late.timed_out(), "no {what}: {:?}", now.requests);
    }

    /// Begins anew with another port and secret, and without its contexts.
    pub fn restart(&self) {
        self.set(|bench| bench.contexts.clear());
        self.start();
    }

    /// The same, but it has kept them.
    pub fn start(&self) {
        let (listener, port) = listen();
        let secret = format!("{SECRET}{port}");
        self.now().secret.clone_from(&secret);
        *self.port.lock().unwrap() = port;
        let state = Arc::clone(&self.state);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let (state, secret) = (Arc::clone(&state), secret.clone());
                thread::spawn(move || serve(&state, &secret, stream.unwrap()));
            }
        });
        self.back();
    }

    /// Says that it is on this machine.
    pub fn on(&self, machine: &str) {
        self.now().machine = Some(machine.into());
        self.back();
    }

    /// Nobody finds it any more.
    pub fn away(&self) {
        fs::remove_file(&self.file).unwrap();
    }

    pub fn back(&self) {
        let (secret, machine) = {
            let now = self.now();
            (now.secret.clone(), now.machine.clone())
        };
        let machine = json!({ "machine": machine });
        announce(&self.file, *self.port.lock().unwrap(), &secret, &machine);
    }
}

fn serve(state: &(Mutex<Bench>, Condvar), secret: &str, mut stream: TcpStream) {
    let request = Request::read(&stream);
    let mut bench = state.0.lock().unwrap();
    // One that was replaced is not there any more.
    if bench.secret != secret {
        return;
    }
    assert_eq!(
        request.header("authorization"),
        Some(&*format!("Bearer {secret}"))
    );
    let mut line = request.line().split(' ');
    let (method, path) = (line.next().unwrap(), line.next().unwrap());
    let parts: Vec<_> = path.split('/').skip(2).collect();
    let mut cut = false;
    let (status, body) = match (method, &parts[..]) {
        ("GET", ["info"]) => (200, bench.info.clone()),
        ("PUT", ["contexts", id]) => {
            bench.requests.push("PUT context".into());
            bench.contexts.entry((*id).to_owned()).or_default();
            (200, json!({}))
        }
        ("DELETE", ["contexts", id]) => {
            bench.requests.push("DELETE context".into());
            bench.contexts.remove(*id);
            (200, json!({}))
        }
        ("POST", ["contexts", id, "stop"]) => {
            bench.requests.push("POST stop".into());
            let call = request.json()["request_id"].as_str().unwrap().to_owned();
            if let Some(context) = bench.contexts.get_mut(*id) {
                context.stopped.insert(call.clone());
                state.1.notify_all();
                let runs = |bench: &mut Bench| {
                    let context = bench.contexts.get(*id);
                    context.is_some_and(|c| c.running.as_ref() == Some(&call))
                };
                drop(state.1.wait_while(bench, runs).unwrap());
                (200, json!({}))
            } else {
                error(404, "no_such_context")
            }
        }
        ("POST", ["tools", _]) => {
            bench.requests.push("POST call".into());
            state.1.notify_all();
            if bench.drop > 0 {
                bench.drop -= 1;
                state.1.notify_all();
                return;
            }
            cut = bench.cut > 0;
            if cut {
                bench.cut -= 1;
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
            call(state, bench, &request.json())
        }
        _ => panic!("{method} {path}"),
    };
    state.1.notify_all();
    if !cut {
        let _ = respond(&mut stream, &format!("{status} X"), &body.to_string());
    }
}

/// Carries out a call, or says why not. Nothing is done twice.
fn call(
    (state, changed): &(Mutex<Bench>, Condvar),
    mut bench: MutexGuard<'_, Bench>,
    body: &Value,
) -> (u16, Value) {
    let text = |name: &str| body[name].as_str().unwrap().to_owned();
    let (id, request) = (text("context"), text("request_id"));
    assert!(id.len() == 32 && request.len() == 32 && id != request);
    let gone = || error(404, "no_such_context");
    let Some(context) = bench.contexts.get_mut(&id) else {
        return gone();
    };
    let is_repeat = context.calls.contains_key(&request);
    if let Some((before, _)) = context.calls.get(&request) {
        if *before != body["arguments"] {
            return error(400, "invalid_request");
        }
    } else if context.running.is_some() {
        return error(429, "busy");
    } else if context.stopped.contains(&request) {
        return error(422, "stopped");
    } else {
        let call = (body["arguments"].clone(), None);
        context.calls.insert(request.clone(), call);
        context.running = Some(request.clone());
        let work = body["arguments"]["text"].as_str().unwrap().to_owned();
        bench.done.push(work);
        changed.notify_all();
        let runs = |bench: &mut Bench| {
            let context = bench.contexts.get(&id);
            bench.hold && context.is_some_and(|c| !c.stopped.contains(&request))
        };
        bench = changed.wait_while(bench, runs).unwrap();
        let number = bench.done.len();
        let Some(context) = bench.contexts.get_mut(&id) else {
            return gone();
        };
        let answer = if context.stopped.contains(&request) {
            error(422, "stopped")
        } else {
            (200, json!({ "text": format!("done {number}") }))
        };
        context.running = None;
        context.calls.get_mut(&request).unwrap().1 = Some(answer);
        changed.notify_all();
    }
    drop(bench);
    let waits = |bench: &mut Bench| {
        let context = bench.contexts.get(&id);
        context.is_some_and(|c| c.calls[&request].1.is_none())
    };
    let bench = changed.wait_while(state.lock().unwrap(), waits).unwrap();
    if is_repeat && bench.forgets {
        return error(422, "answer_lost");
    }
    let context = bench.contexts.get(&id);
    context.map_or_else(gone, |c| c.calls[&request].1.clone().unwrap())
}
