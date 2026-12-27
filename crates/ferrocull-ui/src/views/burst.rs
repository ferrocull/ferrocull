//! What marks a frame as one of a run: the same glyph everywhere, worded for the
//! view that shows it.

use iced::Element;

use crate::{icons, kit, media_view::BurstStatus, theme::Surface};

/// What a caption says beside the burst glyph: the total when folded, position over
/// total when open.
///
/// The grid spells a position `2/5` where the info strip spells it `2 of 5`.
/// The strip renders capture settings in photographic notation and the control
/// sits immediately left of a shutter speed, so `2/5   1/250` would put two
/// unrelated fractions one gap apart; a caption has no such neighbour and little
/// room.
pub(crate) fn cell_label(status: BurstStatus) -> String {
    match status {
        BurstStatus::Collapsed { count, .. } => count.to_string(),
        BurstStatus::Expanded {
            position, count, ..
        } => format!("{position}/{count}"),
    }
}

/// What the control says in a single-frame view, which shows one member at a
/// time: how many frames a folded burst holds, or which of them is on screen.
fn strip_label(status: BurstStatus) -> String {
    match status {
        BurstStatus::Collapsed { count, .. } => count.to_string(),
        BurstStatus::Expanded {
            position, count, ..
        } => format!("{position} of {count}"),
    }
}

/// The control in the info strip that folds and unfolds the burst.
pub(crate) fn strip_control<Message: Clone + 'static>(
    status: BurstStatus,
    on_press: Message,
) -> Element<'static, Message> {
    kit::button_with_glyph(icons::burst(), strip_label(status), Surface::Sheet)
        .on_press(on_press)
        .into()
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;

    use super::{BurstStatus, cell_label, strip_label};

    fn key() -> Timestamp {
        "2024-05-01T10:14:22Z"
            .parse::<Timestamp>()
            .expect("valid test timestamp")
    }

    fn collapsed() -> BurstStatus {
        BurstStatus::Collapsed {
            key: key(),
            count: 5,
        }
    }

    fn expanded() -> BurstStatus {
        BurstStatus::Expanded {
            key: key(),
            position: 2,
            count: 5,
        }
    }

    #[test]
    fn a_folded_burst_badge_counts_the_frames_behind_it() {
        assert_eq!(
            strip_label(collapsed()),
            cell_label(collapsed()),
            "a folded burst reads the same in either view"
        );
        assert_eq!(cell_label(collapsed()), "5");
    }

    #[test]
    fn an_open_burst_badge_says_which_frame_is_on_screen() {
        assert_eq!(strip_label(expanded()), "2 of 5");
    }

    #[test]
    fn a_grid_cell_spells_the_position_as_a_fraction() {
        assert_eq!(cell_label(expanded()), "2/5");
    }
}
