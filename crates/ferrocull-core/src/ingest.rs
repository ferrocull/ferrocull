use std::{
    collections::{HashMap, HashSet},
    fs,
    hash::Hash,
    io, iter,
    path::{Component, Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
};

use crate::{
    FileCategory, MediaFile, READ_CONCURRENCY,
    copy::{
        self, Checksum, Version, VersionError, check_copy, check_unchanged, copy_with_checksum,
        hash_file,
    },
    metadata_store,
    xmp::{self, SidecarWrite, write_sidecar},
};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid rendered destination path '{rendered}' for {}", path.display())]
    InvalidDestinationPath { path: PathBuf, rendered: String },
    #[error(transparent)]
    Copy(#[from] copy::Error),
    #[error("failed to write XMP sidecar at '{}'", dest.display())]
    Xmp {
        dest: PathBuf,
        #[source]
        source: io::Error,
    },
}

/// An ingest job containing source files, destination directories, and backup
/// destinations.
#[derive(Debug, Clone)]
pub struct Job {
    pub files: Vec<MediaFile>,
    pub dest_base: PathBuf,
    pub videos_dest: PathBuf,
    pub backup_destinations: Vec<PathBuf>,
    pub delete_after_ingest: bool,
}

/// Aggregate progress counters bumped by the ingest workers. The caller polls
/// them while [`execute_ingest`] runs on another thread.
#[derive(Debug, Default)]
pub struct Tracker {
    pub files_completed: AtomicUsize,
    /// Bytes of primary media copied. Paired files, sidecars, and XMP writes
    /// advance only `files_completed`.
    pub bytes_copied: AtomicU64,
}

/// Result of copying a single file.
pub type FileResult = Result<Success, Failure>;

#[derive(Debug)]
pub struct Success {
    pub source: PathBuf,
    pub destination: PathBuf,
    /// The pattern rendering this file was ingested under, echoed from the
    /// job. A retry that reuses it targets the same destination even when
    /// the pattern would render differently (e.g. a per-run sequence).
    pub rendered_dest: Option<String>,
    pub checksum: String,
    pub source_deleted: bool,
    /// Backup destinations (including their extras and XMP) that failed, and
    /// extras that failed at the primary destination, unless a different file
    /// was there. The primary copy is intact; the source was kept if deletion
    /// was requested.
    pub backup_failures: Vec<(PathBuf, Error)>,
}

#[derive(Debug)]
pub struct Failure {
    pub source: PathBuf,
    pub destination: PathBuf,
    /// Boxed to keep the `Err` of [`FileResult`] small: a `PathBuf` is larger
    /// on Windows, where this struct would otherwise be over clippy's limit.
    pub error: Box<Error>,
}

/// Write an XMP sidecar next to the destination if the file has metadata worth preserving.
///
/// Returns whether the destination carries all the metadata there was to write: `false`
/// means another tool's sidecar is there and was kept, which must block source deletion.
/// `Err` carries the underlying I/O failure so the caller can fail the file's ingest.
fn write_xmp_sidecar(media_file: &MediaFile, dest: &Path) -> io::Result<bool> {
    let Some(payload) = metadata_store::ingest_payload(media_file) else {
        return Ok(true);
    };

    match write_sidecar(dest, &payload)? {
        SidecarWrite::Written => Ok(true),
        SidecarWrite::KeptForeign => {
            tracing::warn!(
                dest = %dest.display(),
                "keeping an XMP sidecar Ferrocull did not write; rating and color label not written"
            );
            Ok(false)
        }
    }
}

/// Identity of a file, the same under every path that leads to it.
///
/// Only identities taken while the file stays loaded compare: a filesystem
/// without inode numbers of its own (Linux vfat and exfat) makes one up each
/// time it loads a file. [`separate_files`] accounts for that.
#[cfg(unix)]
type FileId = (u64, u64);
#[cfg(not(unix))]
type FileId = PathBuf;

#[cfg(unix)]
fn file_id(path: &Path) -> io::Result<FileId> {
    use std::os::unix::fs::MetadataExt;

    let metadata = fs::metadata(path)?;
    Ok((metadata.dev(), metadata.ino()))
}

/// The canonical path has links resolved and names spelled as stored. It tells
/// hard links apart, which is safe: deleting one leaves the others readable.
#[cfg(not(unix))]
fn file_id(path: &Path) -> io::Result<FileId> {
    fs::canonicalize(path)
}

/// The paths in `matched` that lead to a file of their own, not to one of
/// `sources`. A path whose identity cannot be established is left out.
///
/// `matched` is identified both before and after `sources`. A number made up
/// at load is never handed out twice, so a path that has the same one both
/// times stayed loaded in between, and a source that is the same file showed
/// that number too.
///
/// A path that differs from a source's only in letter case, as given or with
/// links resolved, is left out as well: a mount that numbers files by name
/// (many FUSE filesystems) can give each spelling of one file its own number.
fn separate_files<Id: Eq + Hash>(
    matched: &HashSet<PathBuf>,
    sources: &[&Path],
    resolve: impl Fn(&Path) -> io::Result<PathBuf>,
    mut identify: impl FnMut(&Path) -> io::Result<Id>,
) -> HashSet<PathBuf> {
    if matched.is_empty() {
        return HashSet::new();
    }

    let warn = |path: &Path, e: &io::Error| {
        tracing::warn!(
            dest = %path.display(),
            error = %e,
            "failed to tell a destination from the source files"
        );
    };
    let folded = |path: &Path| PathBuf::from(path.to_string_lossy().to_lowercase());
    let spellings = |path: &Path| Ok([folded(path), folded(&resolve(path)?)]);

    let mut before = Vec::new();
    for path in matched {
        match spellings(path).and_then(|names| Ok((names, identify(path)?))) {
            Ok((names, id)) => before.push((path, names, id)),
            Err(e) => warn(path, &e),
        }
    }

    let mut source_names = HashSet::new();
    let mut source_ids = HashSet::new();
    for source in sources {
        match spellings(source).and_then(|names| Ok((names, identify(source)?))) {
            Ok((names, id)) => {
                source_names.extend(names);
                source_ids.insert(id);
            }
            // Not found included: a volume that drops out for a moment brings
            // the file back.
            Err(e) => {
                tracing::warn!(
                    path = %source.display(),
                    error = %e,
                    "failed to identify a source file; no existing destination counts as a copy"
                );
                return HashSet::new();
            }
        }
    }

    before
        .into_iter()
        .filter(|(path, names, id)| {
            !source_ids.contains(id)
                && !names.iter().any(|name| source_names.contains(name))
                && identify(path)
                    .inspect_err(|e| warn(path, e))
                    .is_ok_and(|after| after == *id)
        })
        .map(|(path, ..)| path.clone())
        .collect()
}

/// Whether every one of `copies` that this run wrote still holds what was read
/// from `source`, in a file of its own, logging the reason for each one that
/// does not. As something else can have put a link to the source there since,
/// it must not be the source.
///
/// Those in `matched` were there before: they are compared, and whether one is
/// a source is settled for the whole job, before this.
fn still_hold_copies(
    source: &Path,
    source_version: &Version,
    copies: &[PathBuf],
    matched: &MatchedDests,
) -> bool {
    let written: HashSet<PathBuf> = copies
        .iter()
        .filter(|copy| !matched.contains_key(*copy))
        .cloned()
        .collect();
    let separate = separate_files(&written, &[source], |path| fs::canonicalize(path), file_id);
    for copy in written.difference(&separate) {
        tracing::warn!(
            dest = %copy.display(),
            "destination is its own source, or cannot be told from it"
        );
    }

    let changed = written.iter().filter(|copy| {
        check_copy(copy, source_version)
            .inspect_err(|e| {
                tracing::warn!(
                    dest = %copy.display(),
                    error = %e,
                    "destination is not known to hold a copy of its source"
                );
            })
            .is_err()
    });
    changed.count() == 0 && separate == written
}

/// Whether every condition for deleting `source` holds, logging the reason for
/// each one that does not.
fn may_delete_source(source: &Path, conditions: &[(bool, &str)]) -> bool {
    for (_, reason) in conditions.iter().filter(|(met, _)| !met) {
        tracing::warn!(path = %source.display(), reason, "keeping source files");
    }
    conditions.iter().all(|(met, _)| *met)
}

/// The paired and sidecar files that are ingested with `media_file`. One that
/// is a file of the job itself is copied, and deleted, as that file.
fn own_extras<'a>(
    media_file: &'a MediaFile,
    primary_sources: &HashSet<PathBuf>,
) -> impl Iterator<Item = &'a PathBuf> {
    media_file
        .paired_files
        .iter()
        .chain(&media_file.sidecars)
        .filter(|extra| !primary_sources.contains(*extra))
}

