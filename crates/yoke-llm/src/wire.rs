//! What the servers send and expect.

use std::fmt::Write;
use std::iter;

use serde_json::{Value, json};

use crate::{Call, Details, Image, Kind, Message, Model, Phase, Request, Usage};

/// Something in one line of a reply.
#[derive(Debug, PartialEq, Eq)]
pub enum Part {
    Thinking(String),
    Text(String),
    /// A call or, if it has a number, perhaps only a piece of the call with
    /// that number.
    Call(Option<u64>, Call),
    Usage(Usage),
    /// Why the model stopped writing.
    Reason(String),
    /// The mark at the end of every whole reply.
    End,
}

pub fn path(kind: Kind) -> &'static str {
    match kind {
        Kind::Ollama => "/api/chat",
        Kind::DeepSeek => "/chat/completions",
    }
}

/// The body of a request. Each message becomes text before the next one is
/// made, as images are large, and all would be in memory twice more.
pub fn body(request: &Request) -> String {
    let kind = request.server.kind();
    let system = Some(&request.system).filter(|text| !text.is_empty());
    let system = system.map(|text| json!({ "role": "system", "content": text }));
    let messages = request.messages.iter().map(|m| message(kind, m));
    let mut body = String::from(r#"{"messages":["#);
    for (i, message) in system.into_iter().chain(messages).enumerate() {
        let comma = if i > 0 { "," } else { "" };
        let _ = write!(body, "{comma}{message}");
    }
    body += "],";
    // Without its first bracket.
    body += &settings(request).to_string()[1..];
    body
}

/// All of the body except the messages.
fn settings(request: &Request) -> Value {
    let kind = request.server.kind();
    let mut body = json!({ "model": request.model, "stream": true });
    let think = request.think.as_deref();
    match kind {
        Kind::Ollama => {
            match think {
                Some("on") => body["think"] = true.into(),
                Some("off") => body["think"] = false.into(),
                Some(level) => body["think"] = level.into(),
                None => {}
            }
            if let Some(size) = request.context {
                body["options"] = json!({ "num_ctx": size });
            }
        }
        Kind::DeepSeek => {
            body["stream_options"] = json!({ "include_usage": true });
            if let Some(level) = think {
                let on = if level == "off" {
                    "disabled"
                } else {
                    "enabled"
                };
                body["thinking"] = json!({ "type": on });
                if !matches!(level, "on" | "off") {
                    body["reasoning_effort"] = level.into();
                }
            }
        }
    }
    if !request.tools.is_empty() {
        let tools = request.tools.iter().map(|tool| {
            let function = json!({
                "name": tool.name,
                "description": tool.description,
                "parameters": tool.parameters,
            });
            json!({ "type": "function", "function": function })
        });
        body["tools"] = tools.collect();
        if kind == Kind::DeepSeek && request.last {
            body["tool_choice"] = "none".into();
        }
    }
    if kind == Kind::Ollama {
        // Otherwise it drops the oldest messages without a word if there are
        // too many, and the question may be one of them.
        body["truncate"] = false.into();
    }
    body
}

fn message(kind: Kind, message: &Message) -> Value {
    match message {
        Message::User { text, images } => {
            let mut message = json!({ "role": "user", "content": text });
            if !images.is_empty() {
                add_images(kind, &mut message, images);
            }
            message
        }
        Message::Model {
            text,
            thinking,
            calls,
        } => {
            let mut message = json!({ "role": "assistant", "content": text });
            match kind {
                Kind::Ollama if thinking.is_empty() => {}
                Kind::Ollama => message["thinking"] = thinking.as_str().into(),
                // It refuses calls without this, but it may be empty, as when
                // thinking was off or another server wrote them.
                Kind::DeepSeek => message["reasoning_content"] = thinking.as_str().into(),
            }
            if !calls.is_empty() {
                message["tool_calls"] = calls.iter().map(|c| call(kind, c)).collect();
            }
            message
        }
        Message::Result { id, name, text } => {
            let mut result = json!({ "role": "tool", "tool_call_id": id, "content": text });
            if kind == Kind::Ollama {
                result["tool_name"] = name.as_str().into();
            }
            result
        }
    }
}

/// They come after the text, in order, as it says which is which.
fn add_images(kind: Kind, message: &mut Value, images: &[Image]) {
    match kind {
        Kind::Ollama => message["images"] = images.iter().map(|image| &*image.base64).collect(),
        Kind::DeepSeek => {
            let text = json!({ "type": "text", "text": message["content"].take() });
            let images = images.iter().map(|Image { mime, base64 }| {
                let mut image = json!({ "type": "image_url", "image_url": {} });
                // Inside the macro, it would be copied.
                image["image_url"]["url"] = format!("data:{mime};base64,{base64}").into();
                image
            });
            message["content"] = iter::once(text).chain(images).collect();
        }
    }
}

fn call(kind: Kind, call: &Call) -> Value {
    let arguments = match kind {
        Kind::DeepSeek => call.arguments.as_str().into(),
        // It takes nothing but an object. The model was told what was wrong.
        Kind::Ollama => serde_json::from_str(&call.arguments)
            .ok()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({})),
    };
    let function = json!({ "name": call.name, "arguments": arguments });
    json!({ "id": call.id, "type": "function", "function": function })
}

