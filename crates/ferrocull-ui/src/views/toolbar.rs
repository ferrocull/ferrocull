//! Filter bar with sort, type, grouping, rating, and color label controls.

use std::collections::BTreeSet;

use ferrocull_core::{
    ColorLabel,
    media::{FilterMode, SortOrder},
};
use iced::{
    Center, Element,
    widget::{row, text, tooltip},
};

use crate::{
    icons, kit,
    messages::filters::Message,
    theme::{spacing, tokens},
};

/// Room between two groups, and between two lines of groups.
const GROUP_GAP: f32 = 10.0;
const LINE_GAP: f32 = 6.0;

pub(crate) fn sort_controls(order: SortOrder, ascending: bool) -> Element<'static, Message> {
    let (arrow, label) = if ascending {
        (icons::sort_ascending(), "Ascending")
    } else {
        (icons::sort_descending(), "Descending")
    };
    let direction = kit::icon(arrow, false).on_press(Message::AscendingToggled);

    row![
        kit::drop_down(SortOrder::ALL, order, Message::SortChanged),
        kit::tip(direction, label, tooltip::Position::Bottom),
    ]
    .spacing(2)
    .into()
}

pub(crate) fn filter_mode_controls(mode: FilterMode) -> Element<'static, Message> {
    kit::choices(FilterMode::ALL.map(|m| {
        kit::choice(text(m.to_string()).size(kit::TEXT), m == mode)
            .on_press(Message::FilterChanged(m))
            .into()
    }))
}

fn toggle(
    label: &'static str,
    is_on: bool,
    on_toggle: Option<Message>,
) -> Element<'static, Message> {
    kit::on_off(text(label).size(kit::TEXT), is_on, on_toggle).into()
}

#[expect(
    clippy::fn_params_excessive_bools,
    reason = "one flag per toggle in the row, each an independent view axis"
)]
pub(crate) fn toggles(
    new_only: bool,
    group_raw_jpeg: bool,
    group_bursts: bool,
    expand_bursts: bool,
    hide_rejected: bool,
) -> Element<'static, Message> {
    let hide_label = row![
        text("Hide").size(kit::TEXT),
        icons::reject().size(10).color(tokens().error),
    ]
    .spacing(4)
    .align_y(Center);

    row![
        // Composes with the type choice rather than replacing it, so a photo
        // or RAW filter can also be "new only".
        toggle("New", new_only, Some(Message::NewOnlyToggled)),
        toggle("R+J", group_raw_jpeg, Some(Message::GroupRawJpegToggled)),
        toggle("Bursts", group_bursts, Some(Message::GroupBurstsToggled)),
        // Says how bursts are shown, so it means nothing without them.
        toggle(
            "Expand",
            expand_bursts,
            group_bursts.then_some(Message::ExpandBurstsToggled)
        ),
        kit::on_off(
            hide_label,
            hide_rejected,
            Some(Message::HideRejectedToggled)
        ),
    ]
    .into()
}

pub(crate) fn rating_filter(selected: &BTreeSet<i8>) -> Element<'static, Message> {
    let choices = kit::choices((0..=5i8).map(|rating| {
        let label: Element<'static, Message> = if rating == 0 {
            icons::unrated().size(11).into()
        } else {
            text(rating.to_string()).size(kit::TEXT).into()
        };
        kit::choice(label, selected.contains(&rating))
            .on_press(Message::RatingFilterToggled(rating))
            .into()
    }));

    row![
        icons::star_filled()
            .size(kit::TEXT)
            .color(tokens().ink_secondary),
        choices,
    ]
    .spacing(spacing::XS)
    .align_y(Center)
    .into()
}

pub(crate) fn color_label_filter(
    selected: &BTreeSet<Option<ColorLabel>>,
) -> Element<'static, Message> {
    let labels = std::iter::once(None).chain(ColorLabel::ALL.map(Some));
    row(labels.map(|label| {
        kit::swatch(label, selected.contains(&label))
            .on_press(Message::ColorLabelFilterToggled(label))
            .into()
    }))
    .into()
}

/// The groups in a row that wraps whole groups onto further lines, so a narrow
/// window cuts none of them off.
pub(crate) fn filter_bar(groups: [Element<'static, Message>; 5]) -> Element<'static, Message> {
    iced::widget::Row::from_iter(groups)
        .spacing(GROUP_GAP)
        .align_y(Center)
        .wrap()
        .vertical_spacing(LINE_GAP)
        .into()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ferrocull_core::{
        ColorLabel,
        media::{FilterMode, SortOrder},
    };
    use iced::{Element, Rectangle, Size};

    use super::{
        LINE_GAP, color_label_filter, filter_bar, filter_mode_controls, rating_filter,
        sort_controls, toggles,
    };
    use crate::{
        headless::{lay_out, press, renderer},
        messages::filters::Message,
        theme::height,
    };

    fn groups() -> [Element<'static, Message>; 5] {
        [
            sort_controls(SortOrder::Time, true),
            filter_mode_controls(FilterMode::All),
            toggles(true, true, true, true, true),
            rating_filter(&BTreeSet::from([0, 5])),
            color_label_filter(&BTreeSet::from([None, Some(ColorLabel::Red)])),
        ]
    }

    /// Where the bar puts each group when it is `width` wide.
    fn placed(width: f32) -> Vec<Rectangle> {
        lay_out(&renderer(), filter_bar(groups()), Size::new(width, 1000.0))
            .children()
            .iter()
            .map(iced::advanced::layout::Node::bounds)
            .collect()
    }

    /// The narrowest bar here is the one the default window leaves with both
    /// panels open. This covers the bar's layout, not the status bar and not
    /// what is painted.
    #[test]
    #[expect(
        clippy::cast_precision_loss,
        reason = "sweep bounds are far below f32's exact-integer range"
    )]
    fn no_control_is_cut_off_at_any_width() {
        let natural: Vec<Size> = groups()
            .into_iter()
            .map(|group| lay_out(&renderer(), group, Size::new(2000.0, 1000.0)).size())
            .collect();

        for width in (334..=1400).step_by(13) {
            let width = width as f32;
            for (i, (group, whole)) in placed(width).into_iter().zip(&natural).enumerate() {
                assert_eq!(group.size(), *whole, "group {i} is squeezed at {width}");
                assert!(
                    group.x + group.width <= width,
                    "group {i} ends at {} in a bar {width} wide",
                    group.x + group.width
                );
            }
        }
    }

    #[test]
    fn expand_answers_only_while_bursts_are_grouped() {
        let renderer = renderer();
        let size = Size::new(1000.0, 26.0);
        for group_bursts in [false, true] {
            let row = || toggles(false, false, group_bursts, false, false);
            let expand = lay_out(&renderer, row(), size).children()[3].bounds();
            let sent = press(&renderer, row(), size, expand.center());
            assert_eq!(
                matches!(sent[..], [Message::ExpandBurstsToggled]),
                group_bursts,
                "{sent:?}"
            );
        }
    }

    #[test]
    fn a_narrow_bar_takes_more_lines() {
        let lines = |width| {
            let mut tops: Vec<f32> = placed(width).iter().map(|b| b.y + b.height / 2.0).collect();
            tops.dedup();
            tops
        };
        assert_eq!(lines(1400.0).len(), 1);
        // What the default window leaves with both panels open.
        let narrow = lines(334.0);
        assert!(narrow.len() > 1);
        for pair in narrow.windows(2) {
            assert_eq!(pair[1] - pair[0], height::CONTROL + LINE_GAP);
        }
    }
}
