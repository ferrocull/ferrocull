//! Checks the sharpness of the loaded photos in the background.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use ferrocull_core::{
    READ_CONCURRENCY,
    cache::{PreviewCache, SharpnessCache, cache_key_from_disk},
    sharpness::{self, Measurement},
    thumbnail::extract_largest_preview,
};
use ferrocull_devices::{UnmountOptions, unmount};
use iced::Task;
use tokio::sync::Semaphore;

use super::{Ferrocull, ViewMode, preview::load_kept_preview, sources::find_storage_device};
use crate::{
    media_view::is_in_sources,
    messages::Message,
    sharpness::{Check, MeasureError},
};

/// Photos measured at the same time. Each one decodes a preview and looks for
/// faces in it, which itself takes several threads.
const MAX_MEASURED: usize = 4;

/// Of the photos being measured, those whose files may be read now.
static READS: Semaphore = Semaphore::const_new(READ_CONCURRENCY);

#[derive(Default)]
pub(super) struct Background {
    running: HashSet<usize>,
    /// Sources to unmount, by the path of their device.
    unmounting: HashMap<PathBuf, Unmount>,
}

struct Unmount {
    /// None for a card that the system cannot read, which holds no photo.
    mount_point: Option<PathBuf>,
    /// False while photos are read from it, which would make it fail.
    is_sent: bool,
}

impl Unmount {
    fn holds(&self, path: &Path) -> bool {
        let mount_point = self.mount_point.as_ref();
        mount_point.is_some_and(|mount_point| path.starts_with(mount_point))
    }
}

impl Ferrocull {
    /// Start what the check can do now. Every message may be the one that makes room
    /// for more, so this runs after each.
    pub(super) fn check_sharpness(&mut self) -> Task<Message> {
        let unmounts = self.unmount_unread_sources();
        let mut measurements = Vec::new();
        while let Some(idx) = self.next_to_measure() {
            self.sharpness.running.insert(idx);
            measurements.push(self.measure(idx));
        }
        Task::batch([unmounts, Task::batch(measurements)])
    }

    /// Take in the photos that a scan brought, and look for what an earlier check
    /// kept of them. That reads nothing from their files, so it waits for nothing.
    pub(super) fn take_arrivals_for_sharpness(&mut self, photos: Vec<usize>) -> Task<Message> {
        if photos.is_empty() {
            return Task::none();
        }
        self.media.regroup_for_sharpness(&self.config.params());
        self.keep_focus_on_shown_photo();
        let paths: Vec<(usize, PathBuf)> = photos
            .into_iter()
            .map(|idx| (idx, self.media.item(idx).path.clone()))
            .collect();
        let cache = Arc::clone(&self.sharpness_cache);
        let missing = paths.iter().map(|&(idx, _)| (idx, None)).collect();
        blocking(
            move || {
                paths
                    .into_iter()
                    .map(|(idx, path)| (idx, load_kept(&cache, &path)))
                    .collect()
            },
            |result| {
                Message::KeptSharpness(result.unwrap_or_else(|e| {
                    tracing::error!("sharpness cache task failed: {e}");
                    missing
                }))
            },
        )
    }

    pub(super) fn handle_kept_sharpness(&mut self, kept: Vec<(usize, Option<Measurement>)>) {
        for (idx, measurement) in kept {
            // Two scans can look up the same photo, and the second answer can come
            // after the photo was measured.
            if matches!(self.media.checks().check(idx), Check::Measured(_)) {
                continue;
            }
            self.record_check(idx, measurement.map_or(Check::NotKept, Check::Measured));
        }
    }

    pub(super) fn handle_sharpness_measured(
        &mut self,
        idx: usize,
        result: Result<Measurement, Arc<MeasureError>>,
    ) {
        self.sharpness.running.remove(&idx);
        let check = match result {
            Ok(measurement) => Check::Measured(measurement),
            Err(error) => {
                let path = self.media.item(idx).path.display();
                tracing::warn!(%path, "sharpness not measured: {error}");
                Check::Unreadable
            }
        };
        self.record_check(idx, check);
    }

    pub(super) fn is_worth_another_check(&self, idx: usize) -> bool {
        *self.media.checks().check(idx) == Check::Unreadable
    }

