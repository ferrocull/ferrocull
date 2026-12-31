//! The window: what lies where, and what is drawn over what.
//!
//! The grid runs the full height of the window, and the toolbar and the status
//! bar float over it on glass. Full-screen views and dialogs are drawn over all
//! of that, so opening one never disturbs the grid beneath.

use std::{borrow::Cow, path::PathBuf};

use iced::{
    Center, Element, Fill, Function, Length, Size,
    widget::{
        Row, Space, center, column, container, mouse_area, opaque, responsive, row, stack, text,
        text::Wrapping, tooltip,
    },
};

use super::{
    CompareState, Ferrocull, Modal, PreviewState, SettingsState, StatusMessage, file_count,
    shortcuts,
};
use crate::{
    icons, kit,
    messages::{
        Message, Panel, Section, compare as compare_msg, destination as destination_msg,
        filters as filters_msg, grid as grid_msg, settings as settings_msg, sources as sources_msg,
    },
    styles,
    theme::{Surface, height, radius, spacing, tokens},
    views::{self, Remark, collapsible_section, thumbnails::Insets, toolbar::Toolbar},
    widgets::{Slide, Splitter, ViewState, glass::Pane, splitter::Side},
};

/// The smallest window the panels, the toolbar and the grid all fit.
pub(super) const MIN_SIZE: Size = Size::new(900.0, 600.0);
/// The least room the side panels leave the grid.
const MIN_GRID_WIDTH: f32 = 420.0;
/// The window's margin, and the gap between a panel and the grid.
const MARGIN: f32 = spacing::SM;
/// What the bars over the grid cover at either end of it.
const INSETS: Insets = Insets {
    top: MARGIN + height::BAR,
    bottom: MARGIN + height::BAR,
};
/// The narrowest status bar that shows the thumbnail size slider.
const SLIDER_FITS: f32 = 620.0;
/// The same while the bar also has an error to say.
const SLIDER_FITS_ERROR: f32 = 860.0;
/// The narrowest status bar that shows the session tally.
const TALLY_FITS: f32 = 420.0;

/// The widths of the open side panels in a window `window` wide, scaled down
/// together where they would leave the grid less than [`MIN_GRID_WIDTH`]. A
/// closed panel is `None` and takes nothing.
fn panel_widths(window: f32, left: Option<f32>, right: Option<f32>) -> (f32, f32) {
    let wanted = [left, right];
    let total: f32 = wanted.iter().flatten().sum();
    let margins: f32 = wanted.iter().flatten().map(|_| MARGIN).sum();
    let room = window - 2.0 * MARGIN - margins - MIN_GRID_WIDTH;
    let scale = if total > room {
        room.max(0.0) / total
    } else {
        1.0
    };
    let width = |panel: Option<f32>| panel.map_or(0.0, |width| (width * scale).floor());
    (width(left), width(right))
}

/// The most a side panel can take in a window `window` wide, next to another one
/// `beside` wide, or 0 where that one is closed.
pub(super) fn panel_room(window: f32, beside: f32) -> f32 {
    let beside = if beside > 0.0 { beside + MARGIN } else { 0.0 };
    window - 3.0 * MARGIN - beside - MIN_GRID_WIDTH
}

/// The widths the side panels rest at, 0 for a closed one.
pub(super) fn open_panel_widths(state: &Ferrocull) -> (f32, f32) {
    let open = |panel, width| state.panel(panel).is_shown().then_some(width);
    panel_widths(
        state.window_size.width,
        open(Panel::Left, state.panel_widths.left),
        open(Panel::Right, state.panel_widths.right),
    )
}

pub(super) fn view(state: &Ferrocull) -> Element<'_, Message> {
    let is_open = |panel| state.panel(panel).is_shown();
    let (left, right) = open_panel_widths(state);
    // The grid takes its final width at once and reflows once, while the panel
    // slides over it.
    let beside = |panel, width| {
        if is_open(panel) {
            MARGIN + width + MARGIN
        } else {
            MARGIN
        }
    };
    let middle = container(middle(state))
        .padding(iced::padding::left(beside(Panel::Left, left)).right(beside(Panel::Right, right)));
    let table = container(middle)
        .width(Fill)
        .height(Fill)
        .style(|_| styles::table(tokens()));

    // Always root the tree in a stack! so the root widget type stays consistent
    // across all modes. Without this, switching between stack![main, overlay]
    // and bare main content changes the root widget type, which makes iced
    // discard the entire widget state tree, including the grid's scroll
    // position.
    let mut root = stack![table, side_panels(state)];
    match state.view_mode {
        // Both overlays cover the whole window and own every pointer event over
        // them, so `opaque` keeps presses and wheels off the layer beneath.
        super::ViewMode::Compare(ref cmp) => {
            root = root.push(opaque(compare_overlay(state, cmp)));
        }
        super::ViewMode::Preview(ref p) => root = root.push(opaque(preview_overlay(state, p))),
        super::ViewMode::Grid => {}
    }
    if let Some(ref modal) = state.modal {
        let overlay = match modal {
            Modal::Settings(s) => settings_overlay(state, s),
            Modal::IngestFailures => ingest_failures_overlay(state),
            Modal::Shortcuts => shortcuts::shortcuts_overlay(state.float_shown()),
        };
        root = root.push(overlay);
    }
    root.into()
}

