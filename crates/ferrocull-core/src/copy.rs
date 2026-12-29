use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

use sha2::{Digest, Sha256};

/// Chunk size for copy and hash passes. Sized to keep syscall count low on
/// USB card readers, where small reads dominate the per-chunk cost.
const BUFFER_SIZE: usize = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not read {}: {source}", src.display())]
    Read { src: PathBuf, source: io::Error },
    /// Creating, writing or reading back a destination failed.
    #[error("I/O error copying {} to {}: {source}", src.display(), dest.display())]
    Io {
        src: PathBuf,
        dest: PathBuf,
        source: io::Error,
    },
    #[error("destination already exists: {}", path.display())]
    DestinationExists { path: PathBuf },
    #[error("source changed while it was being copied: {}", src.display())]
    SourceChanged { src: PathBuf },
    #[error("destination changed during the ingest: {}", path.display())]
    DestinationChanged { path: PathBuf },
}

/// SHA-256 of a file's contents.
pub(crate) type Checksum = [u8; 32];

/// How much of a file's start a [`Version`] covers: enough for the metadata at
/// the head of a photo, and one small read to compare.
const HEAD_SIZE: u64 = 64 * 1024;

/// What tells the file that was read from any other file found at its path
/// later, and from a later version of itself.
///
/// Inode numbers are left out: Linux vfat and exfat change them while a file
/// stays the same, and two volumes can share them. The start of the file tells
/// apart two photos of the same name, size and time. What is missed is a file
/// that differs only further in.
#[derive(Debug)]
pub(crate) struct Version {
    bytes_read: u64,
    /// The size the filesystem gave, which some mounts report too small.
    reported_size: u64,
    modified: SystemTime,
    head: Checksum,
}

impl Version {
    /// Whether as much was read as the filesystem said there is. If not,
    /// nothing tells whether all of the file was there to read.
    pub(crate) const fn has_reported_size(&self) -> bool {
        self.bytes_read == self.reported_size
    }
}

/// Why a file is not known to be the one that was read.
#[derive(Debug, thiserror::Error)]
pub(crate) enum VersionError {
    #[error("the file changed while it was read")]
    ChangedWhileRead,
    #[error("the file differs from the one that was read")]
    Differs,
    #[error(transparent)]
    Io(#[from] io::Error),
}

impl VersionError {
    /// The error of a copy or comparison that found this of its source.
    pub(crate) fn of_source(self, src: &Path) -> Error {
        let src = src.to_path_buf();
        match self {
            Self::ChangedWhileRead | Self::Differs => Error::SourceChanged { src },
            Self::Io(source) => Error::Read { src, source },
        }
    }

    /// The error of a comparison that found this of its destination.
    pub(crate) fn of_destination(self, src: &Path, dest: &Path) -> Error {
        let dest = dest.to_path_buf();
        match self {
            Self::ChangedWhileRead | Self::Differs => Error::DestinationChanged { path: dest },
            Self::Io(source) => Error::Io {
                src: src.to_path_buf(),
                dest,
                source,
            },
        }
    }
}

/// Check that `path` still leads to the version that was `read`.
pub(crate) fn check_unchanged(path: &Path, read: &Version) -> Result<(), VersionError> {
    let now = VersionReader::open(path)?;
    if (now.size, now.modified) != (read.reported_size, read.modified) {
        return Err(VersionError::Differs);
    }
    now.check_head(read)
}

/// Check that `path` still holds a copy of the version that was `read`. A copy
/// has a modification time of its own, so its time says nothing.
pub(crate) fn check_copy(path: &Path, read: &Version) -> Result<(), VersionError> {
    let now = VersionReader::open(path)?;
    if now.size != read.bytes_read {
        return Err(VersionError::Differs);
    }
    now.check_head(read)
}

/// Reads a file from start to end, taking its [`Version`] from the same handle.
struct VersionReader {
    file: File,
    size: u64,
    modified: SystemTime,
    head: Sha256,
    bytes_read: u64,
}

impl VersionReader {
    fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let metadata = file.metadata()?;
        Ok(Self {
            file,
            size: metadata.len(),
            modified: metadata.modified()?,
            head: Sha256::new(),
            bytes_read: 0,
        })
    }

    /// Check that an unread file has the start of `other`.
    fn check_head(mut self, other: &Version) -> Result<(), VersionError> {
        io::copy(&mut (&mut self).take(HEAD_SIZE), &mut io::sink())?;
        if Checksum::from(self.head.finalize()) != other.head {
            return Err(VersionError::Differs);
        }
        Ok(())
    }

