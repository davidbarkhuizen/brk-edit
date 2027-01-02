//! The two kinds of server, and what they offer.

use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use ureq::http::{Response, Uri};
use ureq::tls::TlsConfig;
use ureq::{Agent, Body, Error};

use crate::{Again, Failure, wire};

/// How the standard library begins when a name has no address.
const NO_ADDRESS: &str = "failed to lookup address";

const DEEPSEEK: &str = "https://api.deepseek.com";

/// For looking up a name, and again for connecting.
const CONNECT: Duration = Duration::from_secs(10);

/// For an answer that needs no model.
pub(crate) const QUICK: Duration = Duration::from_secs(10);

/// The longest wait that a server can ask for.
const LONGEST_WAIT: u64 = 3600;

/// The most of an error message to read, and to show.
const ERROR_READ: u64 = 64 << 10;
const ERROR_SHOWN: usize = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Ollama,
    DeepSeek,
}

/// A secret. It cannot be printed by accident.
#[derive(Clone)]
pub struct Key(String);

impl Key {
    /// None if it cannot be a key.
    pub fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        let good = !text.is_empty() && text.bytes().all(|b| b.is_ascii_graphic());
        good.then(|| Self(text.to_owned()))
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Key")
    }
}

/// Only made by the functions here, so a key always goes with DeepSeek's own
/// address, which uses HTTPS.
#[derive(Clone, Debug)]
pub struct Server {
    kind: Kind,
    address: String,
    key: Option<Key>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub name: String,
    /// It runs elsewhere, although the server may be near.
    pub remote: bool,
}

/// What a server says about one model.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Details {
    /// None if the server does not say.
    pub remote: Option<bool>,
    /// The size of its context in tokens, if the server says.
    pub context: Option<u64>,
    /// `on`, `off` or levels. Empty if there is nothing to choose.
    pub think: Vec<String>,
    /// Whether it can call tools. None if the server does not say.
    pub tools: Option<bool>,
    /// Whether it takes images. Not if the server does not say.
    pub images: bool,
}

impl Server {
    pub fn ollama(address: &str) -> Result<Self, String> {
        let address = address.trim_end_matches('/');
        let known = address.starts_with("http://") || address.starts_with("https://");
        let uri = address.parse::<Uri>().ok().filter(|_| known);
        if uri.is_none_or(|uri| uri.host().is_none_or(str::is_empty)) {
            return Err(format!(
                "\"{address}\" is not an address such as \"http://localhost:11434\""
            ));
        }
        Ok(Self {
            kind: Kind::Ollama,
            address: address.to_owned(),
            key: None,
        })
    }

    pub fn deepseek(key: Key) -> Self {
        Self {
            kind: Kind::DeepSeek,
            address: DEEPSEEK.to_owned(),
            key: Some(key),
        }
    }

