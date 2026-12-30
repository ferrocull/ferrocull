//! Controlled viewer widget for preview and compare modes.
//!
//! A controlled fork of iced's `Viewer` that emits events instead of mutating internal state,
//! enabling synchronized zoom/pan between multiple panes.
//!
//! iced's own `Viewer` keeps its scale and offset private, so two panes built on it cannot be
//! locked together, nor can the Z toggle set a pane's state outright. Swapping it back in reads as
//! a simplification and silently breaks compare mode's lock. The fork tracks iced's
//! `advanced::Widget` API instead of a stable widget call: check it on every iced upgrade.

use iced::{
    ContentFit, Element, Length, Padding, Point, Radians, Rectangle, Size, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget,
        image::{self, FilterMethod, Image},
        layout, mouse, renderer,
        widget::tree::{self, Tree},
    },
    border,
};

/// Zoom/pan state owned by `Ferrocull`, passed into the widget.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewState {
    /// Size relative to the fitted photo.
    pub scale: f32,
    /// The point of the photo at the centre of its area, each axis from 0 to 1.
    /// It holds whatever the size of the area, which only the widget knows.
    pub center: Point,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            scale: Self::FITTED,
            center: Point::new(0.5, 0.5),
        }
    }
}

impl ViewState {
    const FITTED: f32 = 1.0;
    const MAX_ZOOM: f32 = 8.0;
    /// What one step of the wheel multiplies or divides the scale by.
    const WHEEL_STEP: f32 = 1.25;
    /// Zoom level for Z key toggle (400%).
    const TOGGLE_ZOOM: f32 = 4.0;

    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Zoomed as `Z` does, on the centre of the photo.
    #[must_use]
    pub const fn zoomed() -> Self {
        Self {
            scale: Self::TOGGLE_ZOOM,
            center: Point::new(0.5, 0.5),
        }
    }

    /// The same zoom with `center`, or the nearest point of the photo, in the
    /// middle.
    #[must_use]
    pub const fn centered(self, center: Point) -> Self {
        Self {
            center: Point::new(center.x.clamp(0.0, 1.0), center.y.clamp(0.0, 1.0)),
            ..self
        }
    }

    /// The state after `event`. A fitted photo is always centred.
    #[must_use]
    pub fn after(self, event: Event) -> Self {
        match event {
            Event::Zoomed { direction, cursor } => {
                let scale = match direction {
                    Direction::In => (self.scale * Self::WHEEL_STEP).min(Self::MAX_ZOOM),
                    Direction::Out => (self.scale / Self::WHEEL_STEP).max(Self::FITTED),
                };
                let zoomed = Self { scale, ..self };
                if zoomed.is_fitted() {
                    return Self::new();
                }
                // The point under the cursor is `center + cursor / scale`.
                let closer = 1.0 / self.scale - 1.0 / scale;
                zoomed.centered(self.center + cursor.in_photos() * closer)
            }
            Event::Panned { .. } if self.is_fitted() => self,
            Event::Panned { movement } => {
                self.centered(self.center + movement.in_photos() * (1.0 / self.scale))
            }
        }
    }

    #[must_use]
    pub fn is_fitted(self) -> bool {
        self.scale <= Self::FITTED
    }
}

/// Which way the wheel turned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    In,
    Out,
}

/// A distance on screen, over a photo.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Distance {
    pub pixels: Vector,
    /// The size of the photo when fitted, never zero.
    pub fitted: Size,
}

impl Distance {
    /// As a fraction of the fitted photo.
    fn in_photos(self) -> Vector {
        Vector::new(
            self.pixels.x / self.fitted.width,
            self.pixels.y / self.fitted.height,
        )
    }

    /// The same distance over a photo with these sides, the longer one being 1.
    fn over(self, (width, height): (f32, f32)) -> Self {
        let longer = self.fitted.width.max(self.fitted.height);
        Self {
            fitted: Size::new(width * longer, height * longer),
            ..self
        }
    }
}