/// The grid with its two bars floating over it.
fn middle(state: &Ferrocull) -> Element<'_, Message> {
    let toolbar = Toolbar {
        view: &state.config.view,
        ratings: &state.config.selected_ratings,
        labels: &state.config.selected_color_labels,
        blurred_only: state.config.blurred_only.then(|| state.unchecked()),
        has_photographs: !state.media.is_empty(),
        sources_shown: state.panel(Panel::Left).is_shown(),
        ingest_shown: state.panel(Panel::Right).is_shown(),
        tagged: state.selected.len(),
        popover: state.popover,
        shown: state.float_shown(),
    };
    let bars = column![
        toolbar.element(),
        Space::new().height(Fill),
        status_bar(state)
    ]
    .padding(iced::Padding {
        top: MARGIN,
        // The scrollbar runs beside the bars, never under them. An empty grid
        // keeps its room: a toolbar that grew when a filter hid everything could
        // drop the very menu the filter was chosen in.
        right: views::thumbnails::SCROLLBAR_GUTTER,
        bottom: MARGIN,
        left: 0.0,
    });

    let grid: Element<'_, Message> = if state.media.is_view_empty() {
        center(nothing_to_show(state))
            .padding([INSETS.top, MARGIN])
            .into()
    } else {
        thumbnail_grid(state)
    };
    stack![grid, bars].width(Fill).height(Fill).into()
}

/// What stands in for the grid when it has no photograph, and the way on from
/// there.
fn nothing_to_show(state: &Ferrocull) -> Element<'_, Message> {
    let (heading, hint, action) = if state.config.selected_sources.is_empty() {
        if state.sources.is_empty() {
            let add = kit::button("Add Directory\u{2026}", Surface::Sheet)
                .on_press(Message::Sources(sources_msg::Message::AddDirectoryClicked));
            (
                "No photographs yet",
                Some(
                    "Insert a memory card and it appears under Sources, or add a directory.".into(),
                ),
                Some(add),
            )
        } else {
            (
                "No source is selected",
                Some("Select one under Sources to see its photographs.".into()),
                None,
            )
        }
    } else if !state.media.is_empty() && state.config.has_active_filters() {
        let clear = kit::button("Clear Filters", Surface::Sheet)
            .on_press(Message::Filters(filters_msg::Message::ClearAll));
        let (heading, hint) = match state.unchecked() {
            // The next one checked may be what the photographer looks for.
            left if state.config.blurred_only && left > 0 => (
                "No blurred photographs found yet",
                Cow::from(format!("{left} still to check.")),
            ),
            _ => (
                "No photographs match the filters",
                Cow::from("Clear them to see everything from the selected sources."),
            ),
        };
        (heading, Some(hint), Some(clear))
    } else if state.scan_in_flight() {
        ("Looking for photographs\u{2026}", None, None)
    } else {
        (
            "No photographs here",
            Some("The selected sources hold no photograph or video that Ferrocull reads.".into()),
            None,
        )
    };

    let on_table = tokens();
    column![
        icons::photographs()
            .size(40)
            .color(on_table.ink_secondary_on_table),
        kit::title(heading).color(on_table.ink_on_table),
        hint.map(|hint| {
            text(hint)
                .size(kit::TEXT)
                .align_x(Center)
                .color(on_table.ink_secondary_on_table)
        }),
        action,
    ]
    .spacing(spacing::MD)
    .align_x(Center)
    .into()
}

/// The two side panels at the window's edges, each with the gap that resizes it.
fn side_panels(state: &Ferrocull) -> Element<'_, Message> {
    let amount_shown = |panel| {
        let amount = state.panel(panel).amount(state.now);
        (amount > 0.0).then_some(amount)
    };
    let (left, right) = (amount_shown(Panel::Left), amount_shown(Panel::Right));
    let resting = open_panel_widths(state);
    let leaving = panel_widths(
        state.window_size.width,
        left.map(|_| state.panel_widths.left),
        right.map(|_| state.panel_widths.right),
    );
    // A panel on its way out keeps the width it had.
    let width = |panel, open, closing| {
        if state.panel(panel).is_shown() {
            open
        } else {
            closing
        }
    };
    let widths = (
        width(Panel::Left, resting.0, leaving.0),
        width(Panel::Right, resting.1, leaving.1),
    );
    let nothing = || Element::from(Space::new());

    let sources = left.map_or_else(nothing, |shown| {
        let panel = container(sources_panel(state)).padding(iced::padding::left(MARGIN));
        Slide::new(opaque(panel), Side::Left, MARGIN + widths.0, shown).into()
    });
    let sources_gap = left.map_or_else(nothing, |_| panel_gap(Panel::Left, widths.0));
    let ingest = right.map_or_else(nothing, |shown| {
        let panel = container(ingest_panel(state)).padding(iced::padding::right(MARGIN));
        Slide::new(opaque(panel), Side::Right, MARGIN + widths.1, shown).into()
    });
    let ingest_gap = right.map_or_else(nothing, |_| panel_gap(Panel::Right, widths.1));

    // The order and number of children never change, so a panel keeps its scroll
    // position while the other one comes and goes.
    row![
        sources,
        sources_gap,
        Space::new().width(Fill),
        ingest_gap,
        ingest,
    ]
    .padding([MARGIN, 0.0])
    .into()
}

