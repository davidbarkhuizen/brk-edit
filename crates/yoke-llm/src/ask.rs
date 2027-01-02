//! Sends a question, and reports the reply as it arrives.

use std::io::{self, BufRead, BufReader, Read};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ureq::{Agent, SendBody};

use crate::wire::{self, Part};
use crate::{Again, Call, Ending, Event, Failure, Kind, Message, Phase, Request, Usage};

/// The longest line of a reply. Real ones are far shorter.
const LONGEST: u64 = 16 << 20;

#[derive(Clone, Copy)]
pub(crate) struct Limits {
    /// After this much silence, Ollama is asked what it is doing.
    pub quiet: Duration,
    /// After this long without any sign of life, the server is gone.
    pub dead: Duration,
    /// After this long without any of the reply, there will be none.
    pub silent: Duration,
}

const LIMITS: Limits = Limits {
    quiet: Duration::from_secs(2),
    dead: Duration::from_secs(60),
    silent: Duration::from_secs(3600),
};

/// What the threads of one request tell the one that reports.
enum Signal {
    /// A part of the request was taken for sending.
    Sent,
    Line(Vec<u8>),
    /// There are no more lines.
    End(Result<(), Failure>),
    /// What Ollama is doing, if it answered.
    Seen(Option<Phase>),
    Stop,
}

/// Stops the request when asked, or when dropped.
pub struct Stop {
    agent: Agent,
    signals: Sender<Signal>,
}

impl Stop {
    pub fn stop(&self) {
        // Reported at once, even if the server is still being looked up.
        let _ = self.signals.send(Signal::Stop);
        self.agent.clone().shutdown();
    }
}

impl Drop for Stop {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Reports from a thread of its own, until the reply ends or `report` returns
/// false.
pub fn ask(request: Request, report: impl FnMut(Event) -> bool + Send + 'static) -> Stop {
    ask_within(LIMITS, request, report)
}

pub(crate) fn ask_within(
    limits: Limits,
    request: Request,
    mut report: impl FnMut(Event) -> bool + Send + 'static,
) -> Stop {
    let (signals, receiver) = channel();
    let agent = request.server.agent();
    let stop = Stop {
        agent: agent.clone(),
        signals: signals.clone(),
    };
    thread::spawn(move || {
        // Before any clock runs, as it takes time if there are large images.
        let body = wire::body(&request);
        let images = has_images(&request);
        let Request { server, model, .. } = request;
        let mut reply = Reply::default();
        let mut waiting = Some(Phase::Sent);
        let (mut alive, mut heard) = (Instant::now(), Instant::now());
        let mut asking = false;
        let mut sent = false;
        {
            let (agent, server, signals) = (agent.clone(), server.clone(), signals.clone());
            thread::spawn(move || {
                let sent = || drop(signals.send(Signal::Sent));
                let lines = |line| signals.send(Signal::Line(line)).is_ok();
                let end = read(&agent, &server, body, sent, lines);
                let _ = signals.send(Signal::End(end));
            });
        }
        let mut going = report(Event::Waiting(Phase::Sent));
        while going {
            let last = match receiver.recv_timeout(limits.quiet) {
                Ok(Signal::Sent) => {
                    sent = true;
                    alive = Instant::now();
                    None
                }
                Ok(Signal::Line(line)) => {
                    (alive, heard) = (Instant::now(), Instant::now());
                    let parts = wire::parts(server.kind(), &line);
                    // The connection ended in the middle of it.
                    let whole = line.ends_with(b"\n") || parts.is_ok();
                    match parts {
                        Ok(parts) => {
                            let (events, last) = reply.take(parts);
                            if !events.is_empty() {
                                waiting = None;
                            }
                            going = events.into_iter().all(&mut report);
                            last
                        }
                        Err(_) if !whole => Some(early(&server)),
                        Err(error) => {
                            let failure = Failure::passing(server.said(&error));
                            Some(Event::Failed(failure.begun()))
                        }
                    }
                }
                Ok(Signal::End(Ok(()))) => Some(early(&server)),
                Ok(Signal::End(Err(failure))) => Some(Event::Failed(failure)),
                Ok(Signal::Stop) => Some(Event::Stopped),
                Ok(Signal::Seen(phase)) => {
                    asking = false;
                    if phase.is_some() {
                        alive = Instant::now();
                    }
                    if waiting.is_some() && phase.is_some() && phase != waiting {
                        waiting = phase;
                        going = phase.is_none_or(|phase| report(Event::Waiting(phase)));
                    }
                    None
                }
                Err(RecvTimeoutError::Timeout) => {
                    if server.kind() == Kind::Ollama && !asking {
                        asking = true;
                        let (agent, server) = (agent.clone(), server.clone());
                        let (model, signals) = (model.clone(), signals.clone());
                        thread::spawn(move || {
                            let running = server.get(&agent, "/api/ps").ok();
                            let phase = running.map(|running| wire::phase(&running, &model));
                            let _ = signals.send(Signal::Seen(phase));
                        });
                    }
                    None
                }
                Err(RecvTimeoutError::Disconnected) => break,
            };
            let begun = waiting.is_none() || !reply.calls.is_empty();
            // A server that refuses a large request may close the connection
            // before it has read all of it. Then its reason is not known.
            let broken = begun || images && sent;
            if let Some(mut last) = last {
                if let Event::Failed(failure) = &mut last {
                    failure.broken |= broken;
                }
                report(last);
                break;
            }
            // A server that is alive, but writes nothing, will not do better.
            let silences = [
                (alive, limits.dead, Again::Later(None)),
                (heard, limits.silent, Again::Never),
            ];
            for (since, limit, again) in silences {
                if going && since.elapsed() >= limit {
                    let seconds = limit.as_secs();
                    let why =
                        format!("lost the connection to {server}: nothing for {seconds} seconds");
                    let failure = Failure::new(again, why);
                    report(Event::Failed(Failure { broken, ..failure }));
                    going = false;
                }
            }
        }
        agent.shutdown();
    });
    stop
}

fn early(server: &crate::Server) -> Event {
    Event::Failed(Failure::passing(format!("{server} ended the reply early")))
}

fn has_images(request: &Request) -> bool {
    let mut messages = request.messages.iter();
    messages.any(|m| matches!(m, Message::User { images, .. } if !images.is_empty()))
}

/// A body that says each time when a part of it is taken. The next part is
/// only taken when the connection has room for it.
struct Watched<'a, F> {
    rest: &'a [u8],
    taken: F,
}

