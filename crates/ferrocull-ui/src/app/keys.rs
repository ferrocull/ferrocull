//! Keyboard shortcuts. Each one names the exact modifiers it needs, so a chord
//! that is not listed does nothing. Esc alone ignores them: it closes things,
//! and must do so whatever is held.
//!
//! `AltGr` with an arrow, F1 or another named key still acts as the bare key:
//! where it is not Option, the press reports no modifier that would tell.

use std::path::PathBuf;

use ferrocull_core::ColorLabel;
use iced::keyboard::{Key, Modifiers, key::Named};

use super::{Ferrocull, Modal, ViewMode};
use crate::messages::{Message, Panel, Step, compare, grid, preview, settings};

const COMMAND_SHIFT: Modifiers = Modifiers::COMMAND.union(Modifiers::SHIFT);

/// How `AltGr` arrives when it types a character. macOS types with Option.
/// Windows usually reports no modifier for it, but can report Ctrl+Alt. Linux
/// never reports one, so there is nothing to set aside.
const ALT_GR: Modifiers = if cfg!(target_os = "macos") {
    Modifiers::ALT
} else if cfg!(target_os = "windows") {
    Modifiers::CTRL.union(Modifiers::ALT)
} else {
    Modifiers::NONE
};

/// The system's Help chord, which only macOS has: Cmd+Shift+/.
const SYSTEM_HELP: Option<Modifiers> = if cfg!(target_os = "macos") {
    Some(COMMAND_SHIFT)
} else {
    None
};

impl Ferrocull {
    /// The step a key asks for from control to control. On a menu or a dialog the
    /// arrows step too, having no photograph to move to, but not a keypad digit.
    pub(super) fn step(&self, key: &Key, modified_key: &Key, modifiers: Modifiers) -> Option<Step> {
        let Key::Named(key) = keypad_digit(key, modified_key, modifiers).unwrap_or(key) else {
            return None;
        };
        let on_surface = self.modal.is_some() || self.popover.is_some();
        match (key, modifiers) {
            _ if !on_surface && !matches!(self.view_mode, ViewMode::Grid) => None,
            (Named::Tab, Modifiers::NONE) => Some(Step::Next),
            (Named::Tab, Modifiers::SHIFT) => Some(Step::Previous),
            _ if !on_surface || !modifiers.is_empty() => None,
            (Named::ArrowRight | Named::ArrowDown, _) => Some(Step::Next),
            (Named::ArrowLeft | Named::ArrowUp, _) => Some(Step::Previous),
            _ => None,
        }
    }

    pub(super) fn handle_key_press(
        &mut self,
        key: &Key,
        modified_key: &Key,
        modifiers: Modifiers,
    ) -> Vec<Message> {
        // A modal swallows every global shortcut so grid/rating keys can't fire
        // behind the scrim. Esc dismisses any modal; the shortcut overlay also
        // closes on the keys that toggle it.
        if let Some(ref modal) = self.modal {
            let closes = match modal {
                Modal::Shortcuts => {
                    matches!(key, Key::Named(Named::Escape))
                        || toggles_shortcuts(key, modified_key, modifiers, SYSTEM_HELP)
                }
                Modal::Settings(_) | Modal::IngestFailures => {
                    matches!(key, Key::Named(Named::Escape))
                }
            };
            if closes {
                self.modal = None;
            }
            return Vec::new();
        }

        // An open menu holds the keyboard too: it covers cards, and a mark must
        // not land on a frame it hides.
        if self.popover.is_some() {
            return if matches!(key, Key::Named(Named::Escape)) {
                vec![Message::PopoverShown(None)]
            } else {
                Vec::new()
            };
        }

        if toggles_shortcuts(key, modified_key, modifiers, SYSTEM_HELP) {
            return vec![Message::ToggleShortcuts];
        }

        let key = keypad_digit(key, modified_key, modifiers).unwrap_or(key);
        match key {
            Key::Named(named) => self.handle_named_key(*named, modifiers),
            Key::Character(c) => self.handle_character_key(key, c, modified_key, modifiers),
            Key::Unidentified => Vec::new(),
        }
    }

    fn handle_named_key(&mut self, key: Named, modifiers: Modifiers) -> Vec<Message> {
        let message = match (&self.view_mode, modifiers, key) {
            (ViewMode::Grid, Modifiers::SHIFT, Named::ArrowRight) => {
                Message::Grid(grid::Message::ExtendFocus(grid::Direction::Right))
            }
            (ViewMode::Grid, Modifiers::SHIFT, Named::ArrowLeft) => {
                Message::Grid(grid::Message::ExtendFocus(grid::Direction::Left))
            }
            (ViewMode::Grid, Modifiers::SHIFT, Named::ArrowDown) => {
                Message::Grid(grid::Message::ExtendFocus(grid::Direction::Down))
            }
            (ViewMode::Grid, Modifiers::SHIFT, Named::ArrowUp) => {
                Message::Grid(grid::Message::ExtendFocus(grid::Direction::Up))
            }
            (ViewMode::Grid, Modifiers::NONE, Named::ArrowRight) => {
                Message::Grid(grid::Message::FocusNext)
            }
            (ViewMode::Grid, Modifiers::NONE, Named::ArrowLeft) => {
                Message::Grid(grid::Message::FocusPrev)
            }
            (ViewMode::Grid, Modifiers::NONE, Named::ArrowDown) => {
                Message::Grid(grid::Message::FocusDown)
            }
            (ViewMode::Grid, Modifiers::NONE, Named::ArrowUp) => {
                Message::Grid(grid::Message::FocusUp)
            }
            (ViewMode::Grid, Modifiers::NONE, Named::PageDown) => {
                Message::Grid(grid::Message::FocusPageDown)
            }
            (ViewMode::Grid, Modifiers::NONE, Named::PageUp) => {
                Message::Grid(grid::Message::FocusPageUp)
            }
            (ViewMode::Grid, Modifiers::NONE, Named::Home) => {
                Message::Grid(grid::Message::FocusHome)
            }
            (ViewMode::Grid, Modifiers::NONE, Named::End) => Message::Grid(grid::Message::FocusEnd),
            (ViewMode::Grid, Modifiers::NONE | Modifiers::SHIFT, Named::Space)
            | (ViewMode::Grid, Modifiers::NONE, Named::Enter) => {
                let Some(idx) = self.focused_index else {
                    return Vec::new();
                };
                Message::Grid(grid::Message::OpenPreview(idx))
            }
            (ViewMode::Grid, _, Named::Escape) => {
                self.focused_index = None;
                return Vec::new();
            }

            (ViewMode::Preview(_), Modifiers::NONE, Named::ArrowRight | Named::ArrowDown) => {
                Message::Preview(preview::Message::Next)
            }
            (ViewMode::Preview(_), Modifiers::NONE, Named::ArrowLeft | Named::ArrowUp) => {
                Message::Preview(preview::Message::Prev)
            }
            (ViewMode::Preview(_), _, Named::Escape) => Message::Preview(preview::Message::Close),

            // Arrows always move the candidate pane; the select stays as the
            // reference.
            (ViewMode::Compare(_), Modifiers::NONE, Named::ArrowRight | Named::ArrowDown) => {
                Message::Compare(compare::Message::CandidateNext)
            }
            (ViewMode::Compare(_), Modifiers::NONE, Named::ArrowLeft | Named::ArrowUp) => {
                Message::Compare(compare::Message::CandidatePrev)
            }
            (ViewMode::Compare(cmp), Modifiers::NONE | Modifiers::SHIFT, Named::Tab) => {
                let other_pane = match cmp.active_pane {
                    compare::Pane::Select => compare::Pane::Candidate,
                    compare::Pane::Candidate => compare::Pane::Select,
                };
                Message::Compare(compare::Message::ActivePaneChanged(other_pane))
            }
            (ViewMode::Compare(_), _, Named::Escape) => Message::Compare(compare::Message::Exit),

            _ => return Vec::new(),
        };
        vec![message]
    }

