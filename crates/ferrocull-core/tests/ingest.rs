//! Filesystem-level tests of the ingest contract: sources are only deleted
//! after every copy verifies, backup failures are reported rather than
//! swallowed, and a re-run repairs a partially failed ingest in place
//! instead of duplicating or destroying verified copies.

use std::{
    fs,
    path::{Path, PathBuf},
};

use ferrocull_core::{
    CopyError, FileCategory, MediaFile,
    ingest::{self, Job, Tracker, execute_ingest},
};
use jiff::Timestamp;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

const CONTENT: &[u8] = b"raw sensor payload";
const RENDERED: &str = "2024/IMG_0001.CR2";

struct Fixture {
    _root: TempDir,
    card: PathBuf,
    dest: PathBuf,
    backup: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = TempDir::new().expect("failed to create temp dir");
        let card = root.path().join("card");
        let dest = root.path().join("dest");
        let backup = root.path().join("backup");
        for dir in [&card, &dest, &backup] {
            fs::create_dir(dir).expect("failed to create fixture dir");
        }
        fs::write(card.join("IMG_0001.CR2"), CONTENT).expect("failed to write source");
        Self {
            _root: root,
            card,
            dest,
            backup,
        }
    }

    fn source(&self) -> PathBuf {
        self.card.join("IMG_0001.CR2")
    }

    fn primary(&self) -> PathBuf {
        self.dest.join(RENDERED)
    }

    fn backup_copy(&self) -> PathBuf {
        self.backup.join(RENDERED)
    }

    fn media_file(&self) -> MediaFile {
        MediaFile {
            path: self.source(),
            datetime: "2024-05-01T10:14:22Z"
                .parse::<Timestamp>()
                .expect("valid test timestamp"),
            media_type: FileCategory::Raw,
            paired_files: Vec::new(),
            sidecars: Vec::new(),
            xmp_sidecar: None,
            rating: 0,
            color_label: None,
            rendered_dest: Some(RENDERED.to_owned()),
        }
    }

    fn job(&self, delete_after_ingest: bool) -> Job {
        Job {
            files: vec![self.media_file()],
            dest_base: self.dest.clone(),
            videos_dest: self.dest.clone(),
            backup_destinations: vec![self.backup.clone()],
            delete_after_ingest,
        }
    }
}

fn run(job: &Job) -> Vec<ingest::FileResult> {
    execute_ingest(job, &Tracker::default())
}

fn single_success(mut results: Vec<ingest::FileResult>) -> ingest::Success {
    assert_eq!(results.len(), 1, "one file in, one result out");
    results
        .pop()
        .expect("results is empty")
        .expect("expected the file to ingest successfully")
}

fn file_count(dir: &Path) -> usize {
    fs::read_dir(dir)
        .expect("failed to read dir")
        .map(|entry| entry.expect("failed to read dir entry"))
        .map(|entry| {
            if entry.file_type().expect("failed to stat entry").is_dir() {
                file_count(&entry.path())
            } else {
                1
            }
        })
        .sum()
}

#[test]
fn clean_run_copies_everywhere_and_deletes_the_source() {
    let fx = Fixture::new();

    let success = single_success(run(&fx.job(true)));

    assert!(success.backup_failures.is_empty());
    assert!(success.source_deleted);
    assert!(!fx.source().exists(), "source stays on the card");
    assert_eq!(fs::read(fx.primary()).expect("primary missing"), CONTENT);
    assert_eq!(fs::read(fx.backup_copy()).expect("backup missing"), CONTENT);
}

#[test]
fn backup_failure_is_reported_and_keeps_the_source() {
    let fx = Fixture::new();
    // A file where the backup needs a directory makes every copy into that
    // backup fail while leaving the primary untouched.
    fs::write(fx.backup.join("2024"), b"not a directory").expect("failed to write blocker");

    let success = single_success(run(&fx.job(true)));

    assert_eq!(success.backup_failures.len(), 1);
    assert!(!success.source_deleted);
    assert!(fx.source().exists(), "source must survive a backup failure");
    assert_eq!(fs::read(fx.primary()).expect("primary missing"), CONTENT);
}

#[test]
fn rerun_after_backup_failure_repairs_in_place() {
    let fx = Fixture::new();
    fs::write(fx.backup.join("2024"), b"not a directory").expect("failed to write blocker");
    let job = fx.job(true);
    let first = single_success(run(&job));
    assert_eq!(first.backup_failures.len(), 1);

    fs::remove_file(fx.backup.join("2024")).expect("failed to remove blocker");
    let second = single_success(run(&job));

    assert!(second.backup_failures.is_empty());
    assert_eq!(second.checksum, first.checksum);
    assert!(second.source_deleted);
    assert!(!fx.source().exists());
    assert_eq!(fs::read(fx.backup_copy()).expect("backup missing"), CONTENT);
    assert_eq!(
        file_count(&fx.dest),
        1,
        "the matched primary must not be duplicated"
    );
}

#[test]
fn matching_existing_backup_is_a_completed_copy() {
    let fx = Fixture::new();
    fs::create_dir(fx.backup.join("2024")).expect("failed to create backup dir");
    fs::write(fx.backup_copy(), CONTENT).expect("failed to pre-fill backup");

    let success = single_success(run(&fx.job(true)));

    assert!(success.backup_failures.is_empty());
    assert!(success.source_deleted);
}

