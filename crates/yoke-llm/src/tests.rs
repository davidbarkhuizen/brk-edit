//! Every case runs against a server inside the test, which plays back a script.

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use yoke_test::Request as Asked;

use crate::ask::{Limits, ask_within};
use crate::{Again, Call, Details, Failure, Image, Stop, Tool, balance, details, models};
use crate::{Ending, Event, Key, Kind, Message, Model, Phase, Request, Server, Usage};

const BOTH: [Kind; 2] = [Kind::Ollama, Kind::DeepSeek];

#[derive(Clone)]
enum Step {
    Send(Vec<u8>),
    Pause(u64),
    /// Until the other side closes the connection.
    Hang,
}

use Step::{Hang, Pause, Send};

struct Fake {
    address: String,
    /// Each question.
    asked: Receiver<Asked>,
    /// A question's connection was closed by the other side.
    closed: Receiver<()>,
}

/// Plays the script for a question, and answers `running` when asked for the
/// loaded models. Without it, that question hangs.
fn fake(script: Vec<Step>, running: Option<Value>) -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let (ask, asked) = channel();
    let (close, closed) = channel();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let (script, running) = (script.clone(), running.clone());
            let (ask, close) = (ask.clone(), close.clone());
            thread::spawn(move || {
                let mut stream = stream.unwrap();
                let question = Asked::read(&stream);
                if question.line().starts_with("GET /api/ps") {
                    match running {
                        Some(value) => stream.write_all(&whole(200, &value.to_string())).unwrap(),
                        None => hang(&mut stream),
                    }
                    return;
                }
                let _ = ask.send(question);
                for step in script {
                    match step {
                        Send(bytes) => {
                            if stream.write_all(&bytes).is_err() {
                                break;
                            }
                        }
                        Pause(time) => thread::sleep(Duration::from_millis(time)),
                        Hang => {
                            hang(&mut stream);
                            let _ = close.send(());
                        }
                    }
                }
            });
        }
    });
    Fake {
        address,
        asked,
        closed,
    }
}

fn hang(stream: &mut TcpStream) {
    while stream.read(&mut [0; 64]).is_ok_and(|read| read > 0) {}
}

fn whole(status: u16, body: &str) -> Vec<u8> {
    yoke_test::answer(&format!("{status} X"), body)
}

/// The start of a reply whose end is that of the connection.
fn start() -> Step {
    Send(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec())
}

fn thinking(kind: Kind, text: &str) -> Vec<u8> {
    match kind {
        Kind::Ollama => line(
            kind,
            &json!({ "message": { "thinking": text, "content": "" } }),
        ),
        Kind::DeepSeek => delta(&json!({ "reasoning_content": text, "content": null }), None),
    }
}

fn text(kind: Kind, text: &str) -> Vec<u8> {
    match kind {
        Kind::Ollama => line(
            kind,
            &json!({ "message": { "content": text }, "done": false }),
        ),
        Kind::DeepSeek => delta(&json!({ "content": text }), None),
    }
}

fn delta(delta: &Value, reason: Option<&str>) -> Vec<u8> {
    let choice = json!({ "delta": delta, "finish_reason": reason });
    line(
        Kind::DeepSeek,
        &json!({ "choices": [choice], "usage": null }),
    )
}

fn end(kind: Kind, reason: &str) -> Vec<u8> {
    match kind {
        Kind::Ollama => line(
            kind,
            &json!({ "message": { "content": "" }, "done": true, "done_reason": reason,
                "prompt_eval_count": 7, "eval_count": 3 }),
        ),
        Kind::DeepSeek => {
            let mut last = line(
                kind,
                &json!({ "choices": [{ "delta": { "content": "" }, "finish_reason": reason }],
                    "usage": { "prompt_tokens": 7, "completion_tokens": 3 } }),
            );
            last.extend(b"data: [DONE]\n\n");
            last
        }
    }
}

fn line(kind: Kind, value: &Value) -> Vec<u8> {
    match kind {
        Kind::Ollama => format!("{value}\n").into_bytes(),
        Kind::DeepSeek => format!("data: {value}\n\n").into_bytes(),
    }
}

fn said(text: &str, thinking: &str, calls: &[Call]) -> Message {
    Message::Model {
        text: text.into(),
        thinking: thinking.into(),
        calls: calls.to_vec(),
    }
}

fn request(kind: Kind, address: &str) -> Request {
    Request {
        server: Server::fake(kind, address.into()),
        model: "small".into(),
        think: None,
        context: None,
        system: String::new(),
        messages: vec![
            Message::user("one"),
            said("two", "hm", &[]),
            Message::user("three"),
        ],
        tools: Vec::new(),
        last: false,
    }
}

/// No limit that a test on a slow machine could reach.
const PATIENT: Limits = Limits {
    quiet: Duration::from_millis(20),
    dead: Duration::from_secs(60),
    silent: Duration::from_secs(60),
};

fn ask(limits: Limits, request: Request) -> (Stop, Receiver<Event>) {
    let (send, events) = channel();
    let stop = ask_within(limits, request, move |event| send.send(event).is_ok());
    (stop, events)
}

fn next(events: &Receiver<Event>) -> Event {
    events.recv_timeout(Duration::from_secs(10)).unwrap()
}

/// All events to the end, except those about waiting.
fn rest(events: &Receiver<Event>) -> Vec<Event> {
    let mut all = Vec::new();
    loop {
        match events.recv_timeout(Duration::from_secs(10)) {
            Ok(Event::Waiting(_)) => {}
            Ok(event) => all.push(event),
            Err(RecvTimeoutError::Disconnected) => return all,
            Err(RecvTimeoutError::Timeout) => panic!("no end after {all:?}"),
        }
    }
}

fn play(kind: Kind, script: Vec<Step>) -> Vec<Event> {
    let server = fake(script, Some(json!({ "models": [] })));
    let (_stop, events) = ask(PATIENT, request(kind, &server.address));
    rest(&events)
}