/// What the user did in the viewer. iced hands a widget every waiting event
/// before the first message is handled, so an event tells the movement on screen
/// and never a new state or a scale, which would come from an old one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// One step of the wheel, with the cursor's offset from the centre of the
    /// area.
    Zoomed {
        direction: Direction,
        cursor: Distance,
    },
    /// A drag moved the centre by this much.
    Panned { movement: Distance },
}

impl Event {
    /// The same gesture over a photo with these sides, the longer one being 1.
    #[must_use]
    pub fn over(self, sides: (f32, f32)) -> Self {
        match self {
            Self::Zoomed { direction, cursor } => Self::Zoomed {
                direction,
                cursor: cursor.over(sides),
            },
            Self::Panned { movement } => Self::Panned {
                movement: movement.over(sides),
            },
        }
    }
}

/// Internal drag tracking state (not zoom/pan position).
#[derive(Debug, Clone, Copy, Default)]
struct DragState {
    /// Where the cursor was at the last event of the drag in progress.
    last_cursor: Option<Point>,
}

/// A controlled viewer widget that emits events for zoom/pan changes.
///
/// Unlike iced's `Viewer`, this widget doesn't own the zoom/pan state.
/// The caller passes `ViewState` and receives `Event` via callback.
pub struct Viewer<'a, Handle, Message> {
    handle: Handle,
    view_state: ViewState,
    on_change: Box<dyn Fn(Event) -> Message + 'a>,
    safe_area: Padding,
    width: Length,
    height: Length,
    filter_method: FilterMethod,
    content_fit: ContentFit,
}

impl<'a, Handle, Message> Viewer<'a, Handle, Message> {
    pub fn new<F>(handle: impl Into<Handle>, view_state: ViewState, on_change: F) -> Self
    where
        F: Fn(Event) -> Message + 'a,
    {
        Self {
            handle: handle.into(),
            view_state,
            on_change: Box::new(on_change),
            safe_area: Padding::ZERO,
            width: Length::Shrink,
            height: Length::Shrink,
            filter_method: FilterMethod::default(),
            content_fit: ContentFit::default(),
        }
    }

    #[must_use]
    pub const fn filter_method(mut self, filter_method: FilterMethod) -> Self {
        self.filter_method = filter_method;
        self
    }

    #[must_use]
    pub const fn content_fit(mut self, content_fit: ContentFit) -> Self {
        self.content_fit = content_fit;
        self
    }

    /// What to keep free around the image while it is fitted. Zoomed in, the image
    /// covers it like the rest of the widget.
    #[must_use]
    pub fn safe_area(mut self, padding: Padding) -> Self {
        self.safe_area = padding;
        self
    }

    #[must_use]
    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    #[must_use]
    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.height = height.into();
        self
    }
}

impl<Handle, Message> Viewer<'_, Handle, Message> {
    /// The size the photo takes in `area` at `scale`.
    #[expect(
        clippy::cast_precision_loss,
        reason = "image dimensions are typically well within f32 precision"
    )]
    fn photo_size<Renderer>(&self, renderer: &Renderer, area: Size, scale: f32) -> Size
    where
        Renderer: image::Renderer<Handle = Handle>,
    {
        let size = renderer.measure_image(&self.handle).unwrap_or_default();
        let fitted = self
            .content_fit
            .fit(Size::new(size.width as f32, size.height as f32), area);
        Size::new(fitted.width * scale, fitted.height * scale)
    }
}

impl<Message, Theme, Renderer, Handle> Widget<Message, Theme, Renderer>
    for Viewer<'_, Handle, Message>
