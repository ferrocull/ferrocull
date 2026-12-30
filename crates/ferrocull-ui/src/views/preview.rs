//! Full-screen preview mode for culling workflow.
//!
//! The photograph has the whole window. It is fitted between the bars, which
//! float over it on glass, and runs on beneath them once zoomed in.

use ferrocull_core::media::Item;
use iced::{
    Center, Element, Fill, Padding,
    alignment::Horizontal,
    widget::{Space, column, container, image, opaque, row, stack},
};

use crate::{
    icons, kit,
    media_view::BurstStatus,
    messages::{Message, preview},
    styles,
    theme::{height, spacing, tokens},
    views::{self, info, status},
    widgets::{ViewState, glass::Pane},
    zoom::Lost,
};

/// Height of the pieces of the top bar.
const PIECE: f32 = 36.0;
/// Room held on either side of the capture settings, for the burst control on
/// the left. Equal on both sides, so the settings stay centred without one.
const BURST: f32 = 130.0;

/// Where the frame stands, its file name with its marks, and the way out: three
/// pieces of glass, so the photograph shows between them.
pub(crate) fn top_bar(
    item: &Item,
    is_tagged: bool,
    position: Option<usize>,
    total: usize,
    lost: Option<Lost>,
) -> Element<'static, Message> {
    let close =
        kit::icon(icons::close(), false).on_press(Message::Preview(preview::Message::Close));
    let piece = |pane, content| {
        opaque(kit::glass(
            pane,
            container(content)
                .padding([0.0, spacing::XS])
                .center_y(PIECE),
        ))
    };
    row![
        container(piece(
            Pane::PreviewPosition,
            row![
                views::position(position, total),
                views::note(lost, true, tokens().ink_secondary),
            ]
            .align_y(Center)
            .into()
        ))
        .width(Fill),
        piece(
            Pane::PreviewName,
            status::chip(item, is_tagged, tokens().ink)
        ),
        container(piece(
            Pane::PreviewClose,
            kit::tip(
                close,
                "Close (Esc)",
                iced::widget::tooltip::Position::Bottom
            )
            .into()
        ))
        .align_right(Fill),
    ]
    .spacing(spacing::SM)
    .into()
}

/// The info strip's burst control, folding the same burst the grid's does.
pub(crate) fn burst_control(status: BurstStatus) -> Element<'static, Message> {
    views::burst::strip_control(status, Message::Preview(preview::Message::ToggleBurst))
}

/// The capture settings of the frame, fronted by the control of its burst.
pub(crate) fn info(
    values: &[String; info::FIELD_COUNT],
    burst: Option<Element<'static, Message>>,
) -> Element<'static, Message> {
    let t = tokens();
    row![
        container(burst).width(BURST).align_x(Horizontal::Right),
        info::strip(values, [false; info::FIELD_COUNT], t.ink, t.ink_secondary),
        Space::new().width(BURST),
    ]
    .spacing(spacing::MD)
    .align_y(Center)
    .height(info::HEIGHT)
    .into()
}

/// What the bars leave free, where the photograph is fitted.
fn safe_area(has_info: bool) -> Padding {
    let info = if has_info { info::HEIGHT } else { 0.0 };
    Padding {
        top: PIECE + 2.0 * spacing::SM,
        right: spacing::SM,
        bottom: height::BAR + info + 2.0 * spacing::SM,
        left: spacing::SM,
    }
}

/// The whole view: the photograph, or a spinner until it is decoded, under the
/// `top` bar and the bar of `item_controls`, with the capture settings in `info`
/// above those while they are open.
pub(crate) fn compose(
    top: Element<'static, Message>,
    photograph: Option<(&image::Handle, ViewState)>,
    info: Option<Element<'static, Message>>,
    item_controls: Element<'static, Message>,
) -> Element<'static, Message> {
    let photograph = container(views::photograph(
        photograph,
        safe_area(info.is_some()),
        |event| Message::Preview(preview::Message::ViewStateChanged(event)),
    ))
    .width(Fill)
    .height(Fill)
    .style(|_| styles::table(tokens()));

    let controls = row![
        views::previous(Message::Preview(preview::Message::Prev)),
        item_controls,
        views::next(Message::Preview(preview::Message::Next)),
    ]
    .spacing(spacing::LG)
    .align_y(Center)
    .height(height::BAR);
    let bottom = opaque(kit::glass(
        Pane::PreviewControls,
        container(column![info, controls].align_x(Center)).padding([0.0, spacing::SM]),
    ));
    let bars = column![
        top,
        Space::new().height(Fill),
        container(bottom).center_x(Fill)
    ]
    .padding(spacing::SM);

    stack![photograph, bars].into()
}

#[cfg(test)]
mod tests {
    use iced::Size;

    use super::{PIECE, top_bar};
    use crate::{
        headless,
        messages::Message,
        theme::spacing,
        views::{self, status::tests::item},
        zoom::Lost,
    };

    /// Tagging and rejecting while looking at a frame must not shift the
    /// photograph under the bar.
    #[test]
    fn the_top_bar_keeps_its_height_whatever_the_marks() {
        let renderer = headless::renderer();
        let bar = |rating, is_ingested, is_tagged| {
            let node = headless::lay_out(
                &renderer,
                top_bar(&item(rating, is_ingested), is_tagged, Some(0), 12, None),
                Size::new(1000.0, 700.0),
            );
            let chip = node.children()[1].bounds();
            (node.size().height, chip.y, chip.height, chip.width)
        };
        let clean = bar(0, false, false);
        assert_eq!(clean.0, PIECE);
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

    #[test]
    fn a_note_widens_the_position_and_moves_nothing_else() {
        let renderer = headless::renderer();
        let bar = |lost| {
            let node = headless::lay_out(
                &renderer,
                top_bar(&item(0, false), false, Some(0), 12, lost),
                Size::new(900.0, 600.0),
            );
            let [position, chip, _] = node.children() else {
                panic!("three pieces");
            };
            let position = position.children()[0].bounds();
            (node.size().height, chip.bounds(), position)
        };
        let clean = bar(None);
        let alone = headless::lay_out(
            &renderer,
            views::position::<Message>(Some(0), 12),
            Size::new(900.0, 600.0),
        );
        assert_eq!(clean.2.width, alone.size().width + 2.0 * spacing::XS);
        for lost in [Lost::NoFace, Lost::NotFound, Lost::DetectionFailed] {
            let noted = bar(Some(lost));
            assert_eq!((noted.0, noted.1), (clean.0, clean.1), "{lost:?}");
            assert!(noted.2.width > clean.2.width, "{lost:?} shows");
            assert!(noted.2.x + noted.2.width < noted.1.x, "{lost:?} fits");
        }
    }
}
