//! Looks for faces in the photos shown full screen and those next to them, beside
//! their display.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use ferrocull_core::{
    faces::{self, Faces, Gap},
    media::Item,
};
use iced::{Task, widget::image::Handle};

use super::{Ferrocull, ViewMode};
use crate::{
    messages::Message,
    zoom::{self, Detected, Pair, Pane},
};

/// Photos searched at the same time. Each one decodes a preview, so this bounds
/// the memory they take.
const MAX_DETECTIONS: usize = 2;

/// Faces found since the preview was opened. Two cards can hold different photos
/// at the same path, so nothing found is kept once it closes.
#[derive(Default)]
pub(super) struct Visit {
    /// Tells the results asked for in this visit from those of an earlier one.
    number: u64,
    known: HashMap<PathBuf, Detected>,
    /// Searches that have not ended, those of earlier visits included.
    running: HashSet<(u64, PathBuf)>,
    /// Photos whose preview did not load.
    unreadable: HashSet<PathBuf>,
}

impl Visit {
    pub(super) fn of(&self, path: &Path) -> Option<&Detected> {
        self.known.get(path)
    }

    pub(super) fn end(&mut self) {
        self.number = self.number.wrapping_add(1);
        self.known.clear();
        self.unreadable.clear();
    }

    pub(super) fn set_readable(&mut self, path: &Path) {
        self.unreadable.remove(path);
    }

    pub(super) fn of_pair(&self, select: &Item, candidate: &Item) -> Pair<'_> {
        let known_of_select = match self.of(&select.path) {
            Some(detected) => zoom::Select::Known(detected),
            None if self.unreadable.contains(&select.path) => zoom::Select::Unreadable,
            None => zoom::Select::Pending,
        };
        Pair {
            select: known_of_select,
            candidate: self.of(&candidate.path),
            gap: gap_between(select, candidate),
        }
    }

    /// The first of `wanted` to search now, if there is room for one more.
    fn next<'a>(
        &self,
        wanted: &'a [PathBuf],
        is_loaded: impl Fn(&Path) -> bool,
    ) -> Option<&'a PathBuf> {
        if self.running.len() >= MAX_DETECTIONS {
            return None;
        }
        wanted.iter().find(|path| {
            !self.known.contains_key(*path)
                && !self.running.contains(&(self.number, (*path).clone()))
                && is_loaded(path)
        })
    }
}

pub(super) fn gap_between(one: &Item, other: &Item) -> Gap {
    if one.capture_time.within_burst_threshold(&other.capture_time) {
        Gap::QuickSuccession
    } else {
        Gap::Longer
    }
}

impl Ferrocull {
    /// The photos whose faces are of use now, the ones shown first. None while the
    /// photos are fitted: a search takes the processor from the previews that load,
    /// and every step would be slower.
    fn photos_to_search(&self) -> Vec<PathBuf> {
        let indices = match &self.view_mode {
            ViewMode::Grid => Vec::new(),
            ViewMode::Preview(p) if p.zoom == Pane::Fitted => Vec::new(),
            ViewMode::Compare(cmp) if cmp.zoom.are_fitted() => Vec::new(),
            ViewMode::Preview(p) => self.with_neighbours(p.index).collect(),
            ViewMode::Compare(cmp) => vec![cmp.select_index, cmp.candidate_index],
        };
        indices
            .into_iter()
            .map(|idx| self.media.item(idx).path.clone())
            .collect()
    }

    /// Search as many of the photos to search as there is room for. `just_loaded`
    /// is one that is not in the preview cache yet.
    pub(super) fn detect_faces(&mut self, just_loaded: Option<(&Path, &Handle)>) -> Task<Message> {
        let wanted = self.photos_to_search();
        let loaded = |path: &Path| match just_loaded {
            Some((loaded, handle)) if loaded == path => Some(handle),
            _ => self
                .preview_cache
                .get(path)
                .map(iced::widget::image::Allocation::handle),
        };
        let mut searches = Vec::new();
        while let Some(path) = self.faces.next(&wanted, |path| loaded(path).is_some()) {
            let Some(Handle::Bytes(_, preview)) = loaded(path) else {
                unreachable!("previews are loaded as encoded bytes");
            };
            let visit = self.faces.number;
            self.faces.running.insert((visit, path.clone()));
            searches.push(detect(visit, path.clone(), preview.clone()));
        }
        Task::batch(searches)
    }

