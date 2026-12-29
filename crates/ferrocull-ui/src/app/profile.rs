use std::path::PathBuf;

use ferrocull_core::{Hook, IngestConfig, Profile};
use iced::Task;

use super::Ferrocull;
use crate::messages::{Message, profile};

pub(super) fn update(state: &mut Ferrocull, msg: profile::Message) -> Task<Message> {
    match msg {
        profile::Message::ProfileSelected(name) => state.handle_load_profile(name),
        profile::Message::SaveRequested => state.handle_save_profile(),
        profile::Message::DeleteRequested(name) => state.handle_delete_profile(&name),
        profile::Message::NameChanged(name) => state.profile_name_input = name,
        profile::Message::HookAddRequested => state.handle_add_hook(),
        profile::Message::HookRemoved(id) => {
            state.hooks.remove(&id);
            state.persist_settings();
        }
        profile::Message::HookToggled(id) => {
            if let Some(hook) = state.hooks.get_mut(&id) {
                hook.enabled = !hook.enabled;
                state.persist_settings();
            }
        }
        profile::Message::HookCommandEdited(id, cmd) => {
            if let Some(hook) = state.hooks.get_mut(&id) {
                hook.command = cmd;
                state.persist_settings();
            }
        }
    }
    Task::none()
}

impl Ferrocull {
    fn handle_load_profile(&mut self, name: String) {
        if let Some(named) = self.profiles.iter().find(|p| p.name == name) {
            self.photos_dest = named.profile.ingest.photos_dest.display().to_string();
            self.videos_dest = named.profile.ingest.videos_dest.display().to_string();
            self.photo_pattern = named.profile.ingest.photo_pattern.clone();
            self.video_pattern = named.profile.ingest.video_pattern.clone();
            self.backup_destinations = named.profile.ingest.backup_destinations.clone();
            self.current_profile = Some(name);
            self.persist_settings();
        }
    }

    fn handle_save_profile(&mut self) {
        let name = self.profile_name_input.trim();
        if name.is_empty() {
            return;
        }
        let name = name.to_owned();
        let profile = Profile {
            ingest: IngestConfig {
                photos_dest: PathBuf::from(&self.photos_dest),
                videos_dest: PathBuf::from(&self.videos_dest),
                photo_pattern: self.photo_pattern.clone(),
                video_pattern: self.video_pattern.clone(),
                backup_destinations: self.backup_destinations.clone(),
            },
        };
        self.metadata.save_profile(&name, &profile);
        self.profiles = self.metadata.profiles();
        self.current_profile = Some(name);
        self.profile_name_input.clear();
        self.status_message = None;
    }

    fn handle_delete_profile(&mut self, name: &str) {
        self.metadata.delete_profile(name);
        self.profiles = self.metadata.profiles();
        if self.current_profile.as_deref() == Some(name) {
            self.current_profile = None;
        }
    }

    fn handle_add_hook(&mut self) {
        let idx = self.hooks.len() + 1;
        let hook = Hook {
            name: format!("Hook {idx}"),
            command: String::new(),
            enabled: true,
        };
        self.hooks.insert(self.next_hook_id, hook);
        self.next_hook_id.0 += 1;
        self.persist_settings();
    }
}

#[cfg(test)]
mod tests {
    use iced::{Event, Point, Size, keyboard, mouse};

    use super::{
        super::{dispatch, tests::app},
        Ferrocull, Message, profile,
    };
    use crate::{headless, views::hooks::hooks_panel};

    fn app_with_hooks(dir: &tempfile::TempDir, count: usize) -> Ferrocull {
        let mut state = app(dir);
        for _ in 0..count {
            send(&mut state, profile::Message::HookAddRequested);
        }
        state
    }

    fn send(state: &mut Ferrocull, message: profile::Message) {
        drop(dispatch(state, Message::Profile(message)));
    }

    fn drawn(state: &Ferrocull, x: f32) -> Vec<profile::Message> {
        let size = Size::new(300.0, 400.0);
        headless::press_down(&headless::renderer(), || hooks_panel(&state.hooks), size, x)
    }

    fn removes(state: &Ferrocull) -> Vec<profile::Message> {
        let mut messages = drawn(state, 270.0);
        messages.retain(|message| matches!(message, profile::Message::HookRemoved(_)));
        messages
    }

    fn toggles(state: &Ferrocull) -> Vec<profile::Message> {
        let mut messages = drawn(state, 17.0);
        messages.retain(|message| matches!(message, profile::Message::HookToggled(_)));
        messages
    }

