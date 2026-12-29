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
    widgets::{self, Place, TabStop, glass::Pane},
};

/// Room between two groups of controls.
const GROUP_GAP: f32 = 12.0;
/// The narrowest toolbar that shows every filter in the line.
const ALL_FILTERS: f32 = 990.0;
/// The narrowest toolbar that shows the choice of file types in the line.
const FILE_TYPES: f32 = 630.0;

/// The container of the open menu, whose controls the keyboard walks apart from
/// the toolbar's.
pub(crate) const MENU_ID: &str = "toolbar-menu";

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
    All,
    Types,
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

    /// The line has the same children whatever fits. iced finds the state of a
    /// widget by its position, and the button that opens a panel must keep the
    /// keys when the narrower toolbar has room for fewer filters.
    fn line(self, fit: Fit) -> Element<'a, Message> {
        let place = Place::Bar;
        // One child, so that the Filter button keeps its place when the file types
        // leave. An empty widget there would add a gap.
        let mut first = row![self.sources_button()]
            .spacing(GROUP_GAP)
            .align_y(Center);
        if self.has_photographs && fit != Fit::Nothing {
            first = first.push(file_types(self.view.filter_mode, place).map(Message::Filters));
        }
        let mut leading = row![first].spacing(GROUP_GAP).align_y(Center);
        if self.has_photographs {
            // The open Filter menu keeps its button.
            if fit == Fit::All && self.popover != Some(Popover::Filter) {
                leading = leading
                    .push(rating_filter(self.ratings, place).map(Message::Filters))
                    .push(label_filter(self.labels, place).map(Message::Filters))
                    .push(new_only(self.view.new_only, place).map(Message::Filters));
            } else {
                leading = leading.push(self.filter_menu(fit));
            }
        }
        let view_menu = if self.has_photographs {
            self.view_menu()
        } else {
            Space::new().into()
        };
        row![
            leading,
            Space::new().width(Fill),
            view_menu,
            self.trailing()
        ]
        .spacing(GROUP_GAP)
        .align_y(Center)
        .height(Fill)
        .into()
    }

    fn sources_button(self) -> Element<'a, Message> {
        let label = if self.sources_shown {
            "Hide sources"
        } else {
            "Show sources"
        };
        let button = kit::stop(
            kit::icon(icons::sources_panel(), self.sources_shown),
            Some(Message::TogglePanel(Panel::Left)),
            Place::Bar,
        );
        kit::tip(button, label, tooltip::Position::Bottom).into()
    }

    fn trailing(self) -> Element<'a, Message> {
        let settings = kit::tip(
            kit::stop(
                kit::icon(icons::settings(), false),
                Some(Message::Settings(settings::Message::Open)),
                Place::Bar,
            ),
            "Settings",
            tooltip::Position::Bottom,
        );
        let on_press = Some(Message::TogglePanel(Panel::Right));
        let (ingest, label): (TabStop<'a, Message>, _) = if self.ingest_shown {
            let button = kit::icon(icons::ingest_panel(), true);
            (kit::stop(button, on_press, Place::Bar), "Hide ingest")
        } else if self.tagged > 0 {
            let count = format!("Ingest {}\u{2026}", self.tagged);
            let button = kit::primary_stop(count, on_press, Place::Bar);
            (button, "Show ingest")
        } else {
            let button = kit::button("Ingest\u{2026}", Surface::Card);
            (kit::stop(button, on_press, Place::Bar), "Show ingest")
        };
        // Each form has the tooltip, so that the button keeps the keys from one
        // form to the next.
        let ingest = kit::tip(ingest, label, tooltip::Position::Bottom);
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
        let is_open = self.popover == Some(which);
        let surface = is_open.then(|| {
            let content = container(kit::scroll(container(content()).padding(spacing::MD)))
                .id(MENU_ID)
                .width(MENU_WIDTH);
            let glass = kit::glass(Pane::Popover, content).shown(self.shown);
            let glass = widgets::one_press(glass, true, false, |_, _, _| false);
            widgets::offer_keys(glass, true).into()
        });
        let place = if is_open { Place::OpenMenu } else { Place::Bar };
        let on_press = Message::PopoverShown((!is_open).then_some(which));
        widgets::Popover::new(
            kit::stop(button, Some(on_press), place),
            surface,
            Message::PopoverShown(None),
        )
        .into()
    }

    /// How many filters are in force that a line with this `fit` does not show.
    fn hidden_filters(self, fit: Fit) -> usize {
        let file_type =
            usize::from(fit == Fit::Nothing && self.view.filter_mode != FilterMode::All);
        file_type + usize::from(self.view.new_only) + self.ratings.len() + self.labels.len()
    }

    /// The filters the line has no room for.
    fn filter_menu(self, fit: Fit) -> Element<'a, Message> {
        let active = self.hidden_filters(fit);
        let label = if active == 0 {
            String::from("Filter")
        } else {
            format!("Filter ({active})")
        };
        let button = kit::menu_button(label, active > 0 || self.popover == Some(Popover::Filter));
        self.menu(Popover::Filter, button, || {
            let place = Place::Surface;
            let types = (fit == Fit::Nothing).then(|| file_types(self.view.filter_mode, place));
            let clear = (active > 0).then(|| {
                kit::stop(
                    kit::button("Clear Filters", Surface::Card),
                    Some(filters::Message::ClearAll),
                    place,
                )
            });
            let content = column![
                // One child, so that those below keep their places.
                column![types, kit::heading("Rating")].spacing(spacing::SM),
                rating_filter(self.ratings, place),
                kit::heading("Color Label"),
                label_filter(self.labels, place),
                kit::flush(new_only(self.view.new_only, place)),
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
                    Place::Surface,
                )),
                // Says how bursts are shown, so it means nothing without them.
                kit::flush(toggle(
                    "Expand bursts",
                    expand_bursts,
                    group_bursts.then_some(filters::Message::ExpandBurstsToggled),
                    Place::Surface,
                )),
                kit::flush(toggle(
                    "Combine RAW and JPEG",
                    group_raw_jpeg,
                    Some(filters::Message::GroupRawJpegToggled),
                    Place::Surface,
                )),
                kit::flush(toggle(
                    "Hide rejected",
                    hide_rejected,
                    Some(filters::Message::HideRejectedToggled),
                    Place::Surface,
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
        let label = text(o.to_string()).size(kit::TEXT);
        let on_press = filters::Message::SortChanged(o);
        kit::choice_stop(label, o == order, on_press, Place::Surface).into()
    }))
}

