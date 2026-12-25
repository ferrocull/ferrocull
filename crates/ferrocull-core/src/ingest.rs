use std::{
    collections::HashSet,
    fs, io,
    path::{Component, Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
};

use crate::{
    FileCategory, MediaFile, READ_CONCURRENCY,
    copy::{self, copy_with_checksum, hash_file},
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
    /// Backup destinations (including their extras and XMP) that failed. The
    /// primary copy is intact; the source was kept if deletion was requested.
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

/// Identities of every source file of a job, taken before anything is copied.
///
/// A destination that already existed may be one of the job's own sources:
/// the file itself, or another one with the same contents. It is then no copy
/// at all, and deleting the source could delete the last one.
struct Sources(HashSet<FileId>);

impl Sources {
    fn new(files: &[MediaFile]) -> io::Result<Self> {
        let mut ids = HashSet::new();
        for file in files {
            let extras = file.paired_files.iter().chain(&file.sidecars);
            for source in std::iter::once(&file.path).chain(extras) {
                match file_id(source) {
                    Ok(id) => {
                        ids.insert(id);
                    }
                    // Already gone, so no destination can be this file.
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(Self(ids))
    }

    /// Whether every one of the pre-existing `matched` destinations is a file
    /// of its own. One that cannot be checked counts as a source.
    fn are_separate_from<'p>(&self, matched: impl IntoIterator<Item = &'p PathBuf>) -> bool {
        matched.into_iter().all(|dest| match file_id(dest) {
            Ok(id) => !self.0.contains(&id),
            Err(e) => {
                tracing::warn!(
                    dest = %dest.display(),
                    error = %e,
                    "failed to tell a destination from the source files"
                );
                false
            }
        })
    }
}

/// Whether every condition for deleting `source` holds, logging the reason for
/// each one that does not.
fn may_delete_source(source: &Path, conditions: &[(bool, &str)]) -> bool {
    for (_, reason) in conditions.iter().filter(|(met, _)| !met) {
        tracing::warn!(path = %source.display(), reason, "keeping source files");
    }
    conditions.iter().all(|(met, _)| *met)
}

/// Delete the source file and its paired/sidecar files.
/// Returns true if the primary source file was deleted.
fn delete_source_files(
    media_file: &MediaFile,
    primary_sources: &HashSet<PathBuf>,
    copied_extras: &HashSet<PathBuf>,
) -> bool {
    if let Err(e) = fs::remove_file(&media_file.path) {
        tracing::warn!(
            path = %media_file.path.display(),
            error = %e,
            "failed to delete source after ingest"
        );
        return false;
    }

    for extra in media_file.paired_files.iter().chain(&media_file.sidecars) {
        if primary_sources.contains(extra) {
            continue;
        }
        if !copied_extras.contains(extra) {
            tracing::warn!(
                path = %extra.display(),
                "skipping extra source delete because destination copy was not verified"
            );
            continue;
        }
        if let Err(e) = fs::remove_file(extra) {
            tracing::warn!(
                path = %extra.display(),
                error = %e,
                "failed to delete paired/sidecar source file"
            );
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

fn same_contents(left: &Path, right: &Path) -> Result<bool, io::Error> {
    Ok(hash_file(left)? == hash_file(right)?)
}

/// Split backup failures into real failures and destinations that already
/// hold the source's contents: an existing, matching backup is a completed
/// copy from an earlier run, not a failure. A compare error keeps the
/// original failure.
fn split_matched_backups(
    src: &Path,
    failures: Vec<(PathBuf, copy::Error)>,
) -> (Vec<(PathBuf, copy::Error)>, Vec<PathBuf>) {
    let mut real = Vec::new();
    let mut matched = Vec::new();
    for (path, error) in failures {
        if matches!(error, copy::Error::DestinationExists { .. })
            && same_contents(src, &path).is_ok_and(|same| same)
        {
            matched.push(path);
        } else {
            real.push((path, error));
        }
    }
    (real, matched)
}

/// Accept an existing destination as the primary copy when its contents
/// match the source, returning the shared checksum. This lets a re-run
/// repair a partially failed ingest; a mismatch is a genuine collision.
fn match_existing_primary(src: &Path, dest: &Path) -> Result<String, copy::Error> {
    let map_io = |source: io::Error| copy::Error::Io {
        src: src.to_path_buf(),
        dest: dest.to_path_buf(),
        source,
    };
    let source_hash = hash_file(src).map_err(map_io)?;
    if source_hash == hash_file(dest).map_err(map_io)? {
        Ok(hex::encode(source_hash))
    } else {
        Err(copy::Error::DestinationExists {
            path: dest.to_path_buf(),
        })
    }
}

/// How [`copy_or_match`] satisfied the destination.
enum CopyOutcome {
    Copied,
    /// The destination already existed with contents matching the source.
    Matched,
}

/// Copy `src` to `dest`, accepting an existing destination whose contents
/// already match the source.
fn copy_or_match(src: &Path, dest: &Path) -> Result<CopyOutcome, copy::Error> {
    match copy_with_checksum(src, dest, &[], |_| {}) {
        Ok(_) => Ok(CopyOutcome::Copied),
        Err(copy::Error::DestinationExists { path }) => match same_contents(src, dest) {
            Ok(true) => Ok(CopyOutcome::Matched),
            Ok(false) => Err(copy::Error::DestinationExists { path }),
            Err(e) => Err(copy::Error::Io {
                src: src.to_path_buf(),
                dest: dest.to_path_buf(),
                source: e,
            }),
        },
        Err(e) => Err(e),
    }
}

/// Outcome of copying a file's paired and sidecar extras.
struct Extras {
    /// Source paths safe to delete: copied successfully, or existed at the
    /// primary destination with identical contents.
    copied_or_matched: HashSet<PathBuf>,
    /// Every extra reached the primary destination (copied or verified).
    all_verified: bool,
    /// Destinations that already held an extra's contents.
    matched: Vec<PathBuf>,
    backup_failures: Vec<(PathBuf, Error)>,
}

/// Copy paired and sidecar files alongside the primary destination, teeing
/// each to the backup destinations.
fn copy_extras(
    media_file: &MediaFile,
    relative: &Path,
    extras_dir: &Path,
    backups: &[PathBuf],
    primary_sources: &HashSet<PathBuf>,
) -> Extras {
    let mut extras = Extras {
        copied_or_matched: HashSet::new(),
        all_verified: true,
        matched: Vec::new(),
        backup_failures: Vec::new(),
    };

    for extra in media_file.paired_files.iter().chain(&media_file.sidecars) {
        if primary_sources.contains(extra) {
            continue;
        }

        let name = extra.file_name().expect("path has no filename");
        let extra_dest = extras_dir.join(name);
        let backup_dests: Vec<PathBuf> = backups
            .iter()
            .map(|backup| backup.join(relative.with_file_name(name)))
            .collect();

        match copy_with_checksum(extra, &extra_dest, &backup_dests, |_| {}) {
            Ok(tee) => {
                extras.copied_or_matched.insert(extra.clone());
                let (failures, matched) = split_matched_backups(extra, tee.backup_failures);
                extras.matched.extend(matched);
                extras
                    .backup_failures
                    .extend(failures.into_iter().map(|(p, e)| (p, e.into())));
                continue;
            }
            Err(copy::Error::DestinationExists { .. }) => match same_contents(extra, &extra_dest) {
                Ok(true) => {
                    extras.copied_or_matched.insert(extra.clone());
                    extras.matched.push(extra_dest);
                }
                Ok(false) => {
                    extras.all_verified = false;
                    tracing::warn!(
                        src = %extra.display(),
                        dest = %extra_dest.display(),
                        "destination paired/sidecar exists with different contents"
                    );
                }
                Err(e) => {
                    extras.all_verified = false;
                    tracing::warn!(
                        src = %extra.display(),
                        dest = %extra_dest.display(),
                        error = %e,
                        "failed to compare paired/sidecar file with existing destination"
                    );
                }
            },
            Err(e) => {
                extras.all_verified = false;
                tracing::warn!(
                    src = %extra.display(),
                    dest = %extra_dest.display(),
                    error = %e,
                    "failed to copy paired/sidecar file"
                );
            }
        }

        // The tee wrote no backups, so bring each destination up to date on
        // its own: a backup the extra never reached must be recorded as a
        // failure, not silently skipped.
        for backup_dest in backup_dests {
            match copy_or_match(extra, &backup_dest) {
                Ok(CopyOutcome::Copied) => {}
                Ok(CopyOutcome::Matched) => extras.matched.push(backup_dest),
                Err(e) => extras.backup_failures.push((backup_dest, e.into())),
            }
        }
    }

    extras
}

/// Resolve the destination path relative to the base directory: the rendered
/// pattern when present (rejecting absolute or parent-escaping components),
/// otherwise the source filename.
fn resolve_relative_path(rendered: Option<&str>, source: &Path) -> Result<PathBuf, Error> {
    let filename = source.file_name().expect("path has no filename");
    let Some(rendered) = rendered else {
        return Ok(PathBuf::from(filename));
    };

    let mut relative = PathBuf::new();
    for component in Path::new(rendered).components() {
        match component {
            Component::Normal(part) => relative.push(part),
            Component::CurDir => {}
            Component::Prefix(_) | Component::RootDir | Component::ParentDir => {
                return Err(Error::InvalidDestinationPath {
                    path: source.to_path_buf(),
                    rendered: rendered.to_owned(),
                });
            }
        }
    }

    if relative.as_os_str().is_empty() {
        return Err(Error::InvalidDestinationPath {
            path: source.to_path_buf(),
            rendered: rendered.to_owned(),
        });
    }

    Ok(relative)
}

/// One file whose copies are made and whose source is still in place.
struct Copied<'a> {
    media_file: &'a MediaFile,
    success: Success,
    /// Destinations that already held the source's contents.
    matched: HashSet<PathBuf>,
    extras: Extras,
    /// Every copy carries the rating and color label there was to write.
    xmp_complete: bool,
}

impl Copied<'_> {
    /// Settle the file once every worker is done, and delete its source when
    /// `delete_from` holds the job's sources and every copy is verified. A
    /// destination that is itself a source file, or that kept another tool's
    /// XMP sidecar, keeps the source.
    ///
    /// Waiting matters for a matched destination: another worker may have
    /// created it during this run, and removes it again if its own file fails.
    fn finish(
        self,
        primary_sources: &HashSet<PathBuf>,
        delete_from: Option<&Sources>,
    ) -> FileResult {
        let Self {
            media_file,
            mut success,
            matched,
            extras,
            xmp_complete,
        } = self;

        for path in &matched {
            let Err(source) = fs::metadata(path) else {
                continue;
            };
            let error = Error::from(copy::Error::Io {
                src: success.source.clone(),
                dest: path.clone(),
                source,
            });
            if *path == success.destination {
                return Err(Failure {
                    source: success.source,
                    destination: success.destination,
                    error: Box::new(error),
                });
            }
            success.backup_failures.push((path.clone(), error));
        }

        if let Some(sources) = delete_from {
            success.source_deleted =
                may_delete_source(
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
                            // Only a destination that existed before its copy was
                            // attempted can be a source file.
                            sources.are_separate_from(matched.iter().chain(&extras.matched)),
                            "a destination is itself a source file",
                        ),
                    ],
                ) && delete_source_files(media_file, primary_sources, &extras.copied_or_matched);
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
    tracker: &Tracker,
) -> Result<Copied<'a>, Failure> {
    let source = media_file.path.clone();

    let base = if media_file.media_type == FileCategory::Video {
        &job.videos_dest
    } else {
        &job.dest_base
    };
    let relative = match resolve_relative_path(media_file.rendered_dest.as_deref(), &source) {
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

    // Destinations that already held the source's contents before this run.
    // A rollback must leave them in place: they are verified copies from an
    // earlier run, not work to undo.
    let mut matched: HashSet<PathBuf> = HashSet::new();
    let (checksum, tee_failures) =
        match copy_with_checksum(&media_file.path, &dest, &backup_dests, |bytes| {
            tracker.bytes_copied.fetch_add(bytes, Ordering::Relaxed);
        }) {
            Ok(tee) => {
                let (failures, matched_backups) =
                    split_matched_backups(&media_file.path, tee.backup_failures);
                matched.extend(matched_backups);
                (tee.checksum, failures)
            }
            // A matching primary is a completed copy from an earlier, partially
            // failed run; each backup is then brought up to date on its own.
            Err(copy::Error::DestinationExists { .. }) => {
                match match_existing_primary(&media_file.path, &dest) {
                    Ok(checksum) => {
                        matched.insert(dest.clone());
                        let mut failures = Vec::new();
                        for backup_dest in &backup_dests {
                            match copy_or_match(&media_file.path, backup_dest) {
                                Ok(CopyOutcome::Copied) => {}
                                Ok(CopyOutcome::Matched) => {
                                    matched.insert(backup_dest.clone());
                                }
                                Err(e) => failures.push((backup_dest.clone(), e)),
                            }
                        }
                        (checksum, failures)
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
            if !matched.contains(&dest) {
                copy::remove_partial(&dest);
            }
            for backup_dest in &backup_dests {
                if !matched.contains(backup_dest)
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
        success: Success {
            source,
            destination: dest,
            rendered_dest: media_file.rendered_dest.clone(),
            checksum,
            source_deleted: false,
            backup_failures,
        },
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
/// sidecar another tool wrote is neither overwritten nor deleted. Deletion
/// failures are logged but do not affect the overall success status.
///
/// Returns a result for each file, in job order.
pub fn execute_ingest(job: &Job, tracker: &Tracker) -> Vec<FileResult> {
    let primary_sources: HashSet<PathBuf> = job.files.iter().map(|f| f.path.clone()).collect();
    let sources = if job.delete_after_ingest {
        Sources::new(&job.files)
            .inspect_err(|e| {
                tracing::warn!(error = %e, "keeping every source file: failed to identify them");
            })
            .ok()
    } else {
        None
    };
    let queue = Mutex::new(job.files.iter().enumerate());
    let (tx, rx) = mpsc::channel::<(usize, Result<Copied, Failure>)>();

    std::thread::scope(|scope| {
        for _ in 0..READ_CONCURRENCY.min(job.files.len()) {
            let tx = tx.clone();
            let queue = &queue;
            let primary_sources = &primary_sources;
            scope.spawn(move || {
                // Keep the lock inside the closure: a `queue.lock()...next()`
                // scrutinee holds the guard across the whole loop body, which
                // serializes the workers.
                let next_file = || queue.lock().expect("ingest queue lock poisoned").next();
                while let Some((index, media_file)) = next_file() {
                    let result = ingest_file(media_file, job, primary_sources, tracker);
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
        .map(|slot| {
            slot.expect("worker sent no result for file index")?
                .finish(&primary_sources, sources.as_ref())
        })
        .collect()
}