fn failure(events: &[Event]) -> &str {
    match events.last() {
        Some(Event::Failed(Failure { why, .. })) => why,
        other => panic!("did not fail: {other:?}"),
    }
}

/// Whether to try again, and whether it counts as broken off.
fn last(events: Vec<Event>) -> (Again, bool) {
    match events.into_iter().last() {
        Some(Event::Failed(Failure { again, broken, .. })) => (again, broken),
        other => panic!("did not fail: {other:?}"),
    }
}

const COUNTED: Usage = Usage {
    read: 7,
    written: 3,
};

#[test]
fn a_reply_arrives_in_pieces() {
    for kind in BOTH {
        let mut bytes = thinking(kind, "hm");
        bytes.extend(text(kind, "é日"));
        bytes.extend(text(kind, " and 🙂"));
        bytes.extend(end(kind, "stop"));
        // The pieces end anywhere, also inside a character.
        let mut script = vec![start(), Send(b": keep-alive\n\n".to_vec())];
        if kind == Kind::Ollama {
            script.pop();
        }
        for piece in bytes.chunks(5) {
            script.push(Send(piece.to_vec()));
            script.push(Pause(1));
        }
        assert_eq!(
            play(kind, script),
            [
                Event::Thinking("hm".into()),
                Event::Text("é日".into()),
                Event::Text(" and 🙂".into()),
                Event::Done(COUNTED, Ending::Whole),
            ],
            "{kind:?}"
        );
    }
}

/// The heading and the body of a request.
fn sent(kind: Kind, change: impl FnOnce(&mut Request)) -> (String, Value) {
    let server = fake(vec![Send(whole(200, ""))], None);
    let mut request = request(kind, &server.address);
    change(&mut request);
    let (_stop, _events) = ask(PATIENT, request);
    let asked = server.asked.recv_timeout(Duration::from_secs(10)).unwrap();
    let body = asked.json();
    (asked.heading, body)
}

fn call(id: &str, name: &str, arguments: &str) -> Call {
    Call {
        id: id.into(),
        name: name.into(),
        arguments: arguments.into(),
    }
}

#[test]
fn calls_arrive_whole_or_in_pieces() {
    let path = r#"{"path":"é\"\\"}"#;
    let whole = |id: &str, name: &str, arguments: Value| {
        let function = json!({ "name": name, "arguments": arguments });
        json!({ "message": { "tool_calls": [{ "id": id, "function": function }] } })
    };
    let ollama = [
        whole("x", "read", serde_json::from_str(path).unwrap()),
        whole("y", "list", json!({})),
    ];
    let piece = |index: u64, id: Option<&str>, name: Option<&str>, arguments: &str| {
        let function = json!({ "name": name, "arguments": arguments });
        json!({ "index": index, "id": id, "type": "function", "function": function })
    };
    let (start, end) = path.split_at(path.find('"').unwrap() + 10);
    // The pieces of two calls, mixed, and two in one line.
    let deepseek = [
        json!([piece(0, Some("x"), Some("read"), "")]),
        json!([
            piece(0, None, None, start),
            piece(1, Some("y"), Some("list"), "{")
        ]),
        json!([piece(1, None, None, "}")]),
        json!([piece(0, None, None, end)]),
    ];
    for (kind, reason) in [(Kind::Ollama, "stop"), (Kind::DeepSeek, "tool_calls")] {
        let reply = |reason| {
            let mut bytes = thinking(kind, "hm");
            bytes.extend(text(kind, "I'll look"));
            match kind {
                Kind::Ollama => ollama.iter().for_each(|v| bytes.extend(line(kind, v))),
                Kind::DeepSeek => deepseek
                    .iter()
                    .for_each(|calls| bytes.extend(delta(&json!({ "tool_calls": calls }), None))),
            }
            bytes.extend(self::end(kind, reason));
            let mut script = vec![self::start()];
            script.extend(bytes.chunks(7).map(|piece| Send(piece.to_vec())));
            play(kind, script)
        };
        let before = [
            Event::Thinking("hm".into()),
            Event::Text("I'll look".into()),
        ];
        let events = reply(reason);
        assert_eq!(events[..2], before, "{kind:?}");
        assert_eq!(
            events[2..],
            [
                Event::Call(call("x", "read", path)),
                Event::Call(call("y", "list", "{}")),
                Event::Done(COUNTED, Ending::Calls),
            ]
        );
        // Their arguments may not be whole.
        let events = reply("length");
        assert_eq!(events[..2], before);
        assert_eq!(events[2..], [Event::Done(COUNTED, Ending::CutOff)]);
    }
    // An older Ollama gives no ids, but DeepSeek may need them later.
    let nameless = json!({ "message": { "tool_calls": [
        { "function": { "name": "a", "arguments": {} } },
        { "function": { "name": "b", "arguments": {} } },
    ] } });
    let kind = Kind::Ollama;
    let script = [line(kind, &nameless), self::end(kind, "stop")].map(Send);
    let events = play(kind, [vec![self::start()], script.to_vec()].concat());
    let [Event::Call(a), Event::Call(b), Event::Done(..)] = &events[..] else {
        panic!("{events:?}");
    };
    assert!(!a.id.is_empty() && !b.id.is_empty() && a.id != b.id);
}