    /// The version that was read, once the end of the file is reached. An
    /// error if the file changed on the way, or gave less than its size.
    ///
    /// More than its size is no change: some mounts report a size of zero or
    /// one that is too small, and every file there would fail.
    fn finish(self) -> Result<Version, VersionError> {
        let metadata = self.file.metadata()?;
        if self.bytes_read < self.size
            || (metadata.len(), metadata.modified()?) != (self.size, self.modified)
        {
            return Err(VersionError::ChangedWhileRead);
        }
        Ok(Version {
            bytes_read: self.bytes_read,
            reported_size: self.size,
            modified: self.modified,
            head: self.head.finalize().into(),
        })
    }
}

impl Read for VersionReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.file.read(buffer)?;
        let head_left = HEAD_SIZE.saturating_sub(self.bytes_read);
        let head_len = usize::try_from(head_left).map_or(count, |left| left.min(count));
        self.head.update(&buffer[..head_len]);
        self.bytes_read += count as u64;
        Ok(count)
    }
}

/// Outcome of a successful tee copy: the primary destination is written and
/// synced; individual backup destinations may still have failed.
#[derive(Debug)]
pub(crate) struct Tee {
    /// SHA-256 of the source stream, shared by every copy.
    pub checksum: Checksum,
    pub source_version: Version,
    pub backup_failures: Vec<(PathBuf, Error)>,
}

/// A backup destination writer that is still alive, or the error that killed it.
type BackupSlot = Result<(PathBuf, File), (PathBuf, Error)>;

fn open_writer(src: &Path, dest: &Path) -> Result<File, Error> {
    let map_io = |source: io::Error| Error::Io {
        src: src.to_path_buf(),
        dest: dest.to_path_buf(),
        source,
    };

    let parent = dest.parent().expect("dest has a parent directory");
    fs::create_dir_all(parent).map_err(map_io)?;

    File::create_new(dest).map_err(|e| {
        if e.kind() == io::ErrorKind::AlreadyExists {
            Error::DestinationExists {
                path: dest.to_path_buf(),
            }
        } else {
            map_io(e)
        }
    })
}

/// Remove a partially or wrongly written destination file, logging a failure
/// to do so: a stray file blocks a later retry with `DestinationExists`.
pub(crate) fn remove_partial(path: &Path) {
    if let Err(e) = fs::remove_file(path) {
        tracing::warn!(
            path = %path.display(),
            error = %e,
            "failed to remove partial destination file"
        );
    }
}

/// Copies a file from `src` to `dest` while computing SHA-256 in a single
/// pass, teeing the stream to every backup destination along the way.
///
/// The primary copy is all-or-nothing: any error on the source or `dest`, or a
/// source that changes while it is read, removes every file this call created
/// and fails the call. A backup destination that fails (open, write, or sync)
/// has its partial file removed and is reported in [`Tee::backup_failures`]
/// without affecting the other copies.
///
/// No copy is read back to verify it, and backups are not made afterwards
/// from the primary copy. Either doubles the I/O and serializes the wall
/// time, and a read-back right after the write is served from the page cache,
/// so it checks memory rather than the media; a real check would need
/// `O_DIRECT`, which mainstream ingest tools do not use either.
///
/// `progress_fn` receives the byte count of each chunk as it is copied.
///
/// # Errors
///
/// Returns `Error::DestinationExists` if `dest` already exists.
/// Returns `Error::SourceChanged` if `src` changed while it was read.
/// Returns `Error::Read` if `src` cannot be read, and `Error::Io` on
/// primary-destination I/O failures.
pub(crate) fn copy_with_checksum(
    src: &Path,
    dest: &Path,
    backups: &[PathBuf],
    mut progress_fn: impl FnMut(u64),
) -> Result<Tee, Error> {
    let map_io = |source: io::Error| Error::Io {
        src: src.to_path_buf(),
        dest: dest.to_path_buf(),
        source,
    };

    let unreadable = |source: io::Error| Error::Read {
        src: src.to_path_buf(),
        source,
    };

    let mut src_file = VersionReader::open(src).map_err(unreadable)?;

    let mut primary = open_writer(src, dest)?;
    let mut backup_slots: Vec<BackupSlot> = backups
        .iter()
        .map(|path| match open_writer(src, path) {
            Ok(writer) => Ok((path.clone(), writer)),
            Err(e) => Err((path.clone(), e)),
        })
        .collect();

    let result = (|| {
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; BUFFER_SIZE].into_boxed_slice();

        loop {
            let bytes_read = src_file.read(&mut buffer).map_err(unreadable)?;
            if bytes_read == 0 {
                break;
            }

            let chunk = &buffer[..bytes_read];
            hasher.update(chunk);
            primary.write_all(chunk).map_err(map_io)?;
            write_to_backups(&mut backup_slots, src, chunk);

            progress_fn(bytes_read as u64);
        }

        primary.sync_all().map_err(map_io)?;
        let source_version = src_file.finish().map_err(|e| e.of_source(src))?;
        Ok((Checksum::from(hasher.finalize()), source_version))
    })();

    match result {
        Ok((checksum, source_version)) => Ok(Tee {
            checksum,
            source_version,
            backup_failures: finish_backups(backup_slots, src),
        }),
        Err(e) => {
            remove_partial(dest);
            for (path, writer) in backup_slots.into_iter().flatten() {
                drop(writer);
                remove_partial(&path);
            }
            Err(e)
        }
    }
}