    fn saved(state: &Ferrocull) -> Vec<(String, String, bool)> {
        let hooks = state.metadata.settings().post_ingest_hooks;
        hooks
            .into_iter()
            .map(|hook| (hook.name, hook.command, hook.enabled))
            .collect()
    }

    fn untouched(name: &str) -> (String, String, bool) {
        (name.to_owned(), String::new(), true)
    }

    #[test]
    fn two_clicks_on_one_remove_button_remove_one_hook() {
        for clicked in 0..3 {
            let dir = tempfile::tempdir().unwrap();
            let mut state = app_with_hooks(&dir, 3);
            let button = removes(&state).swap_remove(clicked);
            let mut left = saved(&state);
            left.remove(clicked);

            send(&mut state, button.clone());
            send(&mut state, button);

            assert_eq!(saved(&state), left, "row {clicked}");
        }
    }

    const PANEL: Size = Size::new(300.0, 400.0);
    const PRESS: Event = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    const RELEASE: Event = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));

    /// Where the remove button and the command field of a row are.
    fn controls(state: &Ferrocull, row: usize) -> (Point, Point) {
        let id = *state.hooks.keys().nth(row).expect("a hook in that row");
        let renderer = headless::renderer();
        let remove = (0u16..400)
            .step_by(4)
            .map(|y| Point::new(270.0, f32::from(y)))
            .find(|at| {
                let sent = headless::press(&renderer, hooks_panel(&state.hooks), PANEL, *at);
                matches!(sent[..], [profile::Message::HookRemoved(removed)] if removed == id)
            })
            .expect("a remove button in that row");
        (remove, Point::new(150.0, remove.y + 40.0))
    }

    /// What the panel publishes for `events`, drawn as it is now.
    fn events(
        window: &mut headless::Window,
        state: &Ferrocull,
        events: &[Event],
        at: Point,
    ) -> Vec<profile::Message> {
        window.events(hooks_panel(&state.hooks), events, Some(at)).0
    }

    fn type_letter(window: &mut headless::Window, state: &mut Ferrocull, letter: &str) {
        let key = keyboard::Key::Character(letter.into());
        let native = keyboard::key::NativeCode::Unidentified;
        let typed = Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: keyboard::key::Physical::Unidentified(native),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::NONE,
            text: Some(letter.into()),
            repeat: false,
        });
        for message in events(window, state, &[typed], Point::ORIGIN) {
            send(state, message);
        }
    }

    #[test]
    fn typing_in_a_command_field_changes_only_its_own_hook() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_hooks(&dir, 3);
        let mut window = headless::Window::new(PANEL);
        let (_, field) = controls(&state, 1);

        events(&mut window, &state, &[PRESS, RELEASE], field);
        type_letter(&mut window, &mut state, "a");
        type_letter(&mut window, &mut state, "b");

        let edited = ("Hook 2".to_owned(), "ab".to_owned(), true);
        assert_eq!(
            saved(&state),
            [untouched("Hook 1"), edited, untouched("Hook 3")]
        );
    }

    /// Both clicks reach the panel before it is drawn without the hook.
    #[test]
    fn a_clicked_command_field_keeps_the_focus_when_another_hook_goes() {
        for (gone, clicked) in [(0, 1), (0, 2), (1, 0), (1, 2), (2, 0), (2, 1)] {
            let dir = tempfile::tempdir().unwrap();
            let mut state = app_with_hooks(&dir, 3);
            let mut window = headless::Window::new(PANEL);
            let (remove, _) = controls(&state, gone);
            let (_, field) = controls(&state, clicked);
            let mut left = saved(&state);
            left[clicked].1 = "a".to_owned();
            left.remove(gone);

            let mut sent = events(&mut window, &state, &[PRESS, RELEASE], remove);
            sent.extend(events(&mut window, &state, &[PRESS, RELEASE], field));
            for message in sent {
                send(&mut state, message);
            }
            type_letter(&mut window, &mut state, "a");

            assert_eq!(saved(&state), left, "removed {gone}, clicked {clicked}");
        }
    }

    /// The click reaches the panel before it is drawn with the new hook.
    #[test]
    fn a_clicked_command_field_keeps_the_focus_when_a_hook_is_added() {
        for clicked in 0..3 {
            let dir = tempfile::tempdir().unwrap();
            let mut state = app_with_hooks(&dir, 3);
            let mut window = headless::Window::new(PANEL);
            let (_, field) = controls(&state, clicked);
            let mut hooks = saved(&state);
            hooks.push(untouched("Hook 4"));
            hooks[clicked].1 = "a".to_owned();

            events(&mut window, &state, &[PRESS, RELEASE], field);
            send(&mut state, profile::Message::HookAddRequested);
            type_letter(&mut window, &mut state, "a");

            assert_eq!(saved(&state), hooks, "clicked {clicked}");
        }
    }

    #[test]
    fn a_press_on_a_remove_button_outlasts_an_added_hook() {
        for pressed in 0..3 {
            let dir = tempfile::tempdir().unwrap();
            let mut state = app_with_hooks(&dir, 3);
            let mut window = headless::Window::new(PANEL);
            let (remove, _) = controls(&state, pressed);
            let mut left = saved(&state);
            left.push(untouched("Hook 4"));
            left.remove(pressed);

            events(&mut window, &state, &[PRESS], remove);
            send(&mut state, profile::Message::HookAddRequested);
            // The scroll bar of the longer list takes some of the width.
            let released = Point::new(262.0, remove.y);
            for message in events(&mut window, &state, &[RELEASE], released) {
                send(&mut state, message);
            }

            assert_eq!(saved(&state), left, "pressed {pressed}");
        }
    }

    /// The panel is drawn without the hook between the second press and its
    /// release, which puts the next remove button under the pointer.
    #[test]
    fn a_press_on_a_removed_hook_does_not_remove_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_hooks(&dir, 3);
        let mut window = headless::Window::new(PANEL);
        let (remove, _) = controls(&state, 0);

        for part in [&[PRESS, RELEASE, PRESS][..], &[RELEASE]] {
            for message in events(&mut window, &state, part, remove) {
                send(&mut state, message);
            }
        }

        assert_eq!(saved(&state), [untouched("Hook 2"), untouched("Hook 3")]);
    }

    /// Removing the first of two hooks and adding one makes two that are equal
    /// in name, command and state.
    #[test]
    fn two_clicks_on_one_of_two_equal_hooks_leave_the_other() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_hooks(&dir, 2);
        let first = removes(&state).swap_remove(0);
        send(&mut state, first);
        send(&mut state, profile::Message::HookAddRequested);
        assert_eq!(saved(&state), [untouched("Hook 2"), untouched("Hook 2")]);

        let button = removes(&state).swap_remove(0);
        send(&mut state, button.clone());
        send(&mut state, button);

        assert_eq!(saved(&state), [untouched("Hook 2")]);
    }

    #[test]
    fn a_click_on_a_removed_hook_leaves_the_one_added_since() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_hooks(&dir, 1);
        let remove = removes(&state).swap_remove(0);
        let toggle = toggles(&state).swap_remove(0);
        send(&mut state, remove.clone());
        send(&mut state, profile::Message::HookAddRequested);

        send(&mut state, remove);
        send(&mut state, toggle);

        assert_eq!(saved(&state), [untouched("Hook 1")]);
    }

    #[test]
    fn a_check_box_switches_only_its_own_hook() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_hooks(&dir, 3);
        let remove = removes(&state).swap_remove(0);
        let boxes = toggles(&state);
        assert_eq!(boxes.len(), 3);
        send(&mut state, remove);

        // The first has no hook left, and the others moved up a row.
        for clicked in boxes {
            send(&mut state, clicked);
        }

        let off = |name: &str| (name.to_owned(), String::new(), false);
        assert_eq!(saved(&state), [off("Hook 2"), off("Hook 3")]);
    }

    #[test]
    fn hooks_added_to_saved_ones_replace_none() {
        let dir = tempfile::tempdir().unwrap();
        drop(app_with_hooks(&dir, 2));
        let mut state = Ferrocull::open(&dir.path().join("ferrocull.db"));
        let first = removes(&state).swap_remove(0);
        send(&mut state, first);

        send(&mut state, profile::Message::HookAddRequested);
        send(&mut state, profile::Message::HookAddRequested);

        let hooks = ["Hook 2", "Hook 2", "Hook 3"].map(untouched);
        assert_eq!(saved(&state), hooks);
    }

    #[test]
    fn an_edit_reaches_only_its_own_hook() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_hooks(&dir, 2);
        let ids: Vec<_> = state.hooks.keys().copied().collect();
        let [gone, kept] = ids[..] else {
            panic!("two hooks were added");
        };
        let edit = |id, command: &str| profile::Message::HookCommandEdited(id, command.to_owned());
        send(&mut state, profile::Message::HookRemoved(gone));

        send(&mut state, edit(gone, "sync"));
        assert_eq!(saved(&state), [untouched("Hook 2")]);
        send(&mut state, edit(kept, "notify"));
        let edited = ("Hook 2".to_owned(), "notify".to_owned(), true);
        assert_eq!(saved(&state), [edited]);
    }
}
