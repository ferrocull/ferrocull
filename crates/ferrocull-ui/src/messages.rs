pub(crate) mod compare {
    use crate::widgets;

    /// Compare mode layout orientation.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub(crate) enum Layout {
        /// Side-by-side (H key)
        #[default]
        Horizontal,
        /// Stacked vertically (V key)
        Vertical,
    }

    /// Which pane is active for navigation.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub(crate) enum Pane {
        /// Left/Top pane - the "keeper"
        #[default]
        Select,
        /// Right/Bottom pane - the "challenger"
        Candidate,
    }

    /// Messages for compare mode interactions.
    #[derive(Debug, Clone, Copy)]
    pub(crate) enum Message {
        /// Enter compare mode with horizontal layout (H key)
        EnterHorizontal,
        /// Enter compare mode with vertical layout (V key)
        EnterVertical,
        /// Exit compare mode (O or Escape)
        Exit,
        /// Promote candidate to select, find new candidate (G key)
        Promote,
        /// Toggle synchronized zoom/pan (L key)
        ToggleLock,
        /// Active pane changed (for ratings/actions)
        ActivePaneChanged(Pane),
        /// Navigate candidate to next image (arrows)
        CandidateNext,
        /// Navigate candidate to previous image (arrows)
        CandidatePrev,
        CandidateNavigateTo(usize),
        /// View state changed (zoom/pan from `Viewer`) for a pane.
        ViewStateChanged(Pane, widgets::Event),
        /// Zoom to the eyes, or back to the fitted photo (Z key)
        ToggleZoom,
        /// Zoom to the eyes of the next face (K key)
        NextFace,
    }
}

pub(crate) mod grid {
    use std::path::PathBuf;

    use ferrocull_core::ColorLabel;
    use jiff::Timestamp;

    /// Focus-movement direction for arrow-key navigation.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Direction {
        Left,
        Right,
        Up,
        Down,
    }

    /// Messages for grid and media item interactions.
    #[derive(Debug, Clone)]
    pub(crate) enum Message {
        /// A click aimed at the card of this item. The card can have left the
        /// grid since it was drawn, and the click then does nothing.
        OnCard(usize, Box<Self>),
        /// Click on thumbnail: sets focus to this item.
        FileFocused(PathBuf),
        /// `T` key or Cmd/Ctrl+Click on thumbnail: tags the whole group, or
        /// untags it when every frame of the group is already tagged.
        FileTagToggled(PathBuf),
        /// Shift+Click on thumbnail: tags the contiguous range from the focused
        /// item to this one, inclusive, and moves focus here.
        RangeTagTo(PathBuf),
        /// Keyboard +: explicitly tag file.
        FileTagged(PathBuf),
        /// Keyboard -: explicitly untag file.
        FileUntagged(PathBuf),
        /// Number key: sets the rating, never clears it by repetition.
        FileRated(PathBuf, i8),
        /// Cmd/Ctrl+number key: sets the color label, `None` for no label.
        FileColorLabelSet(PathBuf, Option<ColorLabel>),
        /// Click on a star: gives the whole group the rating, or clears it
        /// when every frame of the group already has it.
        RatingToggled(PathBuf, i8),
        /// Click on a color swatch: toggles like [`Self::RatingToggled`].
        ColorLabelToggled(PathBuf, ColorLabel),
        TagAll,
        UntagAll,
        /// `X` key or reject button: toggles like [`Self::RatingToggled`].
        RejectFile(PathBuf),
        /// Click on the burst badge of this item's card.
        BurstToggled(usize, Timestamp),
        /// Item the cursor sits over in the grid, `None` over no card.
        ThumbnailHover(Option<usize>),
        StarHover(Option<i8>),
        FocusNext,
        FocusPrev,
        FocusUp,
        FocusDown,
        /// Shift+Arrow: move focus like the plain arrow and tag every item
        /// between the old and new focus, inclusive.
        ExtendFocus(Direction),
        /// Move focus one viewport's worth of rows.
        FocusPageDown,
        FocusPageUp,
        /// Move focus to the first item in the loaded view.
        FocusHome,
        /// Move focus to the last item in the loaded view.
        FocusEnd,
        FocusOn(usize),
        /// `B` key: toggle collapse/expand of the focused item's burst.
        ToggleFocusedBurst,
        /// Ctrl+Z: revert the most recent metadata mutation.
        Undo,
        /// Ctrl+Shift+Z / Ctrl+Y: re-apply the most recently undone mutation.
        Redo,
        OpenPreview(usize),
        /// Wheel scrolled over the grid — snap row-by-row.
        Wheel(iced::mouse::ScrollDelta),
        /// Viewport report: absolute y offset plus the viewport/content
        /// heights. The heights tell an offset clamp apart from a user
        /// scroll.
        Scrolled {
            offset: f32,
            viewport_height: f32,
            content_height: f32,
        },
        /// The width the grid laid its columns out against, from the first
        /// layout on. A change re-anchors the top row, moving it the fewest
        /// rows that keep a focused card the reflow would push off screen in
        /// view.
        Resized(f32),
    }
}

