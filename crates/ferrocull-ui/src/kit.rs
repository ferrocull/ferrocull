//! The control kit: every button, field, row and surface the views are built
//! from, already sized and styled.
//!
//! A constructor returns the iced widget itself, so a call site still chains
//! `on_press` or `width`. A button without a message is disabled, which is how
//! iced spells it.
//!
//! iced 0.14 gives buttons no keyboard focus, so a button the keyboard reaches is
//! a [`TabStop`], from [`stop`] or another constructor that ends in `_stop`.
//! These take the message as an argument. Text fields have a focus of their own.

use ferrocull_core::ColorLabel;
use iced::{
    Center, Color, Element, Fill, Padding, Shrink,
    border::Radius,
    widget::{
        Button, Column, Container, Row, Scrollable, Slider, Space, Text, TextInput, Tooltip,
        button as iced_button, column, container, keyed_column, pick_list, progress_bar, row,
        scrollable, slider, text, text::IntoFragment, text_input, tooltip,
    },
};

use crate::{
    fonts, icons, styles,
    theme::{Surface, colors, height, radius, spacing, tokens, tokens_on},
    widgets::{
        Place, TabStop,
        glass::{Glass, Pane},
    },
};

/// Size of body text and of a control's label.
pub(crate) const TEXT: f32 = 13.0;
/// Size of supporting text: notes, counts, status messages, tooltips.
pub(crate) const SMALL: f32 = 12.0;
/// Glyph size in an icon button.
const GLYPH: f32 = 14.0;
/// Side of an on/off control's check box.
const CHECK_BOX: f32 = 14.0;
/// Side of a color label square in a control.
const SWATCH: f32 = 14.0;
/// Side of the button that folds a tree entry.
pub(crate) const FOLD: f32 = 20.0;
/// Room above and below one line of label text that brings a control to
/// [`height::CONTROL`]. iced lays a line out at 1.3 times its size.
const LABEL_PADDING: f32 = (height::CONTROL - TEXT * 1.3) / 2.0;

/// A panel, bar or other area lying on the table.
pub(crate) fn sheet<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Container<'a, Message> {
    container(content).style(|_| styles::sheet(tokens()))
}

/// The table filling a whole view, with `sheets` lying on it one gap apart.
pub(crate) fn table<'a, Message: 'a>(sheets: Column<'a, Message>) -> Container<'a, Message> {
    container(sheets.spacing(spacing::SM))
        .padding(spacing::SM)
        .width(Fill)
        .height(Fill)
        .style(|_| styles::table(tokens()))
}

/// A bar across the window: `left` and `right` at its ends, `middle` centred
/// between them whatever their widths.
pub(crate) fn bar<'a, Message: 'a>(
    left: impl Into<Element<'a, Message>>,
    middle: impl Into<Element<'a, Message>>,
    right: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let content = row![
        container(left).width(Fill),
        middle.into(),
        container(right).align_right(Fill),
    ]
    .spacing(spacing::MD)
    .align_y(Center);
    sheet(content)
        .padding([0.0, spacing::SM])
        .center_y(height::BAR)
        .width(Fill)
        .into()
}

/// `content` on a sheet of glass that floats over the window.
pub(crate) fn glass<'a, Message: 'a>(
    pane: Pane,
    content: impl Into<Element<'a, Message>>,
) -> Glass<'a, Message> {
    Glass::new(pane, styles::glass(tokens()), tokens().ink, content)
}

/// An inset area on a sheet or a card.
pub(crate) fn well<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Container<'a, Message> {
    container(content)
        .padding(spacing::SM)
        .style(|_| styles::well(tokens()))
}

/// The name of a panel or a dialog, one step above the headings inside it.
pub(crate) fn title<'a>(label: impl IntoFragment<'a>) -> Text<'a> {
    heading(label).size(15)
}

/// The heading over a group of controls.
pub(crate) fn heading<'a>(label: impl IntoFragment<'a>) -> Text<'a> {
    text(label)
        .size(TEXT)
        .font(fonts::SANS_SEMIBOLD)
        .style(|_| styles::ink(tokens().ink))
}