/// Write a chunk to every live backup writer. A writer that fails is killed:
/// its partial file is removed and the slot holds the error from then on.
fn write_to_backups(slots: &mut [BackupSlot], src: &Path, chunk: &[u8]) {
    for slot in slots {
        let Ok((path, writer)) = slot else { continue };
        let Err(e) = writer.write_all(chunk) else {
            continue;
        };
        let path = path.clone();
        let error = Error::Io {
            src: src.to_path_buf(),
            dest: path.clone(),
            source: e,
        };
        // Assigning drops the dead writer, releasing the file before removal.
        *slot = Err((path.clone(), error));
        remove_partial(&path);
    }
}

/// Fsync every surviving backup writer, converting late failures into
/// removed partial files. Returns the accumulated failures.
fn finish_backups(slots: Vec<BackupSlot>, src: &Path) -> Vec<(PathBuf, Error)> {
    slots
        .into_iter()
        .filter_map(|slot| match slot {
            Ok((path, writer)) => match writer.sync_all() {
                Ok(()) => None,
                Err(e) => {
                    remove_partial(&path);
                    let error = Error::Io {
                        src: src.to_path_buf(),
                        dest: path.clone(),
                        source: e,
                    };
                    Some((path, error))
                }
            },
            Err(failure) => Some(failure),
        })
        .collect()
}

/// Hashes a file with SHA256 in a single buffered pass, along with the version
/// that was hashed, or why it cannot be told.
pub(crate) fn hash_file(path: &Path) -> io::Result<(Checksum, Result<Version, VersionError>)> {
    let mut file = VersionReader::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; BUFFER_SIZE].into_boxed_slice();

    loop {
        let bytes_read = file.read(&mut buffer)?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buffer[..bytes_read]);
    }

    Ok((hasher.finalize().into(), file.finish()))
}

#[cfg(test)]
mod tests {
    use std::{io::Seek, mem, slice, time::Duration};

    use super::*;

    #[test]
    fn a_file_has_a_version_only_when_read_whole_and_unchanged() {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let path = dir.path().join("a.CR2");
        for (read, changed, known) in [(8, false, true), (8, true, false), (7, false, false)] {
            fs::write(&path, b"contents").expect("failed to write file");
            let mut reader = VersionReader::open(&path).expect("failed to open");
            io::copy(&mut (&mut reader).take(read), &mut io::sink()).expect("failed to read");
            if changed {
                fs::write(&path, b"contents and more").expect("failed to write file");
            }
            let version = reader.finish();
            let context = format!("read {read}, changed {changed}");
            assert_eq!(version.is_ok(), known, "{context}");
        }
    }

    #[test]
    fn a_source_that_changes_while_it_is_copied_leaves_no_copy() {
        type Change = fn(&File) -> io::Result<()>;
        let changes: [(&str, Change); 3] = [
            ("truncated", |file| file.set_len(1)),
            ("extended", |mut file| {
                file.seek(io::SeekFrom::End(0))?;
                file.write_all(b"more")
            }),
            ("rewritten", |mut file| file.write_all(b"other")),
        ];
        for (kind, change) in changes {
            let dir = tempfile::tempdir().expect("failed to create temp dir");
            let [src, dest, fresh, prior] =
                ["src", "dest", "fresh", "prior"].map(|name| dir.path().join(name));
            fs::write(&src, vec![0; 2 * BUFFER_SIZE]).expect("failed to write source");
            fs::write(&prior, b"earlier copy").expect("failed to write backup");
            let start = SystemTime::now() - Duration::from_secs(60);
            // Opened again for each step: Windows leaves the time alone in writes
            // through a handle that set it, and may update it only once the
            // writer is closed.
            let open = || File::options().write(true).open(&src);
            open()
                .and_then(|file| file.set_modified(start))
                .expect("failed to set time");

            let mut done = false;
            let backups = [fresh.clone(), prior.clone()];
            let error = copy_with_checksum(&src, &dest, &backups, |_| {
                if !mem::replace(&mut done, true) {
                    open()
                        .and_then(|file| change(&file))
                        .expect("failed to change source");
                }
            })
            .expect_err("a torn copy was accepted");

            assert!(
                matches!(&error, Error::SourceChanged { src: path } if *path == src),
                "{kind}: {error}"
            );
            assert!(!dest.exists() && !fresh.exists(), "{kind}: torn copy left");
            assert_eq!(fs::read(&prior).expect("backup removed"), b"earlier copy");
        }
    }

