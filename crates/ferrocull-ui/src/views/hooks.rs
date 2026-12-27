use ferrocull_core::Hook;
use iced::{
    Element,
    widget::{column, row, text, tooltip},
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
                .size(kit::TEXT)
                .wrapping(text::Wrapping::None);
            let toggle = kit::on_off(name, hook.enabled, Some(Message::HookToggled(idx)))
                .width(96)
                .clip(true);
            row![
                // The column cuts a long name off, so the tip gives all of it.
                kit::tip(toggle, hook.name.clone(), tooltip::Position::Top),
                kit::field("command", &hook.command)
                    .on_input(move |command| Message::HookCommandEdited(idx, command)),
                kit::remove(Message::HookRemoved(idx)),
            ]
            .spacing(spacing::XS)
            .align_y(iced::Alignment::Center)
            .into()
        });
        // The check boxes start where the panel's text does by their own padding.
        kit::capped_scroll(column(rows).spacing(spacing::XS), 150.0)
            .padding(iced::padding::right(spacing::SM))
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