/// The name of a list entry, or a line that reads at full strength.
pub(crate) fn body<'a>(label: impl IntoFragment<'a>) -> Text<'a> {
    text(label).size(TEXT).style(|_| styles::ink(tokens().ink))
}

/// The name of the field under it.
pub(crate) fn label<'a>(label: impl IntoFragment<'a>) -> Text<'a> {
    text(label)
        .size(TEXT)
        .style(|_| styles::ink(tokens().ink_secondary))
}

/// Supporting text: hints, paths, counts.
pub(crate) fn note<'a>(label: impl IntoFragment<'a>) -> Text<'a> {
    text(label)
        .size(SMALL)
        .style(|_| styles::ink(tokens().ink_secondary))
}

/// Text that reports a failure.
pub(crate) fn error<'a>(label: impl IntoFragment<'a>) -> Text<'a> {
    text(label)
        .size(SMALL)
        .style(|_| styles::ink(tokens().error))
}

/// Panel content that has no fill of its own, moved in to where the text of the
/// rows and buttons above and below it starts.
pub(crate) fn inset<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Container<'a, Message> {
    container(content).padding([0.0, spacing::SM])
}

/// An [`on_off`] control whose check box, not the padding around it, starts on the
/// line of the text above.
pub(crate) fn flush<'a, Message: 'a>(
    on_off: impl Into<Element<'a, Message>>,
) -> Container<'a, Message> {
    container(on_off).padding(iced::padding::left(-ON_OFF_PADDING))
}

/// `content` centred in the height of the button around it.
fn centered<'a, Message: 'a>(content: impl Into<Element<'a, Message>>) -> Container<'a, Message> {
    container(content).center_y(Fill)
}

/// The standard button, for an action on a sheet or a card.
pub(crate) fn button<'a, Message: 'a>(
    label: impl IntoFragment<'a>,
    surface: Surface,
) -> Button<'a, Message> {
    standard(text(label).size(TEXT), surface)
}

/// A standard button that leads its label with a glyph.
pub(crate) fn button_with_glyph<'a, Message: 'a>(
    glyph: Text<'a>,
    label: impl IntoFragment<'a>,
    surface: Surface,
) -> Button<'a, Message> {
    let content = row![glyph.size(TEXT), text(label).size(TEXT)]
        .spacing(spacing::XS)
        .align_y(Center);
    standard(content, surface)
}

fn standard<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    surface: Surface,
) -> Button<'a, Message> {
    iced_button(centered(content))
        .height(height::CONTROL)
        .padding([0.0, 10.0])
        .style(move |_, status| styles::standard(tokens_on(surface), status))
}

/// `button`, reached with Tab and pressed with Space or Enter. While it has the
/// keys a ring in the focus color shows it. `on_press` of `None` disables it.
pub(crate) fn stop<'a, Message: Clone + 'a>(
    button: Button<'a, Message>,
    on_press: Option<Message>,
    place: Place,
) -> TabStop<'a, Message> {
    TabStop::new(button, on_press, place, tokens().focus, radius::CONTROL)
}

/// A [`choice`] the keyboard reaches.
pub(crate) fn choice_stop<'a, Message: Clone + 'a>(
    content: impl Into<Element<'a, Message>>,
    selected: bool,
    on_press: Message,
    place: Place,
) -> TabStop<'a, Message> {
    stop(choice(content, selected), Some(on_press), place).radius(radius::INNER)
}

/// A [`primary`] button the keyboard reaches. Its ring takes the ink of the
/// button, as the focus color does not read on amber.
pub(crate) fn primary_stop<'a, Message: Clone + 'a>(
    label: impl IntoFragment<'a>,
    on_press: Option<Message>,
    place: Place,
) -> TabStop<'a, Message> {
    stop(primary(label), on_press, place).ring(colors::ON_ACCENT)
}

/// An [`on_off`] button the keyboard reaches.
pub(crate) fn on_off_stop<'a, Message: Clone + 'a>(
    label: impl Into<Element<'a, Message>>,
    is_on: bool,
    on_toggle: Option<Message>,
    place: Place,
) -> TabStop<'a, Message> {
    stop(on_off(label, is_on, on_toggle.clone()), on_toggle, place)
}

