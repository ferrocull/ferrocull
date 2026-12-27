//! Collapsible section of the ingest panel.

use iced::{
    Element,
    widget::{column, container},
};

use crate::{kit, theme::spacing};

pub(crate) fn collapsible_section<'a, Message: Clone + 'a>(
    title: &'a str,
    expanded: bool,
    on_toggle: Message,
    content: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let header = kit::section_header(title, expanded).on_press(on_toggle);
    let content = expanded.then(|| container(content).padding(iced::padding::bottom(spacing::MD)));
    column![header, content].spacing(spacing::XS).into()
}
