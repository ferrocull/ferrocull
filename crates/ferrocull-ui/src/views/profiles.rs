use ferrocull_core::NamedProfile;
use iced::{
    Element, Fill,
    widget::{column, container, row, text},
};

use crate::{
    kit,
    messages::profile::Message,
    theme::{Surface, spacing},
};

pub(crate) fn profiles_panel(
    profiles: &[NamedProfile],
    current: Option<&str>,
    save_name_input: &str,
) -> Element<'static, Message> {
    let list: Element<'static, Message> = if profiles.is_empty() {
        kit::note("No saved profiles").into()
    } else {
        let rows = profiles.iter().map(|named| {
            let name = named.name.clone();
            let label = if current == Some(name.as_str()) {
                kit::success(format!("{name} (active)"))
            } else {
                kit::body(name.clone())
            };
            row![
                label.width(Fill).wrapping(text::Wrapping::WordOrGlyph),
                kit::button("Load", Surface::Sheet)
                    .on_press(Message::ProfileSelected(name.clone())),
                kit::remove(Message::DeleteRequested(name)),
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

    let save = row![
        kit::field("Profile name\u{2026}", save_name_input).on_input(Message::NameChanged),
        kit::button("Save", Surface::Sheet).on_press(Message::SaveRequested),
    ]
    .spacing(spacing::XS);

    kit::inset(column![kit::heading("Profiles"), list, save].spacing(spacing::SM)).into()
}