    /// The cursor stays on the photo that the photographer looks at, as when a scan
    /// brings one that hides it.
    fn record_check(&mut self, idx: usize, check: Check) {
        self.media.record_check(idx, check, &self.config.params());
        self.keep_focus_on_shown_photo();
    }

    /// Unmount a source once no photo is being read from it.
    pub(super) fn request_unmount(&mut self, device_path: PathBuf, mount_point: Option<PathBuf>) {
        self.sharpness
            .unmounting
            .entry(device_path)
            .or_insert(Unmount {
                mount_point,
                is_sent: false,
            });
    }

    pub(super) fn end_unmount(&mut self, device_path: &Path) {
        self.sharpness.unmounting.remove(device_path);
    }

    fn unmount_unread_sources(&mut self) -> Task<Message> {
        let mut unmounts = Vec::new();
        let Background {
            running,
            unmounting,
        } = &mut self.sharpness;
        unmounting.retain(|device_path, waiting| {
            let is_read = running
                .iter()
                .any(|&idx| waiting.holds(&self.media.item(idx).path));
            if waiting.is_sent || is_read {
                return true;
            }
            let Some(device) = find_storage_device(&self.sources, device_path) else {
                // It was pulled out while the unmount waited.
                return false;
            };
            waiting.is_sent = true;
            let device_path = device_path.clone();
            unmounts.push(Task::perform(
                async move {
                    unmount(&device, &UnmountOptions::default())
                        .await
                        .map_err(|e| e.to_string())
                },
                move |result| Message::UnmountResult(device_path, result),
            ));
            true
        });
        Task::batch(unmounts)
    }

    /// The photo to measure now, if there is one and room for it.
    ///
    /// The photos in Preview or Compare come first, then those on screen, then the
    /// rest in display order, and at last what the filters hide. Each one brings
    /// along those of its burst, which its marks depend on, and those that a card
    /// stands for.
    fn next_to_measure(&self) -> Option<usize> {
        if self.sharpness.running.len() >= MAX_MEASURED || self.has_more_urgent_work() {
            return None;
        }
        // This runs after every message, so a finished check must cost little.
        if !(0..self.media.len()).any(|idx| self.can_measure(idx)) {
            return None;
        }
        let checks = self.media.checks();
        let viewed = match &self.view_mode {
            ViewMode::Grid => [None, None],
            ViewMode::Preview(preview) => [Some(preview.index), None],
            ViewMode::Compare(compare) => {
                [Some(compare.select_index), Some(compare.candidate_index)]
            }
        };
        let displayed = || self.media.displayed(self.config.view.ascending);
        let grouped = self.config.view.group_bursts;
        let mut seen = HashSet::new();
        viewed
            .into_iter()
            .flatten()
            .chain(displayed().filter(|idx| self.thumb_window.contains(idx)))
            .chain(displayed())
            .flat_map(|idx| self.media.represented(idx, grouped))
            .chain(0..self.media.len())
            // The first photo of a burst brings along all the others.
            .filter(|&idx| checks.burst(idx).is_none_or(|burst| seen.insert(burst)))
            .flat_map(|idx| checks.deciding_on(idx))
            .find(|&idx| self.can_measure(idx))
    }

    fn can_measure(&self, idx: usize) -> bool {
        *self.media.checks().check(idx) == Check::NotKept
            && self.media.checks().is_unfinished(idx)
            && !self.sharpness.running.contains(&idx)
            && self.is_in_selected_source(idx)
            && !self
                .sharpness
                .unmounting
                .values()
                .any(|unmount| unmount.holds(&self.media.item(idx).path))
    }

    /// The files of a source that is off may be gone.
    fn is_in_selected_source(&self, idx: usize) -> bool {
        is_in_sources(&self.media.item(idx).path, &self.config.selected_sources)
    }

    pub(super) fn left_to_check(&self) -> Option<usize> {
        self.config.blurred_only.then(|| self.unchecked())
    }

    /// Photos of the sources that are on whose marks can still change.
    fn unchecked(&self) -> usize {
        let checks = self.media.checks();
        (0..self.media.len())
            .filter(|&idx| checks.is_unfinished(idx) && self.is_in_selected_source(idx))
            .count()
    }