    #[test]
    fn a_source_that_cannot_be_opened_leaves_no_file() {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let [src, dest, backup] = ["src", "dest", "backup"].map(|name| dir.path().join(name));

        let error = copy_with_checksum(&src, &dest, slice::from_ref(&backup), |_| {})
            .expect_err("a missing source was copied");

        assert!(
            matches!(&error, Error::Read { src: path, .. } if *path == src),
            "{error}"
        );
        assert!(!dest.exists() && !backup.exists(), "empty copy left");
    }

    /// Linux opens a directory and refuses to read it, as a failing card does
    /// with a file.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_source_that_fails_while_read_is_not_blamed_on_the_destination() {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let [src, dest] = ["src", "dest"].map(|name| dir.path().join(name));
        fs::create_dir(&src).expect("failed to create source");

        let error = copy_with_checksum(&src, &dest, &[], |_| {})
            .expect_err("an unreadable source was copied");

        assert!(
            matches!(&error, Error::Read { src: path, .. } if *path == src),
            "{error}"
        );
        assert!(!dest.exists(), "empty copy left");
    }

    #[test]
    fn a_backup_that_cannot_be_written_does_not_stop_the_others() {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let [src, taken, full, good] =
            ["src", "taken", "full", "good"].map(|name| dir.path().join(name));
        fs::write(&full, b"part of a photo").expect("failed to write partial copy");
        // A handle opened for reading refuses every write, as a full disk does.
        let refusing = File::open(&full).expect("failed to open");
        let writer = open_writer(&src, &good).expect("failed to open backup");
        let exists = Error::DestinationExists {
            path: taken.clone(),
        };
        let mut slots = [
            Err((taken.clone(), exists)),
            Ok((full.clone(), refusing)),
            Ok((good.clone(), writer)),
        ];

        for chunk in [b"first ", b"second"] {
            write_to_backups(&mut slots, &src, chunk);
        }
        let failures = finish_backups(slots.into(), &src);

        assert!(
            matches!(
                failures.as_slice(),
                [(first, Error::DestinationExists { .. }), (second, Error::Io { .. })]
                    if *first == taken && *second == full
            ),
            "{failures:?}"
        );
        assert!(!full.exists(), "partial backup left");
        assert_eq!(fs::read(&good).expect("backup missing"), b"first second");
    }

    /// The kernel refuses to sync its own files, as a failing disk does.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_backup_that_cannot_be_synced_is_removed_and_reported() {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let [src, backup] = ["src", "backup"].map(|name| dir.path().join(name));
        fs::write(&backup, b"photo").expect("failed to write backup");
        let refusing = File::open("/proc/version").expect("failed to open kernel file");

        let failures = finish_backups(vec![Ok((backup.clone(), refusing))], &src);

        assert!(
            matches!(failures.as_slice(), [(path, Error::Io { .. })] if *path == backup),
            "{failures:?}"
        );
        assert!(!backup.exists(), "unsynced backup left");
    }

    #[test]
    fn a_file_with_a_wrong_reported_size_is_unchanged_but_no_copy() {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let path = dir.path().join("a.CR2");
        fs::write(&path, b"contents").expect("failed to write file");
        let (_, version) = hash_file(&path).expect("failed to hash");
        let version = version.expect("file changed while it was hashed");
        let longer = Version {
            bytes_read: 9,
            ..version
        };

        check_unchanged(&path, &longer).expect("same file taken for another");
        check_copy(&path, &longer).expect_err("a shorter file taken for a copy");
    }

    #[test]
    fn a_version_covers_the_start_and_size_of_a_long_file() {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let path = dir.path().join("a.CR2");
        let contents: Vec<u8> = (0..=u8::MAX).cycle().take(2 * BUFFER_SIZE + 1).collect();
        fs::write(&path, &contents).expect("failed to write file");

        let (_, version) = hash_file(&path).expect("failed to hash");
        let version = version.expect("file changed while it was hashed");
        check_unchanged(&path, &version).expect("same file taken for another");

        let modified = version.modified;
        let mut file = File::options()
            .append(true)
            .open(&path)
            .expect("failed to open");
        file.write_all(b"more").expect("failed to append");
        file.set_modified(modified).expect("failed to set time");
        check_unchanged(&path, &version).expect_err("longer file taken for the same");
    }
}
