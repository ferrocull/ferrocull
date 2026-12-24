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
    /// XMP sidecar file, if present.
    pub xmp_sidecar: Option<PathBuf>,
}

const CAMERA_FOLDERS: &[&str] = &["DCIM", "PRIVATE", "MP_ROOT"];

fn base_name(path: &Path) -> Option<String> {
    path.file_stem()
        .and_then(OsStr::to_str)
        .map(str::to_ascii_lowercase)
}

/// The message for a failed walk step, with the OS error that `walkdir` leaves
/// out of its own `Display`.
fn walk_error_message(error: &walkdir::Error) -> String {
    error
        .io_error()
        .map_or_else(|| error.to_string(), |cause| format!("{error}: {cause}"))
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
                tracing::warn!(error = %walk_error_message(&e), "skipping directory entry during scan");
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
                tracing::warn!(path = %entry.path().display(), error = %walk_error_message(&e), "skipping file with unreadable metadata");
            }
        }
    }

    let mut groups: HashMap<(PathBuf, String), Vec<PathBuf>> = HashMap::new();
    for path in sizes.keys() {
        let parent = path
            .parent()
            .expect("WalkDir file has parent")
            .to_path_buf();
        let Some(base) = base_name(path) else {
            continue;
        };
        groups.entry((parent, base)).or_default().push(path.clone());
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
    let (mut raws, mut photos, mut videos, mut sidecars) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());

    for path in paths {
        let ext = path
            .extension()
            .and_then(OsStr::to_str)
            .expect("media file has ASCII extension");
        match categorize_extension(ext).expect("media file has known category") {
            FileCategory::Raw => raws.push(path),
            FileCategory::Photo => photos.push(path),
            FileCategory::Video => videos.push(path),
            FileCategory::Sidecar => sidecars.push(path),
        }
    }

    raws.sort_unstable();
    photos.sort_unstable();
    videos.sort_unstable();
    sidecars.sort_unstable();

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

    let xmp_pos = sidecars.iter().position(|p| {
        p.extension()
            .expect("sidecar has extension")
            .to_str()
            .expect("sidecar extension is ASCII")
            .eq_ignore_ascii_case("xmp")
    });
    let xmp_sidecar = xmp_pos.map(|i| sidecars.remove(i));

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
#[expect(
    clippy::disallowed_methods,
    reason = "synchronous tests write their fixtures with no runtime to stall"
)]
mod tests {
    use std::{collections::BTreeMap, fs, io};

    use super::*;

    /// Writes a file of `size` bytes, creating its folders.
    fn write_file(path: &Path, size: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![0; size]).unwrap();
    }

    #[test]
    fn walk_error_message_names_the_path_and_the_os_error() {
        let missing = "/ferrocull-no-such-directory";
        let error = WalkDir::new(missing)
            .into_iter()
            .next()
            .expect("a walk yields its root")
            .expect_err("the root does not exist");
        let os_error = error.io_error().map(io::Error::to_string);

        let message = walk_error_message(&error);

        assert!(message.contains(missing), "{message}");
        assert!(message.contains(&os_error.unwrap()), "{message}");
    }

    #[test]
    fn scan_directory_groups_files_across_nested_folders() {
        let root = tempfile::tempdir().unwrap();
        let shoot = root.path().join("DCIM").join("100NIKON");
        let raw = shoot.join("DSC_0001.NEF");
        let jpeg = shoot.join("DSC_0001.JPG");
        let xmp = shoot.join("DSC_0001.xmp");
        let deep = root.path().join("a/b/c/d/海辺.jpg");
        write_file(&raw, 300);
        write_file(&jpeg, 200);
        write_file(&xmp, 100);
        write_file(&deep, 50);
        write_file(&shoot.join("notes.txt"), 10);
        fs::create_dir(root.path().join("empty")).unwrap();

        let mut files = scan_directory(root.path());
        files.sort_unstable_by_key(|file| file.size);

        let [photo, group] = files.as_slice() else {
            panic!("expected two groups, got {files:?}");
        };
        assert_eq!(photo.path, deep);
        assert_eq!(photo.size, 50);
        assert_eq!(photo.media_type, FileCategory::Photo);
        assert!(photo.paired.is_empty(), "{photo:?}");
        assert_eq!(photo.xmp_sidecar, None);
        assert_eq!(group.path, raw);
        assert_eq!(group.size, 300);
        assert_eq!(group.media_type, FileCategory::Raw);
        assert_eq!(group.paired, [jpeg]);
        assert_eq!(group.xmp_sidecar, Some(xmp));
        assert!(group.sidecars.is_empty(), "{group:?}");
    }

    /// `walkdir` lists a folder through a 32 KiB buffer on Windows and Linux.
    /// These names take at least 80 bytes per entry there, so the listing
    /// needs more than one read.
    #[test]
    fn scan_directory_finds_every_file_of_a_large_folder() {
        let root = tempfile::tempdir().unwrap();
        let expected: BTreeMap<PathBuf, u64> = (0..600_u16)
            .map(|index| {
                let name = format!("{index:04}_{}.jpg", "x".repeat(50));
                write_file(&root.path().join(&name), usize::from(index));
                (root.path().join(name), u64::from(index))
            })
            .collect();

        let files = scan_directory(root.path());

        assert_eq!(files.len(), expected.len());
        let found: BTreeMap<PathBuf, u64> = files
            .into_iter()
            .map(|file| (file.path, file.size))
            .collect();
        assert_eq!(found, expected);
    }
}