/// The source files that were not there when the job started, with the error
/// each gave.
///
/// A copy the job makes can land on such a path. Taken for the source, it would
/// be copied on, maybe half written, and then deleted.
struct MissingSources(HashMap<PathBuf, io::Error>);

impl MissingSources {
    /// Look up every source file of `files`. One that cannot be looked up for
    /// any other reason is not missing: its copy is attempted, and tells.
    fn find(files: &[MediaFile]) -> Self {
        let sources = files.iter().flat_map(|file| {
            iter::once(&file.path)
                .chain(&file.paired_files)
                .chain(&file.sidecars)
        });
        Self(
            sources
                .filter_map(|path| Some((path.clone(), fs::metadata(path).err()?)))
                .filter(|(_, e)| e.kind() == io::ErrorKind::NotFound)
                .collect(),
        )
    }

    /// Fail if `src` was missing, whatever is at its path now.
    fn check(&self, src: &Path) -> io::Result<()> {
        self.0
            .get(src)
            .map_or(Ok(()), |e| Err(io::Error::new(e.kind(), e.to_string())))
    }

    /// [`Self::check`] as the failure of a copy of `src` to `dest`.
    fn check_copy(&self, src: &Path, dest: &Path) -> Result<(), copy::Error> {
        self.check(src).map_err(|source| copy::Error::Io {
            src: src.to_path_buf(),
            dest: dest.to_path_buf(),
            source,
        })
    }
}

/// Remove `path` if it still leads to the file that was `read`.
///
/// Another file can be there by now: the card was swapped, or the file was
/// written again.
fn remove_if_unchanged(path: &Path, read: &Version) -> Result<(), VersionError> {
    check_unchanged(path, read)?;
    Ok(fs::remove_file(path)?)
}

/// Log why the source file at `path` was not deleted.
fn warn_source_left(path: &Path, error: &VersionError) {
    match error {
        VersionError::ChangedWhileRead | VersionError::Differs => tracing::warn!(
            path = %path.display(),
            reason = %error,
            "keeping a source that is not known to be the file that was copied"
        ),
        VersionError::Io(error) => tracing::warn!(
            path = %path.display(),
            error = %error,
            "failed to delete source after ingest"
        ),
    }
}

/// Delete the source file and its paired/sidecar files, each only if it is
/// still the file that was copied. An XMP sidecar is never copied and has its
/// own rule, in [`delete_source_xmp`].
/// Returns true if the primary source file was deleted.
fn delete_source_files(
    media_file: &MediaFile,
    source_version: &Version,
    primary_sources: &HashSet<PathBuf>,
    copied_extras: &HashMap<PathBuf, CopiedExtra>,
) -> bool {
    if let Err(e) = remove_if_unchanged(&media_file.path, source_version) {
        warn_source_left(&media_file.path, &e);
        return false;
    }

    for extra in own_extras(media_file, primary_sources) {
        let Some(copied) = copied_extras.get(extra) else {
            tracing::warn!(
                path = %extra.display(),
                "skipping extra source delete because destination copy was not verified"
            );
            continue;
        };
        if let Err(e) = remove_if_unchanged(extra, &copied.source_version) {
            warn_source_left(extra, &e);
        }
    }

    if let Some(ref xmp) = media_file.xmp_sidecar {
        delete_source_xmp(xmp);
    }

    true
}

/// Delete a source XMP sidecar, unless another tool wrote it.
///
/// Source XMP is read during scan and never copied: the destination gets a
/// freshly generated one only when the frame has a rating or color label.
/// Whatever else another tool's sidecar holds exists only at the source.
fn delete_source_xmp(xmp: &Path) {
    let deleted = xmp::is_generated_sidecar(xmp).and_then(|generated| {
        if generated {
            fs::remove_file(xmp)?;
        }
        Ok(generated)
    });
    match deleted {
        Ok(true) => {}
        Ok(false) => tracing::warn!(
            path = %xmp.display(),
            "keeping a source XMP sidecar Ferrocull did not write"
        ),
        Err(e) => tracing::warn!(
            path = %xmp.display(),
            error = %e,
            "failed to delete source XMP sidecar"
        ),
    }
}

/// A source and an existing destination with the same contents.
struct Match {
    checksum: Checksum,
    source_version: Version,
    dest: MatchedDest,
}

/// Compare the contents of `src` with those of the existing `dest`. `None`
/// means they differ.
fn match_contents(src: &Path, dest: &Path) -> Result<Option<Match>, copy::Error> {
    let map_io = |source: io::Error| copy::Error::Io {
        src: src.to_path_buf(),
        dest: dest.to_path_buf(),
        source,
    };
    let (checksum, source_version) = hash_file(src).map_err(map_io)?;
    let source_version = source_version.map_err(|e| e.of_source(src, dest))?;
    let matched = match_checksum(&checksum, dest).map_err(map_io)?;
    Ok(matched.map(|matched| Match {
        checksum,
        source_version,
        dest: matched,
    }))
}

/// The existing `dest`, if its contents have this `checksum`.
fn match_checksum(checksum: &Checksum, dest: &Path) -> io::Result<Option<MatchedDest>> {
    let (dest_checksum, version) = hash_file(dest)?;
    Ok((dest_checksum == *checksum).then(|| MatchedDest {
        checksum: dest_checksum,
        version: version.ok(),
    }))
}

/// A destination that already held a source's contents.
struct MatchedDest {
    checksum: Checksum,
    /// The version that was compared. `None` if it was written meanwhile, as
    /// another worker does with the copy of an identical photo.
    version: Option<Version>,
}

impl MatchedDest {
    /// Check that `path` still holds the contents that were matched, once no
    /// worker writes to it.
    fn check(&self, path: &Path) -> Result<(), VersionError> {
        if let Some(version) = &self.version {
            return check_unchanged(path, version);
        }
        let (checksum, version) = hash_file(path)?;
        version?;
        if checksum != self.checksum {
            return Err(VersionError::Differs);
        }
        Ok(())
    }
}

/// Accept an existing destination as the primary copy when its contents
/// match the source. This lets a re-run repair a partially failed ingest; a
/// mismatch is a genuine collision.
fn match_existing(src: &Path, dest: &Path) -> Result<Match, copy::Error> {
    match_contents(src, dest)?.ok_or_else(|| copy::Error::DestinationExists {
        path: dest.to_path_buf(),
    })
}

/// Destinations that already held a source's contents.
type MatchedDests = HashMap<PathBuf, MatchedDest>;

