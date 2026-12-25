//! Filesystem-level tests of the ingest contract: sources are only deleted
//! after every copy verifies, backup failures are reported rather than
//! swallowed, and a re-run repairs a partially failed ingest in place
//! instead of duplicating or destroying verified copies.

use std::{
    fs,
    path::{Path, PathBuf},
};

use ferrocull_core::{
    FileCategory, MediaFile,
    ingest::{self, Job, Tracker, execute_ingest},
};
use jiff::Timestamp;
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

    let success = single_success(run(&fx.job(true)));

    assert_eq!(success.backup_failures.len(), 1);
    assert!(!success.source_deleted);
    assert!(fx.source().exists());
    assert_eq!(
        fs::read(fx.backup_copy()).expect("backup missing"),
        b"someone else's photo",
        "a mismatched backup must never be overwritten"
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
