//! Bundled typefaces: IBM Plex Sans for UI text, IBM Plex Mono for content
//! the user reads character-by-character (rename patterns, filename previews,
//! key caps). Static instances, registered at boot in `run()`.
//!
//! Plex ships tabular figures and the mono's marked zero as font defaults,
//! which is required here: iced 0.14 passes no OpenType features to the
//! shaper, so only default behavior is reachable.

use iced::{Font, font::Weight};

pub(crate) const SANS: Font = Font::with_name("IBM Plex Sans");
pub(crate) const SANS_SEMIBOLD: Font = Font {
    weight: Weight::Semibold,
    ..SANS
};
pub(crate) const MONO: Font = Font::with_name("IBM Plex Mono");

const SANS_REGULAR_BYTES: &[u8] = include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf");
const SANS_SEMIBOLD_BYTES: &[u8] = include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf");
const MONO_REGULAR_BYTES: &[u8] = include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf");
const MONO_SEMIBOLD_BYTES: &[u8] = include_bytes!("../assets/fonts/IBMPlexMono-SemiBold.ttf");

/// Everything the app loads at boot, icons included.
pub(crate) const ALL: [&[u8]; 5] = [
    SANS_REGULAR_BYTES,
    SANS_SEMIBOLD_BYTES,
    MONO_REGULAR_BYTES,
    MONO_SEMIBOLD_BYTES,
    iced_fonts::BOOTSTRAP_FONT_BYTES,
];