    fn handle_character_key(
        &self,
        key: &Key,
        c: &str,
        modified_key: &Key,
        modifiers: Modifiers,
    ) -> Vec<Message> {
        let Some(letter) = c.chars().next().map(|ch| ch.to_ascii_lowercase()) else {
            return Vec::new();
        };
        let typed = match modified_key {
            Key::Character(m) => m.chars().next(),
            _ => None,
        };

        // Digits and +/- are matched on what the press typed, not on the base
        // key: classic AZERTY puts digits behind Shift, 6 and 8 on the '-' and
        // '_' keys. On QWERTY Shift+1 types '!', which is no digit, so it falls
        // through to the letters below.
        match (
            chord_beyond_typing(key, modified_key, modifiers, ALT_GR),
            typed,
        ) {
            // Photo Mechanic tags with and without Cmd / Ctrl.
            (Modifiers::NONE | Modifiers::COMMAND, Some('+' | '=')) => {
                return self.action_on_target(grid::Message::FileTagged, false);
            }
            (Modifiers::NONE | Modifiers::COMMAND, Some('-' | '_')) => {
                return self.action_on_target(grid::Message::FileUntagged, false);
            }
            _ => {}
        }
        // Digits do not set AltGr aside: Ctrl+Alt+digit selects by rating in
        // Photo Mechanic, which Ferrocull cannot do yet, so it must stay unused.
        match (modifiers.difference(Modifiers::SHIFT), typed) {
            // Cmd+0-7 (Mac) / Ctrl+0-7 (Win/Linux): color label
            (Modifiers::COMMAND, Some(digit @ '0'..='7')) => {
                let label = ColorLabel::try_from(digit as u8 - b'0').ok();
                return self
                    .action_on_target(|path| grid::Message::FileColorLabelSet(path, label), false);
            }
            // 0-5: star rating, a deliberate divergence from Photo Mechanic,
            // where unmodified digits set the color class (Ferrocull matches
            // PM shortcuts; this is one of the exceptions recorded in
            // docs/solutions/conventions/photo-mechanic-vocabulary-and-shortcuts.md).
            // Control+0-5 is Photo Mechanic's own star rating on a Mac.
            (chord, Some(digit @ '0'..='5'))
                if chord == Modifiers::NONE
                    || (cfg!(target_os = "macos") && chord == Modifiers::CTRL) =>
            {
                #[expect(
                    clippy::cast_possible_wrap,
                    reason = "'0'..='5' yields 0..=5, well within i8 range"
                )]
                let rating = (digit as u8 - b'0') as i8;
                return self
                    .action_on_target(|path| grid::Message::FileRated(path, rating), rating > 0);
            }
            _ => {}
        }

        // AltGr+T is not T, nor AltGr+Ctrl+A Ctrl+A. Linux and Windows report no
        // modifier for AltGr, so only the typed character tells. On a Mac Option
        // is reported, and Cmd may change the letter a layout types.
        let types_its_letter = cfg!(target_os = "macos")
            || typed.and_then(|ch| ch.to_lowercase().next()) == Some(letter);
        if !types_its_letter {
            return Vec::new();
        }
        match modifiers {
            Modifiers::NONE => self.handle_unmodified_char(letter),
            // Photo Mechanic's Ingest. The full-screen views cover the panel.
            Modifiers::COMMAND if letter == 'g' => match self.view_mode {
                ViewMode::Grid => vec![Message::TogglePanel(Panel::Right)],
                ViewMode::Compare(_) | ViewMode::Preview(_) => Vec::new(),
            },
            _ => handle_command_chord(letter, modifiers),
        }
    }

    fn handle_unmodified_char(&self, letter: char) -> Vec<Message> {
        let message = match (&self.view_mode, letter) {
            // T: tag toggle (selection toggle, Photo Mechanic convention)
            (_, 't') => return self.action_on_target(grid::Message::FileTagToggled, false),
            (_, 'x') => return self.action_on_target(grid::Message::RejectFile, true),

            // Compare mode keys (Photo Mechanic conventions)
            (_, 'h') if self.target_index().is_some() => {
                Message::Compare(compare::Message::EnterHorizontal)
            }
            (_, 'v') if self.target_index().is_some() => {
                Message::Compare(compare::Message::EnterVertical)
            }
            (ViewMode::Compare(_), 'o') => Message::Compare(compare::Message::Exit),
            (ViewMode::Compare(_), 'g') => Message::Compare(compare::Message::Promote),
            (ViewMode::Compare(_), 'l') => Message::Compare(compare::Message::ToggleSyncZoom),
            (ViewMode::Compare(_), 'z') => Message::Compare(compare::Message::ResetZoom),
            (ViewMode::Preview(_), 'z') => Message::Preview(preview::Message::ResetZoom),
            // I: Photo Mechanic's Info binding, here the info strip.
            (ViewMode::Compare(_) | ViewMode::Preview(_), 'i') => Message::ToggleInfoStrip,

            // B: toggle collapse/expand of the burst the cursor sits on: the
            // focused card in the grid, the shown frame in the preview.
            (ViewMode::Preview(_), 'b') => Message::Preview(preview::Message::ToggleBurst),
            (ViewMode::Grid, 'b') => Message::Grid(grid::Message::ToggleFocusedBurst),

            _ => return Vec::new(),
        };
        vec![message]
    }

    /// The frame rating, labelling, tagging and rejecting act on: the one a
    /// full-screen view shows (compare's active pane), else the focused card.
    fn target_index(&self) -> Option<usize> {
        match &self.view_mode {
            ViewMode::Compare(cmp) => Some(match cmp.active_pane {
                compare::Pane::Select => cmp.select_index,
                compare::Pane::Candidate => cmp.candidate_index,
            }),
            ViewMode::Preview(p) => Some(p.index),
            ViewMode::Grid => self.focused_index,
        }
    }

    /// Apply an action to the target frame, optionally advancing to the next.
    fn action_on_target(
        &self,
        make_msg: impl FnOnce(PathBuf) -> grid::Message,
        advance: bool,
    ) -> Vec<Message> {
        let Some(idx) = self.target_index() else {
            return Vec::new();
        };
        let action = Message::Grid(make_msg(self.media.item(idx).path.clone()));

        if advance && let Some(next_idx) = self.adjacent_index(idx, true) {
            let advance_msg = match self.view_mode {
                ViewMode::Compare(_) => {
                    Message::Compare(compare::Message::CandidateNavigateTo(next_idx))
                }
                ViewMode::Preview(_) => Message::Preview(preview::Message::NavigateTo(next_idx)),
                ViewMode::Grid => Message::Grid(grid::Message::FocusOn(next_idx)),
            };
            vec![action, advance_msg]
        } else {
            vec![action]
        }
    }
}

