//! Forward reads through a large file that keep only its last part in memory.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
};

/// Bytes added by one [`FileWindow::read_chunk`].
pub(crate) const CHUNK_SIZE: usize = 2 * 1024 * 1024;

/// The part of a file held in memory, and the file to read on from.
pub(crate) struct FileWindow<'a> {
    file: &'a mut File,
    data: Vec<u8>,
    /// Offset of `data` in the file.
    start: usize,
    /// Most bytes to hold.
    limit: usize,
}

impl<'a> FileWindow<'a> {
    /// `head` is what was already read from the start of `file`.
    /// [`Self::read_chunk`] holds at most `limit` bytes, and keeps the last half
    /// of that when it drops any; `limit` is at least twice [`CHUNK_SIZE`].
    pub(crate) const fn new(head: Vec<u8>, file: &'a mut File, limit: usize) -> Self {
        Self {
            file,
            data: head,
            start: 0,
            limit,
        }
    }

    pub(crate) fn data(&self) -> &[u8] {
        &self.data
    }

    /// Offset of [`Self::data`] in the file.
    pub(crate) const fn start(&self) -> usize {
        self.start
    }

    const fn end(&self) -> usize {
        self.start + self.data.len()
    }

    /// Take memory for all that the window may hold in one allocation. The
    /// system backs only the pages that are written, and gets them all back
    /// when it is freed, while the allocator keeps some of what is freed as a
    /// buffer grows step by step.
    pub(crate) fn reserve_all(&mut self) -> io::Result<()> {
        self.data
            .try_reserve_exact(self.limit.saturating_sub(self.data.len()))?;
        Ok(())
    }

    /// Add the next bytes of the file, dropping the first half if they would
    /// not fit. Returns false at the end of the file.
    pub(crate) fn read_chunk(&mut self) -> io::Result<bool> {
        if self.data.len() + CHUNK_SIZE > self.limit {
            self.drop_before(self.end() - self.limit.div_ceil(2));
        }
        if self.data.capacity() - self.data.len() < CHUNK_SIZE {
            let more = self.data.len().max(CHUNK_SIZE);
            self.data
                .try_reserve_exact(more.min(self.limit - self.data.len()))?;
        }
        let read = (&mut *self.file)
            .take(CHUNK_SIZE as u64)
            .read_to_end(&mut self.data)?;
        Ok(read > 0)
    }

    /// Drop the bytes before `offset`, which is within the window or at its end.
    pub(crate) fn drop_before(&mut self, offset: usize) {
        self.data.drain(..offset - self.start);
        self.start = offset;
    }

    /// Release what is held, and read on from `offset`.
    pub(crate) fn restart_at(&mut self, offset: usize) -> io::Result<()> {
        self.data = Vec::new();
        self.start = offset;
        self.file.seek(SeekFrom::Start(offset as u64))?;
        Ok(())
    }

    /// Whether all bytes at `range` are held.
    pub(crate) const fn holds(&self, range: &Range<usize>) -> bool {
        self.start <= range.start && range.end <= self.end()
    }

    /// The bytes at `range`. If they are no longer held, reads them again in
    /// place of what is, after which [`Self::read_chunk`] continues from there.
    pub(crate) fn bytes(&mut self, range: Range<usize>) -> io::Result<&[u8]> {
        if !self.holds(&range) {
            self.restart_at(range.start)?;
            self.data.try_reserve_exact(range.len())?;
            self.data.resize(range.len(), 0);
            self.file.read_exact(&mut self.data)?;
        }
        Ok(&self.data[range.start - self.start..range.end - self.start])
    }

    /// As [`Self::bytes`], keeping nothing else in memory and no second copy.
    pub(crate) fn into_bytes(mut self, range: Range<usize>) -> io::Result<Vec<u8>> {
        self.bytes(range.clone())?;
        self.data.truncate(range.end - self.start);
        self.data.drain(..range.start - self.start);
        self.data.shrink_to_fit();
        Ok(self.data)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    /// A file of `size` bytes that count up to 250 again and again, so that no
    /// two chunks are the same.
    fn numbered(size: usize) -> (Vec<u8>, File) {
        let content: Vec<u8> = (0..size)
            .map(|i| u8::try_from(i % 251).expect("remainder over a byte"))
            .collect();
        let mut file = tempfile::tempfile().expect("create fixture");
        file.write_all(&content).expect("write fixture");
        file.rewind().expect("rewind fixture");
        (content, file)
    }

    #[test]
    fn a_window_holds_a_bounded_tail_of_the_file() {
        let (content, mut file) = numbered(5 * CHUNK_SIZE + 100);
        let limit = 2 * CHUNK_SIZE;
        let mut window = FileWindow::new(Vec::new(), &mut file, limit);
        while window.read_chunk().expect("read chunk") {
            assert!(window.data().len() <= limit);
            assert!(window.data.capacity() <= limit);
            assert!(window.data().len() >= window.end().min(CHUNK_SIZE));
            assert_eq!(window.data(), &content[window.start()..window.end()]);
        }
        assert_eq!(window.end(), content.len());
    }

    #[test]
    fn a_window_that_took_its_memory_keeps_to_it() {
        let (_, mut file) = numbered(5 * CHUNK_SIZE);
        let limit = 2 * CHUNK_SIZE;
        let mut window = FileWindow::new(vec![0; 1000], &mut file, limit);
        window.reserve_all().expect("reserve");
        let taken = window.data.as_ptr();
        while window.read_chunk().expect("read chunk") {}
        assert_eq!(window.data.capacity(), limit);
        assert_eq!(window.data.as_ptr(), taken);
    }

    #[test]
    fn dropped_bytes_are_read_again() {
        let (content, mut file) = numbered(5 * CHUNK_SIZE);
        let mut window = FileWindow::new(Vec::new(), &mut file, 2 * CHUNK_SIZE);
        while window.read_chunk().expect("read chunk") {}
        assert!(window.start() > 0);

        assert_eq!(
            window.bytes(10..500).expect("read again"),
            &content[10..500]
        );
        assert_eq!(window.data().len(), 490);
        assert_eq!(
            window.into_bytes(20..400).expect("take bytes"),
            &content[20..400]
        );
    }

    #[test]
    fn a_window_reads_on_after_a_drop_or_a_restart() {
        let (content, mut file) = numbered(2 * CHUNK_SIZE + 2000);
        let mut window = FileWindow::new(Vec::new(), &mut file, 2 * CHUNK_SIZE);
        window.read_chunk().expect("read chunk");
        window.drop_before(1000);
        window.read_chunk().expect("read chunk");
        assert_eq!(window.data(), &content[1000..2 * CHUNK_SIZE]);

        window.restart_at(2000).expect("restart");
        assert_eq!(window.data.capacity(), 0);
        window.read_chunk().expect("read chunk");
        assert_eq!(window.data(), &content[2000..2000 + CHUNK_SIZE]);

        window.drop_before(window.end());
        assert_eq!(window.data(), b"");
        window.read_chunk().expect("read chunk");
        assert_eq!(window.data(), &content[2000 + CHUNK_SIZE..]);
    }

    #[test]
    fn taken_bytes_are_all_that_stays_in_memory() {
        let (content, mut file) = numbered(CHUNK_SIZE);
        let mut window = FileWindow::new(Vec::new(), &mut file, 2 * CHUNK_SIZE);
        window.read_chunk().expect("read chunk");
        let taken = window.into_bytes(1000..2000).expect("take bytes");
        assert_eq!(taken, &content[1000..2000]);
        assert!(taken.capacity() < CHUNK_SIZE);
    }
}