/// `card` in the middle of the window, on glass over the scrim, fading in.
/// Pressing beside it sends `on_dismiss`.
pub(super) fn dialog<'a>(
    card: impl Into<Element<'a, Message>>,
    on_dismiss: Message,
    shown: f32,
) -> Element<'a, Message> {
    let glass = kit::glass(Pane::Dialog, container(card).padding(spacing::LG)).shown(shown);
    let content = center(opaque(glass)).padding(INSETS.top);
    opaque(
        mouse_area(
            container(content)
                .width(Fill)
                .height(Fill)
                .style(move |_| styles::scrim(shown)),
        )
        .on_press(on_dismiss),
    )
}

/// The heading of a dialog and the button that closes it.
pub(super) fn dialog_header<'a>(
    title: impl text::IntoFragment<'a>,
    on_close: Message,
) -> Element<'a, Message> {
    row![
        kit::title(title),
        Space::new().width(Fill),
        kit::icon(icons::close(), false).on_press(on_close),
    ]
    .align_y(Center)
    .into()
}

/// The files the last ingest could not copy and that are still to be ingested,
/// each with its reason, and a retry for exactly those files.
fn ingest_failures_overlay(state: &Ferrocull) -> Element<'_, Message> {
    let close = Message::Destination(destination_msg::Message::ToggleIngestFailures);
    let rows = state.failures_to_retry().map(|failure| {
        let name = failure
            .source
            .file_name()
            .expect("item path has no filename")
            .to_string_lossy();
        column![
            kit::body(name),
            kit::note(&failure.error).wrapping(Wrapping::WordOrGlyph)
        ]
        .spacing(2)
        .into()
    });
    let list = kit::scroll(
        column(rows)
            .spacing(spacing::MD)
            .padding(iced::padding::right(spacing::MD))
            .width(Fill),
    );
    let retry = kit::primary("Retry").on_press_maybe(state.ingest_progress.is_none().then_some(
        Message::Destination(destination_msg::Message::RetryFailedIngest),
    ));

    let failed = file_count(state.failures_to_retry().count());
    let card = column![
        dialog_header(format!("{failed} not ingested"), close.clone()),
        kit::note("Still tagged. Fix the cause, then try again."),
        container(list).max_height(320.0),
        container(retry).align_right(Fill),
    ]
    .spacing(spacing::MD)
    .width(Length::Fixed(520.0));

    dialog(card, close, state.float_shown())
}

fn map_item_event(path: PathBuf, event: views::rating::ItemEvent) -> Message {
    match event {
        views::rating::ItemEvent::RatingToggled(rating) => {
            Message::Grid(grid_msg::Message::RatingToggled(path, rating))
        }
        views::rating::ItemEvent::ColorLabelToggled(label) => {
            Message::Grid(grid_msg::Message::ColorLabelToggled(path, label))
        }
        views::rating::ItemEvent::TagToggled => {
            Message::Grid(grid_msg::Message::FileTagToggled(path))
        }
        views::rating::ItemEvent::RejectToggled => {
            Message::Grid(grid_msg::Message::RejectFile(path))
        }
        views::rating::ItemEvent::StarHover(star) => {
            Message::Grid(grid_msg::Message::StarHover(star))
        }
    }
}

fn item_controls(state: &Ferrocull, index: usize, surface: Surface) -> Element<'static, Message> {
    let item = state.media.item(index);
    views::rating::item_controls(
        item.rating,
        item.color_label,
        // The button acts on the whole hidden group, so it speaks for all of it.
        state.tag_state(index),
        state.hovered_star,
        state.group_has_rating(index, -1),
        surface,
    )
    .map(map_item_event.with(item.path.clone()))
}

fn compare_overlay(state: &Ferrocull, cmp: &CompareState) -> Element<'static, Message> {
    let select_item = state.media.item(cmp.select_index);
    let candidate_item = state.media.item(cmp.candidate_index);
    let active_pane = cmp.active_pane;
    let active_index = match active_pane {
        compare_msg::Pane::Select => cmp.select_index,
        compare_msg::Pane::Candidate => cmp.candidate_index,
    };

    let top = views::compare::top_bar(
        state.ordinal_position(cmp.select_index),
        state.media.visible_len(),
        cmp.zoom.is_locked,
    );
    let info = |values: &_, differing| {
        let t = tokens();
        let strip = views::info::strip(values, differing, t.ink_on_table, t.ink_secondary_on_table);
        container(strip)
            .center_x(Fill)
            .center_y(views::info::HEIGHT)
            .into()
    };
    // Both readouts are rendered together so each pane can emphasize exactly
    // the fields that differ from the other frame.
    let (select_info, candidate_info) = if state.info_strip_open {
        let select = views::info::readout(&select_item.capture_settings, select_item.capture_time);
        let candidate = views::info::readout(
            &candidate_item.capture_settings,
            candidate_item.capture_time,
        );
        let differing = views::info::differing(&select, &candidate);
        (
            Some(info(&select, differing)),
            Some(info(&candidate, differing)),
        )
    } else {
        (None, None)
    };

    let select_pane = views::compare::image_pane(
        state.photograph(cmp.select_index, &cmp.zoom.select),
        active_pane == compare_msg::Pane::Select,
        "Select",
        select_item,
        state.selected.contains(&cmp.select_index),
        state.remark(cmp.select_index, &cmp.zoom.select),
        select_info,
    );
    let candidate_pane = views::compare::image_pane(
        state.photograph(cmp.candidate_index, &cmp.zoom.candidate),
        active_pane == compare_msg::Pane::Candidate,
        "Candidate",
        candidate_item,
        state.selected.contains(&cmp.candidate_index),
        state.remark(cmp.candidate_index, &cmp.zoom.candidate),
        candidate_info,
    );
    let bottom = views::compare::bottom_bar(
        cmp.layout,
        item_controls(state, active_index, Surface::Sheet),
    );

    views::compare::compose(cmp.layout, top, select_pane, candidate_pane, bottom)
}

