use std::{
    hash::{BuildHasher, BuildHasherDefault, DefaultHasher},
    path::PathBuf,
};

use iced::{
    Element, Fill,
    widget::{column, keyed_column, row, text},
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
        // Keyed, so that a press on a row that goes does not pass to the next.
        // A key has to be `Copy`, which a path is not.
        let keys = BuildHasherDefault::<DefaultHasher>::default();
        let rows = destinations.iter().map(|path| {
            let row = row![
                kit::body(path.display().to_string())
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
                kit::remove(Message::RemoveBackup(path.clone())),
            ]
            .spacing(spacing::XS)
            .align_y(iced::Alignment::Center);
            (keys.hash_one(path), row.into())
        });
        kit::capped_scroll(keyed_column(rows).spacing(spacing::XS), 120.0).into()
    };

    let add = kit::button("Add Backup\u{2026}", Surface::Sheet).on_press(Message::AddBackupClicked);
    kit::inset(column![list, add].spacing(spacing::SM)).into()
}