    pub(super) fn handle_faces_detected(
        &mut self,
        visit: u64,
        path: PathBuf,
        result: Result<Faces, String>,
    ) -> Task<Message> {
        let detected = match result {
            Ok(found) => Detected::Found(found),
            Err(e) => {
                tracing::warn!(path = %path.display(), "face detection failed: {e}");
                Detected::Failed
            }
        };
        self.faces.running.remove(&(visit, path.clone()));
        if visit == self.faces.number {
            self.faces.known.insert(path, detected);
        }
        self.settle_zoom();
        self.detect_faces(None)
    }

    /// Nothing will be known of the photo at `path`, so nothing waits for it.
    pub(super) fn handle_unreadable_preview(&mut self, path: PathBuf) {
        self.faces.unreadable.insert(path);
        self.settle_zoom();
    }

    /// Place the photos shown that wait for what is known now.
    pub(super) fn settle_zoom(&mut self) {
        match &mut self.view_mode {
            ViewMode::Grid => {}
            ViewMode::Preview(p) => p.zoom.settle(self.faces.of(&self.media.item(p.index).path)),
            ViewMode::Compare(_) => self.zoom_compare(|zoom, _, photos| zoom.settle(photos)),
        }
    }
}

fn detect(visit: u64, path: PathBuf, preview: impl AsRef<[u8]> + Send + 'static) -> Task<Message> {
    Task::perform(
        tokio::task::spawn_blocking(move || faces::detect(preview.as_ref())),
        move |result| {
            let result = match result {
                Ok(result) => result.map_err(|e| e.to_string()),
                Err(e) => Err(format!("face detection task panicked: {e}")),
            };
            Message::FacesDetected(visit, path, result)
        },
    )
}

#[cfg(test)]
mod tests {
    use std::{path::PathBuf, time::Duration};

    use ferrocull_core::media::CaptureTime;
    use iced::{advanced::image::Renderer as _, widget::image::Handle};

    use super::{Ferrocull, MAX_DETECTIONS, ViewMode, Visit};
    use crate::{
        app::{tests::app, update},
        headless,
        media_view::MediaView,
        messages::{Message, compare, grid, preview},
        widgets::viewer::Direction,
        zoom::{
            Detected, Lost, Pane, Panes,
            tests::{assert_view, drag, found, wheel},
        },
    };

    /// `a`, `b` and `c` of the app, with `b` 0.2 s after `a` and `c` 3 s after `b`.
    fn shoot(dir: &tempfile::TempDir) -> Ferrocull {
        let mut state = app(dir);
        let taken = state.media.item(0).capture_time.second;
        let mut frames: Vec<_> = (0..3).map(|idx| state.media.item(idx).clone()).collect();
        frames[1].capture_time = CaptureTime::new(taken, 200_000_000);
        frames[2].capture_time = CaptureTime::new(taken + Duration::from_secs(3), 200_000_000);
        state.config.view.group_bursts = false;
        state.media = MediaView::new();
        for frame in frames {
            state.media.insert(frame, &state.config.params());
        }
        drop(update(
            &mut state,
            Message::Grid(grid::Message::OpenPreview(0)),
        ));
        state
    }

    fn send(state: &mut Ferrocull, message: preview::Message) {
        drop(update(state, Message::Preview(message)));
    }

    /// The faces of the photo `name` arrive, each by its eyes and its width.
    fn arrive(state: &mut Ferrocull, name: &str, faces: &[(f32, f32, f32)]) {
        let Detected::Found(faces) = found(faces) else {
            unreachable!("made of faces");
        };
        let visit = state.faces.number;
        let path = PathBuf::from("/src").join(name);
        drop(update(
            state,
            Message::FacesDetected(visit, path, Ok(faces)),
        ));
    }

    fn zoom(state: &Ferrocull) -> &Pane {
        let ViewMode::Preview(p) = &state.view_mode else {
            panic!("no preview");
        };
        &p.zoom
    }