impl Ferrocull {
    /// The photo of a pane and how to draw it, or `None` while it is loading or its
    /// place is not known: drawn at the old one, it would jump.
    pub(super) fn photograph(
        &self,
        index: usize,
        zoom: &crate::zoom::Pane,
    ) -> Option<(&iced::widget::image::Handle, ViewState)> {
        let loaded = self.preview_cache.get(&self.media.item(index).path)?;
        Some((loaded.handle(), zoom.view()?))
    }

    fn remark(&self, index: usize, zoom: &crate::zoom::Pane) -> Option<Remark> {
        Remark::of(zoom.lost(), self.media.checks().verdict(index))
    }
}

fn preview_overlay(state: &Ferrocull, p: &PreviewState) -> Element<'static, Message> {
    let item = state.media.item(p.index);
    let is_tagged = state.selected.contains(&p.index);

    let item_ctrl = item_controls(state, p.index, Surface::Card);

    // Emphasis means "differs from the other frame", so with only one frame on
    // screen every field stays in the muted tone.
    let info = state.info_strip_open.then(|| {
        let values = views::info::readout(&item.capture_settings, item.capture_time);
        let burst = state
            .burst_status(p.index)
            .map(views::preview::burst_control);
        views::preview::info(&values, burst)
    });
    let top = views::preview::top_bar(
        item,
        is_tagged,
        state.ordinal_position(p.index),
        state.media.visible_len(),
        state.remark(p.index, &p.zoom),
    );
    views::preview::compose(top, state.photograph(p.index, &p.zoom), info, item_ctrl)
}

/// The settings, on one card that fits what it holds.
fn settings_overlay<'a>(state: &'a Ferrocull, s: &'a SettingsState) -> Element<'a, Message> {
    let close = Message::Settings(settings_msg::Message::Close);
    let settings = views::settings::settings(
        s,
        state.theme_preference,
        state.reduce_motion,
        state.thumbnail_resolution,
        state
            .cache_root()
            .expect("cache root unresolved")
            .display()
            .to_string(),
        state.scan_in_flight(),
    )
    .map(Message::Settings);
    let card = column![
        dialog_header("Settings", close.clone()),
        kit::scroll(settings).spacing(spacing::XS),
    ]
    .spacing(spacing::MD)
    .width(Length::Fixed(480.0));

    dialog(card, close, state.float_shown())
}

/// The gap beside an open side panel `width` wide: it resizes the panel when
/// dragged and hides it when clicked.
fn panel_gap(panel: Panel, width: f32) -> Element<'static, Message> {
    let (side, label, position) = match panel {
        Panel::Left => (Side::Left, "Hide sources", tooltip::Position::Right),
        Panel::Right => (Side::Right, "Hide ingest", tooltip::Position::Left),
    };
    let gap = Splitter::new(MARGIN, width, side, tokens().ink_secondary_on_table)
        .on_resize(move |w| Message::PanelResized(panel, w))
        .on_resize_end(Message::PanelResizeEnd)
        .on_click(Message::TogglePanel(panel));

    kit::tip(gap, label, position).into()
}

/// A side panel: a titled sheet whose content scrolls between its title and an
/// optional footer. The padding keeps the scrollbar clear of the sheet's rounded
/// corners, which iced does not clip to.
fn side_panel<'a>(
    title: &'static str,
    actions: Element<'a, Message>,
    content: impl Into<Element<'a, Message>>,
    footer: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let header = row![kit::title(title), Space::new().width(Fill), actions]
        .align_y(Center)
        .height(height::BAR)
        .padding(iced::padding::left(spacing::MD).right(spacing::SM));
    // Rows and quiet buttons run closer to the edge than the panel's text, by
    // the padding they carry, so their labels line up with it.
    let body = container(content).padding(iced::Padding {
        top: 0.0,
        right: spacing::XS + 2.0,
        bottom: spacing::MD,
        left: spacing::XS,
    });
    let footer = footer.map(|footer| container(footer).padding([spacing::MD, spacing::MD]));
    let bottom = if footer.is_some() { 0.0 } else { radius::SHEET };

    kit::sheet(column![header, kit::scroll(body).height(Fill), footer])
        .padding(iced::Padding {
            top: 0.0,
            right: 2.0,
            bottom,
            left: 0.0,
        })
        .width(Fill)
        .height(Fill)
        .into()
}

fn sources_panel(state: &Ferrocull) -> Element<'_, Message> {
    let action = |glyph, label, message| {
        kit::tip(
            kit::icon(glyph, false).on_press(Message::Sources(message)),
            label,
            tooltip::Position::Bottom,
        )
    };
    let actions = row![
        action(
            icons::refresh(),
            "Look for sources again",
            sources_msg::Message::RefreshSources
        ),
        action(
            icons::add(),
            "Add Directory\u{2026}",
            sources_msg::Message::AddDirectoryClicked
        ),
    ];
    let sources = views::sources::source_list(&state.sources, &state.config.selected_sources)
        .map(Message::Sources);
    let dates = views::date_tree::date_tree(
        state.media.items(),
        state.media.version(),
        state.config.selected_dates,
        &state.expanded_years,
        &state.expanded_months,
        state.config.view.date_tree_ascending,
    )
    .map(Message::Filters);

    side_panel(
        "Sources",
        actions.into(),
        column![sources, dates].spacing(spacing::LG),
        None,
    )
}