where
    Renderer: image::Renderer<Handle = Handle>,
    Handle: Clone,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<DragState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(DragState::default())
    }

    fn size(&self) -> Size<Length> {
        Size {
            width: self.width,
            height: self.height,
        }
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "image dimensions are typically well within f32 precision"
    )]
    fn layout(
        &mut self,
        _tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let image_size = renderer.measure_image(&self.handle).unwrap_or_default();
        let image_size = Size::new(image_size.width as f32, image_size.height as f32);
        let raw_size = limits.resolve(self.width, self.height, image_size);
        let full_size = self.content_fit.fit(image_size, raw_size);

        let final_size = Size {
            width: match self.width {
                Length::Shrink => f32::min(raw_size.width, full_size.width),
                _ => raw_size.width,
            },
            height: match self.height {
                Length::Shrink => f32::min(raw_size.height, full_size.height),
                _ => raw_size.height,
            },
        };

        layout::Node::new(final_size)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &iced::Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let area = fitted_area(bounds, self.safe_area);
        let drag_state = tree.state.downcast_mut::<DragState>();

        match event {
            iced::Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let Some(cursor_position) = cursor.position_over(bounds) else {
                    return;
                };

                let y = match *delta {
                    mouse::ScrollDelta::Lines { y, .. } | mouse::ScrollDelta::Pixels { y, .. } => y,
                };

                let direction = if y > 0.0 {
                    Some(Direction::In)
                } else if y < 0.0 {
                    Some(Direction::Out)
                } else {
                    None
                };
                let fitted = self.photo_size(renderer, area.size(), ViewState::FITTED);
                if let Some(direction) = direction
                    && let Some(from_center) = distance(fitted, cursor_position - area.center())
                {
                    shell.publish((self.on_change)(Event::Zoomed {
                        direction,
                        cursor: from_center,
                    }));
                }

                shell.request_redraw();
                shell.capture_event();
            }
            iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let Some(cursor_position) = cursor.position_over(bounds) else {
                    return;
                };

                drag_state.last_cursor = Some(cursor_position);

                shell.capture_event();
            }
            iced::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                drag_state.last_cursor = None;
            }
            iced::Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(last) = drag_state.last_cursor {
                    drag_state.last_cursor = Some(*position);
                    let fitted = self.photo_size(renderer, area.size(), ViewState::FITTED);
                    if let Some(movement) = distance(fitted, last - *position) {
                        shell.publish((self.on_change)(Event::Panned { movement }));
                    }
                    shell.request_redraw();
                    shell.capture_event();
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let drag_state = tree.state.downcast_ref::<DragState>();
        let bounds = layout.bounds();
        let is_mouse_over = cursor.is_over(bounds);

        if drag_state.last_cursor.is_some() {
            mouse::Interaction::Grabbing
        } else if is_mouse_over {
            mouse::Interaction::Grab
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let area = fitted_area(bounds, self.safe_area);

        let ViewState { scale, center } = self.view_state;
        let size = self.photo_size(renderer, area.size(), scale);
        let top_left = area.center() - Vector::new(center.x * size.width, center.y * size.height);

        renderer.with_layer(bounds, |renderer| {
            renderer.draw_image(
                Image {
                    handle: self.handle.clone(),
                    border_radius: border::Radius::default(),
                    filter_method: self.filter_method,
                    rotation: Radians(0.0),
                    opacity: 1.0,
                    snap: true,
                },
                Rectangle::new(top_left, size),
                *viewport,
            );
        });
    }
}

/// The part of `bounds` a fitted image takes.
fn fitted_area(bounds: Rectangle, safe_area: Padding) -> Rectangle {
    Rectangle {
        x: bounds.x + safe_area.left,
        y: bounds.y + safe_area.top,
        width: (bounds.width - safe_area.left - safe_area.right).max(0.0),
        height: (bounds.height - safe_area.top - safe_area.bottom).max(0.0),
    }
}

/// `pixels` over a photo that is `fitted` at this size. A window too small for the
/// photo draws nothing to measure against.
fn distance(fitted: Size, pixels: Vector) -> Option<Distance> {
    (fitted.width > 0.0 && fitted.height > 0.0).then_some(Distance { pixels, fitted })
}

