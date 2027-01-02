//! The right-click menu: opening it for the text, and using it anywhere.

use std::time::{Duration, Instant};

use yoke_core::Selection;
use yoke_tui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

use super::{App, Dialog, Focus, Wait};
use crate::command::Command;
use crate::prompt::{Action, Menu, MenuItem, Prompt};

/// How long the menu waits to know whether there is something to paste.
const MENU_WAIT: Duration = Duration::from_millis(200);

/// What the desktop's clipboard has answered.
pub enum Answer {
    Text(Option<String>),
    Late,
}

impl App {
    pub(super) fn show_menu(&mut self, menu: Menu) {
        // Until it is drawn, it is nowhere, and an earlier place is wrong.
        self.places.menu = None;
        self.prompt = Some(Prompt::Menu(menu));
    }

    pub(super) fn mouse_with_menu(&mut self, mouse: MouseEvent) {
        let Some(Prompt::Menu(menu)) = &mut self.prompt else {
            return;
        };
        let MouseEventKind::Down(button) = mouse.kind else {
            return;
        };
        let at = (mouse.column, mouse.row).into();
        let place = self.places.menu.as_ref();
        if let Some(place) = place.filter(|place| place.area.contains(at)) {
            let item = menu.top + usize::from(mouse.row.saturating_sub(place.items.y));
            if button == MouseButton::Left && place.items.contains(at) && item < menu.items.len() {
                menu.chosen = item;
                self.notice.clear();
                self.accept();
            }
            return;
        }
        self.prompt = None;
        if button == MouseButton::Right {
            // Another menu, if there is one for that place.
            self.mouse(mouse);
        }
    }

    /// A right-click in the text. The menu opens once it is known whether
    /// there is something to paste, because items must not move under the
    /// pointer.
    pub(super) fn right_click_in_text(&mut self, x: u16, y: u16) {
        self.focus = Focus::Editor;
        let document = self.document();
        let at = document.view.position(&document.buffer, x, y);
        let selections = document.buffer.selections();
        if !selections.iter().any(|s| s.range().contains(&at)) {
            document.buffer.set_selections(vec![Selection::at(at)]);
        }
        if self.document().dialog.is_some() {
            // Pasting there says so if there is nothing, or if it takes long.
            self.open_text_menu((x, y), Answer::Late);
        } else if self.document().lossy || !self.ask_clipboard() {
            self.open_text_menu((x, y), Answer::Text(None));
        } else {
            self.wait = Some(Wait::Menu(Instant::now() + MENU_WAIT, (x, y)));
        }
    }

    /// A menu of the commands that apply.
    pub(super) fn show_commands(
        &mut self,
        at: (u16, u16),
        items: &[(&'static str, Command, bool)],
    ) {
        let items = items.iter().filter(|(_, _, applies)| *applies);
        let items = items.map(|&(name, command, _)| MenuItem {
            name,
            keys: self.keys.keys(command),
            action: Action::Run(command),
        });
        let items: Vec<_> = items.collect();
        if items.is_empty() {
            self.notice = "nothing to do here".into();
        } else {
            self.show_menu(Menu::new(at, items));
        }
    }

    pub(super) fn open_text_menu(&mut self, at: (u16, u16), answer: Answer) {
        self.wait = None;
        let can_paste = match answer {
            Answer::Text(desktop) => {
                let pieces = self.clipboard.paste(desktop);
                pieces.iter().any(|piece| !piece.is_empty())
            }
            // Pasting will say so if there is nothing.
            Answer::Late => true,
        };
        let document = self.document();
        let may_edit = !document.lossy;
        let selected = document.buffer.selections().iter().any(|s| !s.is_empty());
        let empty = document.buffer.rope().len_bytes() == 0;
        let dialog = document.dialog.as_deref();
        let items = [
            ("Cut", Command::Cut, selected && may_edit),
            ("Copy", Command::Copy, selected),
            ("Paste", Command::Paste, can_paste && may_edit),
            ("Select All", Command::SelectAll, !empty),
            (
                Command::AttachFile.title(),
                Command::AttachFile,
                dialog.is_some(),
            ),
            (
                Command::RemoveAttachment.title(),
                Command::RemoveAttachment,
                dialog.is_some_and(Dialog::has_attached),
            ),
            (
                Command::PutAttachment.title(),
                Command::PutAttachment,
                dialog.is_some_and(Dialog::has_for_box),
            ),
        ];
        self.show_commands(at, &items);
        self.release();
    }
}