fn thumbnail_grid(state: &Ferrocull) -> Element<'_, Message> {
    let command_held = state.modifiers.command();
    let shift_held = state.modifiers.shift();

    views::thumbnail_grid(
        state.media.items(),
        state.media.sorted_view(),
        |idx| state.tag_state(idx),
        |idx| {
            let group_bursts = state.config.view.group_bursts;
            state.media.blur_state(idx, group_bursts)
        },
        |idx| state.files_behind(idx),
        |idx| state.burst_status(idx),
        &state.loaded_thumbs,
        state.today,
        state.config.view.thumbnail_size,
        state.window_scale,
        state.config.view.sort_order,
        state.config.view.ascending,
        state.config.view.group_raw_jpeg,
        state.hovered_thumbnail,
        state.hovered_star,
        state.focused_index,
        state.grid_scroll_y,
        state.grid_viewport_height,
        INSETS,
    )
    .map(move |event| Message::Grid(grid_message(event, shift_held, command_held)))
}

pub(super) fn grid_message(
    event: views::thumbnails::Event,
    shift_held: bool,
    command_held: bool,
) -> grid_msg::Message {
    use views::thumbnails::Event;

    let (card, message) = match event {
        Event::CellClicked(idx, path) => {
            let message = if shift_held {
                grid_msg::Message::RangeTagTo(path)
            } else if command_held {
                grid_msg::Message::FileTagToggled(path)
            } else {
                grid_msg::Message::FileFocused(path)
            };
            (idx, message)
        }
        Event::CellDoubleClicked(idx) => (idx, grid_msg::Message::OpenPreview(idx)),
        Event::RatingToggled(idx, path, rating) => {
            (idx, grid_msg::Message::RatingToggled(path, rating))
        }
        Event::BurstToggle(idx, key) => (idx, grid_msg::Message::BurstToggled(idx, key)),
        Event::Hover(idx) => return grid_msg::Message::ThumbnailHover(idx),
        Event::StarHover(star) => return grid_msg::Message::StarHover(star),
        Event::Wheel(delta) => return grid_msg::Message::Wheel(delta),
        Event::Scrolled {
            offset,
            viewport_height,
            content_height,
        } => {
            return grid_msg::Message::Scrolled {
                offset,
                viewport_height,
                content_height,
            };
        }
        Event::Resized(width) => return grid_msg::Message::Resized(width),
    };
    grid_msg::Message::OnCard(card, Box::new(message))
}

/// How an ingest is set up, top to bottom in the order it happens, over a footer
/// that says what the button under it will do.
fn ingest_panel(state: &Ferrocull) -> Element<'_, Message> {
    let section = |title, section, content| {
        collapsible_section(
            title,
            state.sections.is_expanded(section),
            Message::ToggleSection(section),
            content,
        )
    };
    let variables = kit::fold_line(
        "Variables",
        state.sections.is_expanded(Section::Variables),
        Message::ToggleSection(Section::Variables),
        views::rename::variables,
    );
    let rename = column![
        views::rename::rename_panel(
            &state.photo_pattern,
            &state.video_pattern,
            &state.saved_patterns,
            state.today,
        )
        .map(Message::Destination),
        variables,
    ]
    .spacing(spacing::XS);

    let content = column![
        section(
            "Profiles",
            Section::Profiles,
            views::profiles::profiles_panel(
                &state.profiles,
                state.current_profile.as_deref(),
                &state.profile_name_input,
            )
            .map(Message::Profile)
        ),
        section(
            "Destination",
            Section::Destination,
            views::destination::destination_panel(&state.photos_dest, &state.videos_dest)
                .map(Message::Destination)
        ),
        section(
            "Job Code",
            Section::JobCode,
            views::jobcode::jobcode_panel(&state.job_code, state.job_code_history.codes())
                .map(Message::Destination)
        ),
        section("Rename", Section::Rename, rename.into()),
        section(
            "Backup",
            Section::Backup,
            views::backup::backup_panel(&state.backup_destinations).map(Message::Destination)
        ),
        section(
            "Hooks",
            Section::Hooks,
            views::hooks::hooks_panel(&state.hooks).map(Message::Profile)
        ),
    ]
    .spacing(spacing::XS);

    let hide = kit::icon(icons::close(), false).on_press(Message::TogglePanel(Panel::Right));
    let hide = kit::tip(hide, "Hide ingest", tooltip::Position::Bottom);
    side_panel("Ingest", hide.into(), content, Some(ingest_footer(state)))
}

fn ingest_footer(state: &Ferrocull) -> Element<'_, Message> {
    let tagged = state.selected.len();
    let is_running = state.ingest_progress.is_some();
    let missing = state
        .missing_destination(state.selected.iter().copied())
        .filter(|_| !is_running);
    let start = (tagged > 0 && !is_running && missing.is_none())
        .then_some(Message::Destination(destination_msg::Message::StartIngest));
    let backups = backup_note(state);
    column![
        backups.map(kit::note),
        views::delete::delete_panel(state.delete_after_ingest, is_running)
            .map(Message::Destination),
        kit::primary(missing.unwrap_or_else(|| ingest_label(
            tagged,
            state.delete_after_ingest,
            is_running
        )))
        .width(Fill)
        .on_press_maybe(start),
    ]
    .spacing(spacing::SM)
    .into()
}