/// Reads one line of a reply, or returns the error that it holds.
pub fn parts(kind: Kind, line: &[u8]) -> Result<Vec<Part>, String> {
    let mut line = line.trim_ascii();
    if kind == Kind::DeepSeek {
        // The others are comments, to show that the server is alive.
        let Some(data) = line.strip_prefix(b"data:") else {
            return Ok(Vec::new());
        };
        line = data.trim_ascii();
        if line == b"[DONE]" {
            return Ok(vec![Part::End]);
        }
    }
    if line.is_empty() {
        return Ok(Vec::new());
    }
    let value: Value =
        serde_json::from_slice(line).map_err(|_| "a reply that cannot be read".to_owned())?;
    if let Some(error) = error(&value) {
        return Err(error.to_owned());
    }
    let mut parts = Vec::new();
    let count = |value: &Value| value.as_u64().unwrap_or(0);
    let text = |value: &Value| value.as_str().filter(|t| !t.is_empty()).map(str::to_owned);
    let choice = &value["choices"][0];
    let (thinking, answer, calls, reason) = match kind {
        Kind::Ollama => {
            let message = &value["message"];
            (
                &message["thinking"],
                &message["content"],
                &message["tool_calls"],
                &value["done_reason"],
            )
        }
        Kind::DeepSeek => {
            let delta = &choice["delta"];
            (
                &delta["reasoning_content"],
                &delta["content"],
                &delta["tool_calls"],
                &choice["finish_reason"],
            )
        }
    };
    parts.extend(text(thinking).map(Part::Thinking));
    parts.extend(text(answer).map(Part::Text));
    for call in calls.as_array().into_iter().flatten() {
        let function = &call["function"];
        let part = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let arguments = match &function["arguments"] {
            Value::Null => String::new(),
            Value::String(text) => text.clone(),
            value => value.to_string(),
        };
        let number = match kind {
            // Always whole, and not always numbered.
            Kind::Ollama => None,
            Kind::DeepSeek => Some(count(&call["index"])),
        };
        parts.push(Part::Call(
            number,
            Call {
                id: part(&call["id"]),
                name: part(&function["name"]),
                arguments,
            },
        ));
    }
    let done = value["done"] == true;
    let usage = &value["usage"];
    if done {
        parts.push(Part::Usage(Usage {
            read: count(&value["prompt_eval_count"]),
            written: count(&value["eval_count"]),
        }));
    } else if usage.is_object() {
        parts.push(Part::Usage(Usage {
            read: count(&usage["prompt_tokens"]),
            written: count(&usage["completion_tokens"]),
        }));
    }
    parts.extend(text(reason).map(Part::Reason));
    if done {
        parts.push(Part::End);
    }
    Ok(parts)
}

/// The message in an error from either server.
pub fn error(value: &Value) -> Option<&str> {
    let error = value.get("error").filter(|error| !error.is_null())?;
    let text = error.as_str().or_else(|| error["message"].as_str());
    Some(text.unwrap_or("an error without a message"))
}

pub fn models(kind: Kind, answer: &Value) -> Vec<Model> {
    let list = match kind {
        Kind::Ollama => &answer["models"],
        Kind::DeepSeek => &answer["data"],
    };
    let model = |value: &Value| {
        let given = |name: &str| value[name].as_str().is_some_and(|text| !text.is_empty());
        Some(match kind {
            Kind::Ollama => Model {
                name: value["name"].as_str()?.to_owned(),
                remote: given("remote_host") || given("remote_model"),
            },
            Kind::DeepSeek => Model {
                name: value["id"].as_str()?.to_owned(),
                remote: true,
            },
        })
    };
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(model)
        .collect()
}