/// The digit a keypad key types with `NumLock` on. Linux and Windows still
/// report the key it is with `NumLock` off as its base key: End for 1, and on
/// Linux no known key for 5. macOS reports the digit as both.
///
/// Shift keeps the base key: some Linux keymaps type the digit for Shift with
/// `NumLock` off, and that press must go on moving the focus.
fn keypad_digit<'a>(key: &Key, modified_key: &'a Key, modifiers: Modifiers) -> Option<&'a Key> {
    match (key, modified_key) {
        (Key::Named(_) | Key::Unidentified, Key::Character(typed))
            if !modifiers.shift() && typed.starts_with(|ch: char| ch.is_ascii_digit()) =>
        {
            Some(modified_key)
        }
        _ => None,
    }
}

/// Whether the press opens or closes the shortcut overlay: `?`, F1, Shift+F1 or
/// the `system_help` chord.
fn toggles_shortcuts(
    key: &Key,
    modified_key: &Key,
    modifiers: Modifiers,
    system_help: Option<Modifiers>,
) -> bool {
    match (key, modified_key) {
        (Key::Named(Named::F1), _) => matches!(modifiers, Modifiers::NONE | Modifiers::SHIFT),
        // `?` is matched on the modified key: it lives on a different physical
        // key per layout (Shift+/ on QWERTY, Shift+, on AZERTY, ...), and only
        // the modified key resolves what the press actually typed.
        (_, Key::Character(typed)) if typed == "?" => {
            chord_beyond_typing(key, modified_key, modifiers, ALT_GR) == Modifiers::NONE
                || system_help == Some(modifiers)
        }
        // In case Cmd keeps Shift from changing the character, a key that is `/`
        // without Shift counts too, the keypad's included. AZERTY types `/`
        // with Shift on another key, which does not.
        (Key::Character(base), Key::Character(typed)) if base == "/" && typed == "/" => {
            system_help == Some(modifiers)
        }
        _ => false,
    }
}

/// The modifiers held beyond those that typed the character. Shift only picks
/// the character. `alt_gr` counts as typing when it is all that is held and the
/// press typed something else than its base key.
fn chord_beyond_typing(
    key: &Key,
    modified_key: &Key,
    modifiers: Modifiers,
    alt_gr: Modifiers,
) -> Modifiers {
    let chord = modifiers.difference(Modifiers::SHIFT);
    if chord == alt_gr && modified_key != key {
        Modifiers::NONE
    } else {
        chord
    }
}