/// Says how many backups an ingest makes, as the section that lists them is
/// folded most of the time.
pub(super) fn backup_note(state: &Ferrocull) -> Option<String> {
    let backups = state
        .ingest_progress
        .as_ref()
        .map_or(state.backup_destinations.len(), |ingest| ingest.backups);
    match backups {
        0 => None,
        1 => Some(String::from("Also copied to 1 backup directory.")),
        n => Some(format!("Also copied to {n} backup directories.")),
    }
}

/// The button that starts an ingest says what it will do, the deleting included.
fn ingest_label(tagged: usize, deletes: bool, is_running: bool) -> String {
    match (tagged, deletes) {
        (_, false) if is_running => String::from("Ingesting\u{2026}"),
        (_, true) if is_running => String::from("Ingesting and Deleting Originals\u{2026}"),
        (0, _) => String::from("Tag photographs to ingest them"),
        (_, false) => format!("Ingest {tagged}"),
        (_, true) => format!("Ingest {tagged} and Delete Originals"),
    }
}

/// Renders a labeled progress bar for the status bar.
/// `fraction` drives the bar fill independently of the `completed`/`total`
/// counts in the label, so byte-accurate progress can back a file-count label.
fn progress_indicator<'a>(
    completed: usize,
    total: usize,
    fraction: f32,
    kind: styles::Progress,
) -> Element<'a, Message> {
    let label = match kind {
        styles::Progress::Ingest => format!("Ingest: {completed}/{total}"),
        styles::Progress::Neutral => format!("{completed}/{total}"),
    };
    row![
        text(label).size(kit::SMALL).wrapping(Wrapping::None),
        kit::progress(fraction, kind).length(120),
    ]
    .spacing(spacing::SM)
    .align_y(Center)
    .into()
}

/// An icon and its count, at the status bar's label scale.
fn tally_pair(icon: iced::widget::Text<'_>, count: usize) -> Row<'_, Message> {
    row![
        icon.size(10).color(tokens().ink_secondary),
        text(count.to_string()).size(kit::TEXT),
    ]
    // Tighter than the layout scale: the glyph and its number read as one mark.
    .spacing(3)
    .align_y(Center)
}

fn files_shown(visible: usize, total: usize) -> String {
    if visible < total {
        format!("Showing {visible} of {total}")
    } else {
        file_count(total)
    }
}

fn status_readout(state: &Ferrocull, with_tally: bool) -> Element<'_, Message> {
    let total = state.media.len();
    if total == 0 {
        return kit::label("No files").into();
    }

    // Amber says that files will be ingested, so none tagged takes none.
    let ink = if state.selected.is_empty() {
        tokens().ink_secondary
    } else {
        tokens().amber_ink
    };
    let tagged = row![
        icons::tag_check().size(kit::SMALL).color(ink),
        text(format!("Tagged {}", state.selected.len()))
            .size(kit::TEXT)
            .font(crate::fonts::SANS_SEMIBOLD)
            .color(ink),
    ]
    .spacing(3)
    .align_y(Center);

    let mut readout = row![
        text(files_shown(state.media.visible_len(), total)).size(kit::TEXT),
        tagged,
    ]
    .spacing(spacing::MD)
    .align_y(Center);

    if !with_tally {
        return readout.into();
    }
    readout = readout
        .push(tally_pair(icons::star_filled(), state.media.rated_count()))
        .push(tally_pair(icons::reject(), state.media.rejected_count()));
    let undo_depth = state.undo_stack.undo_len();
    if undo_depth > 0 {
        readout = readout.push(tally_pair(icons::undo(), undo_depth));
    }

    readout.into()
}

/// What the app is doing or has just done, on one line. The most important
/// item comes first, because a narrow window cuts the end off.
fn status_activity(state: &Ferrocull) -> Element<'_, Message> {
    let mut items = row![].spacing(spacing::MD).align_y(Center);

    #[expect(clippy::cast_precision_loss, reason = "progress fraction needs float")]
    if let Some(ref ingest) = state.ingest_progress {
        // Zero total bytes means every selected item scanned with no size;
        // fall back to the file count so the bar still moves.
        let fraction = if ingest.total_bytes == 0 {
            ingest.files_completed as f32 / ingest.total_files as f32
        } else {
            ingest.bytes_copied as f32 / ingest.total_bytes as f32
        };
        items = items.push(progress_indicator(
            ingest.files_completed,
            ingest.total_files,
            fraction,
            styles::Progress::Ingest,
        ));
    }

    if state.config.blurred_only {
        let left = state.unchecked();
        if left > 0 {
            items =
                items.push(kit::note(format!("{left} to check for blur")).wrapping(Wrapping::None));
        }
    }

    let failures = state.failures_to_retry().count();
    if failures > 0 && state.ingest_progress.is_none() {
        let failed = file_count(failures);
        let label = format!("{failed} failed to ingest, show details");
        items = items.push(
            kit::quiet_in(
                text(label).size(kit::SMALL).wrapping(Wrapping::None),
                tokens().error,
            )
            .on_press(Message::Destination(
                destination_msg::Message::ToggleIngestFailures,
            )),
        );
    }

    if let Some(ref msg) = state.status_message {
        let message = match msg {
            StatusMessage::Error(m) => kit::error(m.as_str()),
            StatusMessage::Echo(m) => text(m.as_str()).size(kit::SMALL),
        };
        items = items.push(message.wrapping(Wrapping::None));
    }

    if state.scanning {
        items = items.push(kit::note("Scanning...").wrapping(Wrapping::None));
    }

    #[expect(clippy::cast_precision_loss, reason = "progress fraction needs float")]
    if let Some(ref thumb) = state.thumbnail_progress {
        items = items.push(progress_indicator(
            thumb.completed,
            thumb.total,
            thumb.completed as f32 / thumb.total as f32,
            styles::Progress::Neutral,
        ));
    }

    container(items).width(Fill).clip(true).into()
}

