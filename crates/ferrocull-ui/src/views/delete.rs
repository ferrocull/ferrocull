use iced::{
    Element,
    widget::{column, text},
};

use crate::{kit, messages::destination::Message, theme::spacing};

/// Delete-after-ingest toggle with warning.
pub(crate) fn delete_panel(enabled: bool, is_running: bool) -> Element<'static, Message> {
    let toggle = kit::on_off(
        text("Delete originals after ingest").size(kit::TEXT),
        enabled,
        (!is_running).then_some(Message::DeleteAfterIngestToggled),
    );
    let warning = enabled
        .then(|| kit::error("Each one is deleted from its source for good once it is copied."));
    column![kit::flush(toggle), warning]
        .spacing(spacing::XS)
        .into()
}
