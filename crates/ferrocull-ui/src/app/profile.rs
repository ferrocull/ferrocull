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
    use super::{
        super::{dispatch, tests::app},
        Ferrocull, Message, profile,
    };
    use crate::messages::profile::HookId;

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

    /// Everything the row of a hook can send but its removal.
    fn change(state: &mut Ferrocull, id: HookId) {
        send(state, profile::Message::HookToggled(id));
        let command = "sync".to_owned();
        send(state, profile::Message::HookCommandEdited(id, command));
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

    /// The new hook equals the removed one and has its place in the list.
    #[test]
    fn clicks_on_a_removed_hook_leave_the_one_added_since() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_hooks(&dir, 1);
        let (&gone, _) = state.hooks.first_key_value().unwrap();
        send(&mut state, profile::Message::HookRemoved(gone));
        send(&mut state, profile::Message::HookAddRequested);

        change(&mut state, gone);
        send(&mut state, profile::Message::HookRemoved(gone));

        assert_eq!(saved(&state), [untouched("Hook 1")]);
    }

    #[test]
    fn a_click_reaches_its_hook_when_one_above_has_gone() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app_with_hooks(&dir, 3);
        let drawn: Vec<_> = state.hooks.keys().copied().collect();
        send(&mut state, profile::Message::HookRemoved(drawn[0]));

        change(&mut state, drawn[1]);

        let changed = ("Hook 2".to_owned(), "sync".to_owned(), false);
        assert_eq!(saved(&state), [changed, untouched("Hook 3")]);
    }

    #[test]
    fn hooks_added_to_saved_ones_replace_none() {
        let dir = tempfile::tempdir().unwrap();
        drop(app_with_hooks(&dir, 2));
        let mut state = Ferrocull::open(&dir.path().join("ferrocull.db"));
        let (&first, _) = state.hooks.first_key_value().unwrap();
        send(&mut state, profile::Message::HookRemoved(first));

        send(&mut state, profile::Message::HookAddRequested);
        send(&mut state, profile::Message::HookAddRequested);

        let hooks = ["Hook 2", "Hook 2", "Hook 3"].map(untouched);
        assert_eq!(saved(&state), hooks);
    }
}