/// The readouts under the grid and the thumbnail size, on glass. What it is told
/// gives way first in a narrow window, then the slider, then the tally.
fn status_bar(state: &Ferrocull) -> Element<'_, Message> {
    let line = responsive(move |size| {
        // An error is worth more than the slider, which Ctrl and the wheel
        // stand in for.
        let has_error = matches!(state.status_message, Some(StatusMessage::Error(_)));
        let needed = if has_error {
            SLIDER_FITS_ERROR
        } else {
            SLIDER_FITS
        };
        let slider = (size.width >= needed && !state.media.is_empty()).then(|| {
            views::thumbnail_size::control(
                state.config.view.thumbnail_size,
                state.grid_area_width,
                state.window_scale,
            )
            .map(Message::Filters)
        });
        row![
            status_readout(state, size.width >= TALLY_FITS),
            status_activity(state),
            slider,
        ]
        .spacing(spacing::LG)
        .align_y(Center)
        .height(Fill)
        .into()
    });
    opaque(kit::glass(
        Pane::StatusBar,
        container(line)
            .padding([0.0, spacing::MD])
            .width(Fill)
            .height(height::BAR),
    ))
}

#[cfg(test)]
mod tests {
    use iced::{Point, Size, widget::text};

    use super::{
        MIN_GRID_WIDTH, MIN_SIZE, files_shown, ingest_footer, ingest_label, middle,
        nothing_to_show, open_panel_widths, panel_widths,
    };
    use crate::{
        app::{dispatch, tests::app},
        headless, kit,
        messages::{Message, Panel, destination, filters, grid, sources},
    };

    #[test]
    fn the_readout_says_how_much_of_the_scan_shows() {
        assert_eq!(files_shown(40, 40), "40 files");
        assert_eq!(files_shown(1, 1), "1 file");
        assert_eq!(files_shown(12, 40), "Showing 12 of 40");
    }

    #[test]
    fn the_ingest_button_says_what_it_does() {
        assert_eq!(ingest_label(3, false, false), "Ingest 3");
        assert_eq!(
            ingest_label(3, true, false),
            "Ingest 3 and Delete Originals"
        );
        assert_eq!(ingest_label(3, false, true), "Ingesting\u{2026}");
        assert_eq!(
            ingest_label(3, true, true),
            "Ingesting and Deleting Originals\u{2026}"
        );
        assert!(ingest_label(0, true, false).starts_with("Tag"));
    }

    /// The running ingest took its own copy of the setting, so a switch that
    /// still moved would claim to call off a deletion that goes ahead.
    #[test]
    fn a_running_ingest_locks_the_delete_switch() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        drop(dispatch(&mut state, Message::Grid(grid::Message::TagAll)));
        state.delete_after_ingest = true;
        let renderer = headless::renderer();
        let size = Size::new(300.0, 500.0);
        let press_switch = |shown: &crate::app::Ferrocull| {
            let footer = headless::lay_out(&renderer, ingest_footer(shown), size);
            let [.., panel, _button] = footer.children() else {
                panic!("a footer without a switch");
            };
            let switch = panel.children()[0].bounds();
            let at = switch.center() + (panel.bounds().position() - Point::ORIGIN);
            headless::press(&renderer, ingest_footer(shown), size, at)
        };
        let toggle = Message::Destination(destination::Message::DeleteAfterIngestToggled);
        assert!(matches!(
            press_switch(&state)[..],
            [Message::Destination(
                destination::Message::DeleteAfterIngestToggled
            )]
        ));

        state.ingest_progress = Some(crate::app::IngestProgress {
            total_files: 3,
            files_completed: 0,
            total_bytes: 0,
            bytes_copied: 0,
            backups: 0,
        });
        assert!(press_switch(&state).is_empty(), "the switch still answers");
        // A press made just before the ingest started arrives after it.
        drop(dispatch(&mut state, toggle.clone()));
        assert!(state.delete_after_ingest, "a late press moved the switch");

