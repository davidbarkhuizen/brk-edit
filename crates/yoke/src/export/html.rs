//! A dialog as one HTML file, which has no scripts and loads nothing.

use yoke_syntax::markdown::{escaped, html};

use super::{Asked, Content, Export, Inside, Piece, Version};
use crate::words::{thought, told};

/// The browser is told as well to load and run nothing. Images are in the page.
const HEAD: &str = r#"<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="referrer" content="no-referrer">
"#;

const STYLE: &str = include_str!("style.css");

const DETAIL: &str = "With file contents, thinking and the system prompt. \
                      Some of it is folded: open it before you pass this on.";

impl Export {
    pub fn html(&self) -> String {
        let title = escaped(&self.title);
        let mut page = format!(
            "{HEAD}<title>{title}</title>\n<style>\n{STYLE}</style>\n</head>\n<body>\n\
             <h1 class=\"title\">{title}</h1>\n"
        );
        if let Some(date) = self.date() {
            page += &format!("<p class=\"note\">{date}</p>\n");
        }
        if self.version == Version::Detail {
            page += &format!("<p class=\"note\">{DETAIL}</p>\n");
        }
        let mut in_message = false;
        for piece in &self.pieces {
            // Both begin something new.
            if matches!(piece, Piece::System(_) | Piece::Speaker(_))
                && std::mem::take(&mut in_message)
            {
                page += "</section>\n";
            }
            in_message |= matches!(piece, Piece::Speaker(_));
            page += &part(piece);
        }
        if in_message {
            page += "</section>\n";
        }
        page + "</body>\n</html>\n"
    }
}

fn part(piece: &Piece) -> String {
    match piece {
        Piece::System(system) => {
            let length = system.chars().count();
            folded(
                &format!("system prompt: {length} characters"),
                &text(system),
            )
        }
        Piece::Note(note) => folded(&escaped(&told(note)), &text(note)),
        Piece::Speaker(None) => "<section class=\"you\">\n<h2 class=\"speaker\">You</h2>\n".into(),
        Piece::Speaker(Some(model)) => {
            let model = escaped(model);
            format!("<section class=\"model\">\n<h2 class=\"speaker\">{model}</h2>\n")
        }
        Piece::Question(question) => {
            format!("<p class=\"question\">{}</p>\n", escaped(question))
        }
        Piece::Attached(name, kind, inside) => {
            let row = format!("attached: {} ({kind})", escaped(name));
            match inside {
                Some(Content::Text(inside)) => folded(&row, &text(inside)),
                Some(Content::Image(address)) => {
                    let (address, name) = (escaped(address), escaped(name));
                    let image = format!("<img src=\"{address}\" alt=\"{name}\">\n");
                    folded(&row, &image)
                }
                None => format!("<p class=\"note\">{row}</p>\n"),
            }
        }
        Piece::Thinking(words) => folded(&thought(words), &text(words)),
        Piece::Reply(reply) => format!("<div class=\"reply\">\n{}</div>\n", html(reply)),
        Piece::Tool(row, None) => {
            format!("<p class=\"tool\"><code>{}</code></p>\n", escaped(row))
        }
        Piece::Tool(row, Some(inside)) => tool(row, inside),
        Piece::End(end) => format!("<p class=\"note\">[{}]</p>\n", escaped(end)),
        Piece::Total(total) => format!("<p class=\"note\">{}</p>\n", escaped(total)),
    }
}

fn tool(row: &str, inside: &Inside) -> String {
    let mut row = format!("<code>{}</code>", escaped(row));
    let asked = match &inside.asked {
        Asked::Arguments(arguments) => text(arguments),
        Asked::Change(lines) => {
            let count = |mark| lines.iter().filter(|line| line.starts_with(mark)).count();
            row += &format!(" ({} lines go, {} come)", count('-'), count('+'));
            let line = |line: &String| {
                let class = if line.starts_with('-') { "gone" } else { "new" };
                format!("<span class=\"{class}\">{}\n</span>", escaped(line))
            };
            let lines: String = lines.iter().map(line).collect();
            format!("<pre>{lines}</pre>\n")
        }
    };
    folded(&row, &format!("{asked}{}", text(&inside.found)))
}

fn text(text: &str) -> String {
    // A browser drops a line end at the start.
    format!("<pre>\n{}</pre>\n", escaped(text))
}

/// The row is HTML, and so is what is inside.
fn folded(row: &str, inside: &str) -> String {
    format!("<details>\n<summary>{row}</summary>\n{inside}</details>\n")
}