fn directions(ascending: bool) -> Element<'static, filters::Message> {
    let choice = |glyph: iced::widget::Text<'static>, label, value| {
        let content = row![glyph.size(kit::SMALL), text(label).size(kit::TEXT)]
            .spacing(spacing::XS)
            .align_y(Center);
        let on_press = filters::Message::DirectionChanged { ascending: value };
        kit::choice_stop(content, value == ascending, on_press, Place::Surface).into()
    };
    kit::choices([
        choice(icons::sort_ascending(), "Ascending", true),
        choice(icons::sort_descending(), "Descending", false),
    ])
}

fn file_types(mode: FilterMode, place: Place) -> Element<'static, filters::Message> {
    kit::choices(FilterMode::ALL.map(|m| {
        let label = text(m.to_string()).size(kit::TEXT);
        kit::choice_stop(label, m == mode, filters::Message::FilterChanged(m), place).into()
    }))
}

fn toggle(
    label: &'static str,
    is_on: bool,
    on_toggle: Option<filters::Message>,
    place: Place,
) -> Element<'static, filters::Message> {
    kit::on_off_stop(text(label).size(kit::TEXT), is_on, on_toggle, place).into()
}

/// Composes with the file type rather than replacing it, so photos or RAW files
/// can also be the new ones alone.
fn new_only(is_on: bool, place: Place) -> Element<'static, filters::Message> {
    let on_toggle = Some(filters::Message::NewOnlyToggled);
    toggle("New only", is_on, on_toggle, place)
}

