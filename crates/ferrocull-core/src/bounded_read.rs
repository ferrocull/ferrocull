//! Whole-file reads that refuse a file over a size limit.

use std::{
    fs::File,
    io::{self, Read, Seek},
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
fn read_rest(file: &mut File, data: &mut Vec<u8>, limit: u64) -> io::Result<()> {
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
/// caller drops the reservation after `data`, which an error leaves empty once
/// memory was reserved. A file that holds more than the size it reported is read
/// again from its start, with `limit` bytes reserved.
pub(crate) fn read_rest_within<'a>(
    file: &mut File,
    data: &mut Vec<u8>,
    limit: u64,
    budget: &'a MemoryBudget,
) -> io::Result<Reservation<'a>> {
    let size = size_within(file, limit)?;
    let reservation = budget.reserve(size);
    let rest = size.saturating_sub(data.len());
    let goes_on = goes_on_after(file, data, rest);
    if matches!(goes_on, Ok(false)) {
        return Ok(reservation);
    }

    // Nothing is held after an error, or while waiting for more memory.
    *data = Vec::new();
    drop(reservation);
    goes_on?;
    let limit_size = usize::try_from(limit).map_err(io::Error::other)?;
    let mut larger = budget.reserve(limit_size);
    // On an error, freed before the reservation is given back.
    let mut whole = Vec::new();
    read_again(file, &mut whole, limit_size)?;
    whole.shrink_to_fit();
    larger.shrink_to(whole.capacity());
    *data = whole;
    Ok(larger)
}

/// Append the next `count` bytes of `file` to `data`, and return whether there
/// are more after them.
fn goes_on_after(file: &mut File, data: &mut Vec<u8>, count: usize) -> io::Result<bool> {
    data.try_reserve_exact(count)?;
    file.take(count as u64).read_to_end(data)?;
    Ok(io::copy(&mut file.take(1), &mut io::sink())? > 0)
}

/// Read `file` from its start into the empty `data`, which never grows past
/// `limit + 1` bytes.
fn read_again(file: &mut File, data: &mut Vec<u8>, limit: usize) -> io::Result<()> {
    file.rewind()?;
    data.try_reserve_exact(limit + 1)?;
    read_rest(file, data, limit as u64)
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
    use std::{fs, io::Write, path::PathBuf, rc::Rc};

    use super::*;
    use crate::memory_budget::tests::on_next_reserve;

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

    /// Read a file of 8 bytes, 3 of which are held already. One item of `added`
    /// is appended to it at each reservation. Returns the data, and the bytes
    /// reserved for it.
    fn read_growing(added: &'static [&str], limit: u64) -> io::Result<(Vec<u8>, usize)> {
        fn append_on_reserve(budget: &Rc<MemoryBudget>, path: PathBuf, added: &'static [&str]) {
            let Some((first, rest)) = added.split_first() else {
                return;
            };
            on_next_reserve(budget, {
                let budget = Rc::clone(budget);
                move || {
                    assert_eq!(budget.free(), budget.total(), "holds memory as it waits");
                    File::options()
                        .append(true)
                        .open(&path)
                        .and_then(|mut file| file.write_all(first.as_bytes()))
                        .expect("append to fixture");
                    append_on_reserve(&budget, path, rest);
                }
            });
        }

        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("IMG_0001.JPG");
        fs::write(&path, b"12345678").expect("write fixture");
        let mut file = File::open(&path).expect("open fixture");
        let mut data = vec![0; 3];
        file.read_exact(&mut data).expect("read head");

        let budget = Rc::new(MemoryBudget::new(1024));
        append_on_reserve(&budget, path, added);
        let result = read_rest_within(&mut file, &mut data, limit, &budget);
        if result.is_err() {
            assert_eq!(data.capacity(), 0, "still held without a reservation");
        }
        let reservation = result?;
        let reserved = budget.total() - budget.free();
        drop(reservation);
        assert_eq!(budget.free(), budget.total());
        Ok((data, reserved))
    }

    #[test]
    fn an_unchanged_file_is_read_within_its_size() {
        let (data, reserved) = read_growing(&[], 512).expect("read file");
        assert_eq!(data, b"12345678");
        assert_eq!((data.capacity(), reserved), (8, 8));
    }

    #[test]
    fn a_file_that_grows_is_read_within_its_reservation() {
        for added in [&["9"][..], &["9", "0123456789"]] {
            let expected = format!("12345678{}", added.concat());
            let (data, reserved) = read_growing(added, 512).expect("read file");
            assert_eq!(data, expected.as_bytes());
            assert!(
                reserved >= data.capacity(),
                "{reserved} bytes reserved for {}",
                data.capacity()
            );
        }
    }

    #[test]
    fn a_file_that_grows_over_the_limit_is_refused() {
        let error = read_growing(&["9"], 8).expect_err("read over the limit");
        assert_eq!(
            error.to_string(),
            "file of 9 bytes is over the limit of 8 bytes"
        );
    }

    /// A directory opens as a file does, and then cannot be read.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_that_cannot_be_read_leaves_nothing_held() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let budget = MemoryBudget::new(1024 * 1024);
        let mut file = File::open(dir.path()).expect("open directory");
        let mut data = vec![0; 3];
        let result = read_rest_within(&mut file, &mut data, 512 * 1024, &budget).map(drop);
        let error = result.expect_err("read a directory");
        assert_eq!(error.kind(), io::ErrorKind::IsADirectory);
        assert_eq!(data.capacity(), 0, "still held without a reservation");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_longer_than_its_reported_size_is_read_within_its_reservation() {
        let budget = MemoryBudget::new(1024 * 1024);
        let mut file = File::open("/proc/self/status").expect("open status");
        let mut data = Vec::new();
        let _reservation =
            read_rest_within(&mut file, &mut data, 512 * 1024, &budget).expect("read status");
        assert!(data.starts_with(b"Name:"));
        assert!(data.ends_with(b"\n"), "cut short");
        assert!(budget.total() - budget.free() >= data.capacity());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_refused_when_read_again_leaves_nothing_held() {
        let budget = MemoryBudget::new(1024);
        let mut file = File::open("/proc/self/status").expect("open status");
        let mut data = Vec::new();
        let result = read_rest_within(&mut file, &mut data, 40, &budget).map(drop);
        let error = result.expect_err("read over the limit");
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
        assert_eq!(data.capacity(), 0, "still held without a reservation");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_read_again_is_not_buffered_past_the_limit() {
        let mut file = File::open("/proc/self/status").expect("open status");
        let mut data = Vec::new();
        let error = read_again(&mut file, &mut data, 40).expect_err("read over the limit");
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
        assert!(data.capacity() <= 41, "{} bytes buffered", data.capacity());
    }
}
