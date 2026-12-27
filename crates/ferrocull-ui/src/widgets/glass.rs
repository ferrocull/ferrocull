//! A glass surface: a rounded sheet that shows a blurred, muted trace of what
//! lies beneath it.
//!
//! The software renderer cannot blur, and neither can a window whose platform
//! gives no copy of its frame. Both draw the same sheet solid.

mod frost;

use frost::{Frost, Step};
use iced::{
    Border, Color, Element, Event, Length, Rectangle, Renderer, Shadow, Size, Theme, Vector,
    advanced::{
        Clipboard, Layout, Shell, Widget, layout, mouse, overlay,
        renderer::{self, Quad, Renderer as _},
        widget::{Operation, tree::Tree},
    },
};
use iced_wgpu::primitive::Renderer as _;

/// Every glass surface a window can show. Each keeps a copy of what is behind
/// it, so two that show at once are two different panes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Pane {
    Toolbar,
    StatusBar,
    Popover,
    PreviewPosition,
    PreviewName,
    PreviewClose,
    PreviewControls,
    Dialog,
}

/// What a glass surface is made of.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Material {
    /// The color it has where it cannot blur, and leans toward where it can.
    pub(crate) tint: Color,
    /// How much of the tint covers the backdrop, from 0 to 1.
    pub(crate) cover: f32,
    /// The lightest the backdrop gets under a dark surface, the darkest under a
    /// light one.
    pub(crate) limit: f32,
    pub(crate) is_light: bool,
    /// How much of the backdrop's color is left, from 0 to 1.
    pub(crate) saturation: f32,
    pub(crate) radius: f32,
    /// Cast straight down: its sideways offset is not drawn.
    pub(crate) shadow: Shadow,
}

/// `content` on a sheet of glass.
pub(crate) struct Glass<'a, Message> {
    pane: Pane,
    content: Element<'a, Message>,
    material: Material,
    ink: Color,
    shown: f32,
}

impl<'a, Message> Glass<'a, Message> {
    /// Text that sets no color of its own takes `ink`.
    pub(crate) fn new(
        pane: Pane,
        material: Material,
        ink: Color,
        content: impl Into<Element<'a, Message>>,
    ) -> Self {
        Self {
            pane,
            content: content.into(),
            material,
            ink,
            shown: 1.0,
        }
    }

    /// How far the surface and its content have faded in, from 0 to 1.
    #[must_use]
    pub(crate) fn shown(mut self, shown: f32) -> Self {
        self.shown = shown;
        self
    }

    fn frost(&self, step: Step) -> Frost {
        Frost {
            pane: self.pane,
            step,
            material: self.material,
            inset: self.reach(),
            shown: self.shown,
        }
    }

    /// How far the shadow reaches past the surface.
    fn reach(&self) -> f32 {
        self.material.shadow.blur_radius + self.material.shadow.offset.y
    }

    fn draw_step(&self, renderer: &mut Renderer, bounds: Rectangle, step: Step) {
        let area = bounds.expand(self.reach());
        renderer.with_layer(area, |renderer| match renderer {
            Renderer::Primary(renderer) => renderer.draw_primitive(area, self.frost(step)),
            Renderer::Secondary(renderer) => {
                if step == Step::Surface {
                    renderer.fill_quad(
                        Quad {
                            bounds,
                            border: Border {
                                radius: self.material.radius.into(),
                                ..Border::default()
                            },
                            shadow: self.material.shadow,
                            snap: true,
                        },
                        self.material.tint,
                    );
                }
            }
        });
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Glass<'_, Message> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    /// The renderer draws each layer's shapes before its text, so the surface,
    /// the content and the veil each take a layer of their own.
    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        self.draw_step(renderer, bounds, Step::Surface);
        renderer.with_layer(bounds, |renderer| {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                &renderer::Style {
                    text_color: self.ink,
                },
                layout,
                cursor,
                viewport,
            );
        });
        if self.shown < 1.0 {
            self.draw_step(renderer, bounds, Step::Veil);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: 'a> From<Glass<'a, Message>> for Element<'a, Message> {
    fn from(glass: Glass<'a, Message>) -> Self {
        Self::new(glass)
    }
}