/// Split backup failures into real failures and destinations that already
/// hold the contents that were copied: an existing, matching backup is a
/// completed copy from an earlier run, not a failure. A compare error keeps
/// the original failure.
fn split_matched_backups(
    checksum: &Checksum,
    failures: Vec<(PathBuf, copy::Error)>,
) -> (Vec<(PathBuf, copy::Error)>, MatchedDests) {
    let mut real = Vec::new();
    let mut matched = MatchedDests::new();
    for (path, error) in failures {
        if matches!(error, copy::Error::DestinationExists { .. })
            && let Ok(Some(found)) = match_checksum(checksum, &path)
        {
            matched.insert(path, found);
        } else {
            real.push((path, error));
        }
    }
    (real, matched)
}

/// How [`copy_or_match`] satisfied the destination.
enum CopyOutcome {
    Copied,
    /// The destination already existed with contents matching the source.
    Matched(MatchedDest),
}

/// Copy `src` to `dest`, accepting an existing destination whose contents
/// already match the source.
///
/// `first_read` is the checksum an earlier read of `src` gave. Contents that
/// differ from it are not accepted: the copies of one file would then differ
/// from each other.
fn copy_or_match(
    src: &Path,
    dest: &Path,
    first_read: &Checksum,
) -> Result<CopyOutcome, copy::Error> {
    match copy_with_checksum(src, dest, &[], |_| {}) {
        Ok(tee) if tee.checksum == *first_read => Ok(CopyOutcome::Copied),
        Ok(_) => {
            copy::remove_partial(dest);
            Err(copy::Error::SourceChanged {
                src: src.to_path_buf(),
            })
        }
        Err(copy::Error::DestinationExists { path }) => match_checksum(first_read, dest)
            .map_err(|source| copy::Error::Io {
                src: src.to_path_buf(),
                dest: dest.to_path_buf(),
                source,
            })?
            .map(CopyOutcome::Matched)
            .ok_or(copy::Error::DestinationExists { path }),
        Err(e) => Err(e),
    }
}

/// Bring each backup up to date on its own, after `src` was read once without
/// writing any. Returns the ones that failed and the ones that already held
/// the contents.
fn complete_backups(
    src: &Path,
    backup_dests: &[PathBuf],
    first_read: &Checksum,
) -> (Vec<(PathBuf, copy::Error)>, MatchedDests) {
    let mut failures = Vec::new();
    let mut matched = MatchedDests::new();
    for dest in backup_dests {
        match copy_or_match(src, dest, first_read) {
            Ok(CopyOutcome::Copied) => {}
            Ok(CopyOutcome::Matched(found)) => {
                matched.insert(dest.clone(), found);
            }
            Err(e) => failures.push((dest.clone(), e)),
        }
    }
    (failures, matched)
}

/// The destinations that hold a copy, which leaves out the backups that failed.
fn copies_made(
    dest: &Path,
    backup_dests: &[PathBuf],
    failures: &[(PathBuf, copy::Error)],
) -> Vec<PathBuf> {
    let made = backup_dests
        .iter()
        .filter(|backup| !failures.iter().any(|(failed, _)| failed == *backup));
    iter::once(dest.to_path_buf())
        .chain(made.cloned())
        .collect()
}

/// The failure of each backup of `src`, which could not be read whole.
fn unreadable_for_each(
    src: &Path,
    backup_dests: &[PathBuf],
    error: &VersionError,
) -> Vec<(PathBuf, copy::Error)> {
    backup_dests
        .iter()
        .map(|dest| {
            let error = match error {
                VersionError::Io(e) => io::Error::new(e.kind(), e.to_string()).into(),
                VersionError::ChangedWhileRead | VersionError::Differs => {
                    VersionError::ChangedWhileRead
                }
            };
            (dest.clone(), error.of_source(src, dest))
        })
        .collect()
}

/// A paired or sidecar file that reached the primary destination.
struct CopiedExtra {
    /// The version of it that was read first.
    source_version: Version,
    /// Every destination that holds a copy of it. No backup that failed.
    copies: Vec<PathBuf>,
}

/// Outcome of copying a file's paired and sidecar extras.
struct Extras {
    /// Source paths safe to delete: copied successfully, or existed at the
    /// primary destination with identical contents.
    copied_or_matched: HashMap<PathBuf, CopiedExtra>,
    /// Every extra reached the primary destination (copied or verified).
    all_verified: bool,
    /// Destinations that already held an extra's contents.
    matched: MatchedDests,
    backup_failures: Vec<(PathBuf, Error)>,
}

impl Extras {
    /// Record that `src` was not verified at the primary destination `dest`.
    /// It is reported with the failed backups, so that the file can be retried.
    fn fail(&mut self, src: &Path, dest: &Path, error: copy::Error) {
        self.all_verified = false;
        tracing::warn!(
            src = %src.display(),
            dest = %dest.display(),
            error = %error,
            "failed to copy or compare paired/sidecar file"
        );
        self.backup_failures
            .push((dest.to_path_buf(), error.into()));
    }
}

/// Copy paired and sidecar files alongside the primary destination, teeing
/// each to the backup destinations.
fn copy_extras(
    media_file: &MediaFile,
    relative: &Path,
    extras_dir: &Path,
    backups: &[PathBuf],
    primary_sources: &HashSet<PathBuf>,
    missing: &MissingSources,
) -> Extras {
    let mut extras = Extras {
        copied_or_matched: HashMap::new(),
        all_verified: true,
        matched: MatchedDests::new(),
        backup_failures: Vec::new(),
    };

    for extra in own_extras(media_file, primary_sources) {
        let name = extra.file_name().expect("path has no filename");
        let extra_dest = extras_dir.join(name);
        let backup_dests: Vec<PathBuf> = backups
            .iter()
            .map(|backup| backup.join(relative.with_file_name(name)))
            .collect();

        let mut matched_read = None;
        let mut failure = None;
        let copied = missing
            .check_copy(extra, &extra_dest)
            .and_then(|()| copy_with_checksum(extra, &extra_dest, &backup_dests, |_| {}));
        match copied {
            Ok(tee) => {
                let (failures, matched) = split_matched_backups(&tee.checksum, tee.backup_failures);
                let verified = CopiedExtra {
                    source_version: tee.source_version,
                    copies: copies_made(&extra_dest, &backup_dests, &failures),
                };
                extras.copied_or_matched.insert(extra.clone(), verified);
                extras.matched.extend(matched);
                extras
                    .backup_failures
                    .extend(failures.into_iter().map(|(p, e)| (p, e.into())));
                continue;
            }
            Err(copy::Error::DestinationExists { .. }) => {
                match match_contents(extra, &extra_dest) {
                    Ok(Some(found)) => {
                        matched_read = Some((found.checksum, found.source_version));
                        extras.matched.insert(extra_dest.clone(), found.dest);
                    }
                    Ok(None) => {
                        extras.all_verified = false;
                        tracing::warn!(
                            src = %extra.display(),
                            dest = %extra_dest.display(),
                            "destination paired/sidecar exists with different contents"
                        );
                    }
                    Err(e) => failure = Some(e),
                }
            }
            Err(e) => failure = Some(e),
        }
        let changed = matches!(failure, Some(copy::Error::SourceChanged { .. }));
        if let Some(e) = failure {
            extras.fail(extra, &extra_dest, e);
        }

        // The tee wrote no backups, so bring each destination up to date on
        // its own: a backup the extra never reached must be recorded as a
        // failure, not silently skipped. One that changed is not read again:
        // the backups would get a version that the primary destination lacks,
        // and refuse the next one on a retry.
        let first_read = matched_read.as_ref().map_or_else(
            || {
                if changed {
                    return Err(VersionError::ChangedWhileRead);
                }
                missing.check(extra)?;
                let (checksum, version) = hash_file(extra)?;
                version.map(|_| checksum)
            },
            |(checksum, _)| Ok(*checksum),
        );
        let (failures, matched) = match first_read {
            Ok(checksum) => complete_backups(extra, &backup_dests, &checksum),
            Err(e) => (
                unreadable_for_each(extra, &backup_dests, &e),
                MatchedDests::new(),
            ),
        };
        if let Some((_, source_version)) = matched_read {
            let verified = CopiedExtra {
                source_version,
                copies: copies_made(&extra_dest, &backup_dests, &failures),
            };
            extras.copied_or_matched.insert(extra.clone(), verified);
        }
        extras.matched.extend(matched);
        extras
            .backup_failures
            .extend(failures.into_iter().map(|(p, e)| (p, e.into())));
    }

    extras
}

