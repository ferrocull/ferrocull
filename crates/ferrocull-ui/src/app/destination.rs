use std::{
    cell::Cell,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use ferrocull_core::{
    CopyError, FileCategory, MediaFile, Pattern, RenderContext,
    hooks::{Context, Spec, run_hooks},
    ingest::{self, FileResult, execute_ingest},
    media::Item,
    xmp::sidecar_path_for,
};
use iced::{Task, task::sipper};

use super::{Ferrocull, Modal, file_count, pick_folder};
use crate::messages::{
    FailureInfo, IngestResult, IngestSnapshot, Message, PostIngest, SuccessInfo, destination,
};

pub(super) fn update(state: &mut Ferrocull, msg: destination::Message) -> Task<Message> {
    match msg {
        destination::Message::PhotosDestChanged(path) => {
            state.photos_dest = path;
            state.persist_settings();
        }
        destination::Message::VideosDestChanged(path) => {
            state.videos_dest = path;
            state.persist_settings();
        }
        destination::Message::PhotoPatternChanged(pattern) => {
            state.photo_pattern = pattern;
            state.persist_settings();
        }
        destination::Message::VideoPatternChanged(pattern) => {
            state.video_pattern = pattern;
            state.persist_settings();
        }
        destination::Message::PatternSaveToggled(pattern) => {
            if let Some(pos) = state.saved_patterns.iter().position(|p| *p == pattern) {
                state.saved_patterns.remove(pos);
            } else {
                state.saved_patterns.insert(0, pattern);
            }
            state.persist_settings();
        }
        destination::Message::BrowsePhotosDest => {
            return pick_folder(|opt| {
                Message::Destination(destination::Message::PhotosDestPicked(opt))
            });
        }
        destination::Message::BrowseVideosDest => {
            return pick_folder(|opt| {
                Message::Destination(destination::Message::VideosDestPicked(opt))
            });
        }
        destination::Message::PhotosDestPicked(None)
        | destination::Message::VideosDestPicked(None)
        | destination::Message::BackupDestPicked(None) => {}
        destination::Message::PhotosDestPicked(Some(path)) => {
            state.photos_dest = path.display().to_string();
            state.persist_settings();
        }
        destination::Message::VideosDestPicked(Some(path)) => {
            state.videos_dest = path.display().to_string();
            state.persist_settings();
        }
        destination::Message::JobCodeChanged(code) => {
            if code.is_empty()
                || Path::new(&code)
                    .file_name()
                    .is_some_and(|f| f == code.as_str())
            {
                state.job_code = code;
            }
        }
        destination::Message::JobCodeSelected(code) => {
            state.job_code_history.add(&code);
            state
                .metadata
                .set_job_code_history(state.job_code_history.codes());
            state.job_code = code;
        }
        destination::Message::AddBackupClicked => {
            return pick_folder(|opt| {
                Message::Destination(destination::Message::BackupDestPicked(opt))
            });
        }
        destination::Message::RemoveBackup(path) => {
            state.backup_destinations.retain(|backup| *backup != path);
            state.persist_settings();
        }
        destination::Message::BackupDestPicked(Some(path)) => state.handle_backup_picked(path),
        destination::Message::DeleteAfterIngestToggled => {
            // A running ingest keeps the setting it started with, so a press
            // queued before it started must not make the panel say otherwise.
            if state.ingest_progress.is_none() {
                state.delete_after_ingest = !state.delete_after_ingest;
                state.persist_settings();
            }
        }
        // The view offers neither press while an ingest runs, so this one was
        // queued before it was redrawn: a repeat of the press that started the
        // ingest, with nothing to report.
        destination::Message::StartIngest | destination::Message::RetryFailedIngest
            if state.ingest_progress.is_some() => {}
        destination::Message::StartIngest => return state.handle_start_ingest(),
        destination::Message::ToggleIngestFailures => {
            state.modal = if matches!(state.modal, Some(Modal::IngestFailures)) {
                None
            } else {
                Some(Modal::IngestFailures)
            };
        }
        destination::Message::RetryFailedIngest => {
            state.modal = None;
            return state.handle_retry_failed_ingest();
        }
    }
    Task::none()
}

fn results_to_ingest_result(results: Vec<FileResult>) -> IngestResult {
    let mut successes = Vec::new();
    let mut failures = Vec::new();
    for result in results {
        match result {
            // A file whose backup copies failed is not done: keeping it in
            // the failure list keeps it tagged, in the working set, and
            // reachable by "Retry failed", which repairs the missing backups
            // by matching the intact primary copy. The retry reuses the
            // rendering so it finds that copy even under a per-run token
            // like {sequence}.
            Ok(s) if !s.backup_failures.is_empty() => {
                // Not all of them are backups: a paired file that missed the
                // primary destination is here too, so each names its own path.
                let mut reasons: Vec<_> = s
                    .backup_failures
                    .iter()
                    .map(|(_, e)| failure_reason(e))
                    .collect();
                // An unreadable source fails every destination the same way.
                reasons.dedup();
                failures.push(FailureInfo {
                    source: s.source,
                    error: reasons.join("\n"),
                    rendered_dest: s.rendered_dest,
                });
            }
            Ok(s) => successes.push(SuccessInfo {
                source: s.source,
                destination: s.destination,
                checksum: s.checksum,
            }),
            // A real failure left nothing at the destination worth matching,
            // so its retry renders fresh; reusing the old rendering would
            // also pin an invalid pattern the user has since fixed.
            Err(f) => failures.push(FailureInfo {
                source: f.source,
                error: failure_reason(&f.error),
                rendered_dest: None,
            }),
        }
    }
    IngestResult {
        successes,
        failures,
    }
}

/// Why a file was not ingested, for the dialog that already names the file.
fn failure_reason(error: &ingest::Error) -> String {
    match error {
        // The file read may be one paired with the file the dialog names.
        ingest::Error::Copy(CopyError::Read { src, source }) => {
            format!("Could not read {}: {}", src.display(), cause(source))
        }
        ingest::Error::Copy(CopyError::Io { dest, source, .. }) => {
            format!("Could not copy it to {}: {}", dest.display(), cause(source))
        }
        ingest::Error::Copy(CopyError::DestinationExists { path }) => {
            format!("Another file is already there: {}", path.display())
        }
        ingest::Error::Copy(CopyError::SourceChanged { src }) => {
            format!("{} changed while it was being copied.", src.display())
        }
        ingest::Error::Copy(CopyError::DestinationChanged { path }) => {
            format!("The copy was changed during the ingest: {}", path.display())
        }
        ingest::Error::Xmp { dest, source } => {
            format!(
                "Could not write its XMP sidecar {}: {}",
                sidecar_path_for(dest).display(),
                cause(source)
            )
        }
        ingest::Error::InvalidDestinationPath { rendered, .. } => {
            format!("The rename pattern gives an unusable path: {rendered}")
        }
    }
}

/// What the system said, without the number that ends it, which means nothing to
/// a reader.
fn cause(error: &std::io::Error) -> String {
    let text = error.to_string();
    text.split_once(" (os error")
        .map_or(&*text, |(words, _)| words)
        .to_owned()
}

/// Render the item's destination with the pattern matching its media type,
/// consuming the next per-run sequence number.
fn render_destination(
    item: &Item,
    photo_pattern: &Pattern,
    video_pattern: &Pattern,
    sequence: &Cell<u32>,
    job_code: &str,
) -> String {
    let pattern = if item.media_type == FileCategory::Video {
        video_pattern
    } else {
        photo_pattern
    };

    let stem = item
        .path
        .file_stem()
        .expect("scanned file has stem")
        .to_string_lossy()
        .into_owned();
    let ext = item
        .path
        .extension()
        .expect("scanned file has extension")
        .to_string_lossy()
        .into_owned();
    let ctx = RenderContext {
        datetime: item.capture_time.second,
        filename: stem,
        extension: ext,
        camera_make: item.capture_settings.make.clone(),
        camera_model: item.capture_settings.model.clone(),
        sequence: {
            sequence.update(|s| s + 1);
            sequence.get()
        },
        iso: item.capture_settings.iso,
        aperture: item.capture_settings.aperture,
        shutter: item.capture_settings.exposure_time,
        focal_length: item.capture_settings.focal_length,
        job_code: (!job_code.is_empty()).then(|| job_code.to_owned()),
    };
    pattern.render(&ctx)
}

fn item_to_media_file(
    item: &Item,
    photo_pattern: &Pattern,
    video_pattern: &Pattern,
    sequence: &Cell<u32>,
    job_code: &str,
    reused_rendering: Option<&str>,
) -> MediaFile {
    // A rendering reused from a failed run replaces the pattern render
    // entirely, leaving the per-run sequence counter untouched: a phantom
    // increment would skew the numbers of freshly rendered siblings.
    let rendered_dest = Some(reused_rendering.map_or_else(
        || render_destination(item, photo_pattern, video_pattern, sequence, job_code),
        str::to_owned,
    ));

    MediaFile {
        path: item.path.clone(),
        datetime: item.capture_time.second,
        media_type: item.media_type,
        paired_files: item.paired.clone(),
        sidecars: item.sidecars.clone(),
        xmp_sidecar: item.xmp_sidecar.clone(),
        rating: item.rating,
        color_label: item.color_label,
        rendered_dest,
    }
}

impl Ferrocull {
    /// Handle ingest start: ingest the current selection.
    fn handle_start_ingest(&mut self) -> Task<Message> {
        let files: Vec<(usize, Option<String>)> =
            self.selected.iter().map(|&idx| (idx, None)).collect();
        self.start_ingest_for(&files)
    }

    /// The files that failed last time and are still to be ingested. Untagging or
    /// rejecting one takes it out, and tagging it again brings it back. One that
    /// is no longer loaded stays, so its failure does not go unseen.
    pub(super) fn failures_to_retry(&self) -> impl Iterator<Item = &FailureInfo> {
        self.last_ingest_failures.iter().filter(|failure| {
            self.media
                .index_of(&failure.source)
                .is_none_or(|idx| self.selected.contains(&idx))
        })
    }

    /// Re-run ingest for exactly the files of [`Self::failures_to_retry`].
    fn handle_retry_failed_ingest(&mut self) -> Task<Message> {
        let total = self.failures_to_retry().count();
        // filter_map, not map+expect: a rescan between failure and retry can
        // legitimately drop failed sources from the loaded set.
        let files: Vec<(usize, Option<String>)> = self
            .failures_to_retry()
            .filter_map(|failure| {
                self.media
                    .index_of(&failure.source)
                    .map(|idx| (idx, failure.rendered_dest.clone()))
            })
            .collect();
        if files.is_empty() {
            self.error(format!(
                "{total} failed file(s) are no longer loaded — rescan the source and ingest again"
            ));
            return Task::none();
        }
        if files.len() < total {
            self.echo(format!(
                "Retrying {} of {total} failed files — the rest are no longer loaded",
                files.len()
            ));
        }
        self.start_ingest_for(&files)
    }

    /// Ingest the given items: create sipper for progress tracking. Each item
    /// may carry a rendering from a previous run to reuse in place of the
    /// pattern, so a retry targets the destination the failed run used.
    fn start_ingest_for(&mut self, files: &[(usize, Option<String>)]) -> Task<Message> {
        let photo_pattern = match Pattern::parse(&self.photo_pattern) {
            Ok(pattern) => pattern,
            Err(e) => {
                self.error(format!("Invalid photo pattern: {e}"));
                return Task::none();
            }
        };
        let video_pattern = match Pattern::parse(&self.video_pattern) {
            Ok(pattern) => pattern,
            Err(e) => {
                self.error(format!("Invalid video pattern: {e}"));
                return Task::none();
            }
        };
        let sequence = Cell::new(0u32);

        let selected: Vec<MediaFile> = files
            .iter()
            .map(|(idx, rendered_override)| {
                item_to_media_file(
                    self.media.item(*idx),
                    &photo_pattern,
                    &video_pattern,
                    &sequence,
                    &self.job_code,
                    rendered_override.as_deref(),
                )
            })
            .collect();

        if selected.is_empty() {
            return Task::none();
        }

        self.status_message = None;
        let total_files = selected.len();
        let total_bytes: u64 = files
            .iter()
            .map(|&(idx, _)| self.media.item(idx).size)
            .sum();
        let job = ingest::Job {
            files: selected,
            dest_base: PathBuf::from(&self.photos_dest),
            videos_dest: PathBuf::from(&self.videos_dest),
            backup_destinations: self.backup_destinations.clone(),
            delete_after_ingest: self.delete_after_ingest,
        };

        let post_ingest = PostIngest {
            enabled_hooks: self.hooks.values().filter(|h| h.enabled).cloned().collect(),
            dest_dir: job.dest_base.clone(),
        };

        self.last_ingest_failures.clear();
        self.modal = None;
        self.ingest_progress = Some(super::IngestProgress {
            total_files,
            files_completed: 0,
            total_bytes,
            bytes_copied: 0,
            backups: job.backup_destinations.len(),
        });

        let ingest_sipper = sipper(async move |mut sender| {
            let tracker = Arc::new(ingest::Tracker::default());
            let worker_tracker = Arc::clone(&tracker);
            let mut handle =
                tokio::task::spawn_blocking(move || execute_ingest(&job, &worker_tracker));

            let snapshot = |counters: &ingest::Tracker| IngestSnapshot {
                files_completed: counters.files_completed.load(Ordering::Relaxed),
                bytes_copied: counters.bytes_copied.load(Ordering::Relaxed),
            };
            let mut ticks = tokio::time::interval(Duration::from_millis(100));
            let results = loop {
                tokio::select! {
                    joined = &mut handle => break joined.expect("ingest task panicked"),
                    _ = ticks.tick() => sender.send(snapshot(&tracker)).await,
                }
            };
            sender.send(snapshot(&tracker)).await;

            // The dialog leaves out what only helps a diagnosis, such as the
            // system's error code. Debug, because an XMP error's text omits its
            // cause.
            for failure in results.iter().filter_map(|result| result.as_ref().err()) {
                tracing::warn!(
                    source = %failure.source.display(),
                    destination = %failure.destination.display(),
                    error = ?failure.error,
                    "file not ingested"
                );
            }
            results_to_ingest_result(results)
        });

        Task::sip(
            ingest_sipper,
            Message::IngestProgressUpdate,
            move |result| Message::IngestComplete(result, post_ingest),
        )
    }

    pub(super) fn handle_ingest_complete(
        &mut self,
        result: &IngestResult,
        post_ingest: PostIngest,
    ) -> Task<Message> {
        self.ingest_progress = None;
        self.last_ingest_failures.clone_from(&result.failures);
        let ingested: Vec<usize> = result
            .successes
            .iter()
            .map(|success| {
                let idx = self
                    .media
                    .index_of(&success.source)
                    .expect("an ingested file's path must resolve to a media item");
                self.media
                    .mutate_item(idx, &self.config.params(), |item| item.is_ingested = true);
                self.metadata.record_ingest(
                    &self.media.item(idx).fingerprint(),
                    &success.checksum,
                    &success.destination,
                );
                idx
            })
            .collect();
        if !ingested.is_empty() {
            // A tag lives until its frame is ingested, so clearing it is durable
            // and keyed the same way the ingest itself was recorded. Frames
            // whose ingest failed keep their tag and stay in the working set.
            self.apply_tags(&ingested, false);
            // Recorded undo/redo entries reference pre-ingest tag state that no
            // longer holds — a stale undo would re-tag already-ingested files.
            self.undo_stack = crate::undo::Stack::default();
            // Reconcile focus: a now-ingested file may leave a "new only"
            // filter. The count comes after, since it matters more than the
            // notice this leaves.
            self.reconcile_focus();
            self.echo(format!("Ingested {}", file_count(ingested.len())));
        }

        if result.successes.is_empty() || post_ingest.enabled_hooks.is_empty() {
            return Task::none();
        }

        let ctx = Context {
            dest_dir: post_ingest.dest_dir,
            files_ingested: result
                .successes
                .iter()
                .map(|s| s.destination.clone())
                .collect(),
        };

        Task::perform(
            tokio::task::spawn_blocking(move || {
                let hook_specs: Vec<_> = post_ingest
                    .enabled_hooks
                    .iter()
                    .map(|h| Spec {
                        name: &h.name,
                        command: &h.command,
                    })
                    .collect();
                for (i, hook_result) in run_hooks(&hook_specs, &ctx).into_iter().enumerate() {
                    if let Err(e) = hook_result {
                        tracing::warn!(hook = i, error = %e, "post-ingest hook failed");
                    }
                }
            }),
            |r| {
                if let Err(e) = r {
                    tracing::error!("hooks task panicked: {e}");
                }
                Message::HooksComplete
            },
        )
    }

    fn handle_backup_picked(&mut self, path: PathBuf) {
        if !self.backup_destinations.contains(&path) {
            self.backup_destinations.push(path);
            self.persist_settings();
        }
    }
}

#[cfg(test)]
mod tests {
    use ferrocull_core::{
        ColorLabel, CopyError,
        ingest::{Error, Failure, Success},
        media::{CaptureSettings, CaptureTime},
    };
    #[cfg(unix)]
    use iced::futures::StreamExt;
    use iced::{Event, Point, Size, mouse};
    use jiff::Timestamp;

    use super::{
        super::{Modal, StatusMessage, dispatch, tests::app},
        Cell, FailureInfo, Ferrocull, FileCategory, Item, Message, PathBuf, Pattern,
        failure_reason, item_to_media_file, results_to_ingest_result,
    };
    use crate::{
        app::window::backup_note,
        headless,
        messages::{PostIngest, destination, filters, grid, profile},
        views::backup::backup_panel,
    };

    /// The reason names the side that failed: a pulled card and a full disk are
    /// fixed in different places.
    #[test]
    fn a_failure_names_the_side_that_failed() {
        let dest = PathBuf::from("/photos/IMG_1234.CR3");
        let os_error = std::io::Error::from_raw_os_error;
        let copy = failure_reason(&Error::Copy(CopyError::Io {
            src: PathBuf::from("/cards/A/IMG_1234.CR3"),
            dest: dest.clone(),
            source: os_error(28),
        }));
        let read = failure_reason(&Error::Copy(CopyError::Read {
            src: PathBuf::from("/cards/A/IMG_1234.CR3"),
            source: os_error(5),
        }));
        let sidecar = failure_reason(&Error::Xmp {
            dest,
            source: os_error(28),
        });
        assert!(copy.contains("/photos/IMG_1234.CR3: "), "{copy}");
        assert!(read.contains("/cards/A/IMG_1234.CR3: "), "{read}");
        assert!(!read.contains("/photos"), "{read}");
        assert!(sidecar.contains("/photos/IMG_1234.CR3.xmp: "), "{sidecar}");
        for reason in [copy, read, sidecar] {
            assert!(!reason.contains("os error"), "{reason}");
        }
    }

    #[test]
    fn a_paired_file_that_missed_the_primary_destination_is_no_backup() {
        let unreadable = || {
            let error = Error::Copy(CopyError::Read {
                src: PathBuf::from("/cards/A/IMG_1234.JPG"),
                source: std::io::Error::from_raw_os_error(5),
            });
            (PathBuf::from("/photos/IMG_1234.JPG"), error)
        };
        let result = results_to_ingest_result(vec![Ok(Success {
            source: PathBuf::from("/cards/A/IMG_1234.CR3"),
            destination: PathBuf::from("/photos/IMG_1234.CR3"),
            rendered_dest: None,
            checksum: String::from("checksum"),
            source_deleted: false,
            backup_failures: vec![unreadable(), unreadable()],
        })]);
        let reason = &result.failures[0].error;
        assert!(
            reason.starts_with("Could not read /cards/A/IMG_1234.JPG: "),
            "{reason}"
        );
        assert!(!reason.to_lowercase().contains("backup"), "{reason}");
        assert_eq!(reason.lines().count(), 1, "{reason}");
    }

    #[test]
    fn two_clicks_on_one_remove_button_remove_one_backup() {
        for clicked in 0..3 {
            let dir = tempfile::tempdir().unwrap();
            let mut state = app(&dir);
            for name in ["/a", "/b", "/c"] {
                let picked = destination::Message::BackupDestPicked(Some(PathBuf::from(name)));
                drop(dispatch(&mut state, Message::Destination(picked)));
            }
            let button = backup_removes(&state).swap_remove(clicked);
            let mut left = state.backup_destinations.clone();
            left.remove(clicked);

            drop(dispatch(&mut state, Message::Destination(button.clone())));
            drop(dispatch(&mut state, Message::Destination(button)));

            let saved = state.metadata.settings().ingest.backup_destinations;
            assert_eq!(saved, left, "row {clicked}");
        }
    }

    /// The panel is drawn without the backup between the second press and its
    /// release, which puts the next remove button under the pointer.
    #[test]
    fn a_press_on_a_removed_backup_does_not_remove_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.backup_destinations = ["/a", "/b", "/c"].map(PathBuf::from).to_vec();
        let mut window = headless::Window::new(Size::new(300.0, 200.0));
        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let release = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
        let first = Some(Point::new(270.0, 14.0));

        for part in [&[press.clone(), release.clone(), press][..], &[release]] {
            let (sent, _) = window.events(backup_panel(&state.backup_destinations), part, first);
            for message in sent {
                drop(dispatch(&mut state, Message::Destination(message)));
            }
        }

        assert_eq!(
            state.backup_destinations,
            ["/b", "/c"].map(PathBuf::from).to_vec()
        );
    }

    #[test]
    fn a_press_on_a_remove_button_outlasts_an_added_backup() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        state.backup_destinations = ["/a", "/b"].map(PathBuf::from).to_vec();
        let mut window = headless::Window::new(Size::new(300.0, 200.0));
        let first = Some(Point::new(270.0, 14.0));
        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let release = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));

        window.events(backup_panel(&state.backup_destinations), &[press], first);
        let picked = destination::Message::BackupDestPicked(Some(PathBuf::from("/c")));
        drop(dispatch(&mut state, Message::Destination(picked)));
        let panel = backup_panel(&state.backup_destinations);
        for message in window.events(panel, &[release], first).0 {
            drop(dispatch(&mut state, Message::Destination(message)));
        }

        assert_eq!(
            state.backup_destinations,
            ["/b", "/c"].map(PathBuf::from).to_vec()
        );
    }

    #[test]
    fn a_click_on_a_backup_leaves_those_of_a_profile_loaded_since() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let other = vec![PathBuf::from("/x"), PathBuf::from("/y")];
        state.backup_destinations.clone_from(&other);
        for message in [
            profile::Message::NameChanged("other".to_owned()),
            profile::Message::SaveRequested,
        ] {
            drop(dispatch(&mut state, Message::Profile(message)));
        }
        state.backup_destinations = vec![PathBuf::from("/a")];
        let button = backup_removes(&state).swap_remove(0);

        let loaded = profile::Message::ProfileSelected("other".to_owned());
        drop(dispatch(&mut state, Message::Profile(loaded)));
        drop(dispatch(&mut state, Message::Destination(button)));

        assert_eq!(state.backup_destinations, other);
    }

    fn backup_removes(state: &Ferrocull) -> Vec<destination::Message> {
        let panel = || backup_panel(&state.backup_destinations);
        let size = Size::new(300.0, 200.0);
        let mut messages = headless::press_down(&headless::renderer(), panel, size, 270.0);
        messages.retain(|message| matches!(message, destination::Message::RemoveBackup(_)));
        messages
    }

    /// An ingest keeps the backup list it started with, so an edit made while
    /// it runs is for the next one.
    #[test]
    fn the_backup_note_describes_the_running_ingest() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let one = Some("Also copied to 1 backup directory.");
        let two = Some("Also copied to 2 backup directories.");
        let picked = |name: &str| {
            let path = Some(dir.path().join(name));
            Message::Destination(destination::Message::BackupDestPicked(path))
        };
        let removed = || {
            let path = dir.path().join("first");
            Message::Destination(destination::Message::RemoveBackup(path))
        };
        let start = || Message::Destination(destination::Message::StartIngest);
        let complete =
            || Message::IngestComplete(results_to_ingest_result(Vec::new()), PostIngest::default());
        let photo = Item {
            path: PathBuf::from("/src/d.CR3"),
            ..item(CaptureSettings::default())
        };
        let tagged = state.media.insert(photo, &state.config.params());
        state.selected.insert(tagged);

        // Dropping the task leaves the ingest running without copying anything.
        drop(dispatch(&mut state, start()));
        assert!(state.ingest_progress.is_some(), "the ingest did not start");
        drop(dispatch(&mut state, picked("first")));
        assert_eq!(backup_note(&state), None, "a backup nobody makes");
        drop(dispatch(&mut state, complete()));
        assert_eq!(backup_note(&state).as_deref(), one);

        drop(dispatch(&mut state, start()));
        drop(dispatch(&mut state, removed()));
        assert_eq!(backup_note(&state).as_deref(), one, "a hidden backup");
        drop(dispatch(&mut state, picked("second")));
        drop(dispatch(&mut state, picked("third")));
        assert_eq!(backup_note(&state).as_deref(), one);
        drop(dispatch(&mut state, complete()));
        assert_eq!(backup_note(&state).as_deref(), two);
    }

    #[cfg(unix)]
    async fn finish(state: &mut Ferrocull, first: iced::Task<Message>) {
        let mut tasks = vec![first];
        while let Some(task) = tasks.pop() {
            let Some(mut actions) = iced_runtime::task::into_stream(task) else {
                continue;
            };
            while let Some(action) = actions.next().await {
                if let iced_runtime::Action::Output(message) = action {
                    tasks.push(dispatch(state, message));
                }
            }
        }
    }

    /// Hooks and destination are edited while the first ingest runs. The retry
    /// of the file it could not read is the next ingest, so it takes the edits.
    #[cfg(unix)]
    #[tokio::test]
    async fn hooks_run_as_set_when_their_ingest_started() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let log = dir.path().join("hooks.log");
        let [first, second] = ["first", "second"].map(|name| dir.path().join(name));
        let hook = |name: &str, enabled| ferrocull_core::Hook {
            name: name.to_owned(),
            command: format!(
                r#"echo "{name} $FERROCULL_FILE_COUNT $FERROCULL_DEST_DIR" >> '{}'"#,
                log.display()
            ),
            enabled,
        };
        let press = Message::Destination;
        let edit = Message::Profile;

        let [readable, missing] = ["readable.CR3", "missing.CR3"].map(|name| dir.path().join(name));
        std::fs::write(&readable, "readable").unwrap();
        for path in [&readable, &missing] {
            let photo = Item {
                path: path.clone(),
                ..item(CaptureSettings::default())
            };
            let tagged = state.media.insert(photo, &state.config.params());
            state.selected.insert(tagged);
        }
        state.photos_dest = first.display().to_string();
        let ids = [0, 1].map(profile::HookId);
        state.hooks = ids
            .into_iter()
            .zip([hook("edited", true), hook("switched", false)])
            .collect();

        let running = dispatch(&mut state, press(destination::Message::StartIngest));
        for message in [
            press(destination::Message::PhotosDestPicked(Some(second.clone()))),
            edit(profile::Message::HookCommandEdited(
                ids[0],
                hook("new", true).command,
            )),
            edit(profile::Message::HookToggled(ids[1])),
        ] {
            drop(dispatch(&mut state, message));
        }
        finish(&mut state, running).await;
        let after_first = format!("edited 1 {}\n", first.display());
        assert_eq!(std::fs::read_to_string(&log).unwrap(), after_first);

        std::fs::write(&missing, "found again").unwrap();
        let retry = dispatch(&mut state, press(destination::Message::RetryFailedIngest));
        finish(&mut state, retry).await;
        let second = second.display();
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            format!("{after_first}new 1 {second}\nswitched 1 {second}\n")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn hooks_removed_during_an_ingest_still_run_in_the_order_added() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let log = dir.path().join("hooks.log");
        let photo = Item {
            path: dir.path().join("d.CR3"),
            ..item(CaptureSettings::default())
        };
        std::fs::write(&photo.path, "photo").unwrap();
        let tagged = state.media.insert(photo, &state.config.params());
        state.selected.insert(tagged);
        state.photos_dest = dir.path().join("photos").display().to_string();
        let edit = |shown: &mut Ferrocull, message| {
            drop(dispatch(shown, Message::Profile(message)));
        };
        let add = |shown: &mut Ferrocull, name: &str| {
            edit(shown, profile::Message::HookAddRequested);
            let (&id, _) = shown.hooks.last_key_value().expect("a hook was added");
            let command = format!("echo {name} >> '{}'", log.display());
            edit(shown, profile::Message::HookCommandEdited(id, command));
        };
        for name in ["second", "first", "third"] {
            add(&mut state, name);
        }

        let start = Message::Destination(destination::Message::StartIngest);
        let running = dispatch(&mut state, start);
        let listed: Vec<_> = state.hooks.keys().copied().collect();
        for id in listed {
            edit(&mut state, profile::Message::HookRemoved(id));
        }
        add(&mut state, "added");
        finish(&mut state, running).await;

        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            "second\nfirst\nthird\n"
        );
    }

    /// `d` and `e` failed, and so did `gone`, which is no longer loaded.
    #[test]
    fn a_retry_takes_only_the_failed_files_still_tagged() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let paths = ["/src/d.CR3", "/src/e.CR3", "/src/gone.CR3"].map(PathBuf::from);
        let [d, e, gone] = &paths;
        for (path, second) in [(d, 180), (e, 240)] {
            let failed = Item {
                path: path.clone(),
                capture_time: CaptureTime::new(Timestamp::from_second(second).unwrap(), 0),
                ..item(CaptureSettings::default())
            };
            state.media.insert(failed, &state.config.params());
        }
        drop(dispatch(&mut state, Message::Grid(grid::Message::TagAll)));
        state.last_ingest_failures = paths
            .iter()
            .map(|source| FailureInfo {
                source: source.clone(),
                error: String::from("error"),
                rendered_dest: None,
            })
            .collect();
        let to_retry = |shown: &Ferrocull| -> Vec<PathBuf> {
            let failures = shown.failures_to_retry();
            failures.map(|failure| failure.source.clone()).collect()
        };

        let reject = Message::Grid(grid::Message::RejectFile(d.clone()));
        drop(dispatch(&mut state, reject.clone()));
        assert_eq!(to_retry(&state), [e.clone(), gone.clone()]);
        drop(dispatch(&mut state, Message::Grid(grid::Message::Undo)));
        assert_eq!(to_retry(&state), paths);

        drop(dispatch(&mut state, reject));
        let retry = Message::Destination(destination::Message::RetryFailedIngest);
        drop(dispatch(&mut state, retry));
        let progress = state.ingest_progress.expect("the retry did not start");
        assert_eq!(progress.total_files, 1);
    }

    /// Two quick clicks both arrive before the view takes the button's press away.
    #[test]
    fn a_second_press_while_an_ingest_runs_does_nothing() {
        for press in [
            destination::Message::StartIngest,
            destination::Message::RetryFailedIngest,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut state = app(&dir);
            let photo = item(CaptureSettings::default());
            let source = photo.path.clone();
            state.media.insert(photo, &state.config.params());
            let tag = grid::Message::FileTagToggled(source.clone());
            drop(dispatch(&mut state, Message::Grid(tag)));
            state.last_ingest_failures = vec![FailureInfo {
                source,
                error: String::from("error"),
                rendered_dest: None,
            }];

            let first = dispatch(&mut state, Message::Destination(press.clone()));
            assert_eq!(first.units(), 1, "{press:?} did not start");
            let running = state.ingest_progress.as_mut().expect("no ingest runs");
            running.files_completed = 1;
            state.modal = Some(Modal::IngestFailures);

            let second = dispatch(&mut state, Message::Destination(press.clone()));
            assert_eq!(second.units(), 0, "{press:?} started work again");
            let progress = state.ingest_progress.expect("the ingest was dropped");
            assert_eq!(progress.files_completed, 1, "{press:?} reset the count");
            assert!(state.status_message.is_none(), "{press:?} left a message");
            assert!(state.modal.is_some(), "{press:?} closed the dialog");
        }
    }

    #[test]
    fn the_count_shows_when_new_only_hides_the_ingested_focus() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        drop(dispatch(
            &mut state,
            Message::Filters(filters::Message::NewOnlyToggled),
        ));
        state.focused_index = Some(0);
        let result = results_to_ingest_result(vec![Ok(Success {
            source: PathBuf::from("/src/a"),
            destination: PathBuf::from("/dest/a"),
            rendered_dest: None,
            checksum: String::from("checksum"),
            source_deleted: false,
            backup_failures: Vec::new(),
        })]);
        drop(dispatch(
            &mut state,
            Message::IngestComplete(result, PostIngest::default()),
        ));

        assert_eq!(state.focused_index, None);
        assert!(
            matches!(&state.status_message, Some(StatusMessage::Echo(text)) if text == "Ingested 1 file"),
        );
    }

    fn item(capture_settings: CaptureSettings) -> Item {
        let second = "2024-05-01T10:14:22Z"
            .parse::<Timestamp>()
            .expect("valid test timestamp");
        Item {
            path: PathBuf::from("/cards/A/IMG_1234.CR3"),
            size: 0,
            media_type: FileCategory::Raw,
            capture_time: CaptureTime::new(second, 0),
            capture_settings,
            is_ingested: false,
            jpeg_pair: None,
            paired: Vec::new(),
            sidecars: Vec::new(),
            xmp_sidecar: None,
            rating: 0,
            color_label: None,
        }
    }

    fn rendered_dest(capture_settings: CaptureSettings) -> String {
        let pattern = Pattern::parse("{camera_make}/{camera_model}/{filename}.{ext}")
            .expect("test pattern parses");
        item_to_media_file(
            &item(capture_settings),
            &pattern,
            &pattern,
            &Cell::new(0),
            "",
            None,
        )
        .rendered_dest
        .expect("every rendered file carries a destination")
    }

    #[test]
    fn camera_tokens_resolve_from_the_scanned_item() {
        let dest = rendered_dest(CaptureSettings {
            make: Some(String::from("Canon")),
            model: Some(String::from("Canon EOS R5")),
            ..CaptureSettings::default()
        });
        assert_eq!(dest, "Canon/Canon EOS R5/IMG_1234.cr3");
    }

    #[test]
    fn a_file_without_camera_tags_still_renders_a_destination() {
        let dest = rendered_dest(CaptureSettings::default());
        assert_eq!(dest, "//IMG_1234.cr3", "both tokens render empty");
    }

    #[test]
    fn an_ingest_receives_the_rating_and_color_label() {
        let culled = Item {
            rating: 4,
            color_label: Some(ColorLabel::Purple),
            ..item(CaptureSettings::default())
        };
        let pattern = Pattern::parse("{filename}.{ext}").expect("test pattern parses");
        let file = item_to_media_file(&culled, &pattern, &pattern, &Cell::new(0), "", None);
        assert_eq!(file.rating, 4);
        assert_eq!(file.color_label, Some(ColorLabel::Purple));
    }

    /// Frame `a` is ingested, `b` misses a backup copy and `c` fails outright.
    #[test]
    fn a_finished_ingest_settles_only_the_frames_that_fully_succeeded() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let [a, b, c] = ["/src/a", "/src/b", "/src/c"].map(PathBuf::from);
        // Undoing the last two puts the tag of `a` back.
        for message in [
            grid::Message::TagAll,
            grid::Message::FileTagToggled(a.clone()),
            grid::Message::FileTagToggled(a.clone()),
        ] {
            drop(dispatch(&mut state, Message::Grid(message)));
        }
        assert!(state.selected.iter().eq(&[0, 1, 2]), "before the ingest");

        let error = |path: &PathBuf| Error::InvalidDestinationPath {
            path: path.clone(),
            rendered: String::new(),
        };
        let copied = |source: &PathBuf, backup_failures| Success {
            source: source.clone(),
            destination: PathBuf::from("/dest").join(source.file_name().unwrap()),
            rendered_dest: Some(String::from("rendered")),
            checksum: String::from("checksum"),
            source_deleted: false,
            backup_failures,
        };
        let result = results_to_ingest_result(vec![
            Ok(copied(&a, Vec::new())),
            Ok(copied(&b, vec![(PathBuf::from("/backup/b"), error(&b))])),
            Err(Failure {
                source: c.clone(),
                destination: PathBuf::from("/dest/c"),
                error: Box::new(error(&c)),
            }),
        ]);
        drop(dispatch(
            &mut state,
            Message::IngestComplete(result, PostIngest::default()),
        ));

        for when in ["after the ingest", "after undo", "after a second undo"] {
            for (idx, item) in state.media.items().iter().enumerate() {
                let name = item.path.display();
                let done = item.path == a;
                let fingerprint = item.fingerprint();
                let stored_tag = state.metadata.load(&fingerprint, None).tagged;
                let recorded = state.metadata.is_ingested(&fingerprint);
                assert_eq!(item.is_ingested, done, "mark of {name} {when}");
                assert_eq!(recorded, done, "ingest history of {name} {when}");
                assert_eq!(state.selected.contains(&idx), !done, "tag of {name} {when}");
                assert_eq!(stored_tag, !done, "stored tag of {name} {when}");
            }
            drop(dispatch(&mut state, Message::Grid(grid::Message::Undo)));
        }
        let failed: Vec<_> = state
            .last_ingest_failures
            .iter()
            .map(|failure| (&failure.source, failure.rendered_dest.as_deref()))
            .collect();
        assert_eq!(failed, [(&b, Some("rendered")), (&c, None)]);
    }
}