    /// Reading a card and decoding photos would slow these down, and what is measured
    /// while the caches move would be kept in the old place.
    fn has_more_urgent_work(&self) -> bool {
        self.cache_move_in_flight
            || self.ingest_progress.is_some()
            || self.scan_in_flight()
            || !self.preview_loading.is_empty()
    }

    fn measure(&self, idx: usize) -> Task<Message> {
        let path = self.media.item(idx).path.clone();
        let previews = Arc::clone(&self.preview_disk_cache);
        let cache = Arc::clone(&self.sharpness_cache);
        Task::perform(measure_photo(previews, cache, path), move |result| {
            Message::SharpnessMeasured(idx, result.map_err(Arc::new))
        })
    }
}

fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
    message: impl FnOnce(Result<T, tokio::task::JoinError>) -> Message + Send + 'static,
) -> Task<Message> {
    Task::perform(
        async move { tokio::task::spawn_blocking(work).await },
        message,
    )
}

/// None as well when the file or what was kept of it cannot be read: measuring it
/// tells what is wrong.
fn load_kept(cache: &SharpnessCache, path: &Path) -> Option<Measurement> {
    let key = cache_key_from_disk(path).ok()?;
    cache.load(&key).unwrap_or_else(|e| {
        tracing::warn!(path = %path.display(), "sharpness cache read failed: {e}");
        None
    })
}

/// Measure a photo in the preview that was kept of it, or in its file. That preview
/// is not kept, since one of every photo of a card would fill the disk.
async fn measure_photo(
    previews: Arc<PreviewCache>,
    cache: Arc<SharpnessCache>,
    path: PathBuf,
) -> Result<Measurement, MeasureError> {
    let read = {
        let path = path.clone();
        move || {
            let key = cache_key_from_disk(&path).map_err(|source| MeasureError::Lookup {
                path: path.clone(),
                source,
            })?;
            let preview = match load_kept_preview(&previews, &key, &path) {
                Some(preview) => preview,
                None => extract_largest_preview(&path)?,
            };
            Ok::<_, MeasureError>((key, preview))
        }
    };
    let (key, preview) = {
        let _turn = READS.acquire().await.expect("acquire a turn to read");
        tokio::task::spawn_blocking(read).await??
    };
    let measure = move || {
        let measurement = sharpness::measure(&preview)?;
        if let Err(e) = cache.put(&key, &measurement) {
            tracing::warn!(path = %path.display(), "sharpness cache write failed: {e}");
        }
        Ok(measurement)
    };
    tokio::task::spawn_blocking(measure).await?
}

#[cfg(test)]
mod tests {
    use std::{io::ErrorKind, path::PathBuf, sync::Arc};

    use ferrocull_core::{
        cache::{PreviewCache, SharpnessCache, cache_key_from_disk},
        sharpness::Score,
    };
    use ferrocull_devices::{Filesystem, Source, StorageDevice};

    use super::{
        super::{
            Ferrocull, IngestProgress,
            tests::{app, rescan, run},
            update,
        },
        MAX_MEASURED, load_kept, measure_photo,
    };
    use crate::{
        messages::{Message, filters, grid, preview, sources},
        sharpness::{Check, MeasureError, tests::measured},
    };

    fn unreadable() -> Arc<MeasureError> {
        Arc::new(MeasureError::Lookup {
            path: PathBuf::from("/src/a"),
            source: ErrorKind::NotFound.into(),
        })
    }

    fn add_burst(state: &mut Ferrocull, of: usize, names: &[&str]) {
        for name in names {
            let mut item = state.media.item(of).clone();
            item.path.set_file_name(name);
            state.media.insert(item, &state.config.params());
        }
        state.media.regroup_for_sharpness(&state.config.params());
    }

    fn find_nothing_kept(state: &mut Ferrocull) {
        for idx in 0..state.media.len() {
            state.record_check(idx, Check::NotKept);
        }
    }

    fn order(state: &mut Ferrocull) -> Vec<usize> {
        let mut order = Vec::new();
        while let Some(idx) = state.next_to_measure() {
            state.record_check(idx, Check::Unreadable);
            order.push(idx);
        }
        order
    }