/// None if anything in the answer is unexpected, as a part would mislead.
pub fn balance(answer: &Value) -> Option<String> {
    if !answer["is_available"].as_bool()? {
        return Some("no credit".into());
    }
    let infos = answer["balance_infos"].as_array()?;
    if !(1..=2).contains(&infos.len()) {
        return None;
    }
    let amounts: Option<Vec<_>> = infos.iter().map(amount).collect();
    Some(format!("{} left", amounts?.join(" + ")))
}

/// As the server wrote it. It goes to the terminal, so nothing else gets through.
fn amount(info: &Value) -> Option<String> {
    let currency = info["currency"].as_str()?;
    let total = info["total_balance"].as_str()?;
    let (minus, rest) = match total.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", total),
    };
    let (whole, part) = rest.split_once('.').unwrap_or((rest, "0"));
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if total.len() > 12 || !digits(whole) || !digits(part) {
        return None;
    }
    match currency {
        "USD" => Some(format!("{minus}${rest}")),
        "CNY" => Some(format!("{minus}¥{rest}")),
        code if code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()) => {
            Some(format!("{code} {total}"))
        }
        _ => None,
    }
}

pub fn deepseek_details(models: &Value, model: &str) -> Details {
    let mut all = models["data"].as_array().into_iter().flatten();
    let found = all.find(|value| value["id"] == model);
    let levels = found.and_then(|m| m["effort"]["supported_levels"].as_array());
    let levels = levels.into_iter().flatten().filter_map(Value::as_str);
    let mut think: Vec<String> = levels.map(str::to_owned).collect();
    if !think.is_empty() {
        think.insert(0, "off".into());
    }
    Details {
        remote: Some(true),
        context: found.and_then(|m| m["context_window"].as_u64()),
        think,
        tools: None,
        images: found.is_some_and(|m| lists(&m["input_modalities"], "image")),
    }
}

/// Whether the model is remote is not part of the answer.
pub fn ollama_details(shown: &Value) -> Details {
    let level = |value: &Value| match value {
        Value::Bool(true) => Some("on".to_owned()),
        Value::Bool(false) => Some("off".to_owned()),
        value => value.as_str().map(str::to_owned),
    };
    let able = |what| lists(&shown["capabilities"], what);
    let think: Vec<_> = match shown["thinking"]["values"].as_array() {
        Some(values) => values.iter().filter_map(level).collect(),
        // Older servers only say that it can think.
        None => {
            let both = ["off", "on"].map(str::to_owned);
            both.into_iter().filter(|_| able("thinking")).collect()
        }
    };
    Details {
        remote: None,
        context: shown["serving_context_length"].as_u64(),
        // A single one is no choice.
        think: if think.len() > 1 { think } else { Vec::new() },
        tools: shown["capabilities"].is_array().then(|| able("tools")),
        images: able("vision"),
    }
}

/// Whether this is a list with that word in it.
fn lists(value: &Value, word: &str) -> bool {
    let mut all = value.as_array().into_iter().flatten();
    all.any(|one| one == word)
}

/// A model in Ollama's list of those that are loaded.
fn loaded<'a>(running: &'a Value, model: &str) -> Option<&'a Value> {
    let mut models = running["models"].as_array().into_iter().flatten();
    models.find(|running| {
        let name = running["name"].as_str();
        name.is_some_and(|name| is_model(name, model))
    })
}

/// Whether Ollama means this model by a name. It shows the version, which can
/// be left out if it is the latest.
pub fn is_model(name: &str, model: &str) -> bool {
    name == model || name.strip_suffix(":latest") == Some(model)
}

/// The size of the context that a model was loaded with, in tokens.
pub fn loaded_context(running: &Value, model: &str) -> Option<u64> {
    loaded(running, model)?["context_length"].as_u64()
}

/// What Ollama is doing, from its list of loaded models.
pub fn phase(running: &Value, model: &str) -> Phase {
    if loaded(running, model).is_some() {
        Phase::ReadingMessages
    } else {
        Phase::LoadingModel
    }
}