pub(crate) mod sources {
    use std::path::PathBuf;

    /// Messages for source selection.
    #[derive(Debug, Clone)]
    pub(crate) enum Message {
        SourceToggled(PathBuf),
        MountStorage(PathBuf),
        UnmountStorage(PathBuf),
        AddDirectoryClicked,
        RefreshSources,
        SourceDirectoryPicked(Option<PathBuf>),
    }
}

pub(crate) mod destination {
    use std::path::PathBuf;

    /// Messages for destination, transfer, and backup configuration.
    #[derive(Debug, Clone)]
    pub(crate) enum Message {
        PhotosDestChanged(String),
        VideosDestChanged(String),
        PhotoPatternChanged(String),
        VideoPatternChanged(String),
        /// Toggle membership of a pattern string in the saved-patterns list.
        PatternSaveToggled(String),
        BrowsePhotosDest,
        BrowseVideosDest,
        PhotosDestPicked(Option<PathBuf>),
        VideosDestPicked(Option<PathBuf>),
        JobCodeChanged(String),
        JobCodeSelected(String),
        AddBackupClicked,
        RemoveBackup(PathBuf),
        BackupDestPicked(Option<PathBuf>),
        DeleteAfterIngestToggled,
        StartIngest,
        /// Toggle the ingest-failure details popup.
        ToggleIngestFailures,
        /// Re-run ingest for exactly the files that failed last time.
        RetryFailedIngest,
    }
}

pub(crate) mod filters {
    use ferrocull_core::{
        ColorLabel,
        media::{DateSelection, FilterMode, SortOrder},
    };

    /// Messages for filter, sort, and grouping controls.
    #[derive(Debug, Clone, Copy)]
    pub(crate) enum Message {
        SortChanged(SortOrder),
        DirectionChanged {
            ascending: bool,
        },
        FilterChanged(FilterMode),
        NewOnlyToggled,
        BlurredOnlyToggled,
        GroupRawJpegToggled,
        GroupBurstsToggled,
        ExpandBurstsToggled,
        HideRejectedToggled,
        RatingFilterToggled(i8),
        ColorLabelFilterToggled(Option<ColorLabel>),
        DateToggled(DateSelection),
        DateSortToggled,
        YearExpanded(i16),
        MonthExpanded(i16, i8),
        ClearAll,
        /// Slider moved: the grid reflows to the new thumbnail size at once,
        /// while the thumbnail load window and the stored preference wait for
        /// the size to settle.
        ThumbnailSizeChanged(u32),
        /// Slider let go: the size has settled, so it is written to the
        /// preferences and the load window catches up.
        ThumbnailSizeReleased,
        /// The quiet window elapsed for one slider change, carrying that
        /// change's generation. A later change supersedes it, and its own timer
        /// settles the size instead.
        ThumbnailSizeSettled(u64),
        /// Wheel over the slider: each notch moves the grid by one column
        /// count, the same step a notch over the grid takes.
        ThumbnailSizeWheel(iced::mouse::ScrollDelta),
    }
}

pub(crate) mod preview {
    use crate::widgets;