impl<F: FnMut()> Read for Watched<'_, F> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        (self.taken)();
        self.rest.read(buffer)
    }
}

/// Sends the question, and passes on each line of the reply.
fn read(
    agent: &Agent,
    server: &crate::Server,
    body: String,
    sent: impl FnMut(),
    mut line: impl FnMut(Vec<u8>) -> bool,
) -> Result<(), Failure> {
    let url = server.url(wire::path(server.kind()));
    let mut request = agent.post(url).header("Content-Type", "application/json");
    if let Some(authorization) = server.authorization() {
        request = request.header("Authorization", authorization);
    }
    // Otherwise it would go in chunks, as a reader has no known size.
    let request = request.header("Content-Length", body.len());
    let mut watched = Watched {
        rest: body.as_bytes(),
        taken: sent,
    };
    let sending = SendBody::from_reader(&mut watched);
    let mut response = request.send(sending).map_err(|e| server.explain(&e))?;
    // It can be large, and the reply can take long.
    drop(body);
    server.check(&mut response)?;
    let mut reader = BufReader::new(response.into_body().into_reader());
    loop {
        let mut bytes = Vec::new();
        let read = reader.by_ref().take(LONGEST).read_until(b'\n', &mut bytes);
        read.map_err(|e| server.explain(&ureq::Error::Io(e)))?;
        if bytes.is_empty() || !line(bytes) {
            return Ok(());
        }
    }
}

/// What is known about a reply before its end.
#[derive(Default)]
struct Reply {
    usage: Usage,
    reason: Option<String>,
    /// With the server's numbers, by which it goes on with one.
    calls: Vec<(Option<u64>, Call)>,
}

impl Reply {
    /// The events for some parts, and the last one if this is the end.
    fn take(&mut self, parts: Vec<Part>) -> (Vec<Event>, Option<Event>) {
        let mut events = Vec::new();
        let mut last = None;
        for part in parts {
            match part {
                Part::Thinking(text) => events.push(Event::Thinking(text)),
                Part::Text(text) => events.push(Event::Text(text)),
                Part::Call(number, piece) => self.add(number, piece),
                Part::Usage(usage) => self.usage = usage,
                Part::Reason(reason) => self.reason = Some(reason),
                Part::End => {
                    let calls = std::mem::take(&mut self.calls);
                    last = Some(match self.reason.as_deref() {
                        // Ollama has no reason of its own for calls.
                        Some("stop" | "tool_calls") if !calls.is_empty() => {
                            events.extend(calls.into_iter().map(|(_, c)| Event::Call(named(c))));
                            Event::Done(self.usage, Ending::Calls)
                        }
                        Some("stop") => Event::Done(self.usage, Ending::Whole),
                        Some("length") => Event::Done(self.usage, Ending::CutOff),
                        Some(reason) => {
                            let again = match reason {
                                "insufficient_system_resource" => Again::Later(None),
                                _ => Again::Never,
                            };
                            let why = format!("the server ended the reply: {reason}");
                            Event::Failed(Failure::new(again, why).begun())
                        }
                        None => {
                            let why = "the server ended the reply early";
                            Event::Failed(Failure::passing(why).begun())
                        }
                    });
                }
            }
        }
        (events, last)
    }

    fn add(&mut self, number: Option<u64>, piece: Call) {
        let same = |(n, _): &&mut (Option<u64>, Call)| number.is_some() && *n == number;
        match self.calls.iter_mut().find(same) {
            Some((_, call)) => {
                call.id += &piece.id;
                call.name += &piece.name;
                call.arguments += &piece.arguments;
            }
            None => self.calls.push((number, piece)),
        }
    }
}

/// Gives a call an id if the server did not, as another one may need it.
fn named(mut call: Call) -> Call {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    if call.id.is_empty() {
        let time = SystemTime::now().duration_since(UNIX_EPOCH);
        let time = time.unwrap_or_default().as_nanos();
        call.id = format!("yoke_{time}_{}", COUNT.fetch_add(1, Ordering::Relaxed));
    }
    call
}