/// A button that opens a popover under it. It stays marked while the popover is
/// open, and while what it holds is in force.
pub(crate) fn menu_button<'a, Message: 'a>(
    label: impl IntoFragment<'a>,
    is_marked: bool,
) -> Button<'a, Message> {
    let content = row![text(label).size(TEXT), icons::dropdown_handle().size(10)]
        .spacing(6)
        .align_y(Center);
    quiet(content).style(move |_, status| styles::quiet(tokens(), is_marked, status))
}

/// The amber button. It grows with a label that wraps, so a narrow panel never
/// cuts off what the button is about to do.
pub(crate) fn primary<'a, Message: 'a>(label: impl IntoFragment<'a>) -> Button<'a, Message> {
    iced_button(
        text(label)
            .size(TEXT)
            .font(fonts::SANS_SEMIBOLD)
            .width(Fill)
            .align_x(Center),
    )
    .width(Shrink)
    .padding([LABEL_PADDING, 14.0])
    .style(|_, status| styles::primary(tokens(), status))
}

/// A toggle that marks a frame: its glyph and fill take the mark's color while
/// the frame has it.
pub(crate) fn mark<'a, Message: 'a>(
    glyph: Text<'a>,
    label: &'a str,
    mark: styles::Mark,
    surface: Surface,
) -> Button<'a, Message> {
    let glyph = glyph
        .size(SMALL)
        .style(move |_| styles::ink(styles::mark_glyph(tokens_on(surface), mark)));
    let content = row![glyph, text(label).size(TEXT)]
        .spacing(6)
        .align_y(Center);
    standard(content, surface)
        .style(move |_, status| styles::mark(tokens_on(surface), mark, status))
}

/// A button with no fill at rest, for an action that supports another.
pub(crate) fn quiet<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Button<'a, Message> {
    iced_button(centered(content))
        .height(height::CONTROL)
        .padding([0.0, 8.0])
        .style(|_, status| styles::quiet(tokens(), false, status))
}

/// A [`quiet`] button around a text of its own color. Under the pointer the text
/// takes full ink like any other, because few colors read on the fill it gets.
/// `label` sets no color itself.
pub(crate) fn quiet_in<'a, Message: 'a>(label: Text<'a>, rest: Color) -> Button<'a, Message> {
    quiet(label).style(move |_, status| styles::quiet_in(tokens(), rest, status))
}

/// A square button carrying one glyph. `selected` marks the state it switches
/// as on.
pub(crate) fn icon<'a, Message: 'a>(glyph: Text<'a>, selected: bool) -> Button<'a, Message> {
    square(glyph.size(GLYPH), height::CONTROL)
        .style(move |_, status| styles::quiet(tokens(), selected, status))
}

/// A square button `side` wide around one glyph, still without a style.
fn square<'a, Message: 'a>(glyph: Text<'a>, side: f32) -> Button<'a, Message> {
    iced_button(container(glyph).center(Fill))
        .width(side)
        .height(side)
        .padding(0)
}

/// Room on either side of an [`on_off`] control's content.
const ON_OFF_PADDING: f32 = 6.0;

/// Room on either side of a [`caption_button`]'s content.
pub(crate) const CAPTION_BUTTON_PADDING: f32 = 3.0;

/// A control inside a caption, in the caption's own ink.
pub(crate) fn caption_button<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    ink: Color,
) -> Button<'a, Message> {
    iced_button(centered(content))
        .padding([0.0, CAPTION_BUTTON_PADDING])
        .style(move |_, status| styles::caption_button(ink, status))
}

/// Takes one entry off a list. Turns red under the pointer.
pub(crate) fn remove<'a, Message: Clone + 'a>(on_press: Message) -> Element<'a, Message> {
    let button = square(icons::remove().size(10), height::CONTROL)
        .style(|_, status| styles::remove(tokens(), status))
        .on_press(on_press);
    tip(button, "Remove", tooltip::Position::Top).into()
}

/// The recessed track holding a group of [`choice`]s.
pub(crate) fn choices<'a, Message: 'a>(
    items: impl IntoIterator<Item = Element<'a, Message>>,
) -> Element<'a, Message> {
    container(Row::with_children(items).spacing(1))
        .padding(2)
        .style(|_| styles::well(tokens()))
        .into()
}

