use iced::{
    Element,
    widget::{column, text},
};

use crate::{kit, messages::destination::Message, theme::spacing};

/// Delete-after-ingest toggle with warning.
pub(crate) fn delete_panel(enabled: bool) -> Element<'static, Message> {
    let toggle = kit::on_off(
        text("Delete source files after ingest").size(kit::TEXT),
        enabled,
        Some(Message::DeleteAfterIngestToggled),
    );
    let warning = enabled.then(|| {
        kit::inset(kit::error(
            "Warning: Files will be permanently deleted from source",
        ))
    });
    column![toggle, warning].spacing(spacing::XS).into()
}