    #[cfg(test)]
    pub(crate) fn fake(kind: Kind, address: String) -> Self {
        let key = (kind == Kind::DeepSeek).then(|| Key("secret-key".into()));
        Self { kind, address, key }
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// How the user sees it, where there is little room.
    pub fn short(&self) -> String {
        self.to_string().replace("http://", "")
    }

    /// Whether messages to it may leave the user's network. A model may be
    /// remote as well.
    pub fn is_remote(&self) -> bool {
        let uri = self.address.parse::<Uri>().ok();
        let host = uri.as_ref().and_then(Uri::host).unwrap_or_default();
        self.kind == Kind::DeepSeek || !is_near(host)
    }

    /// Each request has an agent of its own, as shutting one down is final.
    pub(crate) fn agent(&self) -> Agent {
        // Deprecated as it has no post-quantum key exchange. The other one adds
        // 4 MB to the program.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = TlsConfig::builder().unversioned_rustls_crypto_provider(provider);
        let config = Agent::config_builder()
            .tls_config(tls.build())
            .timeout_resolve(Some(CONNECT))
            .timeout_connect(Some(CONNECT))
            // The server's own words are in the body.
            .http_status_as_error(false)
            // Neither the key nor the messages go to another address.
            .max_redirects(0);
        // Otherwise a proxy in the environment could read a local dialog.
        let config = match self.kind {
            Kind::Ollama => config.proxy(None),
            Kind::DeepSeek => config,
        };
        config.build().into()
    }

    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}{path}", self.address)
    }

    pub(crate) fn authorization(&self) -> Option<String> {
        self.key.as_ref().map(|key| format!("Bearer {}", key.0))
    }

    /// Asks for something small, and waits for it.
    pub(crate) fn get(&self, agent: &Agent, path: &str) -> Result<Value, String> {
        let mut request = agent.get(self.url(path));
        if let Some(authorization) = self.authorization() {
            request = request.header("Authorization", authorization);
        }
        let request = request.config().timeout_global(Some(QUICK)).build();
        self.answer(request.call())
    }

    /// The same for a question with a body. No key goes with it.
    fn post(&self, agent: &Agent, path: &str, body: &Value) -> Result<Value, String> {
        let request = agent.post(self.url(path));
        let request = request.header("Content-Type", "application/json");
        let request = request.config().timeout_global(Some(QUICK)).build();
        self.answer(request.send(body.to_string()))
    }

    fn answer(&self, response: Result<Response<Body>, Error>) -> Result<Value, String> {
        let mut response = response.map_err(|e| self.explain(&e).why)?;
        self.check(&mut response).map_err(|failure| failure.why)?;
        let text = response.body_mut().read_to_string();
        let text = text.map_err(|e| self.explain(&e).why)?;
        serde_json::from_str(&text).map_err(|_| format!("{self} sent something unexpected"))
    }

    /// Turns an error status into words.
    pub(crate) fn check(&self, response: &mut Response<Body>) -> Result<(), Failure> {
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let again = match status.as_u16() {
            401 if self.key.is_some() => Again::WithAnotherKey,
            408 | 429 | 500.. => {
                // A date there is ignored.
                let wait = response.headers().get("Retry-After");
                let wait = wait.and_then(|wait| wait.to_str().ok()?.trim().parse().ok());
                let wait = wait.map(|wait: u64| Duration::from_secs(wait.min(LONGEST_WAIT)));
                Again::Later(wait)
            }
            _ => Again::Never,
        };
        let known = match (self.kind, status.as_u16()) {
            (Kind::DeepSeek, 401) => "the API key is wrong",
            (Kind::DeepSeek, 402) => "there is no credit left",
            (Kind::DeepSeek, 429) => "too many requests",
            (Kind::DeepSeek, 500) => "the server has failed",
            (Kind::DeepSeek, 503) => "the server is busy",
            _ => "",
        };
        if !known.is_empty() {
            return Err(Failure::new(again, format!("{self}: {known}")));
        }
        let body = response.body_mut().with_config().limit(ERROR_READ);
        let body = body.read_to_string().unwrap_or_default();
        let said = serde_json::from_str(&body).ok();
        let said = said.as_ref().and_then(wire::error).unwrap_or(&body);
        let why = self.said(&format!("status {}: {said}", status.as_u16()));
        Err(Failure::new(again, why))
    }

    /// An error in the server's words, which are cut short and never hold the key.
    pub(crate) fn said(&self, text: &str) -> String {
        let text = match &self.key {
            Some(key) => text.replace(&key.0, "[key]"),
            None => text.to_owned(),
        };
        let text: String = text.trim().chars().take(ERROR_SHOWN).collect();
        format!("{self}: {text}")
    }

    pub(crate) fn explain(&self, error: &Error) -> Failure {
        use std::io::ErrorKind::{ConnectionRefused, HostUnreachable, NetworkUnreachable};
        let unreached = match error {
            Error::HostNotFound | Error::ConnectionFailed => true,
            Error::Timeout(which) => {
                matches!(which, ureq::Timeout::Resolve | ureq::Timeout::Connect)
            }
            Error::Io(e) => matches!(
                e.kind(),
                ConnectionRefused | HostUnreachable | NetworkUnreachable
            ),
            _ => false,
        };
        // It has no kind of its own.
        let unknown = matches!(error, Error::Io(e) if e.to_string().starts_with(NO_ADDRESS));
        let why = if unknown || matches!(error, Error::HostNotFound) {
            format!("cannot reach {self}: name not found")
        } else if unreached {
            format!("cannot reach {self}")
        } else {
            format!("lost the connection to {self}: {error}")
        };
        let again = match error {
            Error::BadUri(_) | Error::Http(_) => Again::Never,
            _ => Again::Later(None),
        };
        Failure::new(again, why)
    }
}

impl fmt::Display for Server {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self.kind {
            Kind::Ollama => write!(f, "Ollama at {}", self.address),
            Kind::DeepSeek => f.write_str("DeepSeek"),
        }
    }
}

/// Whether a host is this machine, or on a private network.
fn is_near(host: &str) -> bool {
    let address = host.trim_start_matches('[').trim_end_matches(']');
    match address.parse() {
        Ok(IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Ok(IpAddr::V6(ip)) => {
            ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local()
        }
        Err(_) => !host.contains('.') || host.to_ascii_lowercase().ends_with(".local"),
    }
}

/// Asks a server which models it has, and waits for the answer.
pub fn models(server: &Server) -> Result<Vec<Model>, String> {
    let path = match server.kind {
        Kind::Ollama => "/api/tags",
        Kind::DeepSeek => "/models",
    };
    let answer = server.get(&server.agent(), path)?;
    Ok(wire::models(server.kind, &answer))
}

/// How much credit is left, short and safe to show. Waits for the answer.
/// None if the server has no such thing, or gave no good answer.
pub fn balance(server: &Server) -> Option<String> {
    match server.kind {
        Kind::Ollama => None,
        Kind::DeepSeek => {
            let answer = server.get(&server.agent(), "/user/balance").ok()?;
            wire::balance(&answer)
        }
    }
}

/// Asks a server about one of its models, and waits for the answer.
pub fn details(server: &Server, model: &str) -> Result<Details, String> {
    let agent = server.agent();
    if server.kind == Kind::DeepSeek {
        let models = server.get(&agent, "/models")?;
        return Ok(wire::deepseek_details(&models, model));
    }
    let shown = server.post(&agent, "/api/show", &json!({ "model": model }))?;
    let mut details = wire::ollama_details(&shown);
    if details.context.is_none() {
        // It is only decided when the model is loaded.
        let running = server.get(&agent, "/api/ps").ok();
        details.context = running.and_then(|running| wire::loaded_context(&running, model));
    }
    details.remote = if server.is_remote() {
        Some(true)
    } else {
        // Not saying is not the same as being near.
        let all = models(server).unwrap_or_default();
        let found = all.iter().find(|known| wire::is_model(&known.name, model));
        found.map(|model| model.remote)
    };
    Ok(details)
}
