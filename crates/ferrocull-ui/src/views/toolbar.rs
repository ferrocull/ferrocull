//! The toolbar over the grid: what shows, how it is arranged, and the way to the
//! two side panels.
//!
//! It is always one line. Where the window leaves too little room, the filters
//! move into a popover, the widest first, and the popover's button says how many
//! are on.

use std::collections::BTreeSet;

use ferrocull_core::{
    ColorLabel, ViewPrefs,
    media::{FilterMode, SortOrder},
};
use iced::{
    Center, Element, Fill,
    widget::{Space, column, container, opaque, responsive, row, text, tooltip},
};

use crate::{
    icons, kit,
    messages::{Message, Panel, Popover, filters, settings},
    theme::{Surface, height, spacing, tokens},
    widgets::{self, glass::Pane},
};

/// Room between two groups of controls.
const GROUP_GAP: f32 = 12.0;
/// The narrowest toolbar that shows every filter in the line.
const ALL_FILTERS: f32 = 990.0;
/// The narrowest toolbar that shows the choice of file types in the line.
const FILE_TYPES: f32 = 630.0;

/// What the toolbar shows and answers to.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Toolbar<'a> {
    pub(crate) view: &'a ViewPrefs,
    pub(crate) ratings: &'a BTreeSet<i8>,
    pub(crate) labels: &'a BTreeSet<Option<ColorLabel>>,
    /// Without photographs there is nothing to filter or arrange.
    pub(crate) has_photographs: bool,
    pub(crate) sources_shown: bool,
    pub(crate) ingest_shown: bool,
    pub(crate) tagged: usize,
    pub(crate) popover: Option<Popover>,
    /// How far the open popover has faded in.
    pub(crate) shown: f32,
}

/// Which filters a toolbar has room for, the others being in the popover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    /// Every filter.
    All,
    /// The file types.
    Types,
    /// None.
    Nothing,
}

impl Fit {
    fn of(width: f32) -> Self {
        if width >= ALL_FILTERS {
            Self::All
        } else if width >= FILE_TYPES {
            Self::Types
        } else {
            Self::Nothing
        }
    }
}

