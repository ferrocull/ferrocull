#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use ferrocull_core::{
        AppSettings, FileCategory, Preferences,
        media::{CaptureSettings, CaptureTime, Item},
        metadata_store,
        persistence::MediaDatabase,
    };
    use iced::{
        futures::{StreamExt, executor::block_on},
        keyboard::{Key, Modifiers, key::Named},
    };

    use super::super::{CompareState, Ferrocull, Modal, PreviewState, SettingsState, ViewMode};
    use crate::{messages::compare, widgets::ViewState};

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

    /// An app holding the frames `a`, `b` and `c`, in that order, with its
    /// database and caches in `dir`.
    fn app(dir: &tempfile::TempDir) -> Ferrocull {
        let db_path = dir.path().join("ferrocull.db");
        metadata_store::Store::new(MediaDatabase::open(&db_path).unwrap()).set_settings(
            &AppSettings {
                preferences: Preferences {
                    cache_dir: Some(dir.path().join("cache")),
                    ..Preferences::default()
                },
                ..AppSettings::default()
            },
        );

        let mut state = Ferrocull::open(&db_path);
        state.config.selected_sources.insert(PathBuf::from("/src"));
        for (name, second) in [("a", 0), ("b", 60), ("c", 120)] {
            let item = Item {
                path: PathBuf::from(format!("/src/{name}")),
                size: 0,
                media_type: FileCategory::Raw,
                capture_time: CaptureTime::new(jiff::Timestamp::from_second(second).unwrap(), 0),
                capture_settings: CaptureSettings::default(),
                is_ingested: false,
                jpeg_pair: None,
                paired: Vec::new(),
                sidecars: Vec::new(),
                xmp_sidecar: None,
                rating: 0,
                color_label: None,
            };
            state.media.insert(item, &state.config.params());
        }
        state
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
            lock_scroll: true,
            select_view_state: ViewState::new(),
            candidate_view_state: ViewState::new(),
            layout: compare::Layout::Horizontal,
        })
    }

    /// The messages a key press publishes, in order.
    fn press(state: &mut Ferrocull, press: &Press) -> Vec<String> {
        let task = state.handle_key_press(&press.key, &press.modified_key, press.modifiers);
        let Some(stream) = iced_runtime::task::into_stream(task) else {
            return Vec::new();
        };
        block_on(
            stream
                .map(|action| match action {
                    iced_runtime::Action::Output(message) => format!("{message:?}"),
                    other => panic!("key press ran {other:?}"),
                })
                .collect(),
        )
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

    #[test]
    fn named_keys_move_focus_in_the_grid() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        assert_presses(
            &mut state,
            [(named(Named::Space), &[]), (named(Named::Enter), &[])],
        );

        state.focused_index = Some(1);
        let shift = Modifiers::SHIFT;
        assert_presses(
            &mut state,
            [
                (named(Named::ArrowRight), &["Grid(FocusNext)"]),
                (named(Named::ArrowLeft), &["Grid(FocusPrev)"]),
                (named(Named::ArrowDown), &["Grid(FocusDown)"]),
                (named(Named::ArrowUp), &["Grid(FocusUp)"]),
                (
                    named(Named::ArrowRight).holding(shift),
                    &["Grid(ExtendFocus(Right))"],
                ),
                (
                    named(Named::ArrowLeft).holding(shift),
                    &["Grid(ExtendFocus(Left))"],
                ),
                (
                    named(Named::ArrowDown).holding(shift),
                    &["Grid(ExtendFocus(Down))"],
                ),
                (
                    named(Named::ArrowUp).holding(shift),
                    &["Grid(ExtendFocus(Up))"],
                ),
                (named(Named::PageDown), &["Grid(FocusPageDown)"]),
                (named(Named::PageUp), &["Grid(FocusPageUp)"]),
                (named(Named::Home), &["Grid(FocusHome)"]),
                (named(Named::End), &["Grid(FocusEnd)"]),
                (named(Named::Space), &["Grid(OpenPreview(1))"]),
                (named(Named::Enter), &["Grid(OpenPreview(1))"]),
                (named(Named::Tab), &[]),
                (named(Named::F1), &["ToggleShortcuts"]),
            ],
        );
    }

    #[test]
    fn escape_clears_the_grid_focus() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.focused_index = Some(1);
        assert_presses(&mut state, [(named(Named::Escape), &[])]);
        assert_eq!(state.focused_index, None);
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
                (
                    named(Named::ArrowRight).holding(Modifiers::SHIFT),
                    &["Preview(Next)"],
                ),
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
                (
                    named(Named::ArrowUp).holding(Modifiers::SHIFT),
                    &["Compare(CandidatePrev)"],
                ),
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
    fn command_chords_ignore_the_view_mode() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let command = Modifiers::COMMAND;
        for view_mode in [
            ViewMode::Grid,
            preview(0),
            compare(compare::Pane::Candidate),
        ] {
            state.view_mode = view_mode;
            assert_presses(
                &mut state,
                [
                    (character("a").holding(command), &["Grid(TagAll)"]),
                    (character("d").holding(command), &["Grid(UntagAll)"]),
                    (character("z").holding(command), &["Grid(Undo)"]),
                    (
                        shifted("z", "Z").holding(command | Modifiers::SHIFT),
                        &["Grid(Redo)"],
                    ),
                    (character("y").holding(command), &["Grid(Redo)"]),
                    (character(",").holding(command), &["Settings(Open)"]),
                    (character("t").holding(command), &[]),
                    (character("h").holding(command), &[]),
                ],
            );
        }
    }

    #[test]
    fn letters_and_ratings_need_no_other_modifier() {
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
                    character("-").holding(Modifiers::ALT),
                    &[r#"Grid(FileUntagged("/src/a"))"#],
                ),
            ],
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
                (character("l"), &["Compare(ToggleLockScroll)"]),
                (character("z"), &["Compare(ResetZoom)"]),
                (character("i"), &["ToggleInfoStrip"]),
                (character("b"), &[]),
            ],
        );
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
            (Modal::Shortcuts, shifted("/", "?"), true),
            (Modal::Shortcuts, character("3"), false),
            (settings(), named(Named::Escape), true),
            (settings(), named(Named::F1), false),
            (settings(), shifted("/", "?"), false),
            (settings(), named(Named::ArrowRight), false),
            (Modal::IngestFailures, named(Named::Escape), true),
            (Modal::IngestFailures, named(Named::F1), false),
            (Modal::IngestFailures, character("x"), false),
        ] {
            state.modal = Some(modal);
            assert_eq!(press(&mut state, &key), [""; 0], "{:?}", key.key);
            assert_eq!(state.modal.is_none(), closes, "{:?}", key.key);
        }
        assert_eq!(state.focused_index, Some(1));
    }
}
