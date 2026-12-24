use std::{
    collections::HashMap,
    ffi::OsStr,
    path::{Path, PathBuf},
};

use ferrocull_media::{FileCategory, categorize_extension, is_media_file};
use walkdir::WalkDir;

#[derive(Debug, Clone)]
pub struct ScannedFile {
    /// Primary file path (RAW takes precedence over JPEG in pairs).
    pub path: PathBuf,
    /// Size of the primary file in bytes, stat'd during the walk (no content
    /// read). Feeds the location-independent ingest fingerprint.
    pub size: u64,
    /// Media type determined at scan time (RAW > Video > Photo priority).
    pub media_type: FileCategory,
    /// Paired files (e.g., JPEG paired with RAW).
    pub paired: Vec<PathBuf>,
    /// Non-XMP sidecar files (THM, WAV, MP3).
    pub sidecars: Vec<PathBuf>,
    /// XMP sidecar file, if present. When several share the basename, the one
    /// named after the primary file wins.
    pub xmp_sidecar: Option<PathBuf>,
}

const CAMERA_FOLDERS: &[&str] = &["DCIM", "PRIVATE", "MP_ROOT"];

fn base_name(path: &Path) -> Option<String> {
    path.file_stem()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase)
}

fn is_xmp(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("xmp"))
}

/// The basename left when an XMP sidecar's `base` ends in a photo, RAW or
/// video extension: `img_0001` for `img_0001.cr2` (from `IMG_0001.cr2.xmp`).
fn strip_media_extension(base: &str) -> Option<&str> {
    let (stripped, ext) = base.rsplit_once('.')?;
    match categorize_extension(ext)? {
        FileCategory::Photo | FileCategory::Raw | FileCategory::Video => Some(stripped),
        FileCategory::Sidecar => None,
    }
}

/// Files keyed by folder and lowercased basename.
type Groups = HashMap<(PathBuf, String), Vec<PathBuf>>;

/// The basename of the group an XMP sidecar belongs to, given the groups of
/// all other files.
///
/// Sidecars come as `IMG_0001.xmp` (Lightroom) and `IMG_0001.cr2.xmp`
/// (darktable, and Ferrocull's own ingest). The extra extension is dropped only
/// when the file it names exists: otherwise `IMG_0001.cr2.xmp` may belong to a
/// photo called `IMG_0001.cr2.jpg`, or describe a RAW that is not here, and
/// must not attach to an `IMG_0001.jpg` whose ingest could delete it.
fn xmp_base_name(parent: &Path, base: String, groups: &Groups) -> String {
    let Some(stripped) = strip_media_extension(&base) else {
        return base;
    };
    let names_a_file = groups
        .get(&(parent.to_path_buf(), stripped.to_owned()))
        .is_some_and(|paths| {
            paths.iter().any(|path| {
                path.file_name()
                    .expect("media file has no filename")
                    .eq_ignore_ascii_case(&base)
            })
        });
    if names_a_file {
        stripped.to_owned()
    } else {
        base
    }
}

/// What an XMP sidecar is named after, in order of preference.
///
/// The primary file comes first: it carries the culling state, and its name is
/// the one ingest writes.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum XmpName {
    Primary,
    Basename,
    PairedFile,
}

fn xmp_name(xmp: &Path, primary: &Path) -> XmpName {
    let described = xmp.file_stem().expect("XMP sidecar has no file stem");
    let names = |name: Option<&OsStr>| {
        described.eq_ignore_ascii_case(name.expect("primary file has no filename"))
    };
    if names(primary.file_name()) {
        XmpName::Primary
    } else if names(primary.file_stem()) {
        XmpName::Basename
    } else {
        XmpName::PairedFile
    }
}

/// Scan a directory recursively for media files.
///
/// Returns files grouped by RAW+JPEG pairing and sidecar association.
/// RAW files take precedence as the primary file when paired with JPEG.
#[must_use]
pub fn scan_directory(root: &Path) -> Vec<ScannedFile> {
    let mut sizes: HashMap<PathBuf, u64> = HashMap::new();
    for entry in WalkDir::new(root).follow_links(false) {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                tracing::warn!(error = %e, "skipping directory entry during scan");
                continue;
            }
        };
        if !entry.file_type().is_file() || !is_media_file(entry.path()) {
            continue;
        }
        match entry.metadata() {
            Ok(meta) => {
                sizes.insert(entry.into_path(), meta.len());
            }
            Err(e) => {
                tracing::warn!(path = %entry.path().display(), error = %e, "skipping file with unreadable metadata");
            }
        }
    }

    // Where an XMP sidecar belongs depends on which other files exist, so those
    // are grouped first.
    let (xmps, files): (Vec<&PathBuf>, Vec<&PathBuf>) = sizes.keys().partition(|p| is_xmp(p));
    let mut groups = Groups::new();
    for path in files {
        let parent = path
            .parent()
            .expect("WalkDir file has parent")
            .to_path_buf();
        let Some(base) = base_name(path) else {
            continue;
        };
        groups.entry((parent, base)).or_default().push(path.clone());
    }
    for path in xmps {
        let parent = path.parent().expect("WalkDir file has parent");
        let Some(base) = base_name(path) else {
            continue;
        };
        let base = xmp_base_name(parent, base, &groups);
        groups
            .entry((parent.to_path_buf(), base))
            .or_default()
            .push(path.clone());
    }

    groups
        .into_values()
        .filter_map(|paths| scanned_file(paths, &sizes))
        .collect()
}

