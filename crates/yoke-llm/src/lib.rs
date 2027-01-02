//! Dialogs with language models, on Ollama or DeepSeek.
//!
//! This crate knows nothing about files, terminals or drawing.

mod ask;
mod server;
mod wire;

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

pub use ask::{Stop, ask};
pub use server::{Details, Key, Kind, Model, Server, balance, details, models};

/// One question, with the dialog before it.
pub struct Request {
    pub server: Server,
    pub model: String,
    /// `on`, `off`, or a level that the model has. None for its default.
    pub think: Option<String>,
    /// The size of the context in tokens, for Ollama. None for the model's own.
    pub context: Option<u32>,
    /// What the model is told before the dialog. Empty for nothing.
    pub system: String,
    pub messages: Vec<Message>,
    /// What the model may call. The caller runs the calls, and asks again.
    pub tools: Vec<Tool>,
    /// The model is to answer now, without more calls. Not every server can
    /// make it. The tools stay in the request, for the server's cache.
    pub last: bool,
}

#[derive(Clone, Debug)]
pub struct Tool {
    pub name: Cow<'static, str>,
    pub description: String,
    /// A JSON schema.
    pub parameters: Value,
}

/// The model wants a tool to be run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    pub id: String,
    pub name: String,
    /// Should be a JSON object, but nobody has checked.
    pub arguments: String,
}

/// A picture that goes with a message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    /// Such as `image/png`.
    pub mime: &'static str,
    /// Shared, as it is large, and sent again with every request.
    pub base64: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    User {
        text: String,
        /// Only for a model that takes them: see `Details::images`.
        images: Vec<Image>,
    },
    Model {
        text: String,
        thinking: String,
        calls: Vec<Call>,
    },
    /// What came of a call. Each has one, in order, right after the calls.
    Result {
        id: String,
        name: String,
        text: String,
    },
}

impl Message {
    /// A message of the user without images.
    pub fn user(text: impl Into<String>) -> Self {
        Self::User {
            text: text.into(),
            images: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Nothing of the reply has arrived yet.
    Waiting(Phase),
    Thinking(String),
    Text(String),
    /// Only from a whole reply, just before its end.
    Call(Call),
    /// The last event is this, `Stopped` or `Failed`.
    Done(Usage, Ending),
    Stopped,
    Failed(Failure),
}

/// Why there is no whole reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// For the user.
    pub why: String,
    pub again: Again,
    /// The same request should not be sent again without end. Something of a
    /// reply had arrived, so the server may charge for it. Or the request has
    /// images and had reached the server, so they may be the reason.
    pub broken: bool,
}

/// When the same request can succeed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Again {
    /// Not without a change to something.
    Never,
    WithAnotherKey,
    /// Perhaps the server said how long to wait.
    Later(Option<Duration>),
}

impl Failure {
    fn new(again: Again, why: impl Into<String>) -> Self {
        Self {
            why: why.into(),
            again,
            broken: false,
        }
    }

    fn passing(why: impl Into<String>) -> Self {
        Self::new(Again::Later(None), why)
    }

    /// The reply had begun.
    fn begun(self) -> Self {
        Self {
            broken: true,
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Sent,
    LoadingModel,
    ReadingMessages,
}

/// Counted in tokens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub read: u64,
    pub written: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending {
    Whole,
    /// Whole, and it waits for the results of its calls.
    Calls,
    /// It reached a limit on its length.
    CutOff,
}

#[cfg(test)]
mod tests;
