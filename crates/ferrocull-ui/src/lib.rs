//! The iced user interface, structured as The Elm Architecture.
//!
//! Owns the application state, its messages and update logic, and every view
//! that renders it.

mod app;
pub(crate) mod fonts;
#[cfg(test)]
pub(crate) mod headless;
pub(crate) mod icons;
pub(crate) mod kit;
pub(crate) mod media_view;
pub(crate) mod messages;
pub(crate) mod motion;
pub(crate) mod styles;
pub(crate) mod theme;
pub(crate) mod undo;
pub(crate) mod views;
pub(crate) mod widgets;
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the preview starts to use it in the next change")
)]
pub(crate) mod zoom;

pub use app::run;
pub use iced::Result;
