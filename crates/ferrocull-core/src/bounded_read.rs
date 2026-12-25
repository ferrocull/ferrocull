//! Whole-file reads that refuse a file over a size limit.

use std::{
    fs::File,
    io::{self, Read},
    path::Path,
};

use crate::memory_budget::{MemoryBudget, Reservation};

/// Read the file at `path`, or fail with [`io::ErrorKind::FileTooLarge`] when
/// it holds more than `limit` bytes. The error names both sizes; the caller
/// adds the path.
pub(crate) fn read(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    read_rest(&mut File::open(path)?, &mut data, limit)?;
    Ok(data)
}

/// Append what is left of `file` to `data`, which already holds everything
/// before the read position. `limit` is on the whole file, as for [`read`].
pub(crate) fn read_rest(file: &mut File, data: &mut Vec<u8>, limit: u64) -> io::Result<()> {
    let size = size_within(file, limit)?;
    data.try_reserve_exact(size.saturating_sub(data.len()))?;
    let held = data.len() as u64;
    // The size is only what the filesystem reports, and the file can grow.
    file.take((limit + 1).saturating_sub(held))
        .read_to_end(data)?;
    if data.len() as u64 > limit {
        return Err(too_large(data.len() as u64, limit));
    }
    Ok(())
}

/// As [`read_rest`], with memory for the whole file taken from `budget`. The
/// caller drops the reservation after `data`.
pub(crate) fn read_rest_within<'a>(
    file: &mut File,
    data: &mut Vec<u8>,
    limit: u64,
    budget: &'a MemoryBudget,
) -> io::Result<Reservation<'a>> {
    let reservation = budget.reserve(size_within(file, limit)?);
    read_rest(file, data, limit)?;
    Ok(reservation)
}

/// The size of `file`, or an error when it is over `limit`.
pub(crate) fn size_within(file: &File, limit: u64) -> io::Result<usize> {
    let size = file.metadata()?.len();
    if size > limit {
        return Err(too_large(size, limit));
    }
    usize::try_from(size).map_err(io::Error::other)
}

/// The error for a file of `size` bytes, over a limit of `limit` bytes.
pub(crate) fn too_large(size: u64, limit: u64) -> io::Error {
    io::Error::new(
        io::ErrorKind::FileTooLarge,
        format!("file of {size} bytes is over the limit of {limit} bytes"),
    )
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn a_file_is_read_up_to_the_limit_and_refused_above_it() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("IMG_0001.JPG");
        fs::write(&path, b"12345678").expect("write fixture");

        assert_eq!(read(&path, 8).expect("read at the limit"), b"12345678");

        let error = read(&path, 7).expect_err("read over the limit");
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
        assert_eq!(
            error.to_string(),
            "file of 8 bytes is over the limit of 7 bytes"
        );
    }

    #[test]
    fn the_rest_of_a_file_is_appended_to_its_head() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("IMG_0001.JPG");
        fs::write(&path, b"12345678").expect("write fixture");

        let mut file = File::open(&path).expect("open fixture");
        let mut data = vec![0; 3];
        file.read_exact(&mut data).expect("read head");
        read_rest(&mut file, &mut data, 8).expect("read rest");
        assert_eq!(data, b"12345678");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_limit_covers_the_whole_file() {
        let mut file = File::open("/proc/self/status").expect("open status");
        let mut data = vec![0; 3];
        file.read_exact(&mut data).expect("read head");
        let error = read_rest(&mut file, &mut data, 16).expect_err("read over the limit");
        assert_eq!(
            error.to_string(),
            "file of 17 bytes is over the limit of 16 bytes"
        );
    }

    /// Files under `/proc` report a size of zero whatever they hold.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_longer_than_its_reported_size_is_still_limited() {
        let error = read(Path::new("/proc/self/status"), 16).expect_err("read over the limit");
        assert_eq!(
            error.to_string(),
            "file of 17 bytes is over the limit of 16 bytes",
            "reading stops one byte past the limit"
        );
    }
}
