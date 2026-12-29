use std::collections::BTreeMap;

use ferrocull_core::Hook;
use iced::{
    Element, Fill,
    widget::{column, keyed_column, row, text},
};

use crate::{
    kit,
    messages::profile::{HookId, Message},
    theme::{Surface, spacing},
};

pub(crate) fn hooks_panel(hooks: &BTreeMap<HookId, Hook>) -> Element<'static, Message> {
    let list: Element<'static, Message> = if hooks.is_empty() {
        kit::inset(kit::note("No hooks configured")).into()
    } else {
        let rows = hooks.iter().map(|(&id, hook)| {
            let name = text(hook.name.clone())
                .size(kit::TEXT)
                .wrapping(text::Wrapping::None);
            let toggle = kit::on_off(name, hook.enabled, Some(Message::HookToggled(id)))
                .width(Fill)
                .clip(true);
            let row = column![
                row![toggle, kit::remove(Message::HookRemoved(id))],
                kit::inset(
                    kit::field("Command", &hook.command)
                        .font(crate::fonts::MONO)
                        .on_input(move |command| Message::HookCommandEdited(id, command))
                ),
            ];
            (id, row.into())
        });
        // Keyed, so that the focus stays with its hook when one above it goes.
        // The check boxes start where the panel's text does by their own padding.
        kit::capped_scroll(keyed_column(rows).spacing(spacing::SM), 200.0)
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