/// Cmd (Mac) / Ctrl (Win/Linux) chords, the same in every view mode.
fn handle_command_chord(letter: char, modifiers: Modifiers) -> Vec<Message> {
    let message = match (modifiers, letter) {
        (Modifiers::COMMAND, 'a') => Message::Grid(grid::Message::TagAll),
        (Modifiers::COMMAND, 'd') => Message::Grid(grid::Message::UntagAll),
        (Modifiers::COMMAND, 'z') => Message::Grid(grid::Message::Undo),
        (COMMAND_SHIFT, 'z') | (Modifiers::COMMAND, 'y') => Message::Grid(grid::Message::Redo),
        (Modifiers::COMMAND, ',') => Message::Settings(settings::Message::Open),
        _ => return Vec::new(),
    };
    vec![message]
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use iced::{
        futures::StreamExt,
        keyboard::{Key, Modifiers, key::Named},
    };

    use super::super::{
        CompareState, Ferrocull, Modal, PreviewState, SettingsState, ViewMode, tests::app, update,
    };
    use super::{chord_beyond_typing, toggles_shortcuts};
    use crate::{
        messages::{Message, Popover, compare},
        widgets::ViewState,
    };

    /// A key as iced reports it: the key without modifiers, the key the
    /// modifiers turned it into, and the modifiers held.
    struct Press {
        key: Key,
        modified_key: Key,
        modifiers: Modifiers,
    }

    impl Press {
        fn holding(self, modifiers: Modifiers) -> Self {
            Self { modifiers, ..self }
        }
    }

    fn named(key: Named) -> Press {
        Press {
            key: Key::Named(key),
            modified_key: Key::Named(key),
            modifiers: Modifiers::empty(),
        }
    }

    fn character(c: &str) -> Press {
        shifted(c, c).holding(Modifiers::empty())
    }

    /// The key labelled `base`, pressed with Shift and typing `typed`.
    fn shifted(base: &str, typed: &str) -> Press {
        Press {
            key: Key::Character(base.into()),
            modified_key: Key::Character(typed.into()),
            modifiers: Modifiers::SHIFT,
        }
    }

    /// A keypad digit with `NumLock` on, as Linux and Windows report it: the
    /// key it is with `NumLock` off, typing the digit.
    fn keypad(num_lock_off: Key, digit: &str) -> Press {
        Press {
            key: num_lock_off,
            modified_key: Key::Character(digit.into()),
            modifiers: Modifiers::NONE,
        }
    }

    fn keypad_without_num_lock(key: Key) -> Press {
        Press {
            modified_key: key.clone(),
            key,
            modifiers: Modifiers::NONE,
        }
    }

    fn preview(index: usize) -> ViewMode {
        ViewMode::Preview(PreviewState {
            index,
            opened_at: index,
            view_state: ViewState::new(),
        })
    }

    /// Compare mode with `a` as the select and `b` as the candidate.
    fn compare(active_pane: compare::Pane) -> ViewMode {
        ViewMode::Compare(CompareState {
            select_index: 0,
            candidate_index: 1,
            active_pane,
            sync_zoom: true,
            select_view_state: ViewState::new(),
            candidate_view_state: ViewState::new(),
            layout: compare::Layout::Horizontal,
        })
    }

    fn every_view() -> [ViewMode; 3] {
        [ViewMode::Grid, preview(0), compare(compare::Pane::Select)]
    }

    /// The messages a key press means, in order.
    fn press(state: &mut Ferrocull, press: &Press) -> Vec<String> {
        if let Some(step) = state.step(&press.key, &press.modified_key, press.modifiers) {
            return vec![format!("ControlStepped({step:?})")];
        }
        state
            .handle_key_press(&press.key, &press.modified_key, press.modifiers)
            .iter()
            .map(|message| format!("{message:?}"))
            .collect()
    }

    #[track_caller]
    fn assert_presses<const N: usize>(state: &mut Ferrocull, cases: [(Press, &[&str]); N]) {
        for (case, expected) in cases {
            assert_eq!(
                press(state, &case),
                expected,
                "{:?} typing {:?} with {:?}",
                case.key,
                case.modified_key,
                case.modifiers
            );
        }
    }

    /// Every set of modifiers a press can hold.
    fn all_modifiers() -> impl Iterator<Item = Modifiers> {
        let either = |modifier| [Modifiers::NONE, modifier];
        either(Modifiers::SHIFT)
            .into_iter()
            .flat_map(move |held| either(Modifiers::CTRL).map(|m| held | m))
            .flat_map(move |held| either(Modifiers::ALT).map(|m| held | m))
            .flat_map(move |held| either(Modifiers::LOGO).map(|m| held | m))
    }

    /// The modifiers a key is bound with, and the messages each means.
    type Bound<'a> = &'a [(Modifiers, &'a [&'a str])];

    const NEXT: &[&str] = &["ControlStepped(Next)"];
    const PREVIOUS: &[&str] = &["ControlStepped(Previous)"];
    const TAB: Bound = &[(Modifiers::NONE, NEXT), (Modifiers::SHIFT, PREVIOUS)];
    /// The keys that go from control to control on a menu and a dialog.
    fn surface_keys() -> [(Press, Bound<'static>); 5] {
        const FORTH: Bound = &[(Modifiers::NONE, NEXT)];
        const BACK: Bound = &[(Modifiers::NONE, PREVIOUS)];
        [
            (named(Named::Tab), TAB),
            (named(Named::ArrowRight), FORTH),
            (named(Named::ArrowDown), FORTH),
            (named(Named::ArrowLeft), BACK),
            (named(Named::ArrowUp), BACK),
        ]
    }

    /// Each key pressed with every set of modifiers: the listed ones mean
    /// their messages, all others mean nothing.
    #[track_caller]
    fn assert_bound_only<const N: usize>(state: &mut Ferrocull, keys: [(Press, Bound); N]) {
        for (key, bound) in keys {
            for held in all_modifiers() {
                let expected = bound
                    .iter()
                    .find(|(modifiers, _)| *modifiers == held)
                    .map_or([].as_slice(), |(_, messages)| *messages);
                let case = Press {
                    key: key.key.clone(),
                    modified_key: key.modified_key.clone(),
                    modifiers: held,
                };
                assert_presses(state, [(case, expected)]);
            }
        }
    }

    #[test]
    fn named_keys_move_focus_in_the_grid() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        assert_presses(
            &mut state,
            [(named(Named::Space), &[]), (named(Named::Enter), &[])],
        );

        state.focused_index = Some(1);
        let plain = Modifiers::NONE;
        let shift = Modifiers::SHIFT;
        assert_bound_only(
            &mut state,
            [
                (
                    named(Named::ArrowRight),
                    &[
                        (plain, &["Grid(FocusNext)"]),
                        (shift, &["Grid(ExtendFocus(Right))"]),
                    ],
                ),
                (
                    named(Named::ArrowLeft),
                    &[
                        (plain, &["Grid(FocusPrev)"]),
                        (shift, &["Grid(ExtendFocus(Left))"]),
                    ],
                ),
                (
                    named(Named::ArrowDown),
                    &[
                        (plain, &["Grid(FocusDown)"]),
                        (shift, &["Grid(ExtendFocus(Down))"]),
                    ],
                ),
                (
                    named(Named::ArrowUp),
                    &[
                        (plain, &["Grid(FocusUp)"]),
                        (shift, &["Grid(ExtendFocus(Up))"]),
                    ],
                ),
                (named(Named::PageDown), &[(plain, &["Grid(FocusPageDown)"])]),
                (named(Named::PageUp), &[(plain, &["Grid(FocusPageUp)"])]),
                (named(Named::Home), &[(plain, &["Grid(FocusHome)"])]),
                (named(Named::End), &[(plain, &["Grid(FocusEnd)"])]),
                (
                    named(Named::Space),
                    &[
                        (plain, &["Grid(OpenPreview(1))"]),
                        (shift, &["Grid(OpenPreview(1))"]),
                    ],
                ),
                (named(Named::Enter), &[(plain, &["Grid(OpenPreview(1))"])]),
                (named(Named::Tab), TAB),
            ],
        );
    }

    #[test]
    fn named_keys_step_the_preview() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.view_mode = preview(1);
        state.focused_index = Some(1);
        assert_presses(
            &mut state,
            [
                (named(Named::ArrowRight), &["Preview(Next)"]),
                (named(Named::ArrowDown), &["Preview(Next)"]),
                (named(Named::ArrowLeft), &["Preview(Prev)"]),
                (named(Named::ArrowUp), &["Preview(Prev)"]),
                (named(Named::PageDown), &[]),
                (named(Named::Home), &[]),
                (named(Named::Space), &[]),
                (named(Named::Tab), &[]),
                (named(Named::F1), &["ToggleShortcuts"]),
                (named(Named::Escape), &["Preview(Close)"]),
            ],
        );
        assert_eq!(state.focused_index, Some(1));
    }

    #[test]
    fn named_keys_step_the_compare_candidate() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.view_mode = compare(compare::Pane::Select);
        state.focused_index = Some(0);
        assert_presses(
            &mut state,
            [
                (named(Named::ArrowRight), &["Compare(CandidateNext)"]),
                (named(Named::ArrowDown), &["Compare(CandidateNext)"]),
                (named(Named::ArrowLeft), &["Compare(CandidatePrev)"]),
                (named(Named::ArrowUp), &["Compare(CandidatePrev)"]),
                (named(Named::PageUp), &[]),
                (named(Named::End), &[]),
                (named(Named::Enter), &[]),
                (
                    named(Named::Tab),
                    &["Compare(ActivePaneChanged(Candidate))"],
                ),
                (named(Named::F1), &["ToggleShortcuts"]),
                (named(Named::Escape), &["Compare(Exit)"]),
            ],
        );

        state.view_mode = compare(compare::Pane::Candidate);
        assert_presses(
            &mut state,
            [(named(Named::Tab), &["Compare(ActivePaneChanged(Select))"])],
        );
    }

    #[test]
    fn the_ingest_key_opens_its_panel_in_the_grid_only() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let ingest = || character("g").holding(Modifiers::COMMAND);
        assert_presses(&mut state, [(ingest(), &["TogglePanel(Right)"])]);
        state.view_mode = preview(0);
        assert_presses(&mut state, [(ingest(), &[])]);
    }

    #[test]
    fn culling_keys_need_a_focused_frame_in_the_grid() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        assert_presses(
            &mut state,
            [
                (character("3"), &[]),
                (character("x"), &[]),
                (character("t"), &[]),
                (character("+"), &[]),
                (character("-"), &[]),
                (character("3").holding(Modifiers::COMMAND), &[]),
                (character("h"), &[]),
                (character("v"), &[]),
                (character("b"), &["Grid(ToggleFocusedBurst)"]),
            ],
        );
    }

    #[test]
    fn culling_keys_act_on_the_focused_frame() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.focused_index = Some(0);
        let command = Modifiers::COMMAND;
        assert_presses(
            &mut state,
            [
                (
                    character("5"),
                    &[r#"Grid(FileRated("/src/a", 5))"#, "Grid(FocusOn(1))"],
                ),
                (
                    character("1"),
                    &[r#"Grid(FileRated("/src/a", 1))"#, "Grid(FocusOn(1))"],
                ),
                (character("0"), &[r#"Grid(FileRated("/src/a", 0))"#]),
                (character("6"), &[]),
                (
                    character("x"),
                    &[r#"Grid(RejectFile("/src/a"))"#, "Grid(FocusOn(1))"],
                ),
                (character("t"), &[r#"Grid(FileTagToggled("/src/a"))"#]),
                (character("="), &[r#"Grid(FileTagged("/src/a"))"#]),
                (shifted("=", "+"), &[r#"Grid(FileTagged("/src/a"))"#]),
                (character("-"), &[r#"Grid(FileUntagged("/src/a"))"#]),
                (shifted("-", "_"), &[r#"Grid(FileUntagged("/src/a"))"#]),
                (
                    character("0").holding(command),
                    &[r#"Grid(FileColorLabelSet("/src/a", None))"#],
                ),
                (
                    character("1").holding(command),
                    &[r#"Grid(FileColorLabelSet("/src/a", Some(Red)))"#],
                ),
                (
                    character("7").holding(command),
                    &[r#"Grid(FileColorLabelSet("/src/a", Some(Gray)))"#],
                ),
                (character("8").holding(command), &[]),
            ],
        );

        state.focused_index = Some(2);
        assert_presses(
            &mut state,
            [
                (character("5"), &[r#"Grid(FileRated("/src/c", 5))"#]),
                (character("x"), &[r#"Grid(RejectFile("/src/c"))"#]),
            ],
        );
    }

    #[test]
    fn culling_keys_act_on_the_frame_a_full_screen_view_shows() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.focused_index = Some(2);

        state.view_mode = preview(0);
        assert_presses(
            &mut state,
            [
                (
                    character("4"),
                    &[r#"Grid(FileRated("/src/a", 4))"#, "Preview(NavigateTo(1))"],
                ),
                (character("t"), &[r#"Grid(FileTagToggled("/src/a"))"#]),
            ],
        );

        state.view_mode = compare(compare::Pane::Select);
        assert_presses(
            &mut state,
            [(
                character("x"),
                &[
                    r#"Grid(RejectFile("/src/a"))"#,
                    "Compare(CandidateNavigateTo(1))",
                ],
            )],
        );

        state.view_mode = compare(compare::Pane::Candidate);
        assert_presses(
            &mut state,
            [(
                character("x"),
                &[
                    r#"Grid(RejectFile("/src/b"))"#,
                    "Compare(CandidateNavigateTo(2))",
                ],
            )],
        );
    }

    /// Classic AZERTY types digits with Shift, over base keys that read as
    /// symbols, so the typed character decides and the base key does not.
    #[test]
    fn digits_and_signs_follow_the_typed_character() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.focused_index = Some(0);
        assert_presses(
            &mut state,
            [
                (
                    shifted("\"", "3"),
                    &[r#"Grid(FileRated("/src/a", 3))"#, "Grid(FocusOn(1))"],
                ),
                (
                    shifted("-", "6").holding(Modifiers::COMMAND | Modifiers::SHIFT),
                    &[r#"Grid(FileColorLabelSet("/src/a", Some(Orange)))"#],
                ),
                (shifted("3", "#"), &[]),
                (shifted("/", "?"), &["ToggleShortcuts"]),
                (shifted(",", "?"), &["ToggleShortcuts"]),
            ],
        );
    }

    #[test]
    fn keypad_digits_act_as_the_main_row_with_num_lock_on() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.focused_index = Some(0);
        for view_mode in every_view() {
            state.view_mode = view_mode;
            for (num_lock_off, digit) in [
                (Key::Named(Named::Insert), "0"),
                (Key::Named(Named::End), "1"),
                (Key::Named(Named::ArrowDown), "2"),
                (Key::Named(Named::PageDown), "3"),
                (Key::Named(Named::ArrowLeft), "4"),
                // Linux has no name for the key under 5; Windows calls it Clear.
                (Key::Unidentified, "5"),
                (Key::Named(Named::Clear), "5"),
                (Key::Named(Named::ArrowRight), "6"),
                (Key::Named(Named::Home), "7"),
                (Key::Named(Named::ArrowUp), "8"),
                (Key::Named(Named::PageUp), "9"),
            ] {
                for held in all_modifiers() {
                    // Shift can type the digit with NumLock off, so it leaves
                    // the press to the navigation key.
                    let same_as = if held.shift() {
                        keypad_without_num_lock(num_lock_off.clone())
                    } else {
                        character(digit)
                    };
                    let same_as = press(&mut state, &same_as.holding(held));
                    let expected: Vec<&str> = same_as.iter().map(String::as_str).collect();
                    let case = keypad(num_lock_off.clone(), digit).holding(held);
                    assert_presses(&mut state, [(case, &expected)]);
                }
            }
        }

        state.view_mode = ViewMode::Grid;
        assert_presses(
            &mut state,
            [
                (
                    keypad(Key::Named(Named::End), "1"),
                    &[r#"Grid(FileRated("/src/a", 1))"#, "Grid(FocusOn(1))"],
                ),
                (
                    keypad(Key::Unidentified, "5"),
                    &[r#"Grid(FileRated("/src/a", 5))"#, "Grid(FocusOn(1))"],
                ),
                (
                    keypad(Key::Named(Named::End), "1").holding(Modifiers::COMMAND),
                    &[r#"Grid(FileColorLabelSet("/src/a", Some(Red)))"#],
                ),
                (named(Named::End), &["Grid(FocusEnd)"]),
                (named(Named::ArrowLeft), &["Grid(FocusPrev)"]),
                (keypad_without_num_lock(Key::Unidentified), &[]),
                (
                    keypad(Key::Named(Named::ArrowLeft), "4").holding(Modifiers::SHIFT),
                    &["Grid(ExtendFocus(Left))"],
                ),
                // Shift+Space types a no-break space on some layouts.
                (
                    keypad(Key::Named(Named::Space), "\u{a0}").holding(Modifiers::SHIFT),
                    &["Grid(OpenPreview(0))"],
                ),
            ],
        );
    }

    #[test]
    fn command_chords_ignore_the_view_mode() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let command = Modifiers::COMMAND;
        for view_mode in every_view() {
            state.view_mode = view_mode;
            assert_presses(
                &mut state,
                [
                    (character("z").holding(command), &["Grid(Undo)"]),
                    (
                        shifted("z", "Z").holding(command | Modifiers::SHIFT),
                        &["Grid(Redo)"],
                    ),
                ],
            );
            assert_bound_only(
                &mut state,
                [
                    (character("a"), &[(command, &["Grid(TagAll)"])]),
                    (character("d"), &[(command, &["Grid(UntagAll)"])]),
                    (character("y"), &[(command, &["Grid(Redo)"])]),
                    (character(","), &[(command, &["Settings(Open)"])]),
                ],
            );
        }
    }

    #[test]
    fn letters_and_digits_ignore_unbound_modifiers() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.focused_index = Some(0);
        assert_presses(
            &mut state,
            [
                (shifted("t", "T"), &[]),
                (shifted("x", "X"), &[]),
                (character("t").holding(Modifiers::ALT), &[]),
                (character("3").holding(Modifiers::ALT), &[]),
                (
                    character("0").holding(Modifiers::COMMAND | Modifiers::ALT),
                    &[],
                ),
                (
                    character("3").holding(Modifiers::COMMAND | Modifiers::ALT),
                    &[],
                ),
                (
                    character("7").holding(Modifiers::COMMAND | Modifiers::ALT),
                    &[],
                ),
                (
                    shifted("\"", "3")
                        .holding(Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT),
                    &[],
                ),
                // A digit typed on a key that is a shortcut of its own.
                (
                    shifted("a", "3")
                        .holding(Modifiers::COMMAND | Modifiers::ALT | Modifiers::SHIFT),
                    &[],
                ),
            ],
        );
    }

    #[test]
    fn full_screen_views_step_on_bare_arrows_only() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let plain = Modifiers::NONE;
        state.view_mode = preview(1);
        assert_bound_only(
            &mut state,
            [
                (named(Named::ArrowRight), &[(plain, &["Preview(Next)"])]),
                (named(Named::ArrowDown), &[(plain, &["Preview(Next)"])]),
                (named(Named::ArrowLeft), &[(plain, &["Preview(Prev)"])]),
                (named(Named::ArrowUp), &[(plain, &["Preview(Prev)"])]),
            ],
        );

        state.view_mode = compare(compare::Pane::Candidate);
        assert_bound_only(
            &mut state,
            [
                (
                    named(Named::ArrowRight),
                    &[(plain, &["Compare(CandidateNext)"])],
                ),
                (
                    named(Named::ArrowDown),
                    &[(plain, &["Compare(CandidateNext)"])],
                ),
                (
                    named(Named::ArrowLeft),
                    &[(plain, &["Compare(CandidatePrev)"])],
                ),
                (
                    named(Named::ArrowUp),
                    &[(plain, &["Compare(CandidatePrev)"])],
                ),
                (
                    named(Named::Tab),
                    &[
                        (plain, &["Compare(ActivePaneChanged(Select))"]),
                        (Modifiers::SHIFT, &["Compare(ActivePaneChanged(Select))"]),
                    ],
                ),
            ],
        );
    }

    #[test]
    fn f1_opens_the_shortcuts_bare_or_with_shift() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        for view_mode in every_view() {
            state.view_mode = view_mode;
            assert_bound_only(
                &mut state,
                [(
                    named(Named::F1),
                    &[
                        (Modifiers::NONE, &["ToggleShortcuts"]),
                        (Modifiers::SHIFT, &["ToggleShortcuts"]),
                    ],
                )],
            );
        }
    }

    #[test]
    fn escape_closes_whatever_is_held() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        for held in all_modifiers() {
            state.view_mode = ViewMode::Grid;
            state.focused_index = Some(1);
            assert_presses(&mut state, [(named(Named::Escape).holding(held), &[])]);
            assert_eq!(state.focused_index, None, "{held:?}");

            state.view_mode = preview(0);
            assert_presses(
                &mut state,
                [(named(Named::Escape).holding(held), &["Preview(Close)"])],
            );
            state.view_mode = compare(compare::Pane::Candidate);
            assert_presses(
                &mut state,
                [(named(Named::Escape).holding(held), &["Compare(Exit)"])],
            );
        }
    }

    #[test]
    fn bare_letters_act_without_modifiers_only() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.focused_index = Some(0);
        for view_mode in every_view() {
            state.view_mode = view_mode;
            for letter in ["t", "x", "h", "v", "b", "i", "o", "g", "l"] {
                // Ctrl+G is a shortcut of its own: Photo Mechanic's Ingest.
                let is_bound =
                    |held| held == Modifiers::NONE || (letter == "g" && held == Modifiers::COMMAND);
                for held in all_modifiers().filter(|held| !is_bound(*held)) {
                    assert_presses(&mut state, [(character(letter).holding(held), &[])]);
                }
            }
            for held in all_modifiers().filter(|held| {
                ![
                    Modifiers::NONE,
                    Modifiers::COMMAND,
                    Modifiers::COMMAND | Modifiers::SHIFT,
                ]
                .contains(held)
            }) {
                assert_presses(&mut state, [(character("z").holding(held), &[])]);
            }
            let caps_lock_t = shifted("t", "T").holding(Modifiers::NONE);
            assert_presses(
                &mut state,
                [(caps_lock_t, &[r#"Grid(FileTagToggled("/src/a"))"#])],
            );
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_letter_key_typing_another_character_does_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.focused_index = Some(0);
        for view_mode in every_view() {
            state.view_mode = view_mode;
            assert_presses(
                &mut state,
                [
                    (shifted("t", "\u{167}").holding(Modifiers::NONE), &[]),
                    (shifted("a", "\u{e6}").holding(Modifiers::COMMAND), &[]),
                    (shifted("z", "\u{ab}").holding(Modifiers::COMMAND), &[]),
                ],
            );
        }
    }

    /// The chord each platform reports for `AltGr` types `?`; the others do not.
    #[test]
    fn alt_gr_types_a_question_mark_on_its_own_platform_only() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let opens = |on_platform: bool| -> &[&str] {
            if on_platform {
                &["ToggleShortcuts"]
            } else {
                &[]
            }
        };
        let option = opens(cfg!(target_os = "macos"));
        let ctrl_alt = opens(cfg!(target_os = "windows"));
        assert_presses(
            &mut state,
            [
                (shifted("q", "?").holding(Modifiers::NONE), opens(true)),
                (shifted("q", "?").holding(Modifiers::ALT), option),
                (
                    shifted("/", "?").holding(Modifiers::ALT | Modifiers::SHIFT),
                    option,
                ),
                (
                    shifted("q", "?").holding(Modifiers::CTRL | Modifiers::ALT),
                    ctrl_alt,
                ),
            ],
        );
    }

    #[test]
    fn typed_characters_need_their_exact_chord_in_any_view() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.focused_index = Some(0);
        let shift = Modifiers::SHIFT;
        let command = Modifiers::COMMAND;
        let tag: &[&str] = &[r#"Grid(FileTagged("/src/a"))"#];
        let untag: &[&str] = &[r#"Grid(FileUntagged("/src/a"))"#];
        let unrate: &[&str] = &[r#"Grid(FileRated("/src/a", 0))"#];
        let unlabel: &[&str] = &[r#"Grid(FileColorLabelSet("/src/a", None))"#];
        let signs = |messages| {
            [
                (Modifiers::NONE, messages),
                (shift, messages),
                (command, messages),
                (command | shift, messages),
            ]
        };
        let mut digits = vec![
            (Modifiers::NONE, unrate),
            (shift, unrate),
            (command, unlabel),
            (command | shift, unlabel),
        ];
        if cfg!(target_os = "macos") {
            digits.extend([(Modifiers::CTRL, unrate), (Modifiers::CTRL | shift, unrate)]);
        }
        let mut help: Vec<(Modifiers, &[&str])> = vec![
            (Modifiers::NONE, &["ToggleShortcuts"]),
            (shift, &["ToggleShortcuts"]),
        ];
        let mut slash: Vec<(Modifiers, &[&str])> = Vec::new();
        if cfg!(target_os = "macos") {
            help.push((command | shift, &["ToggleShortcuts"]));
            slash.push((command | shift, &["ToggleShortcuts"]));
        }
        for view_mode in every_view() {
            state.view_mode = view_mode;
            assert_bound_only(
                &mut state,
                [
                    (character("+"), &signs(tag)),
                    (character("="), &signs(tag)),
                    (character("-"), &signs(untag)),
                    (character("_"), &signs(untag)),
                    (character("0"), &digits),
                    (character("?"), &help),
                    (character("/"), &slash),
                ],
            );
        }
    }

    /// The modifiers that type a character differ by platform, so the rule is
    /// checked with each platform's own set rather than the host's.
    #[test]
    fn alt_gr_that_typed_the_character_is_not_part_of_the_chord() {
        let none = Modifiers::NONE;
        let shift = Modifiers::SHIFT;
        let option = Modifiers::ALT;
        let ctrl_alt = Modifiers::CTRL | Modifiers::ALT;
        for (press, alt_gr, chord) in [
            (shifted("/", "?"), none, none),
            (shifted("/", "?").holding(option | shift), none, option),
            (shifted("q", "?").holding(option), option, none),
            (shifted("q", "?").holding(option | shift), option, none),
            (shifted("q", "?").holding(ctrl_alt), option, ctrl_alt),
            (shifted("q", "?").holding(ctrl_alt), ctrl_alt, none),
            (shifted("q", "?").holding(option), ctrl_alt, option),
            (character("+").holding(option), option, option),
            (character("+").holding(ctrl_alt), ctrl_alt, ctrl_alt),
        ] {
            assert_eq!(
                chord_beyond_typing(&press.key, &press.modified_key, press.modifiers, alt_gr),
                chord,
                "{:?} typing {:?} with {:?}, AltGr as {alt_gr:?}",
                press.key,
                press.modified_key,
                press.modifiers
            );
        }
    }

    /// Only macOS has a Help chord, so the rule is checked with and without one
    /// rather than on the host's platform.
    #[test]
    fn the_help_chord_toggles_the_shortcuts_where_there_is_one() {
        let help = Modifiers::LOGO | Modifiers::SHIFT;
        let mac = Some(help);
        for (press, system_help, toggles) in [
            (shifted("/", "?").holding(help), mac, true),
            (shifted("/", "?").holding(help), None, false),
            // Cmd may keep Shift from changing the character.
            (character("/").holding(help), mac, true),
            (character("/").holding(help), None, false),
            // AZERTY types `?` with Shift+, and `/` with Shift+:.
            (shifted(",", "?").holding(help), mac, true),
            (shifted(":", "/").holding(help), mac, false),
            (character("/"), mac, false),
            (character("/").holding(Modifiers::SHIFT), mac, false),
            (character("/").holding(Modifiers::LOGO), mac, false),
            (shifted("/", "?").holding(Modifiers::LOGO), mac, false),
            (shifted("/", "?").holding(help | Modifiers::ALT), mac, false),
        ] {
            assert_eq!(
                toggles_shortcuts(
                    &press.key,
                    &press.modified_key,
                    press.modifiers,
                    system_help
                ),
                toggles,
                "{:?} typing {:?} with {:?}, Help chord {system_help:?}",
                press.key,
                press.modified_key,
                press.modifiers
            );
        }
    }

    fn pressed(key: &Press) -> Message {
        Message::KeyPressed {
            key: key.key.clone(),
            modified_key: key.modified_key.clone(),
            modifiers: key.modifiers,
        }
    }

    /// Handles `messages` as iced does when they arrive together: all of them
    /// first, then those they queued.
    async fn handle_together(state: &mut Ferrocull, messages: Vec<Message>) {
        let mut handle = |message| iced_runtime::task::into_stream(update(state, message));
        let mut queued: VecDeque<_> = messages.into_iter().filter_map(&mut handle).collect();
        while let Some(mut actions) = queued.pop_front() {
            while let Some(action) = actions.next().await {
                if let iced_runtime::Action::Output(message) = action {
                    queued.extend(handle(message));
                }
            }
        }
    }

    #[tokio::test]
    async fn the_end_of_a_scan_does_not_undo_a_move() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let right = pressed(&named(Named::ArrowRight));
        let tag = pressed(&character("t"));
        handle_together(&mut state, vec![Message::ThumbnailsComplete, right, tag]).await;
        assert_eq!(state.focused_index, Some(1));
        assert_eq!(marks(&state), ["b tagged"]);
    }

    fn marks(state: &Ferrocull) -> Vec<String> {
        (0..3)
            .flat_map(|idx| {
                let item = state.media.item(idx);
                let tag = state.selected.contains(&idx).then(|| "tagged".to_owned());
                let rating = (item.rating != 0).then(|| item.rating.to_string());
                let label = item.color_label.map(|label| format!("{label:?}"));
                let name = state.display_name(idx);
                [tag, rating, label]
                    .into_iter()
                    .flatten()
                    .map(move |mark| format!("{name} {mark}"))
            })
            .collect()
    }

    async fn assert_marks_together(view_mode: ViewMode, keys: &[Press], expected: &[&str]) {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.focused_index = Some(0);
        state.view_mode = view_mode;
        handle_together(&mut state, keys.iter().map(pressed).collect()).await;
        let names: Vec<_> = keys.iter().map(|key| &key.key).collect();
        assert_eq!(marks(&state), expected, "{names:?}");
    }

    #[tokio::test]
    async fn keys_pressed_together_mark_the_photograph_moved_to() {
        let right = || named(Named::ArrowRight);
        let tag = || character("t");
        let label = || character("1").holding(Modifiers::COMMAND);
        for view_mode in [|| ViewMode::Grid, || preview(0)] {
            let check = async |keys: &[Press], expected: &[&str]| {
                assert_marks_together(view_mode(), keys, expected).await;
            };
            check(&[right(), tag()], &["b tagged"]).await;
            check(&[right(), character("+")], &["b tagged"]).await;
            check(&[right(), character("3")], &["b 3"]).await;
            check(&[right(), label()], &["b Red"]).await;
            check(&[right(), character("x")], &["b -1"]).await;
            check(&[right(), right(), tag()], &["c tagged"]).await;
            check(&[tag(), right(), tag()], &["a tagged", "b tagged"]).await;
            // A rating and a reject advance on their own.
            check(&[character("3"), tag()], &["a 3", "b tagged"]).await;
            check(&[character("x"), character("4")], &["a -1", "b 4"]).await;
        }
    }

    #[tokio::test]
    async fn keys_pressed_together_mark_the_compare_pane_moved_to() {
        let right = || named(Named::ArrowRight);
        let tab = || named(Named::Tab);
        let tag = || character("t");
        let label = || character("1").holding(Modifiers::COMMAND);
        let candidate = async |keys: &[Press], expected: &[&str]| {
            assert_marks_together(compare(compare::Pane::Candidate), keys, expected).await;
        };
        candidate(&[right(), tag()], &["c tagged"]).await;
        candidate(&[right(), character("3")], &["c 3"]).await;
        candidate(&[right(), label()], &["c Red"]).await;
        candidate(&[right(), character("x")], &["c -1"]).await;
        candidate(&[tag(), right(), tag()], &["b tagged", "c tagged"]).await;
        candidate(&[character("3"), tag()], &["b 3", "c tagged"]).await;
        candidate(&[tab(), tag()], &["a tagged"]).await;

        let select = compare(compare::Pane::Select);
        assert_marks_together(select, &[tab(), right(), tag()], &["c tagged"]).await;
    }

    #[tokio::test]
    async fn keys_pressed_together_follow_a_change_of_view() {
        let right = || named(Named::ArrowRight);
        let space = || named(Named::Space);
        let escape = || named(Named::Escape);
        let tag = || character("t");
        let settings = || character(",").holding(Modifiers::COMMAND);
        let grid = async |keys: &[Press], expected: &[&str]| {
            assert_marks_together(ViewMode::Grid, keys, expected).await;
        };
        grid(&[space(), right(), tag()], &["b tagged"]).await;
        grid(&[right(), space(), tag()], &["b tagged"]).await;
        grid(&[character("h"), named(Named::Tab), tag()], &["b tagged"]).await;
        // Settings hold the keyboard until they close.
        grid(&[settings(), tag()], &[]).await;
        grid(&[settings(), escape(), right(), tag()], &["b tagged"]).await;

        assert_marks_together(preview(0), &[right(), escape(), tag()], &["b tagged"]).await;
    }

    #[tokio::test]
    async fn undo_and_redo_act_on_the_photograph_a_mark_landed_on() {
        let right = || named(Named::ArrowRight);
        let undo = || character("z").holding(Modifiers::COMMAND);
        let redo = || character("y").holding(Modifiers::COMMAND);
        for (mark, expected) in [("t", "b tagged"), ("3", "b 3"), ("x", "b -1")] {
            let mark = || character(mark);
            assert_marks_together(ViewMode::Grid, &[right(), mark(), undo()], &[]).await;
            let keys = [right(), mark(), undo(), redo()];
            assert_marks_together(ViewMode::Grid, &keys, &[expected]).await;
        }
    }

    /// What handling `key` alone leaves for iced to run.
    async fn actions_of(state: &mut Ferrocull, key: &Press) -> Vec<iced_runtime::Action<Message>> {
        match iced_runtime::task::into_stream(update(state, pressed(key))) {
            Some(actions) => actions.collect().await,
            None => Vec::new(),
        }
    }

    #[tokio::test]
    async fn a_key_still_loads_the_preview_it_moves_to() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.view_mode = preview(0);
        let moved_to = state.media.item(1).path.clone();
        let actions = actions_of(&mut state, &named(Named::ArrowRight)).await;
        assert!(
            actions.iter().any(|action| matches!(
                action,
                iced_runtime::Action::Output(Message::PreviewLoaded(_, path, _))
                    if *path == moved_to
            )),
            "no load of {moved_to:?} in {actions:?}"
        );
    }

    #[tokio::test]
    async fn a_key_still_scrolls_to_the_card_it_moves_to() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.focused_index = Some(0);
        // One column, and room for less than one card.
        state.grid_area_width = Some(1.0);
        state.grid_viewport_height = 1.0;
        let actions = actions_of(&mut state, &named(Named::End)).await;
        assert_eq!(state.focused_index, Some(2));
        assert!(
            actions
                .iter()
                .any(|action| matches!(action, iced_runtime::Action::Widget(_))),
            "no scroll in {actions:?}"
        );
    }

    #[test]
    fn letters_follow_the_view_mode() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.focused_index = Some(0);
        assert_presses(
            &mut state,
            [
                (character("h"), &["Compare(EnterHorizontal)"]),
                (character("v"), &["Compare(EnterVertical)"]),
                (character("b"), &["Grid(ToggleFocusedBurst)"]),
                (character("o"), &[]),
                (character("g"), &[]),
                (character("l"), &[]),
                (character("z"), &[]),
                (character("i"), &[]),
            ],
        );

        state.focused_index = None;
        state.view_mode = preview(0);
        assert_presses(
            &mut state,
            [
                (character("h"), &["Compare(EnterHorizontal)"]),
                (character("v"), &["Compare(EnterVertical)"]),
                (character("b"), &["Preview(ToggleBurst)"]),
                (character("z"), &["Preview(ResetZoom)"]),
                (character("i"), &["ToggleInfoStrip"]),
                (character("o"), &[]),
                (character("g"), &[]),
                (character("l"), &[]),
            ],
        );

        state.view_mode = compare(compare::Pane::Select);
        assert_presses(
            &mut state,
            [
                (character("h"), &["Compare(EnterHorizontal)"]),
                (character("v"), &["Compare(EnterVertical)"]),
                (character("o"), &["Compare(Exit)"]),
                (character("g"), &["Compare(Promote)"]),
                (character("l"), &["Compare(ToggleSyncZoom)"]),
                (character("z"), &["Compare(ResetZoom)"]),
                (character("i"), &["ToggleInfoStrip"]),
                (character("b"), &[]),
            ],
        );
    }

    #[test]
    fn an_open_menu_swallows_every_key_but_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.focused_index = Some(1);
        state.popover = Some(Popover::View);
        assert_presses(
            &mut state,
            [
                (character("3"), &[]),
                (character("t"), &[]),
                (character("x"), &[]),
                (character("z").holding(Modifiers::COMMAND), &[]),
                (named(Named::PageDown), &[]),
                (named(Named::Enter), &[]),
                (named(Named::F1), &[]),
                (named(Named::Escape), &["PopoverShown(None)"]),
            ],
        );
        assert_bound_only(&mut state, surface_keys());
        assert_eq!(state.focused_index, Some(1), "a key moved the focus");
    }

    #[test]
    fn a_keypad_digit_steps_on_no_menu_or_dialog() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        for (popover, modal) in [
            (Some(Popover::View), None),
            (None, Some(Modal::Settings(SettingsState::new()))),
        ] {
            (state.popover, state.modal) = (popover, modal);
            for (arrow, digit, step) in [
                (Named::ArrowDown, "2", NEXT),
                (Named::ArrowLeft, "4", PREVIOUS),
                (Named::ArrowRight, "6", NEXT),
                (Named::ArrowUp, "8", PREVIOUS),
            ] {
                let arrow = Key::Named(arrow);
                assert_presses(
                    &mut state,
                    [
                        (keypad(arrow.clone(), digit), &[]),
                        (keypad_without_num_lock(arrow), step),
                    ],
                );
            }
        }
    }

    #[test]
    fn a_modal_swallows_every_key_but_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.focused_index = Some(1);
        let settings = || Modal::Settings(SettingsState::new());

        for (modal, key, closes) in [
            (Modal::Shortcuts, named(Named::Escape), true),
            (Modal::Shortcuts, named(Named::F1), true),
            (
                Modal::Shortcuts,
                named(Named::F1).holding(Modifiers::SHIFT),
                true,
            ),
            (
                Modal::Shortcuts,
                named(Named::F1).holding(Modifiers::COMMAND | Modifiers::SHIFT),
                false,
            ),
            (
                Modal::Shortcuts,
                named(Named::F1).holding(Modifiers::COMMAND),
                false,
            ),
            (Modal::Shortcuts, shifted("/", "?"), true),
            (
                Modal::Shortcuts,
                shifted("/", "?").holding(Modifiers::COMMAND | Modifiers::SHIFT),
                cfg!(target_os = "macos"),
            ),
            (Modal::Shortcuts, character("3"), false),
            (
                Modal::Shortcuts,
                named(Named::Escape).holding(Modifiers::COMMAND),
                true,
            ),
            (settings(), named(Named::Escape), true),
            (
                settings(),
                named(Named::Escape).holding(Modifiers::ALT),
                true,
            ),
            (settings(), named(Named::F1), false),
            (settings(), shifted("/", "?"), false),
            (settings(), named(Named::PageDown), false),
            (settings(), named(Named::Enter), false),
            (Modal::IngestFailures, named(Named::Escape), true),
            (Modal::IngestFailures, named(Named::F1), false),
            (Modal::IngestFailures, character("x"), false),
        ] {
            state.modal = Some(modal);
            let name = format!("{:?} with {:?}", key.key, key.modifiers);
            assert_eq!(press(&mut state, &key), [""; 0], "{name}");
            assert_eq!(state.modal.is_none(), closes, "{name}");
        }
        for modal in [settings(), Modal::IngestFailures, Modal::Shortcuts] {
            state.modal = Some(modal);
            assert_bound_only(&mut state, surface_keys());
        }
        assert_eq!(state.focused_index, Some(1));
    }
}