/// One choice inside [`choices`].
pub(crate) fn choice<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    selected: bool,
) -> Button<'a, Message> {
    iced_button(container(content).center(Shrink).center_y(Fill))
        .height(height::CHOICE)
        .padding([0.0, 8.0])
        .style(move |_, status| styles::choice(tokens(), selected, status))
}

/// An on/off control: a check box and its label in one button, because iced's
/// own checkbox cannot show that it is pressed. `on_toggle` of `None` disables
/// it, for a setting that means nothing or cannot change for now.
pub(crate) fn on_off<'a, Message: Clone + 'a>(
    label: impl Into<Element<'a, Message>>,
    is_on: bool,
    on_toggle: Option<Message>,
) -> Button<'a, Message> {
    let mark: Element<'a, Message> = if is_on {
        icons::toggle_on()
            .size(10)
            .style(|_| styles::ink(tokens().sheet))
            .into()
    } else {
        Space::new().into()
    };
    let enabled = on_toggle.is_some();
    let check_box = container(mark)
        .center(CHECK_BOX)
        .style(move |_| styles::check_box(tokens(), is_on, enabled));

    iced_button(centered(
        row![check_box, label.into()].spacing(5).align_y(Center),
    ))
    .height(height::CONTROL)
    .padding([0.0, ON_OFF_PADDING])
    .style(move |_, status| styles::on_off(tokens(), is_on, status))
    .on_press_maybe(on_toggle)
}

/// A one-line text field.
pub(crate) fn field<'a, Message: Clone + 'a>(
    placeholder: &str,
    value: &str,
) -> TextInput<'a, Message> {
    text_input(placeholder, value)
        .size(TEXT)
        .padding(Padding::from([LABEL_PADDING, 8.0]))
        .style(|_, status| styles::field(tokens(), radius::CONTROL.into(), status))
}

/// A text field preceded by a button that opens a menu of ready values, drawn
/// as one control.
pub(crate) fn field_with_menu<'a, Message: Clone + 'a>(
    placeholder: &str,
    value: &str,
    options: Vec<String>,
    on_input: fn(String) -> Message,
) -> Element<'a, Message> {
    const STRIP: f32 = 26.0;
    let right = Radius::default().right(radius::CONTROL);

    // iced opens a menu at its drop-down's own width, so the drop-down spans
    // the whole control and the field covers all of it but the strip.
    let picker = pick_list(options, None::<String>, on_input)
        .placeholder("")
        .handle(pick_list::Handle::None)
        .font(fonts::MONO)
        .text_size(TEXT)
        .padding(Padding::from([LABEL_PADDING, 8.0]))
        .style(|_, status| styles::drop_down(tokens(), status))
        .menu_style(|_| styles::menu(tokens()))
        .width(Fill);
    let chevron = container(
        icons::dropdown_handle()
            .size(10)
            .style(|_| styles::ink(tokens().ink_secondary)),
    )
    .center_x(STRIP)
    .center_y(height::CONTROL);
    let input = field(placeholder, value)
        .on_input(on_input)
        .font(fonts::MONO)
        .style(move |_, status| styles::field(tokens(), right, status));

    iced::widget::stack![picker, chevron, row![Space::new().width(STRIP), input]].into()
}

/// One row of a list the user picks from, taller when its text wraps.
pub(crate) fn list_row<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    selected: bool,
) -> Button<'a, Message> {
    // The empty space holds a row of one line to the full height.
    let content = row![content.into(), Space::new().height(height::ROW)].align_y(Center);
    iced_button(content)
        .width(Fill)
        .padding([0.0, spacing::SM])
        .style(move |_, status| styles::list_row(tokens(), selected, status))
}

/// The small button that folds and unfolds an entry of a tree.
pub(crate) fn fold<'a, Message: 'a>(expanded: bool) -> Button<'a, Message> {
    square(chevron(expanded).size(10), FOLD)
        .style(|_, status| styles::quiet(tokens(), false, status))
}

fn chevron<'a>(expanded: bool) -> Text<'a> {
    if expanded {
        icons::chevron_expanded()
    } else {
        icons::chevron_collapsed()
    }
}

