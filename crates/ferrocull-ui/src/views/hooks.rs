use ferrocull_core::Hook;
use iced::{
    Element, Fill,
    widget::{column, container, row, text},
};

use crate::{
    kit,
    messages::profile::Message,
    theme::{Surface, spacing},
};

pub(crate) fn hooks_panel(hooks: &[Hook]) -> Element<'static, Message> {
    let list: Element<'static, Message> = if hooks.is_empty() {
        kit::inset(kit::note("No hooks configured")).into()
    } else {
        let rows = hooks.iter().enumerate().map(|(idx, hook)| {
            let name = text(hook.name.clone())
                .size(12)
                .wrapping(text::Wrapping::None);
            row![
                kit::on_off(name, hook.enabled, Some(Message::HookToggled(idx)))
                    .width(96)
                    .clip(true),
                kit::field("command", &hook.command)
                    .on_input(move |command| Message::HookCommandEdited(idx, command)),
                kit::remove(Message::HookRemoved(idx)),
            ]
            .spacing(spacing::XS)
            .align_y(iced::Alignment::Center)
            .into()
        });
        // The check boxes start where the panel's text does by their own padding.
        container(kit::scroll(column(rows).spacing(spacing::XS)).spacing(spacing::XS))
            .padding(iced::padding::right(spacing::SM))
            .max_height(150)
            .width(Fill)
            .into()
    };

    let add = kit::button("Add Hook\u{2026}", Surface::Sheet).on_press(Message::HookAddRequested);
    column![
        kit::inset(kit::label("Run after an ingest")),
        list,
        kit::inset(add),
    ]
    .spacing(spacing::SM)
    .into()
}
