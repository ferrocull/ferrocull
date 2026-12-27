//! Compare mode view: side-by-side or stacked image comparison.
//!
//! Photo Mechanic-style compare functionality with synchronized zoom/pan.

use ferrocull_core::media::Item;
use iced::{
    Alignment, Element, Fill, Padding,
    widget::{column, container, row, text, tooltip},
};

use crate::{
    icons, kit,
    messages::{
        Message,
        compare::{self, Layout, Pane},
    },
    styles,
    theme::{Surface, spacing, tokens},
    views::{self, status},
    widgets::{self, ViewState},
};

/// What happened in an image pane (no pane identity: the parent knows which pane).
#[derive(Clone)]
pub(crate) enum PaneEvent {
    Clicked,
    ViewStateChanged(widgets::Event),
}

/// Renders the top bar with position, scroll lock and close button.
pub(crate) fn top_bar(
    select_position: Option<usize>,
    total: usize,
    lock_scroll: bool,
) -> Element<'static, Message> {
    let lock = kit::on_off(
        text("Sync zoom").size(kit::TEXT),
        lock_scroll,
        Some(Message::Compare(compare::Message::ToggleLockScroll)),
    );
    let close = kit::icon(icons::close(), false).on_press(Message::Compare(compare::Message::Exit));
    kit::bar(
        views::position(select_position, total),
        kit::tip(
            lock,
            "Zoom and pan both frames together (L)",
            tooltip::Position::Bottom,
        ),
        close,
    )
}

/// Renders a single image pane, outlined when it is the active one.
/// Doesn't know its pane identity for event routing: the parent maps `PaneEvent`.
/// `label` is display text ("Select" or "Candidate").
///
/// Each pane carries its own file name and marks, so both panes answer "which of
/// these two is already in my selection?" regardless of which is active.
///
/// `info` is the pane's info-strip readout when the strip is open. It sits
/// beneath the photo, inside the pane, so the mapping from value to frame holds
/// in either layout and no chrome ever covers image pixels.
pub(crate) fn image_pane(
    preview: Option<&iced::widget::image::Handle>,
    is_active: bool,
    view_state: ViewState,
    label: &'static str,
    item: &Item,
    is_tagged: bool,
    info: Option<Element<'static, PaneEvent>>,
) -> Element<'static, PaneEvent> {
    let photograph = views::photograph(
        preview,
        view_state,
        Padding::ZERO,
        PaneEvent::ViewStateChanged,
    );

    let label_ink = if is_active {
        tokens().ink_on_table
    } else {
        tokens().ink_secondary_on_table
    };
    let heading = row![
        kit::quiet_in(text(label).size(kit::TEXT), label_ink).on_press(PaneEvent::Clicked),
        status::chip(item, is_tagged, tokens().ink_on_table),
    ]
    .spacing(spacing::XS)
    .align_y(Alignment::Center);

    container(column![heading, photograph, info].spacing(spacing::XS))
        .width(Fill)
        .height(Fill)
        .padding(spacing::SM)
        .style(move |_| styles::pane(tokens(), is_active))
        .into()
}

/// Renders the bottom bar with navigation, promote, layout controls, and pre-mapped item controls.
pub(crate) fn bottom_bar(
    layout: Layout,
    item_controls: Element<'static, Message>,
) -> Element<'static, Message> {
    let promote = kit::button("Promote", Surface::Sheet)
        .on_press(Message::Compare(compare::Message::Promote));
    let promote = kit::tip(
        promote,
        "Keep the candidate as the select (G)",
        tooltip::Position::Top,
    );
    let choice = |glyph: iced::widget::Text<'static>, tip, is_active, message| {
        let choice =
            kit::choice(glyph.size(kit::TEXT), is_active).on_press(Message::Compare(message));
        kit::tip(choice, tip, tooltip::Position::Top).into()
    };
    let layouts = kit::choices([
        choice(
            icons::side_by_side(),
            "Side by side (H)",
            layout == Layout::Horizontal,
            compare::Message::EnterHorizontal,
        ),
        choice(
            icons::stacked(),
            "Stacked (V)",
            layout == Layout::Vertical,
            compare::Message::EnterVertical,
        ),
    ]);

    kit::bar(
        views::previous(Message::Compare(compare::Message::CandidatePrev)),
        item_controls,
        row![
            promote,
            layouts,
            views::next(Message::Compare(compare::Message::CandidateNext)),
        ]
        .spacing(spacing::SM)
        .align_y(Alignment::Center),
    )
}

/// Assembles the full compare overlay from pre-built sub-elements.
/// Maps pane events to module events with pane identity.
pub(crate) fn compose(
    layout: Layout,
    top: Element<'static, Message>,
    select_pane: Element<'static, PaneEvent>,
    candidate_pane: Element<'static, PaneEvent>,
    bottom: Element<'static, Message>,
) -> Element<'static, Message> {
    let select = select_pane.map(|e| match e {
        PaneEvent::Clicked => Message::Compare(compare::Message::ActivePaneChanged(Pane::Select)),
        PaneEvent::ViewStateChanged(e) => {
            Message::Compare(compare::Message::ViewStateChanged(Pane::Select, e))
        }
    });
    let candidate = candidate_pane.map(|e| match e {
        PaneEvent::Clicked => {
            Message::Compare(compare::Message::ActivePaneChanged(Pane::Candidate))
        }
        PaneEvent::ViewStateChanged(e) => {
            Message::Compare(compare::Message::ViewStateChanged(Pane::Candidate, e))
        }
    });

    let image_area: Element<'static, Message> = match layout {
        Layout::Horizontal => row![select, candidate]
            .spacing(spacing::SM)
            .width(Fill)
            .height(Fill)
            .into(),
        Layout::Vertical => column![select, candidate]
            .spacing(spacing::SM)
            .width(Fill)
            .height(Fill)
            .into(),
    };

    kit::table(column![top, image_area, bottom]).into()
}

#[cfg(test)]
mod tests {
    use iced::{Color, Point, Size};

    use super::{PaneEvent, ViewState, image_pane};
    use crate::{headless, styles, theme::themes, views::status::tests::item};

    /// The outline marks the active pane by colour alone.
    #[test]
    fn only_the_colour_of_the_outline_says_which_pane_is_active() {
        for (theme, t) in themes() {
            let (active, inactive) = (styles::pane(t, true).border, styles::pane(t, false).border);
            assert_eq!(active.width, inactive.width, "{theme}");
            assert_eq!(inactive.color, Color::TRANSPARENT, "{theme}");
            assert_ne!(active.color, inactive.color, "{theme}");
        }
    }

    #[test]
    fn pressing_a_pane_label_picks_the_pane() {
        let pane = image_pane(
            None,
            false,
            ViewState::default(),
            "Select",
            &item(0, false),
            false,
            None,
        );
        let events = headless::press(
            &headless::renderer(),
            pane,
            Size::new(600.0, 400.0),
            Point::new(20.0, 20.0),
        );
        assert!(matches!(events[..], [PaneEvent::Clicked]));
    }
}