#[test]
fn mismatched_existing_backup_fails_and_is_not_overwritten() {
    let fx = Fixture::new();
    fs::create_dir(fx.backup.join("2024")).expect("failed to create backup dir");
    fs::write(fx.backup_copy(), b"someone else's photo").expect("failed to pre-fill backup");
    let mut job = fx.job(true);
    job.files[0].rating = 3;

    let success = single_success(run(&job));

    assert_eq!(success.backup_failures.len(), 1);
    assert!(!success.source_deleted);
    assert!(fx.source().exists());
    assert_eq!(
        fs::read(fx.backup_copy()).expect("backup missing"),
        b"someone else's photo",
        "a mismatched backup must never be overwritten"
    );
    assert!(
        !fx.backup.join("2024/IMG_0001.CR2.xmp").exists(),
        "another photo must not get this one's rating"
    );
}

#[test]
fn mismatched_existing_primary_is_a_collision() {
    let fx = Fixture::new();
    fs::create_dir(fx.dest.join("2024")).expect("failed to create dest dir");
    fs::write(fx.primary(), b"someone else's photo").expect("failed to pre-fill primary");

    let mut results = run(&fx.job(true));
    let failure = results
        .pop()
        .expect("results is empty")
        .expect_err("a mismatched primary must fail the file");

    assert!(matches!(*failure.error, ingest::Error::Copy(_)));
    assert!(fx.source().exists());
    assert_eq!(
        fs::read(fx.primary()).expect("primary missing"),
        b"someone else's photo",
        "a mismatched primary must never be overwritten"
    );
}

#[test]
fn xmp_failure_rolls_back_fresh_copies_but_spares_the_matched_primary() {
    let fx = Fixture::new();
    // The primary already matches, as after a run whose backup failed.
    fs::create_dir(fx.dest.join("2024")).expect("failed to create dest dir");
    fs::write(fx.primary(), CONTENT).expect("failed to pre-fill primary");
    // A rating forces an XMP sidecar write; a directory squatting on the
    // sidecar path makes that write fail after the copies land.
    fs::create_dir_all(fx.dest.join("2024/IMG_0001.CR2.xmp"))
        .expect("failed to create sidecar blocker");
    let mut job = fx.job(true);
    job.files[0].rating = 3;

    let mut results = run(&job);
    let failure = results
        .pop()
        .expect("results is empty")
        .expect_err("a failed XMP write must fail the file");

    assert!(matches!(*failure.error, ingest::Error::Xmp { .. }));
    assert!(fx.source().exists());
    assert_eq!(
        fs::read(fx.primary()).expect("primary missing"),
        CONTENT,
        "a rollback must spare the pre-existing matched primary"
    );
    assert!(
        !fx.backup_copy().exists(),
        "a rollback must remove the backup copied during the failed run"
    );
}

#[test]
fn xmp_failure_spares_a_backup_from_an_earlier_run() {
    let fx = Fixture::new();
    for copy in [fx.primary(), fx.backup_copy()] {
        fs::create_dir(copy.parent().expect("copy path has no parent"))
            .expect("failed to create dir");
        fs::write(copy, CONTENT).expect("failed to pre-fill copy");
    }
    fs::create_dir(fx.dest.join("2024/IMG_0001.CR2.xmp"))
        .expect("failed to create sidecar blocker");
    let mut job = fx.job(true);
    job.files[0].rating = 3;

    let failure = run(&job)
        .pop()
        .expect("results is empty")
        .expect_err("a failed XMP write must fail the file");

    assert!(matches!(*failure.error, ingest::Error::Xmp { .. }));
    assert_eq!(
        fs::read(fx.backup_copy()).expect("backup missing"),
        CONTENT,
        "a rollback must spare the pre-existing matched backup"
    );
}

#[test]
fn xmp_failure_spares_another_photo_in_the_place_of_a_backup() {
    let fx = Fixture::new();
    fs::create_dir(fx.backup.join("2024")).expect("failed to create backup dir");
    fs::write(fx.backup_copy(), b"someone else's photo").expect("failed to pre-fill backup");
    fs::create_dir_all(fx.dest.join("2024/IMG_0001.CR2.xmp"))
        .expect("failed to create sidecar blocker");
    let mut job = fx.job(true);
    job.files[0].rating = 3;

    let failure = run(&job)
        .pop()
        .expect("results is empty")
        .expect_err("a failed XMP write must fail the file");

    assert!(matches!(*failure.error, ingest::Error::Xmp { .. }));
    assert!(fx.source().exists());
    assert!(
        !fx.primary().exists(),
        "a rollback must remove the primary copied during the failed run"
    );
    assert_eq!(
        fs::read(fx.backup_copy()).expect("another photo deleted"),
        b"someone else's photo"
    );
}

#[test]
fn a_failed_xmp_at_a_backup_is_reported_and_keeps_the_source() {
    let fx = Fixture::new();
    fs::create_dir_all(fx.backup.join("2024/IMG_0001.CR2.xmp"))
        .expect("failed to create sidecar blocker");
    let mut job = fx.job(true);
    job.files[0].rating = 3;

    let success = single_success(run(&job));

    assert!(
        matches!(
            success.backup_failures.as_slice(),
            [(path, ingest::Error::Xmp { .. })] if *path == fx.backup_copy()
        ),
        "{:?}",
        success.backup_failures
    );
    assert!(!success.source_deleted);
    assert!(fx.source().exists());
}

