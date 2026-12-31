//! Compare mode view: side-by-side or stacked image comparison.
//!
//! Photo Mechanic-style compare functionality with synchronized zoom/pan.

use ferrocull_core::media::Item;
use iced::{
    Alignment, Element, Fill, Padding,
    widget::{column, container, responsive, row, text, tooltip},
};

use crate::{
    icons, kit,
    messages::{
        Message,
        compare::{self, Layout, Pane},
    },
    styles,
    theme::{Surface, height, spacing, tokens},
    views::{self, Remark, status},
    widgets::{self, ViewState},
    zoom::Lost,
};

/// What happened in an image pane (no pane identity: the parent knows which pane).
#[derive(Clone)]
pub(crate) enum PaneEvent {
    Clicked,
    ViewStateChanged(widgets::Event),
}

pub(crate) fn top_bar(
    select_position: Option<usize>,
    total: usize,
    is_locked: bool,
) -> Element<'static, Message> {
    let sync = kit::on_off(
        text("Lock scrolling").size(kit::TEXT),
        is_locked,
        Some(Message::Compare(compare::Message::ToggleLock)),
    );
    let close = kit::icon(icons::close(), false).on_press(Message::Compare(compare::Message::Exit));
    kit::bar(
        views::position(select_position, total),
        kit::tip(
            sync,
            "Zoom and pan both frames together (L)",
            tooltip::Position::Bottom,
        ),
        close,
    )
}

/// Room for the longer label of a pane, "Candidate".
const LABEL_WIDTH: f32 = 76.0;

/// Room for the note of a pane, in its longer wording.
const fn note_width(remark: Option<Remark>) -> f32 {
    match remark {
        None => 0.0,
        Some(Remark::Lost(Lost::NoFace)) => 86.0,
        Some(Remark::Lost(Lost::DetectionFailed)) => 127.0,
        Some(Remark::Lost(Lost::NotFound)) => 191.0,
        Some(Remark::Sharpness(_)) => 106.0,
        Some(Remark::Blurred) => 54.0,
        Some(Remark::BlurredSharpness(_)) => 156.0,
    }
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
    preview: Option<(&iced::widget::image::Handle, ViewState)>,
    is_active: bool,
    label: &'static str,
    item: &Item,
    is_tagged: bool,
    remark: Option<Remark>,
    info: Option<Element<'static, PaneEvent>>,
) -> Element<'static, PaneEvent> {
    let photograph = views::photograph(preview, Padding::ZERO, PaneEvent::ViewStateChanged);

    let label_ink = if is_active {
        tokens().ink_on_table
    } else {
        tokens().ink_secondary_on_table
    };
    let chip = status::Chip::new(item, is_tagged, tokens().ink_on_table);
    let heading = responsive(move |size| {
        row![
            kit::quiet_in(text(label).size(kit::TEXT), label_ink).on_press(PaneEvent::Clicked),
            chip.within(size.width - LABEL_WIDTH - note_width(remark) - 2.0 * spacing::XS),
            views::note(remark, is_active, tokens().ink_secondary_on_table),
        ]
        .spacing(spacing::XS)
        .align_y(Alignment::Center)
        .into()
    });
    let heading = container(heading).height(height::CONTROL);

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
    use ferrocull_core::media::Item;
    use iced::{Color, Point, Rectangle, Size};

    use super::{LABEL_WIDTH, Lost, PaneEvent, Remark, image_pane, note_width};
    use crate::{
        headless, styles,
        theme::themes,
        views::{status::tests::item, tests::remarks},
    };

    #[test]
    fn only_the_active_pane_shows_an_outline() {
        for (theme, t) in themes() {
            let (active, inactive) = (styles::pane(t, true).border, styles::pane(t, false).border);
            assert!(active.width > 0.0, "{theme}");
            assert_eq!(active.color, t.focus, "{theme}");
            assert_eq!(inactive.color, Color::TRANSPARENT, "{theme}");
        }
    }

    #[test]
    fn pressing_a_pane_label_picks_the_pane() {
        let pane = image_pane(
            None,
            false,
            "Select",
            &item(0, false),
            false,
            Some(Remark::Lost(Lost::NotFound)),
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

    /// The heading of the active candidate `width` wide: its height, the place of
    /// the photograph beneath, and the widths of the label, the chip and the note.
    fn heading(item: &Item, remark: Option<Remark>, width: f32) -> (f32, Rectangle, [f32; 3]) {
        let pane = image_pane(None, true, "Candidate", item, true, remark, None);
        let laid_out = headless::lay_out(&headless::renderer(), pane, Size::new(width, 400.0));
        let [heading, photograph, ..] = laid_out.children()[0].children() else {
            panic!("a heading and a photograph");
        };
        let mut line = heading;
        while let [only] = line.children() {
            line = only;
        }
        let [label, chip, note] = line.children() else {
            panic!("a label, a chip and a note");
        };
        let widths = [label, chip, note].map(|part| part.size().width);
        (heading.size().height, photograph.bounds(), widths)
    }

    /// Side by side in the smallest window, each pane is 438 wide.
    #[test]
    fn a_note_shows_whole_in_a_narrow_pane_beside_any_name() {
        let mut long = item(-1, true);
        long.path
            .set_file_name("20260704_wedding_second-shooter_DSC_0001.NEF");
        for item in [item(0, false), long] {
            for remark in remarks() {
                let clean = heading(&item, None, 438.0);
                let noted = heading(&item, Some(remark), 438.0);
                assert_eq!((noted.0, noted.1), (clean.0, clean.1));
                assert_eq!(clean.2[2], 0.0);
                let [.., whole] = heading(&item, Some(remark), 1600.0).2;
                let [label, chip, note] = noted.2;
                assert_eq!(note, whole, "{remark:?} is cut off");
                assert!(
                    label <= LABEL_WIDTH && note <= note_width(Some(remark)),
                    "{remark:?}"
                );
                assert!(chip > 100.0, "a name of {chip}");
            }
        }
    }
}
