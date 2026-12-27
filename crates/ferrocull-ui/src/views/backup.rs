use std::path::PathBuf;

use iced::{
    Element, Fill,
    widget::{column, container, row, text},
};

use crate::{
    kit,
    messages::destination::Message,
    theme::{Surface, spacing},
};

pub(crate) fn backup_panel(destinations: &[PathBuf]) -> Element<'static, Message> {
    let list: Element<'static, Message> = if destinations.is_empty() {
        kit::note("No backup destinations configured").into()
    } else {
        let rows = destinations.iter().enumerate().map(|(idx, path)| {
            row![
                kit::body(path.display().to_string())
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
                kit::remove(Message::RemoveBackup(idx)),
            ]
            .spacing(spacing::XS)
            .align_y(iced::Alignment::Center)
            .into()
        });
        container(kit::scroll(column(rows).spacing(spacing::XS)).spacing(spacing::XS))
            .max_height(120)
            .width(Fill)
            .into()
    };

    let add = kit::button("Add Backup\u{2026}", Surface::Sheet).on_press(Message::AddBackupClicked);
    kit::inset(column![list, add].spacing(spacing::SM)).into()
}