/// Whether Windows would take the path component `name` for something other
/// than a plain file or folder of that name.
///
/// A colon makes it a drive, which replaces the path it is joined to, or an
/// alternate data stream, which is hidden inside another file. A device name
/// opens the device, with any extension or trailing spaces after it, and `NUL`
/// discards what is written.
fn is_windows_special(name: &str) -> bool {
    const DEVICES: [&str; 6] = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];

    if name.contains(':') {
        return true;
    }
    let stem = name
        .split_once('.')
        .map_or(name, |(stem, _)| stem)
        .trim_end_matches(' ')
        .to_ascii_uppercase();
    let is_port = |port: &str| {
        stem.strip_prefix(port)
            .is_some_and(|n| matches!(n.as_bytes(), [b'1'..=b'9']) || matches!(n, "¹" | "²" | "³"))
    };
    DEVICES.contains(&stem.as_str()) || is_port("COM") || is_port("LPT")
}

/// Resolve the destination path relative to the base directory: the rendered
/// pattern when present (rejecting absolute or parent-escaping components, and
/// with `windows_names` those [`is_windows_special`] finds), otherwise the
/// source filename.
fn resolve_relative_path(
    rendered: Option<&str>,
    source: &Path,
    windows_names: bool,
) -> Result<PathBuf, Error> {
    let filename = source.file_name().expect("path has no filename");
    let Some(rendered) = rendered else {
        return Ok(PathBuf::from(filename));
    };
    let invalid = || Error::InvalidDestinationPath {
        path: source.to_path_buf(),
        rendered: rendered.to_owned(),
    };

    let mut relative = PathBuf::new();
    for component in Path::new(rendered).components() {
        match component {
            Component::Normal(part) => {
                let name = part.to_str().expect("component of a str is not UTF-8");
                if windows_names && is_windows_special(name) {
                    return Err(invalid());
                }
                relative.push(name);
            }
            Component::CurDir => {}
            Component::Prefix(_) | Component::RootDir | Component::ParentDir => {
                return Err(invalid());
            }
        }
    }

    if relative.as_os_str().is_empty() {
        return Err(invalid());
    }

    Ok(relative)
}

/// One file whose copies are made and whose source is still in place.
struct Copied<'a> {
    media_file: &'a MediaFile,
    success: Success,
    /// The version of the source that was copied.
    source_version: Version,
    /// Every destination that holds a copy. No backup that failed.
    copies: Vec<PathBuf>,
    /// Destinations that already held the source's contents.
    matched: MatchedDests,
    extras: Extras,
    /// Every copy carries the rating and color label there was to write.
    xmp_complete: bool,
}

impl Copied<'_> {
    /// Settle the file once every worker is done, and delete its source when
    /// `separate` is given and every copy is verified. It holds the matched
    /// destinations of the whole job that are no source it may delete; any other one
    /// keeps the source, as does one that kept another tool's XMP sidecar.
    ///
    /// Waiting matters for a matched destination: another worker may have
    /// created it during this run, and removes it again if its own file fails.
    fn finish(
        self,
        primary_sources: &HashSet<PathBuf>,
        separate: Option<&HashSet<PathBuf>>,
    ) -> FileResult {
        let Self {
            media_file,
            mut success,
            source_version,
            copies,
            matched,
            extras,
            xmp_complete,
        } = self;

        for (path, found) in matched.iter().chain(&extras.matched) {
            let Err(e) = found.check(path) else {
                continue;
            };
            let error = Error::from(e.of_destination(&success.source, path));
            if *path == success.destination {
                return Err(Failure {
                    source: success.source,
                    destination: success.destination,
                    error: Box::new(error),
                });
            }
            success.backup_failures.push((path.clone(), error));
        }

        if let Some(separate) = separate {
            success.source_deleted = may_delete_source(
                &success.source,
                &[
                    (
                        extras.all_verified,
                        "some paired/sidecar copies were not verified",
                    ),
                    (
                        success.backup_failures.is_empty(),
                        "some backup copies failed",
                    ),
                    (
                        xmp_complete,
                        "a destination kept an XMP sidecar Ferrocull did not write",
                    ),
                    (
                        // A copy this run made is compared only with its own
                        // source, below. It is only written where no file was,
                        // and a source missing at the start is not taken up
                        // when one appears. Not covered: a source that
                        // something else removes during the job.
                        matched
                            .keys()
                            .chain(extras.matched.keys())
                            .all(|dest| separate.contains(dest)),
                        "a destination is a source file, or cannot be told from one",
                    ),
                    (
                        // Otherwise nothing tells whether all of a file was
                        // there to read. Checked for the photo with its paired
                        // files and sidecars, so that they stay together.
                        iter::once(&source_version)
                            .chain(
                                extras
                                    .copied_or_matched
                                    .values()
                                    .map(|extra| &extra.source_version),
                            )
                            .map(Some)
                            .chain(
                                matched
                                    .values()
                                    .chain(extras.matched.values())
                                    .map(|found| found.version.as_ref()),
                            )
                            .all(|version| version.is_some_and(Version::has_reported_size)),
                        "a file gave more than its reported size, or was written while compared",
                    ),
                    (
                        still_hold_copies(&success.source, &source_version, &copies, &matched)
                            && extras.copied_or_matched.iter().all(|(source, extra)| {
                                still_hold_copies(
                                    source,
                                    &extra.source_version,
                                    &extra.copies,
                                    &extras.matched,
                                )
                            }),
                        "a destination is not known to hold a copy of its source",
                    ),
                    (
                        // Before the photo is deleted: they stay together.
                        extras.copied_or_matched.iter().all(|(source, extra)| {
                            check_unchanged(source, &extra.source_version)
                                .inspect_err(|e| warn_source_left(source, e))
                                .is_ok()
                        }),
                        "a paired file or sidecar is not known to be what was copied",
                    ),
                ],
            ) && delete_source_files(
                media_file,
                &source_version,
                primary_sources,
                &extras.copied_or_matched,
            );
        }

        Ok(success)
    }
}