    /// Messages for preview mode.
    #[derive(Debug, Clone, Copy)]
    pub(crate) enum Message {
        Close,
        Prev,
        Next,
        NavigateTo(usize),
        /// Collapse/expand the burst the previewed frame belongs to (`B` key or
        /// a click on the info strip's burst control).
        ToggleBurst,
        /// View state changed (zoom/pan from `Viewer`)
        ViewStateChanged(widgets::Event),
        /// Zoom to the eyes, or back to the fitted photo (Z key)
        ToggleZoom,
        /// Zoom to the eyes of the next face (K key)
        NextFace,
    }
}

pub(crate) mod profile {
    /// Names one hook for as long as the app runs, and no other after it is
    /// removed. Two hooks can hold the same name and command, so neither those
    /// nor a row number tells which one a click was on.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    pub(crate) struct HookId(pub(crate) usize);

    /// Messages for profile and hook management.
    #[derive(Debug, Clone)]
    pub(crate) enum Message {
        ProfileSelected(String),
        SaveRequested,
        DeleteRequested(String),
        NameChanged(String),
        HookAddRequested,
        HookRemoved(HookId),
        HookToggled(HookId),
        HookCommandEdited(HookId, String),
    }
}

pub(crate) mod settings {
    use std::{path::PathBuf, sync::Arc};

    use ferrocull_core::{ThemePreference, cache};

    /// Messages for the Settings popup.
    #[derive(Debug, Clone)]
    pub(crate) enum Message {
        Open,
        Close,
        /// Theme applies live (no confirmation).
        ThemeChanged(ThemePreference),
        ReduceMotionToggled,
        /// Stage a new thumbnail resolution awaiting confirmation (destructive:
        /// clears and regenerates the thumbnail cache).
        ThumbnailResolutionSelected(u32),
        ConfirmThumbnailResolution,
        CancelThumbnailResolution,
        /// Open the folder picker for a new cache location.
        BrowseCacheDir,
        /// Folder picker result; `Some` stages the move awaiting confirmation.
        CacheDirChosen(Option<PathBuf>),
        ConfirmCacheDir,
        CancelCacheDir,
        /// Cache relocation finished: the new resolved root, or the relocation
        /// error (shared for `Clone` — `cache::Error` wraps a non-`Clone`
        /// `io::Error`).
        CacheMoved(Result<PathBuf, Arc<cache::Error>>),
    }
}

use std::{path::PathBuf, sync::Arc};

use ferrocull_core::{
    Hook,
    faces::Faces,
    media::{CaptureSettings, CaptureTime},
    sharpness::Measurement,
    xmp::Metadata,
};
use ferrocull_devices::ScannedFile;
use iced::keyboard::{Key, Modifiers};

use crate::sharpness::MeasureError;

/// One unit of scan progress, drained from the pipeline in batches (see
/// [`Message::ScanBatch`]). The pipeline emits two of these per file — EXIF
/// first, thumbnail second — and that per-file order is preserved within a
/// batch.
#[derive(Debug, Clone)]
pub(crate) enum ScanEvent {
    /// EXIF resolved; carries what item construction needs. `file` and
    /// `capture_settings` are boxed to keep the enum near the size of its
    /// `ThumbnailCached` variant (`clippy::large_enum_variant`,
    /// `variant_size_differences`): batches are mostly thumbnail events.
    ExifLoaded {
        file: Box<ScannedFile>,
        capture_time: CaptureTime,
        capture_settings: Box<CaptureSettings>,
        xmp: Option<Metadata>,
    },
    /// The file's thumbnail is on disk (freshly generated or a cache hit), or
    /// generation failed.
    ThumbnailCached(PathBuf, Result<(), String>),
}

/// Result of an ingest operation.
#[derive(Debug, Clone)]
pub(crate) struct IngestResult {
    pub successes: Vec<SuccessInfo>,
    pub failures: Vec<FailureInfo>,
}

/// What an ingest runs once its files are copied, as set when it started: an
/// edit made while it runs is for the next one.
#[derive(Debug, Clone, Default)]
pub(crate) struct PostIngest {
    pub enabled_hooks: Vec<Hook>,
    pub dest_dir: PathBuf,
    pub videos_dest_dir: PathBuf,
}

