use std::path::{Path, PathBuf};

use ferrocull_core::{
    media::{CaptureSettings, CaptureTime, Item},
    xmp::Metadata,
};
use ferrocull_devices::{
    Filesystem, MountOptions, ScanError, ScannedFile, Source, StorageDevice, UnmountOptions, mount,
    scan_directory, scan_storage, unmount,
};
use iced::Task;

use super::{Ferrocull, ThumbnailProgress, pick_folder, spawn_thumbnail_sipper, toggle_set};
use crate::messages::{Message, sources};

pub(super) fn update(state: &mut Ferrocull, msg: sources::Message) -> Task<Message> {
    match msg {
        sources::Message::SourceToggled(path) => {
            // A card can go between the drawing of its row and a click on it.
            if !state.sources.iter().any(|source| source.path() == path) {
                return Task::none();
            }
            let newly_selected = !state.config.selected_sources.contains(&path);
            let scan_path = path.clone();
            toggle_set(&mut state.config.selected_sources, path);
            state.rebuild_view();
            if newly_selected {
                return state.scan_source_directory(scan_path);
            }
        }
        sources::Message::MountStorage(device_path) => {
            let Some(device) = find_storage_device(&state.sources, &device_path) else {
                return Task::none();
            };

            return Task::perform(
                async move {
                    mount(&device, &MountOptions::default())
                        .await
                        .map_err(|e| e.to_string())
                },
                move |r| Message::MountResult(device_path, r),
            );
        }
        sources::Message::UnmountStorage(device_path) => {
            let Some(device) = find_storage_device(&state.sources, &device_path) else {
                return Task::none();
            };

            return Task::perform(
                async move {
                    unmount(&device, &UnmountOptions::default())
                        .await
                        .map_err(|e| e.to_string())
                },
                move |r| Message::UnmountResult(device_path, r),
            );
        }
        sources::Message::AddDirectoryClicked => {
            return pick_folder(|opt| {
                Message::Sources(sources::Message::SourceDirectoryPicked(opt))
            });
        }
        sources::Message::RefreshSources => {
            return scan_storage_task();
        }
        sources::Message::SourceDirectoryPicked(None) => {}
        sources::Message::SourceDirectoryPicked(Some(p)) => {
            return state.handle_source_directory_picked(p);
        }
    }
    Task::none()
}

fn find_storage_device(sources: &[Source], device_path: &Path) -> Option<StorageDevice> {
    sources.iter().find_map(|s| match s {
        Source::Storage(d) if d.device_path == device_path => Some(d.clone()),
        _ => None,
    })
}

pub(super) fn scan_storage_task() -> Task<Message> {
    Task::perform(scan_storage(), Message::SourcesRefreshed)
}

impl Ferrocull {
    fn scan_source_directory(&mut self, directory: PathBuf) -> Task<Message> {
        self.scan_jobs_in_flight += 1;
        self.scanning = true;
        Task::perform(
            tokio::task::spawn_blocking(move || scan_directory(&directory)),
            |r| {
                Message::ScanComplete(r.unwrap_or_else(|e| {
                    tracing::error!("scan task panicked: {e}");
                    Vec::new()
                }))
            },
        )
    }

    fn handle_source_directory_picked(&mut self, folder_path: PathBuf) -> Task<Message> {
        // Validate at the boundary — once we add to `sources`/`selected_sources`,
        // downstream code (`scan_source_directory`) trusts the path is a directory.
        if !folder_path.is_dir() {
            self.error(format!("not a directory: {}", folder_path.display()));
            return Task::none();
        }

        let already_exists = self.sources.iter().any(|s| match s {
            Source::Storage(d) => d.mount_point().is_some_and(|mp| mp == folder_path),
            Source::Directory(p) => *p == folder_path,
            Source::Camera(_) => false,
        });

        if already_exists {
            if self.config.selected_sources.insert(folder_path.clone()) {
                self.rebuild_view();
                return self.scan_source_directory(folder_path);
            }
            return Task::none();
        }

        self.sources.push(Source::Directory(folder_path.clone()));
        self.config.selected_sources.insert(folder_path.clone());
        self.rebuild_view();
        self.scan_source_directory(folder_path)
    }

    pub(super) fn handle_sources_refreshed(
        &mut self,
        result: Result<Vec<StorageDevice>, ScanError>,
    ) {
        let storage_devices = match result {
            Ok(devices) => devices,
            Err(e) => {
                tracing::warn!("source scan failed: {e}");
                self.error("Can't look for memory cards. Add a directory instead.".to_owned());
                return;
            }
        };

        let user_dirs: Vec<Source> = std::mem::take(&mut self.sources)
            .into_iter()
            .filter(|s| matches!(s, Source::Directory(_)))
            .collect();
        self.sources = storage_devices
            .into_iter()
            .map(Source::Storage)
            .chain(user_dirs)
            .collect();

        let before = self.config.selected_sources.len();
        self.config
            .selected_sources
            .retain(|p| self.sources.iter().any(|s| s.path() == p));
        if self.config.selected_sources.len() != before {
            self.rebuild_view();
        }
    }