    #[test]
    fn photos_on_screen_come_first_and_hidden_ones_last() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        add_burst(&mut state, 0, &["z"]);
        state.media.mutate_item(0, &state.config.params(), |item| {
            item.rating = 5;
        });
        state.config.selected_ratings.insert(0);
        state.rebuild_view();
        find_nothing_kept(&mut state);
        state.thumb_window = [2].into();
        assert_eq!(order(&mut state), [2, 3, 1, 0]);
    }

    #[test]
    fn a_card_brings_all_that_it_stands_for() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        add_burst(&mut state, 2, &["d", "e"]);
        // One card in the grid, but photos of two cameras are not compared.
        for idx in [3, 4] {
            state
                .media
                .mutate_item(idx, &state.config.params(), |item| {
                    item.capture_settings.model = Some("Z 8".to_owned());
                });
        }
        state.media.regroup_for_sharpness(&state.config.params());
        assert_eq!(state.media.checks().burst(2), None);
        find_nothing_kept(&mut state);
        state.thumb_window = [2].into();
        assert_eq!(order(&mut state), [2, 3, 4, 0, 1]);
    }

    #[tokio::test]
    async fn the_photo_in_preview_and_its_burst_go_before_what_is_on_screen() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        add_burst(&mut state, 2, &["d", "e"]);
        state.config.view.expand_bursts = true;
        state.rebuild_view();
        drop(update(
            &mut state,
            Message::Grid(grid::Message::OpenPreview(3)),
        ));
        state.preview_loading.clear();
        find_nothing_kept(&mut state);
        assert_eq!(order(&mut state), [3, 2, 4, 0, 1]);
    }

    #[tokio::test]
    async fn no_more_than_the_limit_are_measured_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        add_burst(&mut state, 0, &["d", "e", "f", "g"]);
        find_nothing_kept(&mut state);
        drop(update(&mut state, Message::Noop));
        assert_eq!(state.sharpness.running.len(), MAX_MEASURED);

        let ended = *state.sharpness.running.iter().next().unwrap();
        let failure = Message::SharpnessMeasured(ended, Err(unreadable()));
        drop(update(&mut state, failure));
        assert_eq!(state.sharpness.running.len(), MAX_MEASURED);
        assert!(!state.sharpness.running.contains(&ended));
    }

    /// Each one ends by a message that says nothing of the check, which must go on.
    #[tokio::test]
    async fn nothing_starts_during_more_urgent_work() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        find_nothing_kept(&mut state);

        state.cache_move_in_flight = true;
        drop(update(&mut state, Message::Noop));
        assert!(state.sharpness.running.is_empty(), "with a cache move");
        state.cache_move_in_flight = false;

        state.thumbnail_jobs_in_flight = 1;
        drop(update(&mut state, Message::Noop));
        assert!(state.sharpness.running.is_empty(), "with a scan");

        state.ingest_progress = Some(IngestProgress {
            total_files: 1,
            files_completed: 0,
            total_bytes: 1,
            bytes_copied: 0,
            backups: 0,
        });
        drop(update(&mut state, Message::ThumbnailsComplete));
        assert!(state.sharpness.running.is_empty(), "with an ingest");

        drop(update(
            &mut state,
            Message::Grid(grid::Message::OpenPreview(0)),
        ));
        let ingested = Message::IngestComplete(
            crate::messages::IngestResult {
                successes: Vec::new(),
                failures: Vec::new(),
            },
            crate::messages::PostIngest::default(),
        );
        drop(update(&mut state, ingested));
        assert!(state.sharpness.running.is_empty(), "with a preview loading");

        let generation = state.preview_generation;
        let loading: Vec<PathBuf> = state.preview_loading.keys().cloned().collect();
        for path in loading {
            let failure = Message::PreviewLoaded(generation, path, Err("unreadable".to_owned()));
            drop(update(&mut state, failure));
        }
        assert_eq!(state.sharpness.running.len(), 3, "once all have ended");
        drop(update(
            &mut state,
            Message::Preview(preview::Message::Close),
        ));
    }

    fn card(filesystem: Filesystem) -> StorageDevice {
        StorageDevice {
            name: "Card".to_owned(),
            filesystem,
            device_path: PathBuf::from("/dev/card"),
            total_bytes: None,
            used_bytes: None,
            #[cfg(target_os = "linux")]
            object_path: String::new(),
        }
    }

    #[tokio::test]
    async fn a_card_that_cannot_be_read_is_unmounted_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let card = card(Filesystem::Unreadable);
        let device_path = card.device_path.clone();
        state.sources = vec![Source::Storage(card)];
        state.record_check(0, Check::NotKept);
        drop(update(&mut state, Message::Noop));
        assert!(state.sharpness.running.contains(&0));
        let request = sources::Message::UnmountStorage(device_path.clone());
        drop(update(&mut state, Message::Sources(request)));
        assert!(state.sharpness.unmounting[&device_path].is_sent);
    }

    #[tokio::test]
    async fn an_unmount_waits_for_the_photos_being_read() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let card = card(Filesystem::Mounted(PathBuf::from("/src")));
        let device_path = card.device_path.clone();
        state.sources = vec![Source::Storage(card)];
        state.record_check(0, Check::NotKept);
        drop(update(&mut state, Message::Noop));
        assert!(state.sharpness.running.contains(&0));
        let is_sent = |app: &Ferrocull| app.sharpness.unmounting[&device_path].is_sent;

        let request = sources::Message::UnmountStorage(device_path.clone());
        drop(update(&mut state, Message::Sources(request)));
        assert!(!is_sent(&state));

        state.record_check(1, Check::NotKept);
        let result = Message::SharpnessMeasured(0, Ok(measured(0.9, 0.5)));
        drop(update(&mut state, result));
        assert!(is_sent(&state));
        assert!(
            state.sharpness.running.is_empty(),
            "a new check on the card"
        );
        assert_eq!(update(&mut state, Message::Noop).units(), 0, "sent twice");

        let failure = Message::UnmountResult(device_path, Err("busy".to_owned()));
        drop(update(&mut state, failure));
        assert!(state.sharpness.running.contains(&1), "the check goes on");
    }

    #[tokio::test]
    async fn a_card_pulled_out_before_its_unmount_is_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let card = card(Filesystem::Mounted(PathBuf::from("/src")));
        let request = sources::Message::UnmountStorage(card.device_path.clone());
        state.sources = vec![Source::Storage(card)];
        state.record_check(0, Check::NotKept);
        drop(update(&mut state, Message::Noop));
        drop(update(&mut state, Message::Sources(request)));
        assert_eq!(state.sharpness.unmounting.len(), 1);

        state.sources.clear();
        drop(update(
            &mut state,
            Message::SharpnessMeasured(0, Err(unreadable())),
        ));
        assert!(state.sharpness.unmounting.is_empty());
    }

    #[tokio::test]
    async fn photos_that_a_scan_brings_are_compared_as_a_burst() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        for name in ["d", "e"] {
            let mut photo = state.media.item(0).clone();
            photo.path.set_file_name(name);
            drop(rescan(&mut state, photo));
        }
        for (idx, contrast) in [(0, 0.5), (3, 1.0), (4, 0.8)] {
            let result = Message::SharpnessMeasured(idx, Ok(measured(0.9, contrast)));
            drop(update(&mut state, result));
        }
        let percent = |idx| {
            let score = state.media.checks().verdict(idx).score;
            score.map(Score::percent)
        };
        assert_eq!([0, 3, 4].map(percent), [Some(50), Some(100), Some(80)]);
    }

    #[tokio::test]
    async fn the_focus_moves_to_the_card_that_a_result_folds_it_into() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        add_burst(&mut state, 0, &["d", "e"]);
        let toggle = Message::Filters(filters::Message::BlurredOnlyToggled);
        drop(update(&mut state, toggle));
        let blurred = |idx| Message::SharpnessMeasured(idx, Ok(measured(0.1, 0.5)));
        drop(update(&mut state, blurred(0)));
        drop(update(&mut state, blurred(3)));
        state.focused_index = Some(3);

        drop(update(&mut state, blurred(4)));
        assert_eq!(state.media.visible_len(), 1);
        assert_eq!(state.focused_index, Some(0));
        assert!(state.status_message.is_none());
    }

    #[tokio::test]
    async fn the_count_of_photos_to_check_ends_at_zero() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        assert_eq!(state.left_to_check(), None, "without the filter");
        let toggle = Message::Filters(filters::Message::BlurredOnlyToggled);
        drop(update(&mut state, toggle));
        assert_eq!(state.left_to_check(), Some(3));
        let kept = vec![(0, Some(measured(0.9, 0.5))), (1, None)];
        drop(update(&mut state, Message::KeptSharpness(kept)));
        assert_eq!(state.left_to_check(), Some(2), "one is still to be read");
        for idx in [1, 2] {
            let result = Message::SharpnessMeasured(idx, Err(unreadable()));
            drop(update(&mut state, result));
        }
        assert_eq!(state.left_to_check(), Some(0));
    }

    #[tokio::test]
    async fn an_unmounted_card_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        find_nothing_kept(&mut state);
        state.config.selected_sources.clear();
        drop(update(&mut state, Message::Noop));
        assert!(state.sharpness.running.is_empty());
    }

    /// The thumbnails of a card opened again may still be loading.
    #[tokio::test]
    async fn a_kept_measurement_shows_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.thumbnail_jobs_in_flight = 1;
        let mut photo = state.media.item(0).clone();
        photo.path = PathBuf::from("/src/d");
        let lookup = rescan(&mut state, photo);
        assert_eq!(lookup.units(), 1, "not looked up during a scan");
        let kept = vec![(3, Some(measured(0.1, 0.5)))];
        drop(update(&mut state, Message::KeptSharpness(kept)));
        assert!(state.media.checks().verdict(3).is_blurred);
    }

    #[tokio::test]
    async fn a_late_lookup_does_not_erase_a_measurement() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let nothing_kept = || Message::KeptSharpness(vec![(0, None)]);
        drop(update(&mut state, nothing_kept()));
        let result = Message::SharpnessMeasured(0, Ok(measured(0.1, 0.5)));
        drop(update(&mut state, result));
        drop(update(&mut state, nothing_kept()));
        assert!(state.media.checks().verdict(0).is_blurred);
        assert!(state.sharpness.running.is_empty(), "measured again");
    }

    #[tokio::test]
    async fn a_scan_finds_what_was_kept_of_a_photo() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let photos = tempfile::tempdir().unwrap();
        let path = photos.path().join("shot.jpg");
        // Measuring it would find nothing to judge.
        image::RgbImage::new(8, 8).save(&path).unwrap();
        let key = cache_key_from_disk(&path).unwrap();
        state
            .sharpness_cache
            .put(&key, &measured(0.1, 0.5))
            .unwrap();

        let picked = sources::Message::SourceDirectoryPicked(Some(photos.path().to_owned()));
        run(&mut state, Message::Sources(picked)).await;
        let idx = state.media.index_of(&path).unwrap();
        assert!(state.media.checks().verdict(idx).is_blurred);
    }

    #[tokio::test]
    async fn a_photo_that_was_unreadable_is_checked_again_after_a_scan() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.record_check(0, Check::Unreadable);
        state.record_check(1, Check::Measured(measured(0.9, 0.5)));
        for idx in [0, 1] {
            let found = state.media.item(idx).clone();
            assert_eq!(rescan(&mut state, found).units(), 1 - idx, "photo {idx}");
        }
    }

    #[tokio::test]
    async fn a_photo_is_read_once_and_its_preview_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let previews = Arc::new(PreviewCache::open_in_root(dir.path()).unwrap());
        let cache = Arc::new(SharpnessCache::open_in_root(dir.path()).unwrap());
        let path = dir.path().join("photo.jpg");
        assert_eq!(load_kept(&cache, &path), None, "no such file");
        image::RgbImage::new(64, 64).save(&path).unwrap();
        assert_eq!(load_kept(&cache, &path), None);

        let measurement = measure_photo(previews, Arc::clone(&cache), path.clone())
            .await
            .unwrap();
        assert_eq!(load_kept(&cache, &path), Some(measurement));
        let kept = |name: &str| std::fs::read_dir(dir.path().join(name)).unwrap().count();
        assert_eq!((kept("previews"), kept("sharpness")), (0, 1));
    }
}