fn rating_filter(selected: &BTreeSet<i8>, place: Place) -> Element<'static, filters::Message> {
    let choices = kit::choices((0..=5i8).map(|rating| {
        let label: Element<'static, filters::Message> = if rating == 0 {
            icons::unrated().size(11).into()
        } else {
            text(rating.to_string()).size(kit::TEXT).into()
        };
        let on_press = filters::Message::RatingFilterToggled(rating);
        kit::choice_stop(label, selected.contains(&rating), on_press, place).into()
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

fn label_filter(
    selected: &BTreeSet<Option<ColorLabel>>,
    place: Place,
) -> Element<'static, filters::Message> {
    let labels = std::iter::once(None).chain(ColorLabel::ALL.map(Some));
    row(labels.map(|label| {
        let on_press = filters::Message::ColorLabelFilterToggled(label);
        let swatch = kit::swatch(label, selected.contains(&label));
        kit::stop(swatch, Some(on_press), place).into()
    }))
    .into()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ferrocull_core::{ColorLabel, ViewPrefs, media::FilterMode};
    use iced::{Size, advanced::layout::Node, widget::container};

    use super::{ALL_FILTERS, FILE_TYPES, Fit, MENU_ID, Toolbar};
    use crate::{
        headless::{Window, lay_out, press, renderer},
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
            // The filters that fit stand in a row of their own at the left end.
            let [leading, others @ ..] = node.children() else {
                panic!("an empty toolbar")
            };
            let controls = leading.children().iter().chain(others);
            controls.map(Node::bounds).collect::<Vec<_>>()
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
        // New only, six ratings and eight labels, then the file type too.
        assert_eq!(toolbar(&session).hidden_filters(Fit::Types), 15);
        assert_eq!(toolbar(&session).hidden_filters(Fit::Nothing), 16);
        assert_eq!(Fit::of(ALL_FILTERS), Fit::All);
        assert_eq!(Fit::of(FILE_TYPES), Fit::Types);
        assert_eq!(Fit::of(FILE_TYPES - 1.0), Fit::Nothing);
    }

    #[test]
    fn expand_answers_only_while_bursts_are_grouped() {
        let mut session = session();
        for group_bursts in [false, true] {
            session.view.group_bursts = group_bursts;
            // The menu has one control per line, so presses down its left side
            // reach each of them.
            let answers = (0..600_u16).step_by(8).any(|y| {
                let mut toolbar = toolbar(&session);
                toolbar.popover = Some(Popover::View);
                let at = iced::Point::new(40.0, f32::from(y));
                press(toolbar.view_menu(), Size::new(400.0, 600.0), at)
                    .iter()
                    .any(|sent| {
                        matches!(
                            sent,
                            Message::Filters(filters::Message::ExpandBurstsToggled)
                        )
                    })
            });
            assert_eq!(answers, group_bursts);
        }
    }

    const FILE_TYPES_SENT: [&str; 4] = [
        "Filters(FilterChanged(All))",
        "Filters(FilterChanged(PhotosOnly))",
        "Filters(FilterChanged(VideosOnly))",
        "Filters(FilterChanged(RawOnly))",
    ];

    /// The ratings, the color labels and New only.
    fn other_filters_sent() -> Vec<String> {
        let ratings = (0..=5).map(|rating| format!("Filters(RatingFilterToggled({rating}))"));
        let labels = std::iter::once(None)
            .chain(ColorLabel::ALL.map(Some))
            .map(|label| format!("Filters(ColorLabelFilterToggled({label:?}))"));
        let new_only = "Filters(NewOnlyToggled)".to_owned();
        ratings.chain(labels).chain([new_only]).collect()
    }

    #[test]
    fn tab_reaches_every_control_of_the_line() {
        let session = session();
        let ends = |filters: Vec<String>| {
            let mut sent = vec!["TogglePanel(Left)".to_owned()];
            sent.extend(filters);
            sent.extend(
                [
                    "PopoverShown(Some(View))",
                    "Settings(Open)",
                    "TogglePanel(Right)",
                ]
                .map(Into::into),
            );
            sent
        };
        let types = || FILE_TYPES_SENT.map(String::from).to_vec();
        let menu = || vec!["PopoverShown(Some(Filter))".to_owned()];
        for (fit, expected) in [
            (Fit::All, [types(), other_filters_sent()].concat()),
            (Fit::Types, [types(), menu()].concat()),
            (Fit::Nothing, menu()),
        ] {
            let line = || container(toolbar(&session).line(fit)).id("line").into();
            let mut window = Window::new(Size::new(1400.0, height::BAR));
            assert_eq!(window.walk(line, "line"), ends(expected), "{fit:?}");
        }
    }

    #[test]
    fn tab_reaches_every_control_of_the_view_menu() {
        let mut session = session();
        for group_bursts in [false, true] {
            session.view.group_bursts = group_bursts;
            let line = || {
                let mut toolbar = toolbar(&session);
                toolbar.popover = Some(Popover::View);
                toolbar.line(Fit::All)
            };
            let mut expected = vec![
                "Filters(SortChanged(Time))",
                "Filters(SortChanged(Rating))",
                "Filters(SortChanged(Filename))",
                "Filters(DirectionChanged { ascending: true })",
                "Filters(DirectionChanged { ascending: false })",
                "Filters(GroupBurstsToggled)",
                "Filters(ExpandBurstsToggled)",
                "Filters(GroupRawJpegToggled)",
                "Filters(HideRejectedToggled)",
            ];
            if !group_bursts {
                expected.remove(6);
            }
            let mut window = Window::new(Size::new(1400.0, 600.0));
            assert_eq!(window.walk(line, MENU_ID), expected);
        }
    }

    #[test]
    fn tab_reaches_every_control_of_the_filter_menu() {
        let filtered = session();
        let unfiltered = Session {
            view: ViewPrefs::default(),
            ratings: BTreeSet::new(),
            labels: BTreeSet::new(),
        };
        for (session, fit) in [
            (&filtered, Fit::Types),
            (&filtered, Fit::Nothing),
            (&unfiltered, Fit::Nothing),
        ] {
            let line = || {
                let mut toolbar = toolbar(session);
                toolbar.popover = Some(Popover::Filter);
                toolbar.line(fit)
            };
            let mut expected = Vec::new();
            if fit == Fit::Nothing {
                expected.extend(FILE_TYPES_SENT.map(String::from));
            }
            expected.extend(other_filters_sent());
            if session.view.new_only {
                expected.push("Filters(ClearAll)".to_owned());
            }
            let mut window = Window::new(Size::new(1400.0, 600.0));
            assert_eq!(window.walk(line, MENU_ID), expected, "{fit:?}");
        }
    }

    #[test]
    fn the_view_button_opens_its_popover() {
        let session = session();
        let sent = press(
            toolbar(&session).view_menu(),
            Size::new(100.0, height::CONTROL),
            iced::Point::new(20.0, 14.0),
        );
        assert!(matches!(
            sent[..],
            [Message::PopoverShown(Some(Popover::View))]
        ));
    }
}