        state.ingest_progress = None;
        drop(dispatch(&mut state, toggle));
        assert!(!state.delete_after_ingest);
    }

    /// A panel squeezed by the other one gets narrower than a drag allows.
    #[test]
    fn the_ingest_button_shows_its_whole_label_at_any_width() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        drop(dispatch(&mut state, Message::Grid(grid::Message::TagAll)));
        state.delete_after_ingest = true;
        let renderer = headless::renderer();
        let mut heights = std::collections::BTreeSet::new();
        for width in 80..=600_u16 {
            let available = Size::new(f32::from(width), 500.0);
            let footer = headless::lay_out(&renderer, ingest_footer(&state), available);
            let button = footer.children().last().expect("a footer without a button");
            let placed = button.children()[0].bounds();
            let label = text(ingest_label(3, true, false))
                .size(kit::TEXT)
                .font(crate::fonts::SANS_SEMIBOLD);
            let whole = headless::lay_out::<Message>(
                &renderer,
                label,
                Size::new(placed.width, f32::INFINITY),
            );
            let button = button.bounds();
            assert!(
                whole.bounds().height <= button.height,
                "the label is cut off at {width}"
            );
            assert!(button.y + button.height <= footer.bounds().height + 0.01);
            #[expect(clippy::cast_possible_truncation, reason = "a small height")]
            heights.insert(button.height.round() as i32);
        }
        assert_eq!(heights.first(), Some(&28), "one line");
        assert!(heights.len() > 1, "the label never wrapped");
    }

    #[test]
    fn open_panels_always_leave_the_grid_its_room() {
        assert_eq!(
            panel_widths(1400.0, Some(250.0), Some(300.0)),
            (250.0, 300.0)
        );
        assert_eq!(panel_widths(1400.0, None, Some(300.0)), (0.0, 300.0));
        let (left, right) = panel_widths(MIN_SIZE.width, Some(600.0), Some(300.0));
        let grid = MIN_SIZE.width - left - right - 4.0 * super::MARGIN;
        assert!(grid >= MIN_GRID_WIDTH, "{grid}");
        assert!(left > right && right > 100.0, "{left} {right}");
    }

    /// The dragged edge follows the pointer in a window that squeezes the panels,
    /// and the other panel keeps still.
    #[test]
    fn a_squeezed_panel_follows_the_drag() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.window_size = MIN_SIZE;
        drop(dispatch(&mut state, Message::TogglePanel(Panel::Right)));
        let (left, right) = open_panel_widths(&state);
        assert!(left < state.panel_widths.left, "{left} is not squeezed");

        drop(dispatch(
            &mut state,
            Message::PanelResized(Panel::Left, left - 4.0),
        ));
        assert_eq!(open_panel_widths(&state), (left - 4.0, right));
        // There is no room to widen it: the grid already has its least.
        drop(dispatch(
            &mut state,
            Message::PanelResized(Panel::Left, left + 40.0),
        ));
        let (widest, still) = open_panel_widths(&state);
        assert!((left - 1.0..=left + 1.0).contains(&widest), "{widest}");
        assert_eq!(still, right);
    }

    /// Beside a much wider panel, a narrow one shows below the width a drag may
    /// give it. Dragging it either way must not make it jump there.
    #[test]
    fn a_panel_squeezed_below_its_least_width_does_not_jump() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.window_size = MIN_SIZE;
        drop(dispatch(&mut state, Message::TogglePanel(Panel::Right)));
        state.panel_widths.left = 600.0;
        state.panel_widths.right = 150.0;
        let (left, right) = open_panel_widths(&state);
        assert!(right < 150.0, "{right} is not squeezed");

        for step in [-5.0, 5.0] {
            drop(dispatch(
                &mut state,
                Message::PanelResized(Panel::Right, right + step),
            ));
            let (still, dragged) = open_panel_widths(&state);
            assert_eq!(still, left, "dragged by {step}");
            assert!((dragged - right).abs() <= 1.0, "{right} to {dragged}");
        }
    }

    /// A filter that hides everything must not widen the toolbar, which would
    /// show every filter in the line and drop the open Filter menu.
    #[test]
    fn the_toolbar_is_as_wide_over_an_empty_grid() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let renderer = headless::renderer();
        let toolbar_width = |shown: &crate::app::Ferrocull| {
            let node = headless::lay_out(&renderer, middle(shown), Size::new(995.0, 700.0));
            node.children()[1].children()[0].bounds().width
        };
        let filled = toolbar_width(&state);

        state.config.selected_ratings.insert(5);
        state.rebuild_view();
        assert!(state.media.is_view_empty());
        assert_eq!(toolbar_width(&state), filled);
    }

    #[test]
    fn the_toolbar_ends_open_the_two_panels() {
        let dir = tempfile::tempdir().unwrap();
        let state = app(&dir);
        let renderer = headless::renderer();
        let size = Size::new(1000.0, 700.0);
        for (panel, x) in [(Panel::Left, 22.0), (Panel::Right, 960.0)] {
            let sent = headless::press(&renderer, middle(&state), size, Point::new(x, 30.0));
            assert!(
                matches!(sent[..], [Message::TogglePanel(toggled)] if toggled == panel),
                "{panel:?}: {sent:?}"
            );
        }
    }

    #[test]
    fn an_empty_grid_offers_the_way_on() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let renderer = headless::renderer();
        let size = Size::new(600.0, 200.0);
        let press_action = |shown: &crate::app::Ferrocull| {
            let node = headless::lay_out(&renderer, nothing_to_show(shown), size);
            let button = node.children().last().expect("an empty state").bounds();
            headless::press(&renderer, nothing_to_show(shown), size, button.center())
        };

        state.config.selected_ratings.insert(5);
        state.rebuild_view();
        // The files are listed long before the last thumbnail is made.
        for thumbnail_jobs in [0, 1] {
            state.thumbnail_jobs_in_flight = thumbnail_jobs;
            let sent = press_action(&state);
            assert!(
                matches!(sent[..], [Message::Filters(filters::Message::ClearAll)]),
                "{thumbnail_jobs} jobs: {sent:?}"
            );
        }
        state.thumbnail_jobs_in_flight = 0;

        state.media = crate::media_view::MediaView::new();
        state.config.selected_sources.clear();
        let added = press_action(&state);
        assert!(
            matches!(
                added[..],
                [Message::Sources(sources::Message::AddDirectoryClicked)]
            ),
            "{added:?}"
        );
    }
}