/// Copy one file: tee the primary copy to all backup destinations, write XMP
/// sidecars, and copy extras. The source is left in place.
fn ingest_file<'a>(
    media_file: &'a MediaFile,
    job: &Job,
    primary_sources: &HashSet<PathBuf>,
    missing: &MissingSources,
    tracker: &Tracker,
) -> Result<Copied<'a>, Failure> {
    let source = media_file.path.clone();

    let base = if media_file.media_type == FileCategory::Video {
        &job.videos_dest
    } else {
        &job.dest_base
    };
    let relative =
        match resolve_relative_path(media_file.rendered_dest.as_deref(), &source, cfg!(windows)) {
            Ok(relative) => relative,
            Err(error) => {
                return Err(Failure {
                    source,
                    destination: PathBuf::new(),
                    error: Box::new(error),
                });
            }
        };
    let dest = base.join(&relative);
    let backup_dests: Vec<PathBuf> = job
        .backup_destinations
        .iter()
        .map(|backup| backup.join(&relative))
        .collect();

    if let Err(error) = missing.check_copy(&source, &dest) {
        return Err(Failure {
            source,
            destination: dest,
            error: Box::new(error.into()),
        });
    }

    // Destinations that already held the source's contents before this run.
    // A rollback must leave them in place: they are verified copies from an
    // earlier run, not work to undo.
    let mut matched = MatchedDests::new();
    let (checksum, source_version, tee_failures) =
        match copy_with_checksum(&media_file.path, &dest, &backup_dests, |bytes| {
            tracker.bytes_copied.fetch_add(bytes, Ordering::Relaxed);
        }) {
            Ok(tee) => {
                let (failures, matched_backups) =
                    split_matched_backups(&tee.checksum, tee.backup_failures);
                matched.extend(matched_backups);
                (tee.checksum, tee.source_version, failures)
            }
            // A matching primary is a completed copy from an earlier, partially
            // failed run; each backup is then brought up to date on its own.
            Err(copy::Error::DestinationExists { .. }) => {
                match match_existing(&media_file.path, &dest) {
                    Ok(found) => {
                        matched.insert(dest.clone(), found.dest);
                        let (failures, matched_backups) =
                            complete_backups(&media_file.path, &backup_dests, &found.checksum);
                        matched.extend(matched_backups);
                        (found.checksum, found.source_version, failures)
                    }
                    Err(error) => {
                        return Err(Failure {
                            source,
                            destination: dest,
                            error: Box::new(error.into()),
                        });
                    }
                }
            }
            Err(error) => {
                return Err(Failure {
                    source,
                    destination: dest,
                    error: Box::new(error.into()),
                });
            }
        };
    let copies = copies_made(&dest, &backup_dests, &tee_failures);
    let mut backup_failures: Vec<(PathBuf, Error)> = tee_failures
        .into_iter()
        .map(|(path, e)| (path, e.into()))
        .collect();

    let mut xmp_complete = match write_xmp_sidecar(media_file, &dest) {
        Ok(complete) => complete,
        Err(xmp_error) => {
            // Roll back the copies written during this run: a leftover fresh
            // copy would block a retry with `DestinationExists`, while a matched
            // copy predates this run and stays valid for the next retry.
            if !matched.contains_key(&dest) {
                copy::remove_partial(&dest);
            }
            for backup_dest in &backup_dests {
                if !matched.contains_key(backup_dest)
                    && !backup_failures.iter().any(|(path, _)| path == backup_dest)
                {
                    copy::remove_partial(backup_dest);
                }
            }
            return Err(Failure {
                source,
                destination: dest.clone(),
                error: Box::new(Error::Xmp {
                    dest,
                    source: xmp_error,
                }),
            });
        }
    };
    for backup_dest in &backup_dests {
        if backup_failures.iter().any(|(path, _)| path == backup_dest) {
            continue;
        }
        match write_xmp_sidecar(media_file, backup_dest) {
            Ok(complete) => xmp_complete &= complete,
            Err(e) => backup_failures.push((
                backup_dest.clone(),
                Error::Xmp {
                    dest: backup_dest.clone(),
                    source: e,
                },
            )),
        }
    }

    let mut extras = copy_extras(
        media_file,
        &relative,
        dest.parent().expect("dest is a file within a directory"),
        &job.backup_destinations,
        primary_sources,
        missing,
    );
    backup_failures.append(&mut extras.backup_failures);

    for (path, error) in &backup_failures {
        tracing::warn!(
            src = %source.display(),
            backup = %path.display(),
            error = %error,
            "backup copy failed"
        );
    }

    Ok(Copied {
        media_file,
        copies,
        success: Success {
            source,
            destination: dest,
            rendered_dest: media_file.rendered_dest.clone(),
            checksum: hex::encode(checksum),
            source_deleted: false,
            backup_failures,
        },
        source_version,
        matched,
        extras,
        xmp_complete,
    })
}

/// Executes an ingest job, copying all files to the destination.
///
/// Videos are routed to `videos_dest`, everything else to `dest_base`. Each
/// file is streamed once, teeing the copy to every backup destination.
/// A small worker pool processes files concurrently, bumping `tracker` as
/// bytes and files complete.
///
/// If `delete_after_ingest` is true, deletes source files once the whole job
/// is copied, each only when its primary and every backup copy verified as
/// files separate from every source. An XMP
/// sidecar another tool wrote is neither overwritten nor deleted. A source that
/// is no longer the file that was copied is kept, as is one with a copy that no
/// longer holds what was read. Deletion
/// failures are logged but do not affect the overall success status.
///
/// A source that is missing when the job starts is not copied, even if a file
/// appears at its path later.
///
/// Returns a result for each file, in job order.
pub fn execute_ingest(job: &Job, tracker: &Tracker) -> Vec<FileResult> {
    let primary_sources: HashSet<PathBuf> = job.files.iter().map(|f| f.path.clone()).collect();
    // Before the first copy, which may land on one of them.
    let missing = MissingSources::find(&job.files);
    let copied = copy_files(job, &primary_sources, &missing, tracker);
    finish_files(job, &primary_sources, copied)
}

/// Copy every file of `job`, leaving the sources in place. Returns a result
/// for each file, in job order.
fn copy_files<'a>(
    job: &'a Job,
    primary_sources: &HashSet<PathBuf>,
    missing: &MissingSources,
    tracker: &Tracker,
) -> Vec<Result<Copied<'a>, Failure>> {
    let queue = Mutex::new(job.files.iter().enumerate());
    let (tx, rx) = mpsc::channel::<(usize, Result<Copied, Failure>)>();

    std::thread::scope(|scope| {
        for _ in 0..READ_CONCURRENCY.min(job.files.len()) {
            let tx = tx.clone();
            let queue = &queue;
            scope.spawn(move || {
                // Keep the lock inside the closure: a `queue.lock()...next()`
                // scrutinee holds the guard across the whole loop body, which
                // serializes the workers.
                let next_file = || queue.lock().expect("ingest queue lock poisoned").next();
                while let Some((index, media_file)) = next_file() {
                    let result = ingest_file(media_file, job, primary_sources, missing, tracker);
                    tracker.files_completed.fetch_add(1, Ordering::Relaxed);
                    tx.send((index, result)).expect("result receiver dropped");
                }
            });
        }
    });
    drop(tx);

    let mut results: Vec<Option<Result<Copied, Failure>>> =
        job.files.iter().map(|_| None).collect();
    for (index, result) in rx {
        results[index] = Some(result);
    }
    results
        .into_iter()
        .map(|slot| slot.expect("worker sent no result for file index"))
        .collect()
}