impl<'a> Toolbar<'a> {
    /// The toolbar as wide as it is given room, on glass.
    pub(crate) fn element(self) -> Element<'a, Message> {
        let line = responsive(move |size| self.line(Fit::of(size.width)));
        let glass = kit::glass(
            Pane::Toolbar,
            container(line)
                .padding([0.0, spacing::SM])
                .width(Fill)
                .height(height::BAR),
        );
        opaque(glass)
    }

    fn line(self, fit: Fit) -> Element<'a, Message> {
        let mut line = row![self.sources_button()]
            .spacing(GROUP_GAP)
            .align_y(Center)
            .height(Fill);
        if self.has_photographs {
            if fit != Fit::Nothing {
                line = line.push(file_types(self.view.filter_mode).map(Message::Filters));
            }
            if fit == Fit::All {
                line = line
                    .push(rating_filter(self.ratings).map(Message::Filters))
                    .push(label_filter(self.labels).map(Message::Filters))
                    .push(new_only(self.view.new_only).map(Message::Filters));
            } else {
                line = line.push(self.filter_menu(fit));
            }
        }
        line = line.push(Space::new().width(Fill));
        if self.has_photographs {
            line = line.push(self.view_menu());
        }
        line.push(self.trailing()).into()
    }

    fn sources_button(self) -> Element<'a, Message> {
        let label = if self.sources_shown {
            "Hide sources"
        } else {
            "Show sources"
        };
        let button = kit::icon(icons::sources_panel(), self.sources_shown)
            .on_press(Message::TogglePanel(Panel::Left));
        kit::tip(button, label, tooltip::Position::Bottom).into()
    }

    /// The settings, and the way to the ingest panel. That button is the amber
    /// one until the panel is open, where the amber moves on to the button that
    /// starts the ingest.
    fn trailing(self) -> Element<'a, Message> {
        let settings = kit::tip(
            kit::icon(icons::settings(), false)
                .on_press(Message::Settings(settings::Message::Open)),
            "Settings",
            tooltip::Position::Bottom,
        );
        let toggle = Message::TogglePanel(Panel::Right);
        let ingest: Element<'a, Message> = if self.ingest_shown {
            let button = kit::icon(icons::ingest_panel(), true).on_press(toggle);
            kit::tip(button, "Hide ingest", tooltip::Position::Bottom).into()
        } else if self.tagged > 0 {
            kit::primary(format!("Ingest {}\u{2026}", self.tagged))
                .on_press(toggle)
                .into()
        } else {
            kit::button("Ingest\u{2026}", Surface::Card)
                .on_press(toggle)
                .into()
        };
        row![settings, ingest]
            .spacing(spacing::SM)
            .align_y(Center)
            .into()
    }

    fn menu(
        self,
        which: Popover,
        button: iced::widget::Button<'a, Message>,
        content: impl FnOnce() -> Element<'a, Message>,
    ) -> Element<'a, Message> {
        let surface = (self.popover == Some(which)).then(|| {
            let content =
                container(kit::scroll(container(content()).padding(spacing::MD))).width(MENU_WIDTH);
            kit::glass(Pane::Popover, content).shown(self.shown).into()
        });
        widgets::Popover::new(
            button.on_press(Message::PopoverToggled(which)),
            surface,
            Message::PopoverDismissed,
        )
        .into()
    }

    /// The filters the line has no room for.
    fn filter_menu(self, fit: Fit) -> Element<'a, Message> {
        let hidden_type =
            usize::from(fit == Fit::Nothing && self.view.filter_mode != FilterMode::All);
        let active =
            hidden_type + usize::from(self.view.new_only) + self.ratings.len() + self.labels.len();
        let label = if active == 0 {
            String::from("Filter")
        } else {
            format!("Filter ({active})")
        };
        let button = kit::menu_button(label, active > 0 || self.popover == Some(Popover::Filter));
        self.menu(Popover::Filter, button, || {
            let types = (fit == Fit::Nothing).then(|| file_types(self.view.filter_mode));
            let clear = (active > 0).then(|| {
                kit::button("Clear Filters", Surface::Card).on_press(filters::Message::ClearAll)
            });
            let content = column![
                types,
                kit::heading("Rating"),
                rating_filter(self.ratings),
                kit::heading("Color Label"),
                label_filter(self.labels),
                kit::flush(new_only(self.view.new_only)),
                clear,
            ]
            .spacing(spacing::SM);
            Element::from(content).map(Message::Filters)
        })
    }

    /// How the photographs are arranged.
    fn view_menu(self) -> Element<'a, Message> {
        let button = kit::menu_button("View", self.popover == Some(Popover::View));
        self.menu(Popover::View, button, || {
            let ViewPrefs {
                sort_order,
                ascending,
                group_bursts,
                expand_bursts,
                group_raw_jpeg,
                hide_rejected,
                ..
            } = *self.view;
            let content = column![
                kit::heading("Sort By"),
                sort_orders(sort_order),
                directions(ascending),
                Space::new().height(spacing::XS),
                kit::heading("Show"),
                kit::flush(toggle(
                    "Group bursts",
                    group_bursts,
                    Some(filters::Message::GroupBurstsToggled),
                )),
                // Says how bursts are shown, so it means nothing without them.
                kit::flush(toggle(
                    "Expand bursts",
                    expand_bursts,
                    group_bursts.then_some(filters::Message::ExpandBurstsToggled),
                )),
                kit::flush(toggle(
                    "Combine RAW and JPEG",
                    group_raw_jpeg,
                    Some(filters::Message::GroupRawJpegToggled),
                )),
                kit::flush(toggle(
                    "Hide rejected",
                    hide_rejected,
                    Some(filters::Message::HideRejectedToggled),
                )),
            ]
            .spacing(spacing::XS);
            Element::from(content).map(Message::Filters)
        })
    }
}

/// Width of a popover: what its widest control, the rating filter, asks for.
const MENU_WIDTH: f32 = 264.0;

fn sort_orders(order: SortOrder) -> Element<'static, filters::Message> {
    kit::choices(SortOrder::ALL.map(|o| {
        kit::choice(text(o.to_string()).size(kit::TEXT), o == order)
            .on_press(filters::Message::SortChanged(o))
            .into()
    }))
}

fn directions(ascending: bool) -> Element<'static, filters::Message> {
    let choice = |glyph: iced::widget::Text<'static>, label, value| {
        let content = row![glyph.size(kit::SMALL), text(label).size(kit::TEXT)]
            .spacing(spacing::XS)
            .align_y(Center);
        kit::choice(content, value == ascending)
            .on_press(filters::Message::DirectionChanged { ascending: value })
            .into()
    };
    kit::choices([
        choice(icons::sort_ascending(), "Ascending", true),
        choice(icons::sort_descending(), "Descending", false),
    ])
}

fn file_types(mode: FilterMode) -> Element<'static, filters::Message> {
    kit::choices(FilterMode::ALL.map(|m| {
        kit::choice(text(m.to_string()).size(kit::TEXT), m == mode)
            .on_press(filters::Message::FilterChanged(m))
            .into()
    }))
}

fn toggle(
    label: &'static str,
    is_on: bool,
    on_toggle: Option<filters::Message>,
) -> Element<'static, filters::Message> {
    kit::on_off(text(label).size(kit::TEXT), is_on, on_toggle).into()
}

/// Composes with the file type rather than replacing it, so photos or RAW files
/// can also be the new ones alone.
fn new_only(is_on: bool) -> Element<'static, filters::Message> {
    toggle("New only", is_on, Some(filters::Message::NewOnlyToggled))
}