impl<'a, Message, Theme, Renderer, Handle> From<Viewer<'a, Handle, Message>>
    for Element<'a, Message, Theme, Renderer>
where
    Renderer: 'a + image::Renderer<Handle = Handle>,
    Message: 'a,
    Handle: Clone + 'a,
{
    fn from(viewer: Viewer<'a, Handle, Message>) -> Self {
        Self::new(viewer)
    }
}

#[cfg(test)]
mod tests {
    use iced::{Color, Length::Fill, Point, Size, Vector, advanced::image::FilterMethod, mouse};

    use super::{Direction, Distance, Event, ViewState, Viewer};
    use crate::headless;

    const RED: [u8; 4] = [255, 0, 0, 255];

    fn zoomed(scale: f32, x: f32, y: f32) -> ViewState {
        ViewState {
            scale,
            center: Point::new(x, y),
        }
    }

    /// A blue photo with one red pixel at `red`.
    fn photo(width: u32, height: u32, red: (u32, u32)) -> iced::widget::image::Handle {
        let mut pixels = [0, 0, 255, 255].repeat((width * height) as usize);
        let start = ((red.1 * width + red.0) * 4) as usize;
        pixels[start..start + 4].copy_from_slice(&RED);
        iced::widget::image::Handle::from_rgba(width, height, pixels)
    }

