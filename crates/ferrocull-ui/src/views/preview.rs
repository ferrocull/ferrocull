//! Full-screen preview mode for culling workflow.

use ferrocull_core::media::Item;
use iced::{Element, widget::column};

use crate::{
    icons, kit,
    media_view::BurstStatus,
    messages::{Message, preview},
    theme::tokens,
    views::{self, status},
    widgets::ViewState,
};

/// Renders the top bar with position, file name and close button.
pub(crate) fn top_bar(
    item: &Item,
    is_tagged: bool,
    position: Option<usize>,
    total: usize,
) -> Element<'static, Message> {
    let close =
        kit::icon(icons::close(), false).on_press(Message::Preview(preview::Message::Close));
    kit::bar(
        views::position(position, total),
        status::chip(item, is_tagged, tokens().ink),
        close,
    )
}

/// Renders the photograph, or a spinner until it is decoded.
pub(crate) fn image_area(
    preview_image: Option<&iced::widget::image::Handle>,
    view_state: ViewState,
) -> Element<'static, Message> {
    views::photograph(preview_image, view_state, |event| {
        Message::Preview(preview::Message::ViewStateChanged(event))
    })
}

/// The info strip's burst control, folding the same burst the grid's does.
pub(crate) fn burst_control(status: BurstStatus) -> Element<'static, Message> {
    views::burst::strip_control(status, Message::Preview(preview::Message::ToggleBurst))
}

/// Renders the bottom bar with navigation and pre-mapped item controls.
pub(crate) fn bottom_bar(item_controls: Element<'static, Message>) -> Element<'static, Message> {
    kit::bar(
        views::previous(Message::Preview(preview::Message::Prev)),
        item_controls,
        views::next(Message::Preview(preview::Message::Next)),
    )
}

/// Assembles the full preview overlay from pre-built sub-elements.
///
/// `info` is the info-strip readout when the strip is open. It sits between the
/// image and the bottom bar, so it never covers image pixels and the bottom bar
/// keeps its single job of carrying the item controls.
pub(crate) fn compose(
    top: Element<'static, Message>,
    image: Element<'static, Message>,
    info: Option<Element<'static, Message>>,
    bottom: Element<'static, Message>,
) -> Element<'static, Message> {
    kit::table(column![top, image, info, bottom]).into()
}

#[cfg(test)]
mod tests {
    use iced::Size;

    use super::top_bar;
    use crate::{headless, theme::height, views::status::tests::item};

    /// Tagging and rejecting while looking at a frame must not shift the
    /// photograph under the bar.
    #[test]
    fn the_top_bar_keeps_its_height_whatever_the_marks() {
        let renderer = headless::renderer();
        let bar = |rating, is_ingested, is_tagged| {
            let node = headless::lay_out(
                &renderer,
                top_bar(&item(rating, is_ingested), is_tagged, Some(0), 12),
                Size::new(1000.0, 700.0),
            );
            let chip = node.children()[0].children()[1].bounds();
            (node.size().height, chip.y, chip.height, chip.width)
        };
        let clean = bar(0, false, false);
        assert_eq!(clean.0, height::BAR);
        for (mark, marked) in [
            ("tagged", bar(0, false, true)),
            ("rejected", bar(-1, false, false)),
            ("ingested", bar(0, true, false)),
            ("all three", bar(-1, true, true)),
        ] {
            assert_eq!(
                (clean.0, clean.1, clean.2),
                (marked.0, marked.1, marked.2),
                "{mark}"
            );
            assert!(marked.3 > clean.3, "the chip shows {mark}");
        }
    }
}