/// Settle every file once all of them are copied, deleting the sources when
/// the job asks for it.
fn finish_files(
    job: &Job,
    primary_sources: &HashSet<PathBuf>,
    results: Vec<Result<Copied, Failure>>,
) -> Vec<FileResult> {
    // Before the first deletion, while every source can still be identified.
    let separate = job.delete_after_ingest.then(|| {
        let matched = results
            .iter()
            .flatten()
            .flat_map(|copied| copied.matched.keys().chain(copied.extras.matched.keys()))
            .cloned()
            .collect();
        // Only what this job could delete: a file that failed, or whose paired
        // files and sidecars did not all verify, stays whole at the source, so
        // a destination may be one of its files.
        let sources: Vec<&Path> = results
            .iter()
            .flatten()
            .filter(|copied| copied.extras.all_verified)
            .flat_map(|copied| {
                let file = copied.media_file;
                iter::once(&file.path).chain(own_extras(file, primary_sources))
            })
            .map(PathBuf::as_path)
            .collect();
        separate_files(&matched, &sources, |path| fs::canonicalize(path), file_id)
    });
    results
        .into_iter()
        .map(|result| result?.finish(primary_sources, separate.as_ref()))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::{
        fs::File,
        slice,
        time::{Duration, SystemTime},
    };

    use sha2::{Digest, Sha256};

    use super::*;

    /// A filesystem that numbers a file when it loads it, and forgets every
    /// number just before lookup `reload_at`.
    struct Renumbering {
        /// Which file each path leads to.
        files: HashMap<PathBuf, u32>,
        loaded: HashMap<u32, u32>,
        next_number: u32,
        lookups: usize,
        reload_at: usize,
    }

    impl Renumbering {
        fn new(files: &[(&str, u32)], reload_at: usize) -> Self {
            Self {
                files: files.iter().map(|(p, f)| (p.into(), *f)).collect(),
                loaded: HashMap::new(),
                next_number: 0,
                lookups: 0,
                reload_at,
            }
        }

        fn identify(&mut self, path: &Path) -> io::Result<u32> {
            if self.lookups == self.reload_at {
                self.loaded.clear();
            }
            self.lookups += 1;
            let file = *self.files.get(path).ok_or(io::ErrorKind::NotFound)?;
            Ok(*self.loaded.entry(file).or_insert_with(|| {
                self.next_number += 1;
                self.next_number
            }))
        }
    }

    /// Resolves or identifies a path by the way it is written.
    #[expect(clippy::unnecessary_wraps, reason = "stands in for a filesystem call")]
    fn as_spelled(path: &Path) -> io::Result<PathBuf> {
        Ok(path.to_path_buf())
    }

    const FILES: &[(&str, u32)] = &[
        ("card/a", 1),
        ("card/b", 2),
        ("link/a", 1),
        ("link/b", 2),
        ("dest/copy", 3),
    ];

    #[test]
    fn a_source_is_no_separate_file_whenever_numbers_change() {
        let sources = ["card/a", "card/b"].map(Path::new);
        for link in ["link/a", "link/b"] {
            let matched = HashSet::from([PathBuf::from(link)]);
            // Two lookups for the link and one for each source.
            for reload_at in 0..=4 {
                let mut fs = Renumbering::new(FILES, reload_at);
                assert_eq!(
                    separate_files(&matched, &sources, as_spelled, |path| fs.identify(path)),
                    HashSet::new(),
                    "{link} reloaded before lookup {reload_at}"
                );
            }
        }
    }

    #[test]
    fn a_source_in_another_letter_case_is_no_separate_file() {
        let dest = PathBuf::from("Card/IMG_1.cr2");
        // Every spelling has an identity of its own, and resolves to a place
        // of its own.
        let resolve = |path: &Path| Ok(PathBuf::from(if path == dest { "1" } else { "2" }));
        let separate = separate_files(
            &HashSet::from([dest.clone()]),
            &[Path::new("card/IMG_1.CR2")],
            resolve,
            as_spelled,
        );
        assert_eq!(separate, HashSet::new());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_source_in_another_letter_case_is_no_separate_file() {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let [card, link] = ["card", "link"].map(|name| dir.path().join(name));
        fs::create_dir(&card).expect("failed to create dir");
        std::os::unix::fs::symlink(&card, &link).expect("failed to link");
        // Two files here, but one file under two spellings where case is
        // ignored. Every spelling has an identity of its own.
        for name in ["IMG_1.CR2", "IMG_1.cr2"] {
            fs::write(card.join(name), b"same").expect("failed to write file");
        }
        let [source, dest] = [card.join("IMG_1.CR2"), link.join("IMG_1.cr2")];

        for (matched, other) in [(&dest, &source), (&source, &dest)] {
            let separate = separate_files(
                &HashSet::from([matched.clone()]),
                &[other],
                |path| fs::canonicalize(path),
                as_spelled,
            );
            assert_eq!(separate, HashSet::new(), "{}", matched.display());
        }
    }

    #[test]
    fn a_copy_is_a_separate_file_beside_a_matched_source() {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let [source, other, copy, missing] =
            ["a", "b", "copy", "missing"].map(|name| dir.path().join(name));
        for path in [&source, &other, &copy] {
            fs::write(path, b"same").expect("failed to write file");
        }

        let matched = HashSet::from([copy.clone(), source.clone(), missing]);
        assert_eq!(
            separate_files(
                &matched,
                &[&source, &other],
                |path| fs::canonicalize(path),
                file_id
            ),
            HashSet::from([copy])
        );
    }

    #[test]
    fn nothing_is_separate_when_a_source_cannot_be_identified() {
        let matched = HashSet::from([PathBuf::from("dest/copy")]);
        let sources = ["card/a", "card/b"].map(Path::new);
        for kind in [io::ErrorKind::PermissionDenied, io::ErrorKind::NotFound] {
            let mut fs = Renumbering::new(FILES, usize::MAX);
            let separate = separate_files(&matched, &sources, as_spelled, |path| {
                if path == Path::new("card/b") {
                    return Err(kind.into());
                }
                fs.identify(path)
            });
            assert_eq!(separate, HashSet::new(), "{kind}");
        }
    }

    #[test]
    fn a_destination_that_cannot_be_identified_again_is_no_separate_file() {
        let matched = HashSet::from([PathBuf::from("dest/copy")]);
        let mut lookups = 0;
        let separate = separate_files(&matched, &[Path::new("card/a")], as_spelled, |path| {
            lookups += 1;
            // The destination, the source, then the destination again.
            if lookups == 3 {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            Ok(path.to_path_buf())
        });
        assert_eq!((separate, lookups), (HashSet::new(), 3));
    }

    #[test]
    fn a_path_that_cannot_be_resolved_leaves_no_separate_file() {
        let matched = HashSet::from([PathBuf::from("dest/copy")]);
        for unresolved in ["card/a", "dest/copy"] {
            let resolve = |path: &Path| {
                if path == Path::new(unresolved) {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                as_spelled(path)
            };
            let separate = separate_files(&matched, &[Path::new("card/a")], resolve, as_spelled);
            assert_eq!(separate, HashSet::new(), "{unresolved}");
        }
    }

    #[test]
    fn identifying_files_takes_a_linear_number_of_lookups() {
        const COUNT: usize = 100;
        let sources: Vec<PathBuf> = (0..COUNT).map(|n| format!("card/{n}").into()).collect();
        let sources: Vec<&Path> = sources.iter().map(PathBuf::as_path).collect();
        let copies: HashSet<PathBuf> = (0..COUNT).map(|n| format!("dest/{n}").into()).collect();

        for (matched, expected) in [(HashSet::new(), 0), (copies, 3 * COUNT)] {
            let mut lookups = 0;
            let separate = separate_files(&matched, &sources, as_spelled, |path| {
                lookups += 1;
                Ok(path.to_path_buf())
            });
            assert_eq!(separate, matched);
            assert_eq!(lookups, expected);
        }
    }

    #[test]
    fn windows_names_must_be_plain_files_and_folders() {
        let source = Path::new("card/IMG_0001.JPG");
        for rendered in [
            "X/D:/IMG.JPG",
            "X/D:IMG.JPG",
            "X/IMG:raw.JPG",
            "X/IMG.JPG:raw",
            "NUL",
            "nul.JPG",
            "Aux /IMG.JPG",
            "X/COM1.JPG",
            "X/LPT².tar.gz",
            "X/CONOUT$",
        ] {
            assert!(
                matches!(
                    resolve_relative_path(Some(rendered), source, true),
                    Err(Error::InvalidDestinationPath { .. })
                ),
                "{rendered}"
            );
        }
        for rendered in [
            "X/IMG.JPG",
            "NIKON /IMG.JPG",
            "Canon./IMG.JPG",
            "CONTAX/NULL.JPG",
            "COM/COM0/COM10.JPG",
            "X/IMG.NUL",
        ] {
            assert_eq!(
                resolve_relative_path(Some(rendered), source, true).expect("plain name rejected"),
                Path::new(rendered)
            );
        }
    }

    #[test]
    fn a_rendered_path_stays_inside_the_destination() {
        let source = Path::new("card/IMG_0001.JPG");
        for rendered in ["../IMG.JPG", "X/../../IMG.JPG", "/X/IMG.JPG", "", "."] {
            for windows_names in [false, true] {
                assert!(
                    matches!(
                        resolve_relative_path(Some(rendered), source, windows_names),
                        Err(Error::InvalidDestinationPath { .. })
                    ),
                    "{rendered:?}"
                );
            }
        }
    }

    #[test]
    fn only_windows_restricts_special_names() {
        let source = Path::new("card/IMG_0001.JPG");
        let rendered = "10:14/NUL.JPG";
        assert_eq!(
            resolve_relative_path(Some(rendered), source, false).expect("plain name rejected"),
            Path::new(rendered)
        );
    }

    /// A job that ingests `sources`, a photo, a paired file and sidecars, into
    /// `dest` and `backups`, and deletes them.
    fn job_of(sources: &[PathBuf], dest: &Path, backups: &[PathBuf]) -> Job {
        Job {
            files: vec![MediaFile {
                path: sources[0].clone(),
                datetime: jiff::Timestamp::UNIX_EPOCH,
                media_type: FileCategory::Raw,
                paired_files: sources.iter().skip(1).take(1).cloned().collect(),
                sidecars: sources.iter().skip(2).cloned().collect(),
                xmp_sidecar: None,
                rating: 0,
                color_label: None,
                rendered_dest: None,
            }],
            dest_base: dest.to_path_buf(),
            videos_dest: dest.to_path_buf(),
            backup_destinations: backups.to_vec(),
            delete_after_ingest: true,
        }
    }

    /// Run [`job_of`] these, calling `between` when everything is copied and nothing is
    /// deleted yet.
    fn ingest_with(
        sources: &[PathBuf],
        dest: &Path,
        backups: &[PathBuf],
        between: impl FnOnce(),
    ) -> FileResult {
        let job = job_of(sources, dest, backups);
        let primary_sources = HashSet::from([sources[0].clone()]);
        let copied = copy_files(
            &job,
            &primary_sources,
            &MissingSources::find(&job.files),
            &Tracker::default(),
        );
        between();
        finish_files(&job, &primary_sources, copied)
            .pop()
            .expect("job returned no result")
    }

    /// Put a new file at `path`, as another volume mounted there would.
    fn replace(path: &Path, contents: &[u8], modified: SystemTime) {
        let new = path.with_extension("new");
        fs::write(&new, contents).expect("failed to write replacement");
        File::options()
            .write(true)
            .open(&new)
            .and_then(|file| file.set_modified(modified))
            .expect("failed to set time");
        fs::rename(&new, path).expect("failed to replace file");
    }

    fn modified(path: &Path) -> SystemTime {
        fs::metadata(path)
            .and_then(|metadata| metadata.modified())
            .expect("failed to read time")
    }

    #[test]
    fn a_source_replaced_after_its_copy_is_kept() {
        const LATER: Duration = Duration::from_secs(2);
        for (replaced, copied_before) in [(0, false), (1, false), (0, true), (1, true)] {
            for (contents, delay) in [
                (b"second".as_slice(), Duration::ZERO),
                (b"longer contents", Duration::ZERO),
                (b"first.", LATER),
            ] {
                let dir = tempfile::tempdir().expect("failed to create temp dir");
                let sources = ["a.CR2", "a.JPG"].map(|name| dir.path().join(name));
                for source in &sources {
                    fs::write(source, b"first.").expect("failed to write source");
                }
                let path = &sources[replaced];
                let dest = dir.path().join("dest");
                if copied_before {
                    fs::create_dir(&dest).expect("failed to create dir");
                    for name in ["a.CR2", "a.JPG"] {
                        fs::write(dest.join(name), b"first.").expect("failed to pre-fill");
                    }
                }

                let success = ingest_with(&sources, &dest, &[], || {
                    replace(path, contents, modified(path) + delay);
                })
                .expect("ingest failed");

                assert_eq!(fs::read(path).expect("replacement deleted"), contents);
                assert!(!success.source_deleted);
                assert!(sources[0].exists(), "photo deleted without its pair");
            }
        }
    }

    #[test]
    fn a_source_reloaded_under_another_inode_number_is_deleted() {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let source = dir.path().join("a.CR2");
        fs::write(&source, b"first.").expect("failed to write source");

        let success = ingest_with(
            slice::from_ref(&source),
            &dir.path().join("dest"),
            &[],
            || {
                replace(&source, b"first.", modified(&source));
            },
        )
        .expect("ingest failed");

        assert!(success.source_deleted);
        assert!(!source.exists());
    }

    #[test]
    fn a_matched_destination_replaced_after_the_comparison_is_a_failure() {
        for replaced in ["a.CR2", "a.JPG"] {
            for (contents, delay) in [
                (b"second", Duration::ZERO),
                (b"first.", Duration::from_secs(2)),
            ] {
                let dir = tempfile::tempdir().expect("failed to create temp dir");
                let sources = ["a.CR2", "a.JPG"].map(|name| dir.path().join(name));
                let dest = dir.path().join("dest");
                fs::create_dir(&dest).expect("failed to create dir");
                for path in sources.iter().chain([&dest.join(replaced)]) {
                    fs::write(path, b"first.").expect("failed to write file");
                }

                let copy = dest.join(replaced);
                let result = ingest_with(&sources, &dest, &[], || {
                    replace(&copy, contents, modified(&copy) + delay);
                });

                let context = format!("{replaced} replaced after {delay:?}");
                let error = match result {
                    Ok(mut success) => {
                        assert_eq!(replaced, "a.JPG", "a replaced primary was accepted");
                        assert!(!success.source_deleted, "{context}");
                        success
                            .backup_failures
                            .pop()
                            .expect("no failure reported")
                            .1
                    }
                    Err(failure) => {
                        assert_eq!(replaced, "a.CR2", "{}", failure.error);
                        *failure.error
                    }
                };
                assert!(
                    matches!(
                        &error,
                        Error::Copy(copy::Error::DestinationChanged { path }) if *path == copy
                    ),
                    "{context}: {error}"
                );
                assert!(sources.iter().all(|source| source.exists()), "{context}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_replaced_by_a_link_to_its_source_keeps_the_source() {
        type Link = fn(&Path, &Path) -> io::Result<()>;
        const NAMES: [&str; 3] = ["a.CR2", "a.JPG", "a.wav"];
        let links: [(&str, Link); 2] = [
            ("symlink", |source, link| {
                std::os::unix::fs::symlink(source, link)
            }),
            ("hard link", |source, link| fs::hard_link(source, link)),
        ];
        for (kind, link) in links {
            for (folder, linked) in ["dest", "backup"]
                .into_iter()
                .flat_map(|folder| NAMES.map(|name| (folder, name)))
            {
                let dir = tempfile::tempdir().expect("failed to create temp dir");
                let sources = NAMES.map(|name| dir.path().join(name));
                for source in &sources {
                    fs::write(source, b"first.").expect("failed to write source");
                }

                let [dest, backup] = ["dest", "backup"].map(|name| dir.path().join(name));
                let success = ingest_with(&sources, &dest, &[backup], || {
                    let copy = dir.path().join(folder).join(linked);
                    fs::remove_file(&copy).expect("failed to remove copy");
                    link(&dir.path().join(linked), &copy).expect("failed to link");
                })
                .expect("ingest failed");

                let context = format!("{folder}/{linked} is a {kind}");
                assert!(!success.source_deleted, "{context}");
                assert!(sources.iter().all(|source| source.exists()), "{context}");
            }
        }
    }

    /// Another worker writes the destination of an identical photo while this
    /// one compares with it. The kernel file reports more than it gives, like a
    /// destination that is not written in full yet.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_match_with_a_destination_still_being_written_is_compared_again() {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let [src, dest] = ["a.CR2", "dest"].map(|name| dir.path().join(name));
        let writing = Path::new("/sys/devices/system/cpu/online");
        let contents = fs::read(writing).expect("failed to read kernel file");
        fs::write(&src, &contents).expect("failed to write source");

        let found = match_existing(&src, writing).expect("same contents not matched");
        fs::write(&dest, &contents).expect("failed to finish the destination");
        found
            .dest
            .check(&dest)
            .expect("finished destination refused");
        fs::write(&dest, b"other").expect("failed to replace the destination");
        let error = found
            .dest
            .check(&dest)
            .expect_err("other contents accepted");
        assert!(matches!(error, VersionError::Differs), "{error}");
    }

    /// The backups would hold a version that the primary destination does not,
    /// and refuse the next one on a retry.
    ///
    /// The paired file is a pipe, to change it exactly while it is read. It is
    /// an ordinary file by the time it would be read again.
    #[cfg(unix)]
    #[test]
    fn a_paired_file_that_changed_is_not_read_again_for_its_backups() {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let sources = ["a.CR2", "a.JPG"].map(|name| dir.path().join(name));
        let [dest, backup, stable] = ["dest", "backup", "new"].map(|name| dir.path().join(name));
        fs::write(&sources[0], b"first.").expect("failed to write source");
        fs::write(&stable, b"stable").expect("failed to write file");
        let made = std::process::Command::new("mkfifo")
            .arg(&sources[1])
            .status()
            .expect("failed to run mkfifo");
        assert!(made.success());

        let success = std::thread::scope(|scope| {
            scope.spawn(|| {
                let mut pipe = File::options()
                    .write(true)
                    .open(&sources[1])
                    .expect("failed to open pipe");
                // More than a pipe holds, so that the reader has started.
                io::Write::write_all(&mut pipe, &vec![0; 1 << 20]).expect("failed to write pipe");
                pipe.set_modified(SystemTime::UNIX_EPOCH)
                    .expect("failed to set time");
                fs::rename(&stable, &sources[1]).expect("failed to replace pipe");
            });
            ingest_with(&sources, &dest, slice::from_ref(&backup), || {}).expect("ingest failed")
        });

        let failed: Vec<&Path> = success
            .backup_failures
            .iter()
            .filter(|(_, error)| {
                matches!(error, Error::Copy(copy::Error::SourceChanged { src }) if *src == sources[1])
            })
            .map(|(path, _)| path.as_path())
            .collect();
        assert_eq!(failed, [dest.join("a.JPG"), backup.join("a.JPG")]);
        assert!(!dest.join("a.JPG").exists() && !backup.join("a.JPG").exists());
    }

    #[test]
    fn a_failed_backup_is_no_copy() {
        for primary_matched in [false, true] {
            let dir = tempfile::tempdir().expect("failed to create temp dir");
            let [dest, taken, backup] = ["dest", "taken", "backup"].map(|n| dir.path().join(n));
            let names = ["a.CR2", "a.JPG"];
            for folder in [&dest, &taken] {
                fs::create_dir(folder).expect("failed to create dir");
            }
            for name in names {
                fs::write(dir.path().join(name), b"first.").expect("failed to write source");
                fs::write(taken.join(name), b"second").expect("failed to write file");
                if primary_matched {
                    fs::write(dest.join(name), b"first.").expect("failed to pre-fill");
                }
            }
            let sources = names.map(|name| dir.path().join(name));
            let job = job_of(&sources, &dest, &[taken, backup.clone()]);

            let copied = copy_files(
                &job,
                &HashSet::from([sources[0].clone()]),
                &MissingSources::find(&job.files),
                &Tracker::default(),
            )
            .pop()
            .expect("job returned no result")
            .expect("ingest failed");

            let extra = &copied.extras.copied_or_matched[&sources[1]];
            for (copies, name) in [(&copied.copies, names[0]), (&extra.copies, names[1])] {
                assert_eq!(*copies, [dest.join(name), backup.join(name)]);
                for copy in copies {
                    assert_eq!(fs::read(copy).expect("copy missing"), b"first.");
                }
            }
        }
    }

    #[test]
    fn a_copy_damaged_before_the_deletion_keeps_the_source() {
        type Damage = fn(&Path) -> io::Result<()>;
        const NAMES: [&str; 3] = ["a.CR2", "a.JPG", "a.wav"];
        let damages: [(&str, Damage); 3] = [
            ("removed", |path| fs::remove_file(path)),
            ("rewritten", |path| fs::write(path, b"second")),
            ("truncated", |path| fs::write(path, b"")),
        ];
        for (damage, apply) in damages {
            for (folder, damaged) in ["dest", "backup"]
                .into_iter()
                .flat_map(|folder| NAMES.map(|name| (folder, name)))
            {
                let dir = tempfile::tempdir().expect("failed to create temp dir");
                let sources = NAMES.map(|name| dir.path().join(name));
                for source in &sources {
                    fs::write(source, b"first.").expect("failed to write source");
                }

                let [dest, backup] = ["dest", "backup"].map(|name| dir.path().join(name));
                let success = ingest_with(&sources, &dest, &[backup], || {
                    apply(&dir.path().join(folder).join(damaged)).expect("failed to damage copy");
                })
                .expect("ingest failed");

                assert!(!success.source_deleted, "{folder}/{damaged} {damage}");
                assert!(
                    sources.iter().all(|source| source.exists()),
                    "{folder}/{damaged} {damage}"
                );
            }
        }
    }

    #[test]
    fn a_backup_must_match_the_first_read_of_the_source() {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let [source, prior, fresh] = ["a", "prior", "fresh"].map(|n| dir.path().join(n));
        for path in [&source, &prior] {
            fs::write(path, b"second").expect("failed to write file");
        }
        let first_read = Checksum::from(Sha256::digest(b"first."));

        for dest in [&prior, &fresh] {
            let (failures, matched) = complete_backups(&source, slice::from_ref(dest), &first_read);
            assert!(matched.is_empty());
            let [(path, error)] = failures.as_slice() else {
                panic!("one failure expected, got {failures:?}");
            };
            assert_eq!(path, dest);
            assert!(
                if dest == &fresh {
                    matches!(error, copy::Error::SourceChanged { src } if *src == source)
                } else {
                    matches!(error, copy::Error::DestinationExists { path: existing } if existing == dest)
                },
                "{error}"
            );
        }
        assert!(prior.exists(), "an existing file is not ours to remove");
        assert!(!fresh.exists(), "a copy of other contents was left behind");

        let failure = copy::Error::DestinationExists {
            path: prior.clone(),
        };
        let (real, matched) = split_matched_backups(&first_read, vec![(prior, failure)]);
        assert_eq!((real.len(), matched.len()), (1, 0));
    }
}