#[derive(Debug, Clone)]
pub(crate) struct SuccessInfo {
    pub source: PathBuf,
    pub destination: PathBuf,
    pub checksum: String,
}

/// Aggregate ingest progress, polled from the worker counters while the
/// ingest runs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct IngestSnapshot {
    pub files_completed: usize,
    pub bytes_copied: u64,
}

/// One failed file from an ingest run, kept for the details popup and retry.
#[derive(Debug, Clone)]
pub(crate) struct FailureInfo {
    pub source: PathBuf,
    pub error: String,
    /// Rendering the retry must reuse so it targets the primary copy left
    /// behind by the failed run; `None` re-renders with current settings.
    pub rendered_dest: Option<String>,
}

/// Ingest panel section identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Section {
    Profiles,
    Destination,
    Rename,
    /// The variables a rename pattern understands, folded inside its section.
    Variables,
    Backup,
    Hooks,
    JobCode,
}

/// Panel identifiers for collapse/expand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Panel {
    Left,
    Right,
}

/// The surfaces the toolbar opens. One is open at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Popover {
    Filter,
    View,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    Compare(compare::Message),
    Grid(grid::Message),
    Sources(sources::Message),
    Destination(destination::Message),
    Filters(filters::Message),
    Preview(preview::Message),
    Profile(profile::Message),
    Settings(settings::Message),

    ToggleSection(Section),
    /// Toggle the keyboard-shortcut reference overlay (`?` / F1).
    ToggleShortcuts,
    /// Show or hide the info strip (`I`). One flag backs compare and preview,
    /// so the readout is on or off everywhere at once.
    ToggleInfoStrip,
    TogglePanel(Panel),
    PopoverToggled(Popover),
    PopoverDismissed,
    /// A frame is about to be drawn while something moves.
    Frame,
    PanelResized(Panel, f32),
    PanelResizeEnd,
    /// Carries both the base key (layout key without modifiers, for
    /// letter/digit bindings) and the modified key (with modifiers applied,
    /// for characters like `?` that live on different keys per layout).
    KeyPressed {
        key: Key,
        modified_key: Key,
        modifiers: Modifiers,
    },
    ModifiersChanged(Modifiers),

    /// A drained batch of scan progress events, applied in one `update` pass so
    /// the grid rebuilds once per batch instead of once per event.
    ScanBatch(Vec<ScanEvent>),
    ScanComplete(Vec<ScannedFile>),
    ThumbnailsComplete,
    ThumbnailLoaded(PathBuf, iced::widget::image::Handle),
    IngestProgressUpdate(IngestSnapshot),
    IngestComplete(IngestResult, PostIngest),
    PreviewLoaded(u64, PathBuf, Result<Vec<u8>, String>),
    PreviewAllocated(
        u64,
        PathBuf,
        Result<iced::widget::image::Allocation, iced::widget::image::Error>,
    ),
    /// The faces of a photo, or why they could not be searched for, with the
    /// number of the visit to the preview that asked.
    FacesDetected(u64, PathBuf, Result<Faces, String>),
    /// For each of these photos, the sharpness measured when it was checked before.
    KeptSharpness(Vec<(usize, Option<Measurement>)>),
    /// The sharpness of a photo, or why it could not be measured.
    SharpnessMeasured(usize, Result<Measurement, Arc<MeasureError>>),
    HooksComplete,
    SourcesRefreshed(Result<Vec<ferrocull_devices::StorageDevice>, ferrocull_devices::ScanError>),
    MountResult(PathBuf, Result<PathBuf, String>),
    UnmountResult(PathBuf, Result<(), String>),
    Tick,
    OsThemeDetected(bool),
    /// Main window opened — kicks off the initial scale-factor fetch.
    WindowOpened(iced::window::Id, iced::Size),
    WindowResized(iced::Size),
    /// Window scale factor (initial fetch or monitor change) — grid cell
    /// widths are floored to whole physical pixels with it.
    WindowScaleChanged(f32),
    /// No-op message — produced by `spawn_blocking` panic fallbacks where the
    /// task failure has already been logged and the caller has nothing to do.
    Noop,
}