    fn viewer(
        handle: &iced::widget::image::Handle,
        state: ViewState,
    ) -> Viewer<'static, iced::widget::image::Handle, Event> {
        Viewer::new(handle.clone(), state, |event| event)
            .width(Fill)
            .height(Fill)
    }

    /// A distance over a square photo, as a fraction of it when fitted.
    const fn over_square(x: f32, y: f32) -> Distance {
        Distance {
            pixels: Vector::new(x, y),
            fitted: Size::new(1.0, 1.0),
        }
    }

    fn assert_near(actual: Point, expected: Point) {
        assert!(
            actual.distance(expected) < 1e-4,
            "{actual:?} is not {expected:?}"
        );
    }

    /// The photo point `cursor` away from the centre of the area.
    fn under(state: ViewState, cursor: Vector) -> Point {
        state.center + cursor * (1.0 / state.scale)
    }

    #[test]
    fn a_wheel_step_keeps_the_point_under_the_cursor() {
        let cursor = Vector::new(0.25, 0.0);
        let step = |direction| Event::Zoomed {
            direction,
            cursor: over_square(0.25, 0.0),
        };
        let zoomed_in = ViewState::new().after(step(Direction::In));
        assert_eq!(zoomed_in.scale, 1.25);
        assert_near(zoomed_in.center, Point::new(0.55, 0.5));
        assert_near(under(zoomed_in, cursor), Point::new(0.75, 0.5));

        assert_eq!(zoomed_in.after(step(Direction::Out)), ViewState::new());
    }

    #[test]
    fn the_wheel_stops_at_the_largest_zoom() {
        let step = Event::Zoomed {
            direction: Direction::In,
            cursor: over_square(0.0, 0.0),
        };
        assert_eq!(zoomed(7.0, 0.5, 0.5).after(step).scale, 8.0);
    }

    #[test]
    fn the_centre_stays_on_the_photo() {
        let pan = Event::Panned {
            movement: over_square(0.8, 0.0),
        };
        assert_eq!(zoomed(4.0, 0.95, 0.5).after(pan), zoomed(4.0, 1.0, 0.5));
        assert_eq!(ViewState::new().after(pan), ViewState::new());
    }

    /// Both steps reach the widget before the app handles the first message.
    #[test]
    fn two_wheel_steps_handled_together_keep_the_point_under_the_cursor() {
        let cursor = Point::new(675.0, 300.0);
        let wheel = mouse::Event::WheelScrolled {
            delta: mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 },
        };
        let events = headless::feed(
            &headless::renderer(),
            viewer(&photo(90, 60, (0, 0)), ViewState::new()),
            Size::new(900.0, 600.0),
            [mouse::Event::CursorMoved { position: cursor }, wheel, wheel],
        );
        let state = events.into_iter().fold(ViewState::new(), ViewState::after);
        assert_eq!(state.scale, 1.5625);
        assert_near(under(state, Vector::new(0.25, 0.0)), Point::new(0.75, 0.5));
    }

    /// Both reach the widget before the app handles the first message.
    #[test]
    fn a_drag_handled_with_a_wheel_step_moves_the_photo_with_the_cursor() {
        let middle = Point::new(450.0, 300.0);
        let events = headless::feed(
            &headless::renderer(),
            viewer(&photo(90, 60, (0, 0)), zoomed(4.0, 0.5, 0.5)),
            Size::new(900.0, 600.0),
            [
                mouse::Event::CursorMoved { position: middle },
                mouse::Event::ButtonPressed(mouse::Button::Left),
                mouse::Event::WheelScrolled {
                    delta: mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 },
                },
                mouse::Event::CursorMoved {
                    position: Point::new(360.0, 300.0),
                },
            ],
        );
        let state = events
            .into_iter()
            .fold(zoomed(4.0, 0.5, 0.5), ViewState::after);
        // 90 pixels of a photo 4500 pixels wide.
        assert_near(state.center, Point::new(0.52, 0.5));
    }

    #[test]
    fn a_drag_publishes_every_movement_once() {
        let at = |x| mouse::Event::CursorMoved {
            position: Point::new(x, 300.0),
        };
        let events = headless::feed(
            &headless::renderer(),
            viewer(&photo(90, 60, (0, 0)), zoomed(4.0, 0.5, 0.5)),
            Size::new(900.0, 600.0),
            [
                at(800.0),
                mouse::Event::ButtonPressed(mouse::Button::Left),
                at(700.0),
                at(440.0),
                mouse::Event::ButtonReleased(mouse::Button::Left),
                at(100.0),
            ],
        );
        assert_eq!(events.len(), 2);
        let state = events
            .into_iter()
            .fold(zoomed(4.0, 0.5, 0.5), ViewState::after);
        assert_near(state.center, Point::new(0.6, 0.5));
    }

    /// The colour of the pixel at `at` of an area of `size`. The software renderer
    /// places an image on a multiple of its scale, so the centres in these tests
    /// are points of the red pixel that put the photo on one.
    fn drawn(
        handle: &iced::widget::image::Handle,
        state: ViewState,
        size: Size,
        at: (usize, usize),
    ) -> [u8; 4] {
        let mut renderer = headless::renderer();
        let viewer = viewer(handle, state).filter_method(FilterMethod::Nearest);
        headless::pixels(&mut renderer, viewer, size, Color::BLACK)(at.0, at.1)
    }

    #[test]
    fn the_centre_is_drawn_in_the_middle_of_the_area() {
        let size = Size::new(300.0, 200.0);
        let handle = photo(30, 20, (6, 5));
        let on_red = zoomed(4.0, 6.75 / 30.0, 5.5 / 20.0);
        assert_eq!(drawn(&handle, on_red, size, (150, 100)), RED);
        assert_eq!(drawn(&handle, ViewState::new(), size, (65, 55)), RED);
    }

    /// In a wide, low area a zoomed portrait is still narrower than the area.
    #[test]
    fn any_point_of_a_portrait_reaches_the_middle_of_a_low_area() {
        let handle = photo(10, 15, (2, 7));
        let on_red = zoomed(4.0, 2.74 / 10.0, 7.88 / 15.0);
        let size = Size::new(600.0, 60.0);
        assert_eq!(drawn(&handle, on_red, size, (300, 30)), RED);
    }
}