/// Scan only standard camera folders (DCIM, PRIVATE, `MP_ROOT`) if they exist.
/// Falls back to full directory scan if no camera folders found.
#[must_use]
pub fn scan_camera_folders(root: &Path) -> Vec<ScannedFile> {
    let camera_dirs: Vec<PathBuf> = CAMERA_FOLDERS
        .iter()
        .map(|name| root.join(name))
        .filter(|p| p.is_dir())
        .collect();

    if camera_dirs.is_empty() {
        return scan_directory(root);
    }

    camera_dirs
        .into_iter()
        .flat_map(|dir| scan_directory(&dir))
        .collect()
}

fn scanned_file(paths: Vec<PathBuf>, sizes: &HashMap<PathBuf, u64>) -> Option<ScannedFile> {
    let (mut raws, mut photos, mut videos, mut sidecars, mut xmps) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());

    for path in paths {
        let ext = path
            .extension()
            .and_then(OsStr::to_str)
            .expect("media file has ASCII extension");
        match categorize_extension(ext).expect("media file has known category") {
            FileCategory::Raw => raws.push(path),
            FileCategory::Photo => photos.push(path),
            FileCategory::Video => videos.push(path),
            FileCategory::Sidecar if is_xmp(&path) => xmps.push(path),
            FileCategory::Sidecar => sidecars.push(path),
        }
    }

    raws.sort_unstable();
    photos.sort_unstable();
    videos.sort_unstable();
    sidecars.sort_unstable();
    xmps.sort_unstable();

    // Priority: RAW > Video > Photo
    let (primary, media_type, mut paired) = if !raws.is_empty() {
        let primary = raws.remove(0);
        raws.extend(videos);
        raws.extend(photos);
        (primary, FileCategory::Raw, raws)
    } else if !videos.is_empty() {
        let primary = videos.remove(0);
        videos.extend(photos);
        (primary, FileCategory::Video, videos)
    } else if !photos.is_empty() {
        let primary = photos.remove(0);
        (primary, FileCategory::Photo, photos)
    } else {
        return None;
    };

    paired.sort_unstable();

    xmps.sort_by_key(|xmp| xmp_name(xmp, &primary));
    let mut xmps = xmps.into_iter();
    let xmp_sidecar = xmps.next();
    for ignored in xmps {
        tracing::warn!(
            path = %ignored.display(),
            primary = %primary.display(),
            "ignoring extra XMP sidecar, it stays on the source"
        );
    }

    let size = *sizes
        .get(&primary)
        .expect("primary file was stat'd during the walk");

    Some(ScannedFile {
        path: primary,
        size,
        media_type,
        paired,
        sidecars,
        xmp_sidecar,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names of one scanned file: primary, paired, sidecars, XMP.
    type Names = (String, Vec<String>, Vec<String>, Option<String>);

    fn name(path: &Path) -> String {
        path.file_name()
            .expect("scanned path has no filename")
            .to_str()
            .expect("fixture name is not UTF-8")
            .to_owned()
    }

    /// Scan a directory holding `files`, sorted by primary name.
    #[expect(
        clippy::disallowed_methods,
        reason = "a synchronous test has no runtime to stall"
    )]
    fn scan(files: &[&str]) -> Vec<Names> {
        let dir = tempfile::tempdir().expect("create tempdir");
        for file in files {
            std::fs::write(dir.path().join(file), b"x").expect("write fixture");
        }
        let mut scanned: Vec<Names> = scan_directory(dir.path())
            .iter()
            .map(|f| {
                (
                    name(&f.path),
                    f.paired.iter().map(|p| name(p)).collect(),
                    f.sidecars.iter().map(|p| name(p)).collect(),
                    f.xmp_sidecar.as_deref().map(name),
                )
            })
            .collect();
        scanned.sort_unstable();
        scanned
    }

    fn file(primary: &str, paired: &[&str], sidecars: &[&str], xmp: Option<&str>) -> Names {
        let owned = |names: &[&str]| names.iter().map(|&n| n.to_owned()).collect();
        (
            primary.to_owned(),
            owned(paired),
            owned(sidecars),
            xmp.map(str::to_owned),
        )
    }

    #[test]
    fn xmp_pairs_under_either_naming_convention() {
        for (primary, xmp) in [
            ("IMG_0001.cr2", "IMG_0001.xmp"),
            ("IMG_0001.cr2", "IMG_0001.cr2.xmp"),
            ("IMG_0001.jpg", "IMG_0001.jpg.xmp"),
            ("IMG_0001.mov", "IMG_0001.mov.xmp"),
            ("IMG_0001.CR2", "img_0001.cr2.XMP"),
        ] {
            assert_eq!(scan(&[primary, xmp]), [file(primary, &[], &[], Some(xmp))]);
        }
    }

    #[test]
    fn dotted_names_keep_their_own_group() {
        assert_eq!(
            scan(&[
                "trip.jpg",
                "trip.day1.jpg",
                "trip.day1.xmp",
                "trip.day2.jpg",
                "trip.day2.jpg.xmp",
            ]),
            [
                file("trip.day1.jpg", &[], &[], Some("trip.day1.xmp")),
                file("trip.day2.jpg", &[], &[], Some("trip.day2.jpg.xmp")),
                file("trip.jpg", &[], &[], None),
            ]
        );
    }

    #[test]
    fn xmp_of_a_photo_whose_basename_ends_in_a_media_extension() {
        assert_eq!(
            scan(&["IMG_0001.CR2.jpg", "IMG_0001.CR2.xmp"]),
            [file("IMG_0001.CR2.jpg", &[], &[], Some("IMG_0001.CR2.xmp"))]
        );
        // With the RAW present the same sidecar names that RAW in full.
        assert_eq!(
            scan(&[
                "IMG_0001.CR2",
                "IMG_0001.CR2.jpg",
                "IMG_0001.CR2.xmp",
                "IMG_0001.CR2.jpg.xmp",
            ]),
            [
                file("IMG_0001.CR2", &[], &[], Some("IMG_0001.CR2.xmp")),
                file("IMG_0001.CR2.jpg", &[], &[], Some("IMG_0001.CR2.jpg.xmp")),
            ]
        );
    }

    #[test]
    fn xmp_naming_an_absent_file_stays_unpaired() {
        assert_eq!(
            scan(&["IMG_0001.jpg", "IMG_0001.cr2.xmp"]),
            [file("IMG_0001.jpg", &[], &[], None)]
        );
    }

    #[test]
    fn xmp_choice_prefers_primary_then_basename_then_paired_file() {
        let pair = ["IMG_0001.cr2", "IMG_0001.jpg"];
        for (xmps, chosen) in [
            (
                // Uppercase sorts first, so only the preference picks the RAW's.
                &["IMG_0001.cr2.xmp", "IMG_0001.jpg.xmp", "IMG_0001.XMP"][..],
                "IMG_0001.cr2.xmp",
            ),
            (&["IMG_0001.jpg.xmp", "IMG_0001.xmp"], "IMG_0001.xmp"),
            (&["IMG_0001.jpg.xmp"], "IMG_0001.jpg.xmp"),
            (&["img_0001.CR2.xmp", "IMG_0001.xmp"], "img_0001.CR2.xmp"),
        ] {
            assert_eq!(
                scan(&[&pair, xmps].concat()),
                [file("IMG_0001.cr2", &["IMG_0001.jpg"], &[], Some(chosen))]
            );
        }
    }

    #[test]
    fn equally_preferred_xmps_resolve_by_name() {
        // Enough candidates that hash map order rarely picks the first name.
        let exts = ["jpg", "png", "heic", "mov", "mp4", "tif"];
        let media: Vec<String> = exts.iter().map(|e| format!("IMG_0001.{e}")).collect();
        let xmps: Vec<String> = media.iter().map(|m| format!("{m}.xmp")).collect();
        let files: Vec<&str> = ["IMG_0001.cr2"]
            .into_iter()
            .chain(media.iter().chain(&xmps).map(String::as_str))
            .collect();

        let scanned = scan(&files);

        assert_eq!(scanned.len(), 1);
        assert_eq!(scanned[0].3.as_deref(), Some("IMG_0001.heic.xmp"));
    }

    #[test]
    fn xmp_of_a_sidecar_stays_unpaired() {
        assert_eq!(
            scan(&["IMG_0001.jpg", "IMG_0001.wav", "IMG_0001.wav.xmp"]),
            [file("IMG_0001.jpg", &[], &["IMG_0001.wav"], None)]
        );
    }

    #[test]
    fn leftover_xmp_is_never_a_plain_sidecar() {
        assert_eq!(
            scan(&[
                "IMG_0001.cr2",
                "IMG_0001.xmp",
                "IMG_0001.cr2.xmp",
                "IMG_0001.THM",
                "IMG_0001.wav",
            ]),
            [file(
                "IMG_0001.cr2",
                &[],
                &["IMG_0001.THM", "IMG_0001.wav"],
                Some("IMG_0001.cr2.xmp")
            )]
        );
    }
}