    pub(super) fn handle_mount_result(
        &mut self,
        device_path: &Path,
        result: Result<PathBuf, String>,
    ) {
        match result {
            Ok(mount_point) => {
                self.status_message = None;
                for source in &mut self.sources {
                    if let Source::Storage(s) = source
                        && s.device_path == device_path
                    {
                        s.filesystem = Filesystem::Mounted(mount_point);
                        break;
                    }
                }
            }
            Err(e) => self.error(e),
        }
    }

    pub(super) fn handle_unmount_result(&mut self, device_path: &Path, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.status_message = None;
                for source in &mut self.sources {
                    if let Source::Storage(s) = source
                        && s.device_path == device_path
                    {
                        // Only a mounted filesystem has a mount point to drop
                        // from the selection. Media the OS cannot read keeps
                        // its state, since presenting it as unmounted would
                        // offer a mount action that always fails.
                        if let Filesystem::Mounted(mount_point) = &s.filesystem {
                            self.config.selected_sources.remove(mount_point);
                            s.filesystem = Filesystem::Unmounted;
                        }
                        break;
                    }
                }
                self.rebuild_view();
            }
            Err(e) => self.error(e),
        }
    }

    /// `Item`s are created when `ExifLoaded` arrives (not here).
    pub(super) fn handle_scan_complete(
        &mut self,
        scanned_files: Vec<ScannedFile>,
    ) -> Task<Message> {
        self.scan_jobs_in_flight = self.scan_jobs_in_flight.saturating_sub(1);
        self.scanning = self.scan_jobs_in_flight > 0;

        if scanned_files.is_empty() {
            return Task::none();
        }

        if let Some(ref mut progress) = self.thumbnail_progress {
            progress.total += scanned_files.len();
        } else {
            self.thumbnail_progress = Some(ThumbnailProgress {
                total: scanned_files.len(),
                completed: 0,
            });
        }

        self.thumbnail_jobs_in_flight += 1;

        spawn_thumbnail_sipper(
            scanned_files,
            self.thumbnail_resolution,
            std::sync::Arc::clone(&self.thumbnail_cache),
        )
    }

    /// Handle EXIF loaded: create `Item` with `capture_time` already set.
    /// O(log n) insertion via `BTreeMap` `sorted_view` if item passes current filters.
    pub(super) fn handle_exif_loaded(
        &mut self,
        scanned: ScannedFile,
        capture_time: CaptureTime,
        capture_settings: CaptureSettings,
        xmp_metadata: Option<&Metadata>,
    ) {
        let jpeg_pair = scanned
            .paired
            .iter()
            .find(|p| {
                let ext = p
                    .extension()
                    .expect("paired file has extension")
                    .to_str()
                    .expect("paired file extension is ASCII");
                ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg")
            })
            .cloned();
        let path = scanned.path;
        if self.media.index_of(&path).is_some() {
            return;
        }

        // The fingerprint keying the stored culling state is derived from the
        // item itself, so the item is built first and its culling fields
        // filled in once the store has answered.
        let mut item = Item {
            path,
            size: scanned.size,
            media_type: scanned.media_type,
            capture_time,
            capture_settings,
            is_ingested: false,
            jpeg_pair,
            paired: scanned.paired,
            sidecars: scanned.sidecars,
            xmp_sidecar: scanned.xmp_sidecar,
            rating: 0,
            color_label: None,
        };
        let fingerprint = item.fingerprint();
        let is_ingested = self.metadata.is_ingested(&fingerprint);
        let culling = self.metadata.load(&fingerprint, xmp_metadata);
        item.is_ingested = is_ingested;
        item.rating = culling.rating;
        item.color_label = culling.color_label;

        // The cursor stays on the photo the photographer is culling from: an
        // arrival that swallows it into a pair or a burst moves it onto the
        // card that now shows that photo, and one that leaves nothing showing
        // it drops it, the way a filter does.
        let idx = self.media.insert(item, &self.config.params());
        if let Some(focused) = self.focused_index
            && !self.media.is_visible(focused)
        {
            self.focused_index = self.media.shown_stand_in(focused);
        }
        let tagged = self
            .arrivals_window
            .tag_for_arrival(culling.tagged, is_ingested);
        if tagged {
            self.selected.insert(idx);
        }
        // An arrival an open window pulled into or out of the working set is a
        // durable tag change, and so is a stale tag dropped on the way in.
        if tagged != culling.tagged {
            self.metadata
                .set_tagged(std::slice::from_ref(&fingerprint), tagged);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use ferrocull_core::{
        ColorLabel,
        media::{CullingState, Item},
        xmp::{self, Metadata},
    };
    use ferrocull_devices::{Filesystem, Source, StorageDevice};
    use iced::futures::StreamExt;

    use super::super::{
        Ferrocull,
        tests::{app, arrive},
        update,
    };
    use crate::messages::{Message, sources};

    /// A frame the app does not hold yet.
    fn new_frame(state: &Ferrocull, path: &str) -> Item {
        Item {
            path: PathBuf::from(path),
            ..state.media.item(0).clone()
        }
    }

    /// The second frame has nothing stored, so whatever loading it wrote back
    /// from the sidecar would show in the database.
    #[test]
    fn an_arriving_frame_merges_its_stored_state_with_its_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let culled = new_frame(&state, "/src/d");
        let untouched = new_frame(&state, "/src/e");
        let fingerprint = untouched.fingerprint();
        state
            .metadata
            .set_color_label(&culled.fingerprint(), Some(ColorLabel::Green));
        state.metadata.set_tagged(&[culled.fingerprint()], true);

        let sidecar = Metadata {
            rating: 4,
            color_label: Some(ColorLabel::Red),
            ..Metadata::default()
        };
        arrive(&mut state, culled, Some(sidecar.clone()));
        arrive(&mut state, untouched, Some(sidecar));

        for (idx, label, tagged) in [(3, ColorLabel::Green, true), (4, ColorLabel::Red, false)] {
            let shown = state.media.item(idx);
            let name = shown.path.display();
            assert_eq!(shown.rating, 4, "rating of {name}");
            assert_eq!(shown.color_label, Some(label), "label of {name}");
            assert!(!shown.is_ingested, "mark of {name}");
            assert_eq!(state.selected.contains(&idx), tagged, "tag of {name}");
        }
        assert_eq!(
            state.metadata.load(&fingerprint, None),
            CullingState::default(),
            "loading stores nothing the sidecar said"
        );
    }

    #[test]
    fn a_frame_ingested_before_arrives_marked() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let frame = new_frame(&state, "/src/d");
        state
            .metadata
            .record_ingest(&frame.fingerprint(), "checksum", Path::new("/dest/d"));

        arrive(&mut state, frame, None);

        assert!(state.media.item(3).is_ingested);
    }

    #[tokio::test]
    async fn a_click_on_a_source_that_has_gone_selects_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let mount_point = dir.path().join("card");
        let device_path = PathBuf::from("/dev/card");
        let card = StorageDevice {
            name: "card".to_owned(),
            device_path: device_path.clone(),
            filesystem: Filesystem::Mounted(mount_point.clone()),
            total_bytes: None,
            used_bytes: None,
            #[cfg(target_os = "linux")]
            object_path: String::new(),
        };
        let click = Message::Sources(sources::Message::SourceToggled(mount_point.clone()));
        let unmounted = Message::UnmountResult(device_path, Ok(()));
        let pulled = Message::SourcesRefreshed(Ok(Vec::new()));

        for gone in [unmounted, pulled] {
            state.sources = vec![Source::Storage(card.clone())];
            drop(update(&mut state, gone));
            drop(update(&mut state, click.clone()));
            assert!(!state.config.selected_sources.contains(&mount_point));
            assert_eq!(state.scan_jobs_in_flight, 0, "a scan of no source");
        }

        for listed in [
            Source::Storage(card),
            Source::Directory(mount_point.clone()),
        ] {
            state.sources = vec![listed];
            for selected in [true, false] {
                drop(update(&mut state, click.clone()));
                let now = state.config.selected_sources.contains(&mount_point);
                assert_eq!(now, selected, "{:?}", state.sources);
            }
        }
    }

    #[tokio::test]
    async fn a_picked_directory_shows_what_its_sidecars_hold() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = app(&dir);
        let photos = dir.path().join("photos");
        std::fs::create_dir(&photos).unwrap();
        let photo = photos.join("shot.jpg");
        image::RgbImage::new(8, 8).save(&photo).unwrap();
        let metadata = Metadata {
            rating: 4,
            color_label: Some(ColorLabel::Red),
            ..Metadata::default()
        };
        xmp::write_sidecar(&photo, &metadata).unwrap();

        let picked = sources::Message::SourceDirectoryPicked(Some(photos));
        let mut tasks = vec![update(&mut state, Message::Sources(picked))];
        while let Some(task) = tasks.pop() {
            let Some(mut actions) = iced_runtime::task::into_stream(task) else {
                continue;
            };
            while let Some(action) = actions.next().await {
                if let iced_runtime::Action::Output(message) = action {
                    tasks.push(update(&mut state, message));
                }
            }
        }

        let idx = state.media.index_of(&photo).expect("photo not scanned");
        let shown = state.media.item(idx);
        assert_eq!(shown.rating, 4);
        assert_eq!(shown.color_label, Some(ColorLabel::Red));
        assert_eq!(shown.xmp_sidecar, Some(xmp::sidecar_path_for(&photo)));
    }
}