/// A photo that is copied and compared in several chunks, no two the same.
fn long_photo() -> Vec<u8> {
    (0..251).cycle().take(5 << 19).collect()
}

#[test]
fn a_long_photo_is_copied_whole() {
    let fx = Fixture::new();
    let photo = long_photo();
    fs::write(fx.source(), &photo).expect("failed to write source");

    let success = single_success(run(&fx.job(false)));

    assert_eq!(success.checksum, hex::encode(Sha256::digest(&photo)));
    for copy in [fx.primary(), fx.backup_copy()] {
        let copied = fs::read(&copy).expect("copy missing");
        assert!(copied == photo, "{} differs", copy.display());
    }
}

#[test]
fn an_existing_file_that_differs_only_at_its_end_is_no_copy() {
    let photo = long_photo();
    let mut other = photo.clone();
    *other.last_mut().expect("photo is empty") ^= 1;
    for (at_backup, name) in [
        (false, "IMG_0001.CR2"),
        (false, "IMG_0001.JPG"),
        (true, "IMG_0001.CR2"),
        (true, "IMG_0001.JPG"),
    ] {
        let fx = Fixture::new();
        let paired = fx.card.join("IMG_0001.JPG");
        let folder = if at_backup { &fx.backup } else { &fx.dest }.join("2024");
        let existing = folder.join(name);
        fs::create_dir(&folder).expect("failed to create dir");
        for (path, contents) in [
            (&fx.source(), &photo),
            (&paired, &photo),
            (&existing, &other),
        ] {
            fs::write(path, contents).expect("failed to write file");
        }
        let mut job = fx.job(true);
        job.files[0].paired_files.push(paired.clone());

        let result = run(&job).pop().expect("results is empty");

        let context = format!("{name}, at backup: {at_backup}");
        if !at_backup && name == "IMG_0001.CR2" {
            let failure = result.expect_err("another photo was taken for a copy");
            assert_eq!(failure.destination, existing);
        } else {
            let success = result.expect("ingest failed");
            let failed: Vec<_> = success.backup_failures.iter().map(|(p, _)| p).collect();
            assert_eq!(failed, [&existing], "{context}");
            assert!(!success.source_deleted, "{context}");
        }
        assert!(fx.source().exists() && paired.exists(), "{context}");
        assert!(
            fs::read(&existing).expect("existing file deleted") == other,
            "{context}: existing file overwritten"
        );
    }
}

#[test]
fn photos_and_videos_go_to_their_own_destination() {
    let fx = Fixture::new();
    let videos = fx.dest.join("videos");
    let mut job = fx.job(true);
    job.videos_dest.clone_from(&videos);
    let mut video = fx.media_file();
    video.path = fx.card.join("MVI_0002.MP4");
    video.media_type = FileCategory::Video;
    video.rendered_dest = Some("2024/MVI_0002.MP4".to_owned());
    fs::write(&video.path, b"video").expect("failed to write video");
    job.files.push(video);

    for result in run(&job) {
        assert!(result.expect("ingest failed").source_deleted);
    }

    for (copy, contents) in [
        (fx.primary(), CONTENT),
        (fx.backup_copy(), CONTENT),
        (videos.join("2024/MVI_0002.MP4"), b"video"),
        (fx.backup.join("2024/MVI_0002.MP4"), b"video"),
    ] {
        assert_eq!(
            fs::read(&copy).unwrap_or_else(|e| panic!("{}: {e}", copy.display())),
            contents
        );
    }
}