    fn picture() -> Vec<u8> {
        let picture = image::RgbImage::from_pixel(8, 8, image::Rgb([9; 3]));
        let mut png = std::io::Cursor::new(Vec::new());
        picture
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("encode a picture");
        png.into_inner()
    }

    /// Puts the photo `name` in the preview cache.
    fn load(state: &mut Ferrocull, name: &str) {
        let allocation = headless::renderer()
            .load_image(&Handle::from_bytes(picture()))
            .expect("load a picture");
        state
            .preview_cache
            .insert(PathBuf::from("/src").join(name), allocation);
    }

    fn running(state: &Ferrocull) -> Vec<&str> {
        let mut names: Vec<_> = state
            .faces
            .running
            .iter()
            .filter_map(|(_, path)| path.file_name()?.to_str())
            .collect();
        names.sort_unstable();
        names
    }

    #[tokio::test]
    async fn the_zoom_opens_when_the_faces_arrive() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = shoot(&dir);
        send(&mut state, preview::Message::ToggleZoom);
        assert_view(zoom(&state), 1.0, 0.5, 0.5);
        arrive(&mut state, "b", &[(0.7, 0.7, 0.1)]);
        assert_view(zoom(&state), 1.0, 0.5, 0.5);
        arrive(&mut state, "a", &[(0.3, 0.4, 0.1)]);
        assert_view(zoom(&state), 4.0, 0.3, 0.4);
    }

    #[tokio::test]
    async fn a_step_before_the_faces_arrive_zooms_on_the_photo_reached() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = shoot(&dir);
        send(&mut state, preview::Message::ToggleZoom);
        send(&mut state, preview::Message::Next);
        arrive(&mut state, "a", &[(0.3, 0.4, 0.1)]);
        assert_view(zoom(&state), 1.0, 0.5, 0.5);
        arrive(&mut state, "b", &[(0.7, 0.6, 0.1)]);
        assert_view(zoom(&state), 4.0, 0.7, 0.6);
    }

    /// The photos are not a burst: grouping is off.
    #[tokio::test]
    async fn a_step_follows_the_person_only_in_quick_succession() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = shoot(&dir);
        arrive(&mut state, "a", &[(0.3, 0.4, 0.05)]);
        arrive(&mut state, "b", &[(0.7, 0.5, 0.09), (0.32, 0.4, 0.05)]);
        arrive(&mut state, "c", &[(0.7, 0.5, 0.09), (0.32, 0.4, 0.05)]);
        send(&mut state, preview::Message::ToggleZoom);
        send(&mut state, preview::Message::Next);
        assert_view(zoom(&state), 4.0, 0.32, 0.4);
        send(&mut state, preview::Message::Next);
        assert_view(zoom(&state), 4.0, 0.7, 0.5);
    }

    #[tokio::test]
    async fn a_photo_is_drawn_once_its_place_is_known() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = shoot(&dir);
        arrive(&mut state, "a", &[(0.3, 0.4, 0.1)]);
        send(&mut state, preview::Message::ToggleZoom);
        send(&mut state, preview::Message::Next);
        load(&mut state, "b");
        assert!(state.photograph(1, zoom(&state)).is_none());
        arrive(&mut state, "b", &[(0.35, 0.4, 0.1)]);
        let (_, view) = state.photograph(1, zoom(&state)).expect("a photo to draw");
        assert_eq!(Some(view), zoom(&state).view());
    }

    #[tokio::test]
    async fn a_rating_that_moves_on_follows_the_person() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = shoot(&dir);
        arrive(&mut state, "a", &[(0.3, 0.4, 0.05)]);
        arrive(&mut state, "b", &[(0.7, 0.5, 0.09), (0.32, 0.4, 0.05)]);
        send(&mut state, preview::Message::ToggleZoom);
        send(
            &mut state,
            preview::Message::ViewStateChanged(drag(0.1, 0.0)),
        );
        send(&mut state, preview::Message::NavigateTo(1));
        assert_view(zoom(&state), 4.0, 0.42, 0.4);
    }

    #[tokio::test]
    async fn the_next_face_is_followed() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = shoot(&dir);
        arrive(&mut state, "a", &[(0.7, 0.5, 0.09), (0.3, 0.4, 0.05)]);
        arrive(&mut state, "b", &[(0.7, 0.5, 0.09), (0.32, 0.4, 0.05)]);
        send(&mut state, preview::Message::ToggleZoom);
        send(&mut state, preview::Message::NextFace);
        assert_view(zoom(&state), 4.0, 0.3, 0.4);
        send(&mut state, preview::Message::Next);
        assert_view(zoom(&state), 4.0, 0.32, 0.4);
    }

    #[tokio::test]
    async fn a_failed_search_opens_on_the_center() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = shoot(&dir);
        send(&mut state, preview::Message::ToggleZoom);
        let failed = Message::FacesDetected(0, PathBuf::from("/src/a"), Err("bad data".into()));
        drop(update(&mut state, failed));
        assert_view(zoom(&state), 4.0, 0.5, 0.5);
        assert_eq!(zoom(&state).lost(), Some(Lost::DetectionFailed));
    }

    #[tokio::test]
    async fn folding_the_burst_ends_the_wait() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = shoot(&dir);
        let mut third = state.media.item(1).clone();
        third.path.set_file_name("d");
        third.capture_time.subsec_nanos *= 2;
        state.media.insert(third, &state.config.params());
        state.config.view.group_bursts = true;
        state.rebuild_view();
        send(&mut state, preview::Message::ToggleBurst);
        send(&mut state, preview::Message::Next);
        send(&mut state, preview::Message::ToggleZoom);
        assert_eq!(*zoom(&state), Pane::Waiting);
        send(&mut state, preview::Message::ToggleBurst);
        arrive(&mut state, "a", &[(0.3, 0.4, 0.1)]);
        assert_eq!(*zoom(&state), Pane::Fitted);
    }

    #[tokio::test]
    async fn nothing_found_is_kept_when_the_preview_closes() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = shoot(&dir);
        load(&mut state, "a");
        send(&mut state, preview::Message::ToggleZoom);
        arrive(&mut state, "b", &[(0.3, 0.4, 0.1)]);
        assert_eq!(running(&state), ["a"]);
        let visit = state.faces.number;
        send(&mut state, preview::Message::Close);
        assert!(state.faces.known.is_empty());
        assert_eq!(running(&state), ["a"], "it still takes memory");
        let late = Message::FacesDetected(visit, PathBuf::from("/src/a"), Err("late".into()));
        drop(update(&mut state, late));
        assert!(state.faces.known.is_empty());
        assert_eq!(running(&state), [""; 0]);
    }

    fn in_compare(dir: &tempfile::TempDir) -> Ferrocull {
        let mut state = shoot(dir);
        send_compare(&mut state, compare::Message::EnterHorizontal);
        state
    }

    fn send_compare(state: &mut Ferrocull, message: compare::Message) {
        drop(update(state, Message::Compare(message)));
    }

    fn panes(state: &Ferrocull) -> &Panes {
        let ViewMode::Compare(cmp) = &state.view_mode else {
            panic!("no compare");
        };
        &cmp.zoom
    }

    #[tokio::test]
    async fn compare_shows_the_person_of_the_select_whatever_the_gap() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = in_compare(&dir);
        arrive(&mut state, "b", &[(0.7, 0.5, 0.09), (0.32, 0.4, 0.05)]);
        send_compare(&mut state, compare::Message::ToggleZoom);
        assert_view(&panes(&state).candidate, 1.0, 0.5, 0.5);
        arrive(&mut state, "a", &[(0.3, 0.4, 0.05)]);
        assert_view(&panes(&state).select, 4.0, 0.3, 0.4);
        assert_view(&panes(&state).candidate, 4.0, 0.32, 0.4);

        // `c` was taken 3.2 s after the select.
        send_compare(&mut state, compare::Message::CandidateNext);
        assert_eq!(panes(&state).candidate.view(), None);
        arrive(&mut state, "c", &[(0.9, 0.8, 0.3), (0.7, 0.5, 0.05)]);
        assert_view(&panes(&state).candidate, 4.0, 0.7, 0.5);
    }

    #[tokio::test]
    async fn a_rating_in_compare_keeps_the_drag_on_the_next_candidate() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = in_compare(&dir);
        for name in ["a", "b", "c"] {
            arrive(&mut state, name, &[(0.3, 0.4, 0.05)]);
        }
        send_compare(&mut state, compare::Message::ToggleZoom);
        send_compare(
            &mut state,
            compare::Message::ViewStateChanged(compare::Pane::Select, drag(0.1, 0.0)),
        );
        send_compare(&mut state, compare::Message::CandidateNavigateTo(2));
        assert_view(&panes(&state).candidate, 4.0, 0.4, 0.4);
    }

    #[tokio::test]
    async fn the_next_face_acts_on_the_active_pane() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = in_compare(&dir);
        for name in ["a", "b", "c"] {
            arrive(&mut state, name, &[(0.3, 0.4, 0.06), (0.6, 0.4, 0.05)]);
        }
        send_compare(&mut state, compare::Message::ToggleZoom);
        send_compare(
            &mut state,
            compare::Message::ActivePaneChanged(compare::Pane::Candidate),
        );
        send_compare(&mut state, compare::Message::NextFace);
        assert_view(&panes(&state).select, 4.0, 0.3, 0.4);
        assert_view(&panes(&state).candidate, 4.0, 0.6, 0.4);
        send_compare(&mut state, compare::Message::Promote);
        assert_view(&panes(&state).select, 4.0, 0.6, 0.4);
        assert_view(&panes(&state).candidate, 4.0, 0.6, 0.4);
    }

    #[tokio::test]
    async fn a_rating_that_moves_on_to_the_candidate_shown_keeps_its_face() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = in_compare(&dir);
        for name in ["a", "b"] {
            arrive(&mut state, name, &[(0.3, 0.4, 0.06), (0.6, 0.4, 0.05)]);
        }
        send_compare(&mut state, compare::Message::ToggleZoom);
        send_compare(
            &mut state,
            compare::Message::ActivePaneChanged(compare::Pane::Candidate),
        );
        send_compare(&mut state, compare::Message::NextFace);
        send_compare(&mut state, compare::Message::CandidateNavigateTo(1));
        assert_view(&panes(&state).candidate, 4.0, 0.6, 0.4);
    }

    #[tokio::test]
    async fn a_select_that_does_not_load_frees_the_candidate() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = in_compare(&dir);
        arrive(&mut state, "b", &[(0.3, 0.4, 0.1)]);
        send_compare(&mut state, compare::Message::ToggleZoom);
        assert_view(&panes(&state).candidate, 1.0, 0.5, 0.5);
        let failed = Message::PreviewLoaded(
            state.preview_generation,
            PathBuf::from("/src/a"),
            Err("no preview".into()),
        );
        drop(update(&mut state, failed));
        assert_view(&panes(&state).candidate, 4.0, 0.3, 0.4);
    }

    #[tokio::test]
    async fn a_select_that_loads_at_last_is_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = in_compare(&dir);
        arrive(&mut state, "b", &[(0.7, 0.5, 0.09), (0.32, 0.4, 0.05)]);
        let failed = Message::PreviewLoaded(
            state.preview_generation,
            PathBuf::from("/src/a"),
            Err("no preview".into()),
        );
        drop(update(&mut state, failed));
        receive(&mut state, "a");
        send_compare(&mut state, compare::Message::ToggleZoom);
        assert_view(&panes(&state).candidate, 1.0, 0.5, 0.5);
        arrive(&mut state, "a", &[(0.3, 0.4, 0.05)]);
        assert_view(&panes(&state).candidate, 4.0, 0.32, 0.4);
    }

    #[tokio::test]
    async fn a_select_without_a_face_leaves_the_candidate_on_its_largest() {
        let dir = tempfile::tempdir().unwrap();
        for (result, lost) in [
            (Ok(&[][..]), Lost::NoFace),
            (Err("bad data"), Lost::DetectionFailed),
        ] {
            let mut state = in_compare(&dir);
            match result {
                Ok(faces) => arrive(&mut state, "a", faces),
                Err(e) => {
                    let visit = state.faces.number;
                    let failed =
                        Message::FacesDetected(visit, PathBuf::from("/src/a"), Err(e.into()));
                    drop(update(&mut state, failed));
                }
            }
            arrive(&mut state, "b", &[(0.3, 0.4, 0.1)]);
            send_compare(&mut state, compare::Message::ToggleZoom);
            assert_eq!(panes(&state).select.lost(), Some(lost));
            assert_view(&panes(&state).candidate, 4.0, 0.3, 0.4);
        }
    }

    #[tokio::test]
    async fn a_search_that_ends_starts_the_one_that_had_no_room() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = shoot(&dir);
        send(&mut state, preview::Message::Next);
        for name in ["a", "b", "c"] {
            load(&mut state, name);
        }
        send(&mut state, preview::Message::ToggleZoom);
        assert_eq!(running(&state).len(), MAX_DETECTIONS);
        arrive(&mut state, "b", &[]);
        assert_eq!(running(&state), ["a", "c"]);
    }

    #[tokio::test]
    async fn photos_loaded_before_the_zoom_in_compare_are_searched() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = in_compare(&dir);
        for name in ["a", "b"] {
            load(&mut state, name);
        }
        assert_eq!(running(&state), [""; 0]);
        send_compare(&mut state, compare::Message::ToggleZoom);
        assert_eq!(running(&state), ["a", "b"]);
    }

    /// Such a photo sends no message that would start it.
    #[tokio::test]
    async fn a_step_to_a_loaded_photo_searches_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = shoot(&dir);
        send(&mut state, preview::Message::ToggleZoom);
        for name in ["a", "b"] {
            load(&mut state, name);
        }
        assert_eq!(running(&state), [""; 0]);
        send(&mut state, preview::Message::Next);
        assert_eq!(running(&state), ["a", "b"]);
    }

    /// The preview of the photo `name` arrives from its file.
    fn receive(state: &mut Ferrocull, name: &str) {
        let loaded = Message::PreviewLoaded(
            state.preview_generation,
            PathBuf::from("/src").join(name),
            Ok(picture()),
        );
        drop(update(state, loaded));
    }

    #[tokio::test]
    async fn a_photo_that_loads_while_zoomed_is_searched() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = shoot(&dir);
        send(&mut state, preview::Message::ToggleZoom);
        receive(&mut state, "a");
        assert_eq!(running(&state), ["a"]);
    }

    #[tokio::test]
    async fn a_photo_that_loads_while_zoomed_in_compare_is_searched() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = in_compare(&dir);
        send_compare(&mut state, compare::Message::ToggleZoom);
        receive(&mut state, "b");
        assert_eq!(running(&state), ["b"]);
    }

    #[tokio::test]
    async fn a_photo_is_searched_once_it_is_zoomed() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = shoot(&dir);
        load(&mut state, "a");
        receive(&mut state, "b");
        send(&mut state, preview::Message::Next);
        send(&mut state, preview::Message::Prev);
        assert_eq!(running(&state), [""; 0]);
        send(
            &mut state,
            preview::Message::ViewStateChanged(wheel(Direction::In)),
        );
        assert_eq!(running(&state), ["a"]);
    }

    #[tokio::test]
    async fn the_photos_of_compare_are_searched_once_they_are_zoomed() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = in_compare(&dir);
        load(&mut state, "a");
        send_compare(&mut state, compare::Message::CandidateNext);
        assert_eq!(running(&state), [""; 0]);
        send_compare(
            &mut state,
            compare::Message::ViewStateChanged(compare::Pane::Select, wheel(Direction::In)),
        );
        assert_eq!(running(&state), ["a"]);
    }

    #[test]
    fn the_next_search_is_the_first_photo_that_needs_one() {
        let wanted = ["a", "b", "c"].map(PathBuf::from);
        let [a, b, c] = &wanted;
        let mut visit = Visit::default();
        visit.known.insert(a.clone(), Detected::Failed);
        visit.running.insert((0, b.clone()));
        assert_eq!(visit.next(&wanted, |_| true), Some(c));
        assert_eq!(visit.next(&wanted, |path| path != c), None, "not loaded");
        assert_eq!(visit.next(&wanted[..2], |_| true), None, "not wanted");
        visit.running.insert((0, c.clone()));
        assert_eq!(visit.running.len(), MAX_DETECTIONS);
        assert_eq!(visit.next(&[PathBuf::from("d")], |_| true), None);
    }
}