/// The header that folds and unfolds a section of a panel.
pub(crate) fn section_header<'a, Message: 'a>(
    title: &'a str,
    expanded: bool,
) -> Button<'a, Message> {
    let title = text(title).size(TEXT).font(fonts::SANS_SEMIBOLD);
    let content = row![chevron(expanded).size(10), title]
        .spacing(spacing::SM)
        .align_y(Center);

    quiet(content)
        .width(Fill)
        .style(|_, status| styles::quiet_in(tokens(), tokens().ink, status))
}

/// A folded-away part of a section, under one line that opens it.
pub(crate) fn fold_line<'a, Message: Clone + 'a>(
    label: &'a str,
    expanded: bool,
    on_toggle: Message,
    content: impl FnOnce() -> Element<'a, Message>,
) -> Element<'a, Message> {
    let line = row![chevron(expanded).size(10), text(label).size(TEXT)]
        .spacing(spacing::SM)
        .align_y(Center);
    column![
        quiet(line).width(Fill).on_press(on_toggle),
        expanded.then(content)
    ]
    .into()
}

/// A color label to pick: `None` stands for "no label".
pub(crate) fn swatch<'a, Message: 'a>(
    label: Option<ColorLabel>,
    selected: bool,
) -> Button<'a, Message> {
    let square = container(Space::new().width(SWATCH).height(SWATCH))
        .style(move |_| styles::swatch(tokens(), label, selected));
    iced_button(container(square).center(Fill))
        .width(20)
        .height(height::CONTROL)
        .padding(0)
        .style(|_, status| styles::quiet(tokens(), false, status))
}

/// A thin bar filled to `fraction`.
pub(crate) fn progress<'a>(fraction: f32, kind: styles::Progress) -> iced::widget::ProgressBar<'a> {
    progress_bar(0.0..=1.0, fraction)
        .girth(3)
        .style(move |_| styles::progress(tokens(), kind))
}

pub(crate) fn slide<'a, Message: Clone + 'a>(
    range: std::ops::RangeInclusive<u32>,
    value: u32,
    on_change: impl Fn(u32) -> Message + 'a,
) -> Slider<'a, u32, Message> {
    slider(range, value, on_change).style(|_, status| styles::slide(tokens(), status))
}

/// `content` in a scrollable with the kit's thin scrollbar.
pub(crate) fn scroll<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
) -> Scrollable<'a, Message> {
    scrollable(content)
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new().width(6).scroller_width(6),
        ))
        .style(|_, status| styles::scrollbar(tokens(), status))
}

/// A list inside a panel, which scrolls on its own past `max_height`.
pub(crate) fn capped_scroll<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    max_height: f32,
) -> Container<'a, Message> {
    container(scroll(content).spacing(spacing::XS))
        .max_height(max_height)
        .width(Fill)
}

/// Rows `gap` apart in a [`capped_scroll`]. The focus and a press stay with the
/// key of their row when another row is added or removed.
pub(crate) fn keyed_scroll<'a, Key, Message>(
    rows: impl IntoIterator<Item = (Key, Element<'a, Message>)>,
    gap: f32,
    max_height: f32,
) -> Container<'a, Message>
where
    Key: Copy + PartialEq + 'static,
    Message: 'a,
{
    let rows = rows.into_iter().enumerate().map(|(position, (key, row))| {
        let above = if position == 0 { 0.0 } else { gap };
        let row = container(row).padding(iced::padding::top(above));
        (Some(key), row.into())
    });
    // iced takes a row added at the end for one added at the top, and moves the
    // state of all others down, unless the last key changes place. This empty
    // row has the last key. The gaps are in the rows, so it adds none.
    let end = std::iter::once((None, Space::new().into()));
    capped_scroll(keyed_column(rows.chain(end)), max_height)
}

/// `content` with a tooltip that says what it does.
pub(crate) fn tip<'a, Message: 'a>(
    content: impl Into<Element<'a, Message>>,
    label: impl IntoFragment<'a>,
    position: tooltip::Position,
) -> Tooltip<'a, Message> {
    let bubble = container(text(label).size(SMALL))
        .padding([4.0, spacing::SM])
        .style(|_| styles::tooltip(tokens()));
    tooltip(content, bubble, position)
        .gap(4)
        .snap_within_viewport(true)
}