#[test]
fn tools_and_results_are_sent_as_each_server_wants_them() {
    let sent = |kind, last| {
        let (_, body) = sent(kind, |request| {
            request.tools = vec![Tool {
                name: "read".into(),
                description: "Read it".into(),
                parameters: json!({ "type": "object" }),
            }];
            request.last = last;
            let calls = [
                call("x", "read", r#"{"path":"a"}"#),
                call("y", "read", "{bad"),
            ];
            let result = |id: &str, text: &str| Message::Result {
                id: id.into(),
                name: "read".into(),
                text: text.into(),
            };
            request.messages = vec![
                Message::user("one"),
                said("", "hm", &calls),
                result("x", "1: a"),
                result("y", "error: no"),
            ];
        });
        body
    };
    let function = json!({ "name": "read", "description": "Read it",
        "parameters": { "type": "object" } });
    let tools = json!([{ "type": "function", "function": function }]);
    let calls = |good: Value, bad: Value| {
        json!([
            { "id": "x", "type": "function", "function": { "name": "read", "arguments": good } },
            { "id": "y", "type": "function", "function": { "name": "read", "arguments": bad } },
        ])
    };

    let body = sent(Kind::Ollama, true);
    assert_eq!((&body["tools"], &body["truncate"]), (&tools, &json!(false)));
    assert_eq!(body.get("tool_choice"), None);
    let expected = json!([
        { "role": "user", "content": "one" },
        { "role": "assistant", "content": "", "thinking": "hm",
            "tool_calls": calls(json!({ "path": "a" }), json!({})) },
        { "role": "tool", "tool_call_id": "x", "tool_name": "read", "content": "1: a" },
        { "role": "tool", "tool_call_id": "y", "tool_name": "read", "content": "error: no" },
    ]);
    assert_eq!(body["messages"], expected);

    let body = sent(Kind::DeepSeek, false);
    assert_eq!((&body["tools"], body.get("truncate")), (&tools, None));
    assert_eq!(body.get("tool_choice"), None);
    let expected = json!([
        { "role": "user", "content": "one" },
        { "role": "assistant", "content": "", "reasoning_content": "hm",
            "tool_calls": calls(json!(r#"{"path":"a"}"#), json!("{bad")) },
        { "role": "tool", "tool_call_id": "x", "content": "1: a" },
        { "role": "tool", "tool_call_id": "y", "content": "error: no" },
    ]);
    assert_eq!(body["messages"], expected);
    // It refuses calls that come without any thinking, even an empty one.
    for (kind, expected) in [(Kind::Ollama, None), (Kind::DeepSeek, Some(&json!("")))] {
        let (_, body) = self::sent(kind, |request| {
            request.messages = vec![said("", "", &[call("x", "read", "{}")])];
        });
        let message = &body["messages"][0];
        let thinking = message.get("thinking").or(message.get("reasoning_content"));
        assert_eq!(thinking, expected, "{kind:?}");
    }
    let last = sent(Kind::DeepSeek, true);
    assert_eq!(
        (&last["tools"], &last["tool_choice"]),
        (&tools, &json!("none"))
    );
}

#[test]
fn the_whole_dialog_is_sent_as_each_server_wants_it() {
    let sent = |kind, think: Option<&str>, context| {
        sent(kind, |request| {
            request.think = think.map(str::to_owned);
            request.context = context;
        })
    };
    let messages = |thinking: &str| {
        json!([
            { "role": "user", "content": "one" },
            { "role": "assistant", "content": "two", thinking: "hm" },
            { "role": "user", "content": "three" },
        ])
    };
    let (heading, body) = sent(Kind::Ollama, None, None);
    assert!(heading.starts_with("POST /api/chat "), "{heading}");
    assert!(!heading.to_lowercase().contains("authorization"));
    let plain = json!({ "model": "small", "stream": true, "truncate": false,
        "messages": messages("thinking") });
    assert_eq!(body, plain);
    let (_, body) = sent(Kind::Ollama, Some("off"), Some(4096));
    assert_eq!(
        (&body["think"], &body["options"]["num_ctx"]),
        (&json!(false), &json!(4096))
    );
    assert_eq!(sent(Kind::Ollama, Some("on"), None).1["think"], true);
    assert_eq!(sent(Kind::Ollama, Some("low"), None).1["think"], "low");

    let (heading, body) = sent(Kind::DeepSeek, None, None);
    assert!(heading.starts_with("POST /chat/completions "), "{heading}");
    assert!(
        heading
            .to_lowercase()
            .contains("authorization: bearer secret-key")
    );
    assert_eq!(body["messages"], messages("reasoning_content"));
    assert_eq!(body["stream_options"]["include_usage"], true);
    assert_eq!(body.get("thinking"), None);
    let (_, body) = sent(Kind::DeepSeek, Some("off"), None);
    assert_eq!(body["thinking"]["type"], "disabled");
    let (_, body) = sent(Kind::DeepSeek, Some("max"), None);
    assert_eq!(body["thinking"]["type"], "enabled");
    assert_eq!(body["reasoning_effort"], "max");
}

#[test]
fn a_request_stops_at_once_even_in_silence() {
    for kind in BOTH {
        for script in [
            vec![Hang],
            vec![start(), Hang],
            vec![start(), Send(text(kind, "a")), Hang],
        ] {
            let replies = script.len() == 3;
            // Ollama does not answer the other question either.
            let server = fake(script, None);
            let (stop, events) = ask(PATIENT, request(kind, &server.address));
            server.asked.recv_timeout(Duration::from_secs(10)).unwrap();
            assert_eq!(next(&events), Event::Waiting(Phase::Sent));
            if replies {
                assert_eq!(next(&events), Event::Text("a".into()));
            }
            thread::sleep(Duration::from_millis(50));
            let begin = Instant::now();
            stop.stop();
            assert_eq!(rest(&events), [Event::Stopped]);
            assert!(begin.elapsed() < Duration::from_secs(1));
            // The server notices, so it can stop working on it.
            server.closed.recv_timeout(Duration::from_secs(10)).unwrap();
        }
    }
    // Dropping it, as when a tab is closed, does the same.
    let server = fake(vec![Hang], None);
    let (stop, _events) = ask(PATIENT, request(Kind::DeepSeek, &server.address));
    server.asked.recv_timeout(Duration::from_secs(10)).unwrap();
    drop(stop);
    server.closed.recv_timeout(Duration::from_secs(10)).unwrap();
}

#[test]
fn replies_that_are_not_whole_say_why() {
    for kind in BOTH {
        let ended = |reason| {
            play(
                kind,
                vec![start(), Send(text(kind, "a")), Send(end(kind, reason))],
            )
        };
        assert_eq!(
            ended("length"),
            [
                Event::Text("a".into()),
                Event::Done(COUNTED, Ending::CutOff)
            ]
        );
        assert!(failure(&ended("content_filter")).contains("content_filter"));
        // The connection closes without the mark at the end.
        let events = play(kind, vec![start(), Send(text(kind, "a"))]);
        assert_eq!(events[0], Event::Text("a".into()));
        assert!(failure(&events).contains("early"), "{events:?}");
        // The status is good, but an error follows.
        let error = line(kind, &json!({ "error": "out of memory" }));
        let events = play(kind, vec![start(), Send(text(kind, "a")), Send(error)]);
        assert!(failure(&events).contains("out of memory"), "{events:?}");
        let events = play(kind, vec![start(), Send(b"data: {nonsense\n".to_vec())]);
        assert!(failure(&events).contains("cannot be read"), "{events:?}");
    }
}

#[test]
fn errors_are_explained_and_never_show_the_key() {
    let answer = |kind, status, body: &str| {
        let events = play(kind, vec![Send(whole(status, body))]);
        failure(&events).to_owned()
    };
    for (status, words) in [
        (401, "key is wrong"),
        (402, "no credit"),
        (429, "too many"),
        (500, "has failed"),
        (503, "busy"),
    ] {
        let error = answer(Kind::DeepSeek, status, "secret-key");
        assert!(error.contains(words), "{error}");
        assert!(!error.contains("secret-key"));
    }
    let echo = r#"{"error": {"message": "bad header: secret-key"}}"#;
    assert_eq!(
        answer(Kind::DeepSeek, 422, echo),
        "DeepSeek: status 422: bad header: [key]"
    );
    let error = answer(Kind::Ollama, 404, r#"{"error": "model 'small' not found"}"#);
    assert!(
        error.ends_with("status 404: model 'small' not found"),
        "{error}"
    );
    let long = answer(Kind::Ollama, 500, &"x".repeat(100_000));
    assert!(long.len() < 500);
    let key = Key::new(" secret-key\n").unwrap();
    assert!(!format!("{:?}", Server::deepseek(key)).contains("secret"));
    assert!(Key::new("two words").is_none() && Key::new("\n").is_none());
}

#[test]
fn servers_that_cannot_be_reached_are_named() {
    // Nothing listens there any more.
    let gone = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let address = format!("http://{gone}");
    let (_stop, events) = ask(PATIENT, request(Kind::Ollama, &address));
    let events = rest(&events);
    assert_eq!(
        failure(&events),
        format!("cannot reach Ollama at {address}")
    );
}

#[test]
fn each_failure_says_whether_to_try_again() {
    let later = |seconds| Again::Later(Some(Duration::from_secs(seconds)));
    for kind in BOTH {
        let status = |status| last(play(kind, vec![Send(whole(status, "{}"))]));
        for passing in [408, 429, 500, 502, 503, 504, 529] {
            assert_eq!(status(passing), (Again::Later(None), false), "{passing}");
        }
        for lasting in [400, 402, 403, 404, 413, 422] {
            assert_eq!(status(lasting), (Again::Never, false), "{lasting}");
        }
        let key = match kind {
            Kind::Ollama => Again::Never,
            Kind::DeepSeek => Again::WithAnotherKey,
        };
        assert_eq!(status(401), (key, false));

        for (wait, expected) in [
            ("7", later(7)),
            ("100000", later(3600)),
            ("Fri, 01 Jan 2027 00:00:00 GMT", Again::Later(None)),
            ("-1", Again::Later(None)),
        ] {
            let heading = format!("HTTP/1.1 429 X\r\nRetry-After: {wait}\r\n");
            let answer = heading + "Content-Length: 0\r\n\r\n";
            let events = play(kind, vec![Send(answer.into_bytes())]);
            assert_eq!(last(events), (expected, false), "{wait}");
        }

        // Replies that break off, or never begin.
        let part = || vec![start(), Send(text(kind, "a"))];
        let with = |more: Vec<u8>| last(play(kind, [part(), vec![Send(more)]].concat()));
        assert_eq!(last(play(kind, Vec::new())), (Again::Later(None), false));
        assert_eq!(last(play(kind, vec![start()])), (Again::Later(None), false));
        assert_eq!(last(play(kind, part())), (Again::Later(None), true));
        let mut half = text(kind, "more");
        half.truncate(20);
        let events = play(kind, [part(), vec![Send(half)]].concat());
        assert!(failure(&events).contains("ended the reply early"));
        assert_eq!(last(events), (Again::Later(None), true));
        let error = line(kind, &json!({ "error": "out of memory" }));
        assert_eq!(with(error), (Again::Later(None), true));
        let busy = "insufficient_system_resource";
        assert_eq!(with(end(kind, busy)), (Again::Later(None), true));
        assert_eq!(with(end(kind, "content_filter")), (Again::Never, true));
    }
    let nowhere = "http://no-such-host.invalid";
    let (_stop, events) = ask(PATIENT, request(Kind::Ollama, nowhere));
    let events = rest(&events);
    assert_eq!(
        failure(&events),
        format!("cannot reach Ollama at {nowhere}: name not found")
    );
    assert_eq!(last(events), (Again::Later(None), false));
}

#[test]
fn nothing_goes_to_another_address() {
    for kind in BOTH {
        let other = fake(vec![Hang], None);
        let to = format!(
            "HTTP/1.1 307 X\r\nLocation: {}/\r\nContent-Length: 0\r\n\r\n",
            other.address
        );
        let events = play(kind, vec![Send(to.into_bytes())]);
        assert!(failure(&events).contains("307"), "{events:?}");
        assert!(other.asked.try_recv().is_err());
    }
}

#[test]
fn a_silent_ollama_is_asked_what_it_does() {
    let limits = Limits {
        quiet: Duration::from_millis(20),
        dead: Duration::from_millis(500),
        silent: Duration::from_secs(60),
    };
    // It loads the model, for longer than a dead server gets.
    let script = |kind| vec![Pause(1_000), start(), Send(end(kind, "stop"))];
    let server = fake(script(Kind::Ollama), Some(json!({ "models": [] })));
    let (_stop, events) = ask(limits, request(Kind::Ollama, &server.address));
    assert_eq!(next(&events), Event::Waiting(Phase::Sent));
    assert_eq!(next(&events), Event::Waiting(Phase::LoadingModel));
    assert_eq!(rest(&events), [Event::Done(COUNTED, Ending::Whole)]);

    let loaded = json!({ "models": [{ "name": "small:latest" }] });
    let server = fake(script(Kind::Ollama), Some(loaded.clone()));
    let (_stop, events) = ask(limits, request(Kind::Ollama, &server.address));
    next(&events);
    assert_eq!(next(&events), Event::Waiting(Phase::ReadingMessages));

    // It answers that question, but never this one.
    let limits = Limits {
        silent: Duration::from_millis(500),
        dead: Duration::from_secs(60),
        ..limits
    };
    let server = fake(vec![Hang], Some(loaded));
    let (_stop, events) = ask(limits, request(Kind::Ollama, &server.address));
    assert!(failure(&rest(&events)).contains("nothing for"));
    server.closed.recv_timeout(Duration::from_secs(10)).unwrap();
}

#[test]
fn a_dead_server_is_noticed() {
    let limits = Limits {
        quiet: Duration::from_millis(20),
        dead: Duration::from_millis(500),
        silent: Duration::from_secs(60),
    };
    for kind in BOTH {
        let server = fake(vec![start(), Hang], None);
        let (_stop, events) = ask(limits, request(kind, &server.address));
        assert!(failure(&rest(&events)).contains("nothing for"));
        server.closed.recv_timeout(Duration::from_secs(10)).unwrap();
    }
    // Signs of life keep DeepSeek's connection.
    let mut script = vec![start()];
    for _ in 0..10 {
        script.extend([Pause(100), Send(b": keep-alive\n\n".to_vec())]);
    }
    script.push(Send(end(Kind::DeepSeek, "stop")));
    let server = fake(script, None);
    let (_stop, events) = ask(limits, request(Kind::DeepSeek, &server.address));
    assert_eq!(rest(&events), [Event::Done(COUNTED, Ending::Whole)]);
}

#[test]
fn addresses_are_near_or_remote() {
    for (address, remote) in [
        ("http://localhost:11434", false),
        ("http://127.0.0.1:11434/", false),
        ("http://[::1]:11434", false),
        ("http://192.168.1.5:11434", false),
        ("http://10.0.0.2", false),
        ("http://server.local:11434", false),
        ("http://server:11434", false),
        ("http://8.8.8.8:11434", true),
        ("https://ollama.com", true),
        ("http://local.example.com", true),
        ("http://[2001:db8::1]:11434", true),
    ] {
        let server = Server::ollama(address).unwrap();
        assert_eq!(server.is_remote(), remote, "{address}");
    }
    for address in [
        "",
        "localhost:11434",
        "ftp://localhost",
        "http://",
        "http://a b",
    ] {
        assert!(Server::ollama(address).is_err(), "{address}");
    }
    let deepseek = Server::deepseek(Key::new("k").unwrap());
    assert!(deepseek.is_remote());
    assert!(deepseek.url("/x").starts_with("https://"));
}

#[test]
fn models_are_listed() {
    let list = |kind, body: Value| {
        let server = fake(vec![Send(whole(200, &body.to_string()))], None);
        models(&Server::fake(kind, server.address)).unwrap()
    };
    let model = |name: &str, remote| Model {
        name: name.into(),
        remote,
    };
    let ollama = json!({ "models": [
        { "name": "small:latest" },
        { "name": "huge:cloud", "remote_host": "https://ollama.com" },
    ] });
    let expected = [model("small:latest", false), model("huge:cloud", true)];
    assert_eq!(list(Kind::Ollama, ollama), expected);
    let deepseek = json!({ "data": [{ "id": "deepseek-flash" }] });
    let expected = [model("deepseek-flash", true)];
    assert_eq!(list(Kind::DeepSeek, deepseek), expected);
}

/// What is shown for an answer about the credit.
fn credit(status: u16, body: &str) -> Option<String> {
    let server = fake(vec![Send(whole(status, body))], None);
    balance(&Server::fake(Kind::DeepSeek, server.address))
}

#[test]
fn only_good_amounts_are_shown() {
    let info =
        |currency: &str, total: Value| json!({ "currency": currency, "total_balance": total });
    let shown = |infos: Value| {
        credit(
            200,
            &json!({ "is_available": true, "balance_infos": infos }).to_string(),
        )
    };
    for (currency, total, expected) in [
        ("USD", "4.20", "$4.20 left"),
        ("CNY", "4.20", "¥4.20 left"),
        ("EUR", "4.20", "EUR 4.20 left"),
        ("USD", "0.00", "$0.00 left"),
        ("USD", "-0.12", "-$0.12 left"),
        ("USD", "7", "$7 left"),
        ("USD", "123456789.12", "$123456789.12 left"),
    ] {
        let found = shown(json!([info(currency, total.into())]));
        assert_eq!(found.as_deref(), Some(expected));
    }
    let (dollars, yuan) = (info("USD", "4.20".into()), info("CNY", "10.00".into()));
    let both = shown(json!([dollars, yuan]));
    assert_eq!(both.as_deref(), Some("$4.20 + ¥10.00 left"));

    for odd in [
        "",
        ".",
        "-",
        "1.",
        ".5",
        "+1",
        "1e5",
        "1,5",
        " 1",
        "--1",
        "1.2.3",
        "٤.٢",
        "4\u{1b}[2J",
        "1234567890.12",
    ] {
        // Nor is the good one beside it.
        let found = shown(json!([dollars, info("CNY", odd.into())]));
        assert_eq!(found, None, "{odd:?}");
    }
    for odd in ["", "usd", "US", "USDT", "U\u{1b}D", "€"] {
        assert_eq!(shown(json!([info(odd, "1.00".into())])), None, "{odd:?}");
    }
    for odd in [
        json!([]),
        json!([dollars, yuan, dollars]),
        json!([info("USD", json!(4.2))]),
        json!([{ "currency": "USD" }]),
        json!(["USD"]),
        json!({}),
        Value::Null,
    ] {
        assert_eq!(shown(odd.clone()), None, "{odd}");
    }

    let none = json!({ "is_available": false, "balance_infos": [dollars] });
    assert_eq!(credit(200, &none.to_string()).as_deref(), Some("no credit"));
    for available in [Value::Null, json!("true"), json!(1)] {
        let body = json!({ "is_available": available, "balance_infos": [dollars] });
        assert_eq!(credit(200, &body.to_string()), None);
    }
    assert_eq!(
        credit(200, &json!({ "balance_infos": [dollars] }).to_string()),
        None
    );
}

#[test]
fn without_a_good_answer_there_is_no_amount() {
    let good = json!({ "is_available": false }).to_string();
    assert!(credit(200, &good).is_some());
    for status in [401, 402, 500] {
        assert_eq!(credit(status, &good), None);
    }
    assert_eq!(credit(200, "<html>"), None);
    let other = fake(vec![Send(whole(200, &good))], None);
    let to = format!(
        "HTTP/1.1 307 X\r\nLocation: {}/\r\nContent-Length: 0\r\n\r\n",
        other.address
    );
    let server = fake(vec![Send(to.into_bytes())], None);
    assert_eq!(balance(&Server::fake(Kind::DeepSeek, server.address)), None);
    assert!(other.asked.try_recv().is_err());
}

#[test]
fn only_deepseek_is_asked_for_the_credit() {
    let good = json!({ "is_available": false }).to_string();
    for kind in BOTH {
        let server = fake(vec![Send(whole(200, &good))], None);
        let found = balance(&Server::fake(kind, server.address));
        let asked = server.asked.try_recv();
        assert!(server.asked.try_recv().is_err());
        if kind == Kind::Ollama {
            assert!(found.is_none() && asked.is_err());
            continue;
        }
        assert_eq!(found.as_deref(), Some("no credit"));
        let asked = asked.unwrap();
        assert!(asked.line().starts_with("GET /user/balance "));
        assert!(
            asked.heading.contains("Bearer secret-key"),
            "{}",
            asked.heading
        );
    }
}

#[test]
fn servers_describe_their_models() {
    let ask = |kind, body: Value| {
        let server = fake(vec![Send(whole(200, &body.to_string()))], Some(json!({})));
        let details = details(&Server::fake(kind, server.address), "small").unwrap();
        (details, server.asked.recv().unwrap())
    };
    let words = |all: &[&str]| all.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    let effort = json!({ "supported_levels": ["low", "max"] });
    let (found, _) = ask(
        Kind::DeepSeek,
        json!({ "data": [{ "id": "other" },
            { "id": "small", "context_window": 1000, "effort": effort,
                "input_modalities": ["text", "image"] }] }),
    );
    let expected = Details {
        remote: Some(true),
        context: Some(1000),
        think: words(&["off", "low", "max"]),
        tools: None,
        images: true,
    };
    assert_eq!(found, expected);
    // Both of Ollama's answers are in one here.
    for (thinking, remote, think) in [
        (json!({ "values": [false, true] }), "", &["off", "on"][..]),
        (json!({ "values": ["low", "high"] }), "x", &["low", "high"]),
        (json!({ "values": [false] }), "", &[]),
        (Value::Null, "", &["off", "on"]),
    ] {
        let (found, asked) = ask(
            Kind::Ollama,
            json!({ "thinking": thinking, "capabilities": ["thinking"],
                "serving_context_length": 2000,
                "models": [{ "name": "small:latest", "remote_host": remote }] }),
        );
        assert_eq!(asked.body, br#"{"model":"small"}"#);
        let expected = Details {
            remote: Some(!remote.is_empty()),
            context: Some(2000),
            think: words(think),
            tools: Some(false),
            images: false,
        };
        assert_eq!(found, expected);
    }
    let (found, _) = ask(Kind::Ollama, json!({}));
    assert_eq!(found, Details::default());
    let (found, _) = ask(Kind::Ollama, json!({ "capabilities": ["tools"] }));
    assert_eq!(found.tools, Some(true));
}

#[test]
fn a_loaded_model_has_a_size() {
    let size = |running: Value| {
        let server = fake(vec![Send(whole(200, "{}"))], Some(running));
        let details = details(&Server::fake(Kind::Ollama, server.address), "small");
        details.unwrap().context
    };
    let running = |name: &str| json!({ "models": [{ "name": name, "context_length": 4096 }] });
    assert_eq!(size(running("small:latest")), Some(4096));
    assert_eq!(size(running("other")), None);
    assert_eq!(size(json!({ "models": [{ "name": "small" }] })), None);
}

#[test]
fn what_is_said_before_the_dialog_comes_first() {
    for kind in [Kind::Ollama, Kind::DeepSeek] {
        let (_, body) = sent(kind, |request| request.system = "be kind".into());
        let system = json!({ "role": "system", "content": "be kind" });
        assert_eq!(body["messages"][0], system);
        assert_eq!(body["messages"][1]["role"], "user");
        let (_, body) = sent(kind, |_| {});
        assert_eq!(body["messages"][0]["role"], "user");
    }
}

/// The server's cache only helps if nothing before the new message changes.
#[test]
fn without_images_the_same_bytes_are_sent_as_ever() {
    for kind in BOTH {
        let server = fake(vec![Send(whole(200, ""))], None);
        let mut request = request(kind, &server.address);
        request.system = "be kind".into();
        request.think = Some("low".into());
        request.context = Some(4096);
        request.last = true;
        request.tools = vec![Tool {
            name: "read".into(),
            description: "Read it".into(),
            parameters: json!({ "type": "object" }),
        }];
        request.messages.extend([
            said("", "", &[call("x", "read", r#"{"path":"é\"\\"}"#)]),
            Message::Result {
                id: "x".into(),
                name: "read".into(),
                text: "1: a\n🙂\u{1b}".into(),
            },
        ]);
        let (_stop, _events) = ask(PATIENT, request);
        let asked = server.asked.recv_timeout(Duration::from_secs(10)).unwrap();
        let expected = match kind {
            Kind::Ollama => concat!(
                r#"{"messages":[{"content":"be kind","role":"system"},"#,
                r#"{"content":"one","role":"user"},"#,
                r#"{"content":"two","role":"assistant","thinking":"hm"},"#,
                r#"{"content":"three","role":"user"},"#,
                r#"{"content":"","role":"assistant","tool_calls":[{"function":"#,
                r#"{"arguments":{"path":"é\"\\"},"name":"read"},"id":"x","type":"function"}]},"#,
                r#"{"content":"1: a\n🙂\u001b","role":"tool","tool_call_id":"x","#,
                r#""tool_name":"read"}],"model":"small","options":{"num_ctx":4096},"#,
                r#""stream":true,"think":"low","tools":[{"function":{"description":"Read it","#,
                r#""name":"read","parameters":{"type":"object"}},"type":"function"}],"#,
                r#""truncate":false}"#,
            ),
            Kind::DeepSeek => concat!(
                r#"{"messages":[{"content":"be kind","role":"system"},"#,
                r#"{"content":"one","role":"user"},"#,
                r#"{"content":"two","reasoning_content":"hm","role":"assistant"},"#,
                r#"{"content":"three","role":"user"},"#,
                r#"{"content":"","reasoning_content":"","role":"assistant","#,
                r#""tool_calls":[{"function":{"arguments":"{\"path\":\"é\\\"\\\\\"}","#,
                r#""name":"read"},"id":"x","type":"function"}]},"#,
                r#"{"content":"1: a\n🙂\u001b","role":"tool","tool_call_id":"x"}],"#,
                r#""model":"small","reasoning_effort":"low","stream":true,"#,
                r#""stream_options":{"include_usage":true},"thinking":{"type":"enabled"},"#,
                r#""tool_choice":"none","tools":[{"function":{"description":"Read it","#,
                r#""name":"read","parameters":{"type":"object"}},"type":"function"}]}"#,
            ),
        };
        assert_eq!(String::from_utf8(asked.body).unwrap(), expected);
        let length = expected.len().to_string();
        let heading = asked.heading.to_lowercase();
        assert!(heading.contains(&format!("\r\ncontent-length: {length}\r\n")));
        assert!(!heading.contains("transfer-encoding"), "{heading}");
    }
}

#[test]
fn servers_say_whether_a_model_takes_images() {
    let takes = |kind, body: Value| {
        let server = fake(vec![Send(whole(200, &body.to_string()))], Some(json!({})));
        details(&Server::fake(kind, server.address), "small").map(|found| found.images)
    };
    for (all, expected) in [
        (json!(["text", "image"]), true),
        (json!(["text"]), false),
        (json!([]), false),
        // None of these says it in a way that is known.
        (Value::Null, false),
        (json!("image"), false),
        (json!({ "image": true }), false),
        (json!([["image"], 1]), false),
    ] {
        let models = json!({ "data": [
            { "id": "other", "input_modalities": ["image"] },
            { "id": "small", "input_modalities": all },
        ] });
        assert_eq!(takes(Kind::DeepSeek, models), Ok(expected), "{all}");
        let all = all.to_string().replace("image", "vision");
        let all: Value = serde_json::from_str(&all).unwrap();
        let shown = json!({ "capabilities": all });
        assert_eq!(takes(Kind::Ollama, shown), Ok(expected), "{all}");
    }
    assert_eq!(takes(Kind::DeepSeek, json!({ "data": [] })), Ok(false));
    for kind in BOTH {
        assert_eq!(takes(kind, json!({})), Ok(false));
        // This is not an answer.
        let server = fake(vec![Send(whole(503, "{}"))], None);
        assert!(details(&Server::fake(kind, server.address), "small").is_err());
    }
}

fn pictures(all: &[&str]) -> Message {
    let image = |base64: &&str| Image {
        mime: "image/png",
        base64: (*base64).into(),
    };
    Message::User {
        text: "what is it?".into(),
        images: all.iter().map(image).collect(),
    }
}

#[test]
fn images_are_sent_as_each_server_wants_them() {
    let sent = |kind| {
        let (_, body) = sent(kind, |request| {
            let mut first = pictures(&["AAAA", "BBBB"]);
            if let Message::User { images, .. } = &mut first {
                images[1].mime = "image/jpeg";
            }
            request.messages = vec![first, said("a cat", "", &[]), Message::user("sure?")];
        });
        body["messages"].clone()
    };
    let messages = sent(Kind::Ollama);
    let expected = json!({ "role": "user", "content": "what is it?", "images": ["AAAA", "BBBB"] });
    assert_eq!(messages[0], expected);
    assert_eq!(messages[2], json!({ "role": "user", "content": "sure?" }));

    let messages = sent(Kind::DeepSeek);
    let expected = json!({ "role": "user", "content": [
        { "type": "text", "text": "what is it?" },
        { "type": "image_url", "image_url": { "url": "data:image/png;base64,AAAA" } },
        { "type": "image_url", "image_url": { "url": "data:image/jpeg;base64,BBBB" } },
    ] });
    assert_eq!(messages[0], expected);
    assert_eq!(messages[2], json!({ "role": "user", "content": "sure?" }));
}

/// More than the system keeps for a connection whose other side does not read.
const LARGE: usize = 24 << 20;

/// A server that gets the connection once the heading of a request is read.
fn reading(server: impl FnOnce(TcpStream) + std::marker::Send + 'static) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let (mut heading, mut byte) = (Vec::new(), [0]);
        while !heading.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).unwrap();
            heading.extend(byte);
        }
        server(stream);
    });
    address
}

/// With a picture of that size, or else as much text.
fn large(kind: Kind, address: &str, images: bool) -> Request {
    let content = "A".repeat(LARGE);
    let message = match images {
        true => pictures(&[&content]),
        false => Message::user(content),
    };
    Request {
        messages: vec![message],
        ..request(kind, address)
    }
}

#[test]
fn a_request_that_is_sent_slowly_is_not_given_up() {
    let limits = Limits {
        quiet: Duration::from_millis(20),
        dead: Duration::from_secs(1),
        silent: Duration::from_secs(60),
    };
    // Longer than a dead server gets. The rest is more than the system keeps,
    // so sending has not ended before.
    let address = reading(|mut stream| {
        let mut part = vec![0; LARGE / 80];
        for _ in 0..40 {
            stream.read_exact(&mut part).unwrap();
            thread::sleep(Duration::from_millis(50));
        }
        let rest = (LARGE - 40 * part.len()) as u64;
        io::copy(&mut stream.try_clone().unwrap().take(rest), &mut io::sink()).unwrap();
        let end = end(Kind::DeepSeek, "stop");
        let heading = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n";
        stream.write_all(&[&heading[..], &end].concat()).unwrap();
        hang(&mut stream);
    });
    let (_stop, events) = ask(limits, large(Kind::DeepSeek, &address, true));
    assert_eq!(rest(&events), [Event::Done(COUNTED, Ending::Whole)]);
}

#[test]
fn a_server_that_stops_reading_is_given_up() {
    let limits = Limits {
        quiet: Duration::from_millis(20),
        dead: Duration::from_millis(500),
        silent: Duration::from_secs(60),
    };
    let (arrive, arrived) = channel();
    let stops_reading = || {
        let arrive = arrive.clone();
        reading(move |mut stream| {
            // Until the test has its answer: reading would be a sign of life.
            let (go_on, wait) = channel::<()>();
            arrive.send(go_on).unwrap();
            let _ = wait.recv();
            hang(&mut stream);
        })
    };
    let address = stops_reading();
    let (_stop, events) = ask(limits, large(Kind::DeepSeek, &address, true));
    let _held = arrived.recv_timeout(Duration::from_secs(10)).unwrap();
    let events = rest(&events);
    assert!(failure(&events).contains("nothing for"), "{events:?}");
    assert_eq!(last(events), (Again::Later(None), true));
    // The user does not have to wait for that.
    let address = stops_reading();
    let (stop, events) = ask(PATIENT, large(Kind::DeepSeek, &address, true));
    let _held = arrived.recv_timeout(Duration::from_secs(10)).unwrap();
    stop.stop();
    assert_eq!(rest(&events), [Event::Stopped]);
}

#[test]
fn a_model_that_looks_at_a_picture_for_long_is_waited_for() {
    let limits = Limits {
        quiet: Duration::from_millis(20),
        dead: Duration::from_millis(500),
        silent: Duration::from_secs(60),
    };
    // All of the request is there, and then nothing comes for longer than a
    // dead server gets. But Ollama says that it is at work.
    let kind = Kind::Ollama;
    let script = vec![Pause(1_500), start(), Send(end(kind, "stop"))];
    let loaded = json!({ "models": [{ "name": "small" }] });
    let server = fake(script, Some(loaded));
    let mut request = request(kind, &server.address);
    request.messages = vec![pictures(&["AAAA"])];
    let (_stop, events) = ask(limits, request);
    assert_eq!(next(&events), Event::Waiting(Phase::Sent));
    assert_eq!(next(&events), Event::Waiting(Phase::ReadingMessages));
    assert_eq!(rest(&events), [Event::Done(COUNTED, Ending::Whole)]);
}

#[test]
fn images_that_a_server_refuses_are_not_sent_without_end() {
    let with = |kind, script: Vec<Step>| {
        let server = fake(script, Some(json!({ "models": [] })));
        let mut request = request(kind, &server.address);
        request.messages.push(pictures(&["AAAA"]));
        let (_stop, events) = ask(PATIENT, request);
        rest(&events)
    };
    for kind in BOTH {
        // As both answer to a damaged picture.
        let said = "the image is damaged";
        let body = match kind {
            Kind::Ollama => json!({ "error": said }),
            Kind::DeepSeek => json!({ "error": { "message": said, "param": null } }),
        };
        let events = with(kind, vec![Send(whole(400, &body.to_string()))]);
        let why = failure(&events);
        assert!(why.ends_with("status 400: the image is damaged"), "{why}");
        assert_eq!(last(events).0, Again::Never);

        // No reply, although the server has got it.
        for script in [vec![Send(whole(500, "{}"))], vec![], vec![start()]] {
            assert_eq!(last(with(kind, script)), (Again::Later(None), true));
        }
    }
    // It refuses before it has read all, so its answer is lost. Without
    // images, this does not count.
    for images in [true, false] {
        let address = reading(|mut stream| {
            let _ = stream.write_all(&whole(413, "{}"));
        });
        let (_stop, events) = ask(PATIENT, large(Kind::DeepSeek, &address, images));
        let events = rest(&events);
        assert!(failure(&events).contains("lost the connection"));
        assert_eq!(last(events), (Again::Later(None), images));
    }
    // It was never sent.
    let gone = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", gone.local_addr().unwrap());
    drop(gone);
    let mut request = request(Kind::Ollama, &address);
    request.messages.push(pictures(&["AAAA"]));
    let (_stop, events) = ask(PATIENT, request);
    assert_eq!(last(rest(&events)), (Again::Later(None), false));
}