/// A limit on the size of a file stands in for a full disk. It holds for a
/// whole process, so the test runs itself again in one of its own.
#[cfg(target_os = "linux")]
#[test]
fn a_photo_that_does_not_fit_fails_and_leaves_no_partial_file() {
    const LIMITED: &str = "FERROCULL_TEST_FILE_SIZE_LIMITED";
    let this_test = std::env::current_exe().expect("failed to find test binary");
    if std::env::var_os(LIMITED).is_none() {
        // Without the trap, going over the limit kills the process.
        let output = std::process::Command::new("sh")
            .args(["-c", "trap '' XFSZ; ulimit -f 1 && exec \"$0\" \"$@\""])
            .arg(this_test)
            .args([
                "--exact",
                "a_photo_that_does_not_fit_fails_and_leaves_no_partial_file",
            ])
            .env(LIMITED, "1")
            .output()
            .expect("failed to run sh");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    let fx = Fixture::new();
    // The binary is a file over the limit, which this process cannot write.
    link_source(&fx.source(), this_test);

    let failure = run(&fx.job(true))
        .pop()
        .expect("results is empty")
        .expect_err("a partial copy was reported as ingested");

    let cause = std::error::Error::source(&*failure.error)
        .and_then(|e| e.downcast_ref::<std::io::Error>())
        .map(std::io::Error::kind);
    assert_eq!(cause, Some(std::io::ErrorKind::FileTooLarge));
    assert_eq!(file_count(&fx.dest) + file_count(&fx.backup), 0);
    assert!(fx.source().is_symlink(), "source deleted");
}

/// Kernel files stand in for sources that read unlike the size they report.
/// The card holds a link, so nothing but the link can be deleted.
#[cfg(target_os = "linux")]
fn link_source(path: &Path, target: impl AsRef<Path>) {
    if path.exists() {
        fs::remove_file(path).expect("failed to remove fixture file");
    }
    std::os::unix::fs::symlink(target, path).expect("failed to link");
}

/// Reports 4096 bytes and gives fewer, as a file cut short while it is read.
#[cfg(target_os = "linux")]
const SHORT_FILE: &str = "/sys/devices/system/cpu/online";

/// The message that a source changed.
#[cfg(target_os = "linux")]
fn changed(source: &Path) -> String {
    format!(
        "source changed while it was being copied: {}",
        source.display()
    )
}

#[cfg(target_os = "linux")]
#[test]
fn a_source_cut_short_while_read_fails_and_leaves_no_copy() {
    for delete in [false, true] {
        let fx = Fixture::new();
        link_source(&fx.source(), SHORT_FILE);

        let failure = run(&fx.job(delete))
            .pop()
            .expect("results is empty")
            .expect_err("a torn copy was reported as ingested");

        assert_eq!(failure.error.to_string(), changed(&fx.source()));
        assert_eq!(file_count(&fx.dest) + file_count(&fx.backup), 0);
        assert!(fx.source().is_symlink(), "source deleted");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_paired_file_cut_short_while_read_is_reported() {
    for delete in [false, true] {
        let fx = Fixture::new();
        let mut job = fx.job(delete);
        let paired = fx.card.join("IMG_0001.JPG");
        link_source(&paired, SHORT_FILE);
        job.files[0].paired_files.push(paired.clone());
        let copies = [&fx.dest, &fx.backup].map(|dir| dir.join("2024/IMG_0001.JPG"));

        let success = single_success(run(&job));

        assert!(!success.source_deleted);
        for copy in &copies {
            assert!(
                success
                    .backup_failures
                    .iter()
                    .any(|(path, error)| path == copy && error.to_string() == changed(&paired)),
                "{} is not reported",
                copy.display()
            );
            assert!(!copy.exists());
        }
        assert!(
            fx.source().exists() && paired.is_symlink(),
            "source deleted"
        );
        assert_eq!(fs::read(fx.primary()).expect("primary missing"), CONTENT);
    }
}

/// `/proc` reports every file as empty, as some mounts do.
#[cfg(target_os = "linux")]
#[test]
fn a_source_longer_than_its_reported_size_is_ingested_and_kept() {
    let fx = Fixture::new();
    link_source(&fx.source(), "/proc/version");
    let contents = fs::read("/proc/version").expect("failed to read");

    // The second run compares with the copies of the first.
    for _ in 0..2 {
        let success = single_success(run(&fx.job(true)));

        assert!(success.backup_failures.is_empty());
        assert!(!success.source_deleted);
        assert!(fx.source().is_symlink(), "source deleted");
        assert_eq!(fs::read(fx.primary()).expect("primary missing"), contents);
    }
}

/// A photo and its paired file stay together at the source.
#[cfg(target_os = "linux")]
#[test]
fn a_paired_file_longer_than_its_reported_size_keeps_the_photo() {
    let fx = Fixture::new();
    let mut job = fx.job(true);
    let paired = fx.card.join("IMG_0001.JPG");
    link_source(&paired, "/proc/version");
    job.files[0].paired_files.push(paired.clone());

    let success = single_success(run(&job));

    assert!(success.backup_failures.is_empty());
    assert!(!success.source_deleted);
    assert!(
        fx.source().exists() && paired.is_symlink(),
        "source deleted"
    );
}

#[test]
fn a_paired_file_that_cannot_be_copied_is_reported_without_backups() {
    let fx = Fixture::new();
    let mut job = fx.job(false);
    job.backup_destinations.clear();
    // Opening a folder or reading from it fails, by platform.
    let paired = fx.card.join("IMG_0001.JPG");
    fs::create_dir(&paired).expect("failed to create dir");
    job.files[0].paired_files.push(paired);

    let success = single_success(run(&job));

    let [(path, _)] = success.backup_failures.as_slice() else {
        panic!("not one failure: {:?}", success.backup_failures);
    };
    assert_eq!(*path, fx.dest.join("2024/IMG_0001.JPG"));
    assert!(!path.exists());
}

#[test]
fn an_extra_that_meets_another_file_is_reported_until_that_file_is_gone() {
    for (name, is_sidecar) in [("IMG_0001.JPG", false), ("IMG_0001.WAV", true)] {
        let fx = Fixture::new();
        let extra = fx.card.join(name);
        let existing = fx.dest.join("2024").join(name);
        let backup = fx.backup.join("2024").join(name);
        fs::create_dir(fx.dest.join("2024")).expect("failed to create dir");
        fs::write(&extra, b"from the card").expect("failed to write extra");
        fs::write(&existing, b"another file").expect("failed to pre-fill");
        let mut job = fx.job(true);
        if is_sidecar {
            job.files[0].sidecars.push(extra.clone());
        } else {
            job.files[0].paired_files.push(extra.clone());
        }

        // The second run finds the photo and the backups already copied.
        for attempt in ["first run", "retry"] {
            let success = single_success(run(&job));

            let [(path, ingest::Error::Copy(CopyError::DestinationExists { path: named }))] =
                success.backup_failures.as_slice()
            else {
                panic!("{name}, {attempt}: {:?}", success.backup_failures);
            };
            assert_eq!([path, named], [&existing, &existing], "{name}, {attempt}");
            assert!(!success.source_deleted, "{name}, {attempt}");
            assert!(fx.source().exists(), "{name}, {attempt}");
            for (file, contents) in [
                (&extra, b"from the card".as_slice()),
                (&existing, b"another file"),
                (&backup, b"from the card"),
            ] {
                assert_eq!(fs::read(file).expect("file missing"), contents, "{attempt}");
            }
        }

        fs::remove_file(&existing).expect("failed to remove the other file");
        let success = single_success(run(&job));

        assert!(success.backup_failures.is_empty(), "{name}");
        assert!(success.source_deleted && !extra.exists(), "{name}");
        assert_eq!(fs::read(&existing).expect("no copy"), b"from the card");
    }
}

const FOREIGN_XMP: &[u8] = b"<x:xmpmeta><rdf:RDF><rdf:Description xmp:Rating=\"3\" \
    darktable:history_end=\"7\"/></rdf:RDF></x:xmpmeta>";

/// A job that ingests the card onto itself, under `rendered`.
fn job_onto_card(fx: &Fixture, rendered: &str) -> Job {
    let mut job = fx.job(true);
    job.dest_base.clone_from(&fx.card);
    job.backup_destinations.clear();
    job.files[0].rendered_dest = Some(rendered.to_owned());
    job
}

/// What Ferrocull writes beside a copy of the fixture's file rated `rating`.
fn own_xmp(rating: i8) -> Vec<u8> {
    let fx = Fixture::new();
    let mut job = fx.job(false);
    job.files[0].rating = rating;
    single_success(run(&job));
    fs::read(fx.dest.join("2024/IMG_0001.CR2.xmp")).expect("sidecar missing")
}

#[test]
fn ingest_onto_its_own_path_keeps_the_only_copy() {
    let fx = Fixture::new();

    let success = single_success(run(&job_onto_card(&fx, "IMG_0001.CR2")));

    assert!(!success.source_deleted);
    assert_eq!(fs::read(fx.source()).expect("source deleted"), CONTENT);
}

#[test]
fn a_backup_that_is_the_source_itself_keeps_the_source() {
    let fx = Fixture::new();
    let mut job = fx.job(true);
    job.backup_destinations = vec![fx.card.clone()];
    job.files[0].rendered_dest = Some("IMG_0001.CR2".to_owned());

    let success = single_success(run(&job));

    assert!(!success.source_deleted);
    assert_eq!(fs::read(fx.source()).expect("source deleted"), CONTENT);
    assert!(fx.dest.join("IMG_0001.CR2").exists());
}

#[cfg(unix)]
#[test]
fn a_destination_that_links_to_the_source_folder_keeps_the_source() {
    let fx = Fixture::new();
    let link = fx.dest.join("link");
    std::os::unix::fs::symlink(&fx.card, &link).expect("failed to link");
    let mut job = job_onto_card(&fx, "IMG_0001.CR2");
    job.dest_base = link;

    let success = single_success(run(&job));

    assert!(!success.source_deleted);
    assert_eq!(fs::read(fx.source()).expect("source deleted"), CONTENT);
}

#[cfg(unix)]
#[test]
fn a_destination_that_links_to_the_source_under_another_name_keeps_it() {
    let fx = Fixture::new();
    std::os::unix::fs::symlink(fx.source(), fx.dest.join("renamed.CR2")).expect("failed to link");
    let mut job = fx.job(true);
    job.backup_destinations.clear();
    job.files[0].rendered_dest = Some("renamed.CR2".to_owned());

    let success = single_success(run(&job));

    assert!(!success.source_deleted);
    assert_eq!(fs::read(fx.source()).expect("source deleted"), CONTENT);
}

#[test]
fn identical_sources_that_are_each_others_destination_both_survive() {
    let fx = Fixture::new();
    let twin = fx.card.join("sub/IMG_0002.CR2");
    fs::create_dir(fx.card.join("sub")).expect("failed to create dir");
    fs::write(&twin, CONTENT).expect("failed to write twin");
    let mut job = job_onto_card(&fx, "sub/IMG_0002.CR2");
    let mut second = fx.media_file();
    second.path.clone_from(&twin);
    second.rendered_dest = Some("IMG_0001.CR2".to_owned());
    job.files.push(second);

    for result in run(&job) {
        assert!(!result.expect("both files match").source_deleted);
    }

    assert!(fx.source().exists());
    assert!(twin.exists());
}

#[test]
fn an_extra_whose_destination_is_itself_survives() {
    let fx = Fixture::new();
    let extra = fx.card.join("IMG_0001.WAV");
    fs::write(&extra, b"voice memo").expect("failed to write extra");
    // Renaming in place copies the photo but leaves its extra where it was.
    let mut job = job_onto_card(&fx, "renamed.CR2");
    job.files[0].sidecars = vec![extra.clone()];

    let success = single_success(run(&job));

    assert!(!success.source_deleted);
    assert_eq!(fs::read(extra).expect("extra deleted"), b"voice memo");
}

#[test]
fn an_existing_foreign_xmp_is_not_overwritten() {
    let fx = Fixture::new();
    for dir in [&fx.dest, &fx.backup] {
        fs::create_dir(dir.join("2024")).expect("failed to create dir");
    }
    let primary_xmp = fx.dest.join("2024/IMG_0001.CR2.xmp");
    let backup_xmp = fx.backup.join("2024/IMG_0001.CR2.xmp");
    for blocked in [&primary_xmp, &backup_xmp] {
        fs::write(blocked, FOREIGN_XMP).expect("failed to write foreign XMP");

        let mut job = fx.job(true);
        job.files[0].rating = 5;
        let success = single_success(run(&job));

        assert_eq!(fs::read(blocked).expect("XMP missing"), FOREIGN_XMP);
        assert!(success.backup_failures.is_empty());
        assert!(
            !success.source_deleted,
            "the rating did not reach every copy, so the source stays"
        );
        fs::remove_file(blocked).expect("failed to reset");
    }
}

#[test]
fn an_xmp_ferrocull_wrote_is_updated() {
    let fx = Fixture::new();
    let mut job = fx.job(true);
    job.delete_after_ingest = false;
    job.files[0].rating = 2;
    single_success(run(&job));

    job.delete_after_ingest = true;
    job.files[0].rating = 5;
    let success = single_success(run(&job));

    assert!(success.source_deleted);
    assert_eq!(
        fs::read(fx.dest.join("2024/IMG_0001.CR2.xmp")).expect("sidecar missing"),
        own_xmp(5)
    );
}

#[test]
fn delete_after_ingest_spares_a_foreign_source_xmp() {
    let own = own_xmp(3);
    let truncated = own[..own.len() - 20].to_vec();
    let mut edited = own.clone();
    edited.extend_from_slice(b"<!-- edited -->");
    for (content, deleted) in [
        (own, true),
        (FOREIGN_XMP.to_vec(), false),
        (truncated, false),
        (edited, false),
        (b"\xff not UTF-8".to_vec(), false),
    ] {
        for name in ["IMG_0001.xmp", "IMG_0001.CR2.xmp"] {
            let fx = Fixture::new();
            let xmp = fx.card.join(name);
            fs::write(&xmp, &content).expect("failed to write source XMP");
            let mut job = fx.job(true);
            job.files[0].xmp_sidecar = Some(xmp.clone());

            let success = single_success(run(&job));

            assert!(success.source_deleted, "the photo itself was copied");
            assert_eq!(!xmp.exists(), deleted, "{}", content.escape_ascii());
        }
    }
}

#[cfg(unix)]
#[test]
fn a_source_reached_under_an_unrelated_name_is_kept() {
    let fx = Fixture::new();
    // Stands in for any filesystem that gives one file two spellings, such as
    // a Unicode-folding one, which a test cannot mount.
    fs::hard_link(fx.source(), fx.card.join("renamed.CR2")).expect("failed to link");

    let success = single_success(run(&job_onto_card(&fx, "renamed.CR2")));

    assert!(!success.source_deleted);
    assert!(fx.source().exists());
}

#[test]
fn an_extra_whose_backup_is_itself_survives() {
    // The backup is matched during the primary copy of the extra, or after it
    // when the extra already reached the primary destination.
    for primary_has_extra in [false, true] {
        let fx = Fixture::new();
        let extra = fx.card.join("IMG_0001.JPG");
        fs::write(&extra, b"paired jpeg").expect("failed to write extra");
        if primary_has_extra {
            fs::write(fx.dest.join("IMG_0001.JPG"), b"paired jpeg").expect("failed to pre-fill");
        }
        let mut job = fx.job(true);
        job.backup_destinations = vec![fx.card];
        job.files[0].rendered_dest = Some("renamed.CR2".to_owned());
        job.files[0].paired_files = vec![extra.clone()];

        let success = single_success(run(&job));

        assert!(!success.source_deleted);
        assert_eq!(fs::read(extra).expect("extra deleted"), b"paired jpeg");
    }
}

/// Identical files sent to one destination: one copies, the other matches.
#[test]
fn identical_sources_sharing_a_destination_do_not_disturb_each_other() {
    const PAIRS: usize = 400;
    let fx = Fixture::new();
    let mut job = fx.job(true);
    job.backup_destinations.clear();
    job.files.clear();
    for pair in 0..PAIRS {
        for twin in ["a", "b"] {
            let mut file = fx.media_file();
            file.path = fx.card.join(format!("{pair}{twin}.CR2"));
            file.rating = 3;
            file.rendered_dest = Some(format!("{pair}.CR2"));
            fs::write(&file.path, CONTENT).expect("failed to write twin");
            job.files.push(file);
        }
    }

    for result in run(&job) {
        match result {
            Ok(success) => assert!(success.destination.exists()),
            // Compared with a copy its twin was still writing.
            Err(failure) => {
                assert!(
                    matches!(*failure.error, ingest::Error::Copy(_)),
                    "{failure:?}"
                );
                assert!(failure.source.exists());
            }
        }
    }
}

#[test]
fn a_rerun_over_existing_copies_deletes_every_source() {
    let fx = Fixture::new();
    let mut job = fx.job(false);
    job.files.clear();
    let mut sources = Vec::new();
    for name in ["A", "B"] {
        let mut file = fx.media_file();
        file.path = fx.card.join(format!("{name}.CR2"));
        file.rendered_dest = Some(format!("{name}.CR2"));
        file.paired_files = vec![fx.card.join(format!("{name}.JPG"))];
        for path in [&file.path, &file.paired_files[0]] {
            fs::write(path, path.as_os_str().as_encoded_bytes()).expect("failed to write source");
            sources.push(path.clone());
        }
        job.files.push(file);
    }
    for result in run(&job) {
        result.expect("first run failed");
    }

    job.delete_after_ingest = true;
    for result in run(&job) {
        assert!(result.expect("second run failed").source_deleted);
    }

    assert!(sources.iter().all(|source| !source.exists()));
}

#[test]
fn a_missing_source_does_not_keep_the_sources_of_other_files() {
    let fx = Fixture::new();
    fs::create_dir(fx.dest.join("2024")).expect("failed to create dir");
    fs::write(fx.primary(), CONTENT).expect("failed to pre-fill primary");
    let mut job = fx.job(true);
    let mut missing = fx.media_file();
    missing.path = fx.card.join("IMG_0002.CR2");
    missing.rendered_dest = Some("2024/IMG_0002.CR2".to_owned());
    // Also as the paired file of another: it still is only its own file's.
    job.files[0].paired_files = vec![missing.path.clone()];
    job.files.push(missing);

    let results = run(&job);

    assert!(results[0].as_ref().expect("copy matches").source_deleted);
    assert!(results[1].is_err());
    assert!(!fx.source().exists());
}

/// Its own destination is new, so only the source shows what it would delete.
#[test]
fn a_destination_that_is_the_source_of_a_freshly_copied_file_is_no_copy() {
    let fx = Fixture::new();
    let twin = fx.card.join("sub/IMG_0002.CR2");
    fs::create_dir(fx.card.join("sub")).expect("failed to create dir");
    fs::write(&twin, CONTENT).expect("failed to write twin");
    let mut job = job_onto_card(&fx, "sub/IMG_0002.CR2");
    let mut second = fx.media_file();
    second.path = twin;
    second.rendered_dest = Some("copy.CR2".to_owned());
    job.files.push(second);

    let deleted: Vec<bool> = run(&job)
        .into_iter()
        .map(|result| result.expect("ingest failed").source_deleted)
        .collect();

    assert_eq!(deleted, [false, true]);
    assert_eq!(fs::read(fx.source()).expect("source deleted"), CONTENT);
}

#[test]
fn a_missing_paired_file_keeps_only_the_sources_of_its_own_file() {
    let fx = Fixture::new();
    let mut job = fx.job(false);
    job.files.clear();
    for name in ["A", "B"] {
        let mut file = fx.media_file();
        file.path = fx.card.join(format!("{name}.CR2"));
        file.rendered_dest = Some(format!("{name}.CR2"));
        file.paired_files = vec![fx.card.join(format!("{name}.JPG"))];
        for path in [&file.path, &file.paired_files[0]] {
            fs::write(path, path.as_os_str().as_encoded_bytes()).expect("failed to write source");
        }
        job.files.push(file);
    }
    for result in run(&job) {
        result.expect("first run failed");
    }
    fs::remove_file(fx.card.join("B.JPG")).expect("failed to remove paired file");

    job.delete_after_ingest = true;
    let deleted: Vec<bool> = run(&job)
        .into_iter()
        .map(|result| result.expect("second run failed").source_deleted)
        .collect();

    assert_eq!(deleted, [true, false]);
    let left = ["A.CR2", "A.JPG", "B.CR2"].map(|name| fx.card.join(name).exists());
    assert_eq!(left, [false, false, true]);
}

/// The file that is kept whole does not protect what another one deletes.
#[test]
fn a_destination_that_is_a_shared_paired_file_is_no_copy() {
    for is_primary in [false, true] {
        let fx = Fixture::new();
        let shared = fx.card.join("sub/IMG_0002.JPG");
        fs::create_dir(fx.card.join("sub")).expect("failed to create dir");
        fs::write(&shared, CONTENT).expect("failed to write paired file");
        let mut job = job_onto_card(&fx, "sub/IMG_0002.JPG");
        let missing = fx.card.join("missing.JPG");
        for (name, paired) in [
            ("kept", vec![shared.clone(), missing]),
            ("deleted", vec![shared.clone()]),
        ] {
            let mut file = fx.media_file();
            file.path = fx.card.join(format!("{name}.CR2"));
            file.rendered_dest = Some(format!("{name}/copy.CR2"));
            file.paired_files = paired;
            fs::write(&file.path, name).expect("failed to write source");
            job.files.push(file);
        }
        if is_primary {
            let mut file = fx.media_file();
            file.path.clone_from(&shared);
            file.rendered_dest = Some("copy.JPG".to_owned());
            job.files.push(file);
        }

        let deleted: Vec<bool> = run(&job)
            .into_iter()
            .map(|result| result.expect("ingest failed").source_deleted)
            .collect();

        assert_eq!(deleted[..3], [false, false, true], "primary: {is_primary}");
        assert!(!shared.exists(), "primary: {is_primary}");
        assert_eq!(fs::read(fx.source()).expect("source deleted"), CONTENT);
    }
}

/// A job that copies the photo to `2.CR2` on the card, then many small files,
/// and last `file`: by then the first copy is done.
fn job_ending_with(fx: &Fixture, file: MediaFile, delete_after_ingest: bool) -> Job {
    let mut job = job_onto_card(fx, "2.CR2");
    job.delete_after_ingest = delete_after_ingest;
    for n in 0..200 {
        let mut filler = fx.media_file();
        filler.path = fx.card.join(format!("filler{n}.CR2"));
        filler.rendered_dest = Some(format!("filler/{n}.CR2"));
        fs::write(&filler.path, b"filler").expect("failed to write filler");
        job.files.push(filler);
    }
    job.files.push(file);
    job
}

#[test]
fn a_copy_on_the_path_of_a_missing_source_is_not_that_source() {
    for delete in [false, true] {
        let fx = Fixture::new();
        let mut missing = fx.media_file();
        missing.path = fx.card.join("2.CR2");
        missing.rendered_dest = Some("moved/2.CR2".to_owned());

        let mut results = run(&job_ending_with(&fx, missing, delete));

        let failure = results
            .pop()
            .expect("results is empty")
            .expect_err("a copy was taken for the missing source");
        assert!(
            matches!(&*failure.error, ingest::Error::Copy(e) if e.to_string().contains("2.CR2")),
            "{}",
            failure.error
        );
        let first = results.swap_remove(0).expect("first file failed");
        assert_eq!(first.source_deleted, delete);
        let copy = fs::read(fx.card.join("2.CR2")).expect("copy deleted");
        assert_eq!(copy, CONTENT);
        assert!(!fx.card.join("moved/2.CR2").exists());
    }
}

#[test]
fn a_copy_on_the_path_of_a_missing_paired_file_is_not_that_file() {
    for (delete, is_sidecar) in [(false, false), (false, true), (true, false), (true, true)] {
        let fx = Fixture::new();
        let mut file = fx.media_file();
        file.path = fx.card.join("last.CR2");
        file.rendered_dest = Some("moved/last.CR2".to_owned());
        let missing = vec![fx.card.join("2.CR2")];
        if is_sidecar {
            file.sidecars = missing;
        } else {
            file.paired_files = missing;
        }
        fs::write(&file.path, b"last").expect("failed to write source");
        let mut job = job_ending_with(&fx, file, delete);
        job.backup_destinations = vec![fx.backup.clone()];

        let mut results = run(&job);

        let last = results
            .pop()
            .expect("results is empty")
            .expect("last file failed");
        assert!(!last.source_deleted, "a paired file was not verified");
        let copies = [&fx.card, &fx.backup].map(|dir| dir.join("moved/2.CR2"));
        let failed: Vec<&PathBuf> = last.backup_failures.iter().map(|(path, _)| path).collect();
        assert_eq!(failed, [&copies[0], &copies[1]]);
        assert!(copies.iter().all(|copy| !copy.exists()));
        let first = results.swap_remove(0).expect("first file failed");
        assert_eq!(first.source_deleted, delete);
        let copy = fs::read(fx.card.join("2.CR2")).expect("copy deleted");
        assert_eq!(copy, CONTENT);
    }
}

/// The entry that keeps the twin does not protect it from the one that does not.
#[test]
fn a_destination_that_is_a_source_listed_twice_is_no_copy() {
    for kept_first in [false, true] {
        let fx = Fixture::new();
        let twin = fx.card.join("sub/IMG_0002.CR2");
        fs::create_dir(fx.card.join("sub")).expect("failed to create dir");
        fs::write(&twin, CONTENT).expect("failed to write twin");
        let mut job = job_onto_card(&fx, "sub/IMG_0002.CR2");
        let mut kept = fx.media_file();
        kept.path.clone_from(&twin);
        kept.rendered_dest = Some("kept/copy.CR2".to_owned());
        kept.paired_files = vec![fx.card.join("missing.JPG")];
        let mut deleted = fx.media_file();
        deleted.path.clone_from(&twin);
        deleted.rendered_dest = Some("deleted/copy.CR2".to_owned());
        job.files.extend(if kept_first {
            [kept, deleted]
        } else {
            [deleted, kept]
        });

        let source_deleted: Vec<bool> = run(&job)
            .into_iter()
            .map(|result| result.expect("ingest failed").source_deleted)
            .collect();

        assert_eq!(source_deleted, [false, !kept_first, kept_first]);
        assert!(!twin.exists());
        assert_eq!(fs::read(fx.source()).expect("source deleted"), CONTENT);
    }
}

/// The source of a file that failed stays, so it is a copy like any other.
#[test]
fn a_destination_that_is_the_source_of_a_failed_file_is_a_copy() {
    let fx = Fixture::new();
    let twin = fx.card.join("sub/IMG_0002.CR2");
    fs::create_dir(fx.card.join("sub")).expect("failed to create dir");
    fs::write(&twin, CONTENT).expect("failed to write twin");
    fs::write(fx.card.join("taken.CR2"), b"another photo").expect("failed to write file");
    let mut job = job_onto_card(&fx, "taken.CR2");
    let mut second = fx.media_file();
    second.path.clone_from(&twin);
    second.rendered_dest = Some("IMG_0001.CR2".to_owned());
    job.files.push(second);

    let results = run(&job);

    assert!(results[0].is_err(), "its destination holds another photo");
    assert!(results[1].as_ref().expect("copy matches").source_deleted);
    assert!(!twin.exists());
    assert_eq!(fs::read(fx.source()).expect("source deleted"), CONTENT);
}
