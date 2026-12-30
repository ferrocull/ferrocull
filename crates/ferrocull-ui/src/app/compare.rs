use std::{collections::HashSet, path::PathBuf};

use iced::Task;

use super::{CompareState, Ferrocull, PreviewState, ViewMode};
use crate::{
    messages::{Message, compare},
    zoom::{Pair, Panes},
};

pub(super) fn update(state: &mut Ferrocull, msg: compare::Message) -> Task<Message> {
    match msg {
        compare::Message::EnterHorizontal => {
            state.enter_compare_mode(compare::Layout::Horizontal);
            state.load_compare_previews()
        }
        compare::Message::EnterVertical => {
            state.enter_compare_mode(compare::Layout::Vertical);
            state.load_compare_previews()
        }
        compare::Message::Exit => {
            state.exit_compare_mode();
            if let ViewMode::Preview(ref p) = state.view_mode {
                state.load_preview_for_index(p.index)
            } else {
                Task::none()
            }
        }
        compare::Message::Promote => {
            state.promote_candidate();
            state.load_compare_previews()
        }
        compare::Message::ToggleSyncZoom => {
            state.zoom_compare(Panes::toggle_lock);
            Task::none()
        }
        compare::Message::ActivePaneChanged(pane) => {
            if let ViewMode::Compare(ref mut cmp) = state.view_mode {
                cmp.active_pane = pane;
            }
            Task::none()
        }
        compare::Message::CandidateNext | compare::Message::CandidatePrev => {
            state.navigate_candidate(matches!(msg, compare::Message::CandidateNext));
            state.load_compare_previews()
        }
        compare::Message::CandidateNavigateTo(idx) => {
            state.set_candidate(idx);
            state.load_compare_previews()
        }
        compare::Message::ViewStateChanged(pane, event) => {
            if let ViewMode::Compare(ref mut cmp) = state.view_mode {
                cmp.zoom.apply(pane, event);
            }
            state.detect_faces(None)
        }
        compare::Message::ToggleZoom => {
            state.zoom_compare(Panes::toggle);
            state.detect_faces(None)
        }
        compare::Message::NextFace => {
            state.zoom_compare(Panes::next_face);
            Task::none()
        }
    }
}

impl Ferrocull {
    /// Change the zoom of both panes, given the active one and what is known of the
    /// photos. Nothing outside compare mode.
    pub(super) fn zoom_compare(&mut self, change: impl FnOnce(&mut Panes, compare::Pane, Pair)) {
        if let ViewMode::Compare(ref mut cmp) = self.view_mode {
            let photos = self.faces.of_pair(
                self.media.item(cmp.select_index),
                self.media.item(cmp.candidate_index),
            );
            change(&mut cmp.zoom, cmp.active_pane, photos);
        }
    }

    fn set_candidate(&mut self, index: usize) {
        let ViewMode::Compare(ref mut cmp) = self.view_mode else {
            return;
        };
        // A rating of the select moves on to the photo after it, which can be the
        // candidate already.
        if cmp.candidate_index == index {
            return;
        }
        cmp.candidate_index = index;
        self.zoom_compare(|zoom, _, photos| zoom.change_candidate(photos));
    }

    /// Enter compare mode with the given layout.
    /// Uses current preview/focused index as select, next image as candidate.
    fn enter_compare_mode(&mut self, layout: compare::Layout) {
        if let ViewMode::Compare(ref mut cmp) = self.view_mode {
            cmp.layout = layout;
            return;
        }

        let select_idx = match self.view_mode {
            ViewMode::Preview(ref p) => Some(p.index),
            _ => self.focused_index,
        };
        let Some(select) = select_idx else {
            return;
        };

        let candidate = self.adjacent_index(select, true).unwrap_or(select);

        self.preview_generation = self.preview_generation.wrapping_add(1);

        self.view_mode = ViewMode::Compare(CompareState {
            select_index: select,
            candidate_index: candidate,
            active_pane: compare::Pane::Select,
            zoom: Panes::default(),
            layout,
        });
    }

    /// Exit compare mode, returning to single preview with the select image.
    fn exit_compare_mode(&mut self) {
        if let ViewMode::Compare(ref cmp) = self.view_mode {
            let select_index = cmp.select_index;
            self.preview_generation = self.preview_generation.wrapping_add(1);
            self.view_mode = ViewMode::Preview(PreviewState {
                index: select_index,
                opened_at: select_index,
                zoom: crate::zoom::Pane::default(),
            });
        }
    }

    /// Promote candidate to select, find new candidate.
    fn promote_candidate(&mut self) {
        let (select, candidate) = match self.view_mode {
            ViewMode::Compare(ref cmp) => (cmp.select_index, cmp.candidate_index),
            _ => return,
        };
        let gap = self
            .faces
            .of_pair(self.media.item(select), self.media.item(candidate))
            .gap;
        let new_candidate = self.adjacent_index(candidate, true).unwrap_or(candidate);

        if let ViewMode::Compare(ref mut cmp) = self.view_mode {
            cmp.select_index = candidate;
            cmp.candidate_index = new_candidate;
            cmp.active_pane = compare::Pane::Select;
        }
        self.zoom_compare(|zoom, _, photos| zoom.promote(gap, photos));
    }

    /// Navigate the candidate pane (select stays as reference).
    fn navigate_candidate(&mut self, forward: bool) {
        let current_idx = match self.view_mode {
            ViewMode::Compare(ref cmp) => cmp.candidate_index,
            _ => return,
        };

        if let Some(new_idx) = self.adjacent_index(current_idx, forward) {
            self.set_candidate(new_idx);
        }
    }

    /// Load previews for compare mode (both panes).
    fn load_compare_previews(&mut self) -> Task<Message> {
        let ViewMode::Compare(ref cmp) = self.view_mode else {
            return Task::none();
        };

        let paths: HashSet<PathBuf> = [cmp.select_index, cmp.candidate_index]
            .into_iter()
            .map(|i| self.media.item(i).path.clone())
            .collect();

        self.load_previews_for_paths(paths)
    }
}