fn rating_filter(selected: &BTreeSet<i8>) -> Element<'static, filters::Message> {
    let choices = kit::choices((0..=5i8).map(|rating| {
        let label: Element<'static, filters::Message> = if rating == 0 {
            icons::unrated().size(11).into()
        } else {
            text(rating.to_string()).size(kit::TEXT).into()
        };
        kit::choice(label, selected.contains(&rating))
            .on_press(filters::Message::RatingFilterToggled(rating))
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

fn label_filter(selected: &BTreeSet<Option<ColorLabel>>) -> Element<'static, filters::Message> {
    let labels = std::iter::once(None).chain(ColorLabel::ALL.map(Some));
    row(labels.map(|label| {
        kit::swatch(label, selected.contains(&label))
            .on_press(filters::Message::ColorLabelFilterToggled(label))
            .into()
    }))
    .into()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ferrocull_core::{ColorLabel, ViewPrefs, media::FilterMode};
    use iced::{Element, Size, advanced::layout::Node};

    use super::{ALL_FILTERS, FILE_TYPES, Fit, Toolbar};
    use crate::{
        headless::{lay_out, press, renderer},
        messages::{Message, Popover, filters},
        theme::{height, spacing},
    };

    struct Session {
        view: ViewPrefs,
        ratings: BTreeSet<i8>,
        labels: BTreeSet<Option<ColorLabel>>,
    }

    /// Every filter on, which gives each button its longest label.
    fn session() -> Session {
        Session {
            view: ViewPrefs {
                new_only: true,
                filter_mode: FilterMode::RawOnly,
                ..ViewPrefs::default()
            },
            ratings: (0..=5).collect(),
            labels: std::iter::once(None)
                .chain(ColorLabel::ALL.map(Some))
                .collect(),
        }
    }

    fn toolbar(session: &Session) -> Toolbar<'_> {
        Toolbar {
            view: &session.view,
            ratings: &session.ratings,
            labels: &session.labels,
            has_photographs: true,
            sources_shown: true,
            ingest_shown: false,
            tagged: 12_345,
            popover: None,
            shown: 1.0,
        }
    }

    /// The narrowest toolbar here is the one the smallest window leaves with
    /// both panels open.
    #[test]
    fn no_control_is_cut_off_at_any_width() {
        let renderer = renderer();
        let session = session();
        let line = |fit, width| {
            let node: Node = lay_out(
                &renderer,
                toolbar(&session).line(fit),
                Size::new(width, height::BAR),
            );
            node.children().iter().map(Node::bounds).collect::<Vec<_>>()
        };
        for width in 394..=1400_u16 {
            let width = f32::from(width);
            let fit = Fit::of(width + 2.0 * spacing::SM);
            let natural = line(fit, 4000.0);
            let placed = line(fit, width);
            // The space that pushes the trailing controls to the right is the
            // one part that gives way.
            for (i, (at, whole)) in placed.iter().zip(&natural).enumerate() {
                if whole.width > 2000.0 {
                    continue;
                }
                assert_eq!(at.width, whole.width, "control {i} is squeezed at {width}");
                assert!(
                    at.x + at.width <= width + 0.01,
                    "control {i} ends past {width}"
                );
            }
        }
    }

    #[test]
    fn a_narrow_toolbar_counts_the_filters_it_hides() {
        let session = session();
        let menu = |fit| {
            let renderer = renderer();
            let button: Element<'_, Message> = toolbar(&session).filter_menu(fit);
            lay_out(&renderer, button, Size::new(400.0, 28.0))
                .size()
                .width
        };
        // The file type counts once it is hidden too: "(15)" to "(16)".
        assert!(menu(Fit::Nothing) >= menu(Fit::Types));
        assert_eq!(Fit::of(ALL_FILTERS), Fit::All);
        assert_eq!(Fit::of(FILE_TYPES), Fit::Types);
        assert_eq!(Fit::of(FILE_TYPES - 1.0), Fit::Nothing);
    }

    #[test]
    fn expand_answers_only_while_bursts_are_grouped() {
        let renderer = renderer();
        for group_bursts in [false, true] {
            let toggle = super::toggle(
                "Expand bursts",
                false,
                group_bursts.then_some(filters::Message::ExpandBurstsToggled),
            );
            let size = Size::new(200.0, height::CONTROL);
            let sent = press(&renderer, toggle, size, iced::Point::new(20.0, 14.0));
            assert_eq!(!sent.is_empty(), group_bursts);
        }
    }

    #[test]
    fn the_view_button_opens_its_popover() {
        let renderer = renderer();
        let session = session();
        let sent = press(
            &renderer,
            toolbar(&session).view_menu(),
            Size::new(100.0, height::CONTROL),
            iced::Point::new(20.0, 14.0),
        );
        assert!(matches!(sent[..], [Message::PopoverToggled(Popover::View)]));
    }
}
