//! The search for the JPEG previews that cameras embed in RAW files.
//!
//! [`extract_raw_largest_preview`] takes the preview with the most pixels, for
//! full-screen display. [`generate_raw_with_preread`] makes a thumbnail of the
//! first one that is large enough and decodes, or else of the largest that does.

use std::{
    cmp::Reverse,
    fs::File,
    io::{self, Seek},
    ops::Range,
    path::Path,
};

use super::{
    Error, MAX_JPEG_SIZE, MAX_RAW_SIZE, Orientation,
    decode::{JpegFrame, MAX_JPEG_PIXELS},
    reorient_bytes, resize_orient_encode,
};
use crate::{
    bounded_read,
    file_window::{CHUNK_SIZE, FileWindow},
    memory_budget::FILE_BODIES,
};

/// Most bytes of a RAW file held while searching it for its full-screen preview.
/// Half of it holds the longest span that is looked for.
const RAW_WINDOW: usize = 2 * MAX_JPEG_SIZE;
const _: () = assert!(
    RAW_WINDOW >= 2 * MAX_JPEG_SIZE,
    "half the window is shorter than the longest span"
);

/// Extract the highest-resolution embedded JPEG preview from a RAW file for
/// full-screen display. Reads the whole file and picks the span with the most
/// pixels, parsed from each candidate's SOF frame header. Byte size is not a
/// reliable proxy for resolution (a more-compressed preview can be larger in
/// pixels yet smaller in bytes), so the scan runs to EOF rather than stopping at
/// the first full-size-class span.
pub(super) fn extract_raw_largest_preview(path: &Path) -> Result<Vec<u8>, Error> {
    let io_error = |source| Error::Io {
        path: path.to_path_buf(),
        source,
    };
    let mut file = File::open(path).map_err(io_error)?;
    let size = bounded_read::size_within(&file, MAX_RAW_SIZE).map_err(io_error)?;
    let orientation = Orientation::read(&mut file);
    file.rewind().map_err(io_error)?;

    FILE_BODIES.with(size, || {
        let mut window = FileWindow::new(Vec::new(), &mut file, RAW_WINDOW);
        let mut scanner = JpegScanner::new();
        while window.read_chunk().map_err(io_error)? {
            scanner.scan(window.data(), window.start());
        }
        let span = scanner
            .largest_by_pixels()
            .ok_or(Error::NoEmbeddedPreview {
                path: path.to_path_buf(),
            })?;
        let jpeg = window.into_bytes(span.range()).map_err(io_error)?;
        match orientation {
            Orientation::Normal => Ok(jpeg),
            _ => reorient_bytes(&jpeg, orientation),
        }
    })
}

/// The frame header of a JPEG, as far as the data read so far tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Header {
    /// The data ends before it.
    Pending,
    Displayable {
        width: u32,
        height: u32,
        /// Bytes from the SOI to the end of what was read of the header.
        header_len: usize,
    },
    /// There is none that can be displayed, whatever comes after the data.
    Unusable,
}

/// Walk the JPEG marker stream to the frame header, which is displayable if it
/// is of a Huffman baseline/extended/progressive frame (SOF0/1/2). The SOF
/// segment is validated the way a conformant decoder does (length against
/// component count, precision, component count), so garbage spans are rejected
/// here rather than at decode time. The walk gives up after
/// [`MAX_HEADER_STEPS`] or [`MAX_HEADER_FILL`]. Expects `data` to start with
/// SOI, which the scanner guarantees by construction.
///
/// RAW files embed their sensor data as JPEG-framed streams too (lossless
/// SOF3, arithmetic-coded variants), and stray `FFD8`/`FFD9` pairs inside
/// compressed data produce garbage spans. The full-screen preview path
/// returns span bytes without decoding them, so the scanner is the only gate.
fn read_header(data: &[u8]) -> Header {
    let mut pos = 2; // past SOI
    let mut fill_left = MAX_HEADER_FILL;
    for _ in 0..MAX_HEADER_STEPS {
        let marker = match data.get(pos..).unwrap_or_default() {
            [] | [0xFF] => return Header::Pending,
            [0xFF, marker, ..] => *marker,
            _ => return Header::Unusable,
        };
        match marker {
            // Fill bytes (0xFF padding before a marker). The last 0xFF of the
            // run starts the marker.
            0xFF => {
                let run = data[pos + 1..]
                    .iter()
                    .take(fill_left + 1)
                    .take_while(|byte| **byte == 0xFF)
                    .count();
                let Some(left) = fill_left.checked_sub(run) else {
                    return Header::Unusable;
                };
                fill_left = left;
                pos += run;
            }
            // SOF layout after the marker: length(2), precision(1),
            // height(2), width(2), component_count(1), then 3 bytes per
            // component.
            //
            // Validate the segment as a conformant decoder would before
            // trusting the dimensions: length must be the fixed 8-byte header
            // plus 3 bytes per component, samples must be 8-bit, and the
            // component count must be displayable (1 gray, 3 YCbCr/RGB, 4
            // CMYK/YCCK). Kept strict on purpose — a stray FFD8..FFD9 span
            // formed inside a RAW's binary data can pass a bare marker walk yet
            // declare garbage dimensions that outscore the real preview, then
            // fail in the renderer. Do not relax.
            0xC0..=0xC2 => {
                let Some(&[l0, l1, precision, h0, h1, w0, w1, components]) =
                    data[pos + 2..].first_chunk()
                else {
                    return Header::Pending;
                };
                let length = u16::from_be_bytes([l0, l1]);
                if precision != 8
                    || !matches!(components, 1 | 3 | 4)
                    || usize::from(length) != 8 + 3 * usize::from(components)
                {
                    return Header::Unusable;
                }
                return Header::Displayable {
                    width: u16::from_be_bytes([w0, w1]).into(),
                    height: u16::from_be_bytes([h0, h1]).into(),
                    header_len: pos + 10,
                };
            }
            // Lossless (C3, C7, CF), hierarchical (C5, C6, CD, CE),
            // arithmetic (C9..CB), and DAC (CC) frames are undecodable
            // downstream; a second SOI, or SOS or EOI before any SOF, is
            // malformed. C4 (DHT) and C8 (reserved) sit inside the C0-CF block
            // but are ordinary length segments, not frame markers.
            //
            // 00 and 02..BF are not markers: a decoder looks for the next one
            // from there or gives up, so what a skipped segment would lead to
            // is not the frame it decodes.
            0x00 | 0x02..=0xBF | 0xC3 | 0xC5..=0xC7 | 0xC9..=0xCF | 0xD8..=0xDA => {
                return Header::Unusable;
            }
            // Standalone markers (no length segment).
            0x01 | 0xD0..=0xD7 => pos += 2,
            _ => {
                let Some(length) = data[pos + 2..].first_chunk() else {
                    return Header::Pending;
                };
                pos += 2 + usize::from(u16::from_be_bytes(*length));
            }
        }
    }
    Header::Unusable
}

/// A completed JPEG stream (SOI through EOI) found inside a scanned buffer,
/// as byte offsets into that buffer, with the pixel dimensions its frame
/// header declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    start: usize,
    len: usize,
    width: u32,
    height: u32,
}

impl Span {
    const fn range(self) -> Range<usize> {
        self.start..self.start + self.len
    }

    fn pixels(self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }
}

/// Most markers and runs of fill bytes read in search of a frame header, so
/// that the cost of a search is linear in the size of the file. An embedded
/// preview has a few before its frame.
const MAX_HEADER_STEPS: usize = 64;

/// Most fill bytes read in search of a frame header. They need a limit of
/// their own because many headers can lead to the same run.
const MAX_HEADER_FILL: usize = 1024;

/// Most bytes from an SOI to the end of its frame header: each step reads at
/// most a marker and the longest segment.
const MAX_HEADER_SIZE: usize = 2 + MAX_HEADER_STEPS * (2 + 65_535) + MAX_HEADER_FILL;

/// Most spans kept from one file, and most decoded in search of one that
/// works. A RAW file embeds a handful of previews; the image tiles of a lossy
/// DNG are JPEGs as well, but smaller than its previews.
const MAX_SPANS: usize = 16;

/// Most pixels decoded from one file in search of a span that works. Each
/// failed attempt can take as long as a whole decode. Leaves room for the
/// largest JPEG after a damaged one of the same size.
const MAX_ATTEMPTED_PIXELS: u64 = 2 * MAX_JPEG_PIXELS as u64;

/// Most SOIs kept waiting for their EOI. Stray ones inside sensor data are
/// about one per 64 KB.
const MAX_OPEN_SOIS: usize = 64 * 1024;

/// An SOI that hasn't found its EOI yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OpenSoi {
    pos: usize,
    header: Header,
}

/// Incremental JPEG span scanner. Tracks open SOI markers across multiple `scan()` calls
/// so that [`PreviewSearch`] only scans newly-read bytes each iteration.
struct JpegScanner {
    /// Byte offset to resume scanning from.
    offset: usize,
    /// Oldest first.
    open_sois: Vec<OpenSoi>,
    /// Offset of the oldest byte that the next [`Self::scan`] needs.
    needed_from: usize,
    /// Completed spans.
    spans: Vec<Span>,
    /// Longest span to keep, in bytes.
    max_span: usize,
}

impl JpegScanner {
    const fn new() -> Self {
        Self {
            offset: 0,
            open_sois: Vec::new(),
            needed_from: 0,
            spans: Vec::new(),
            max_span: MAX_JPEG_SIZE,
        }
    }

    /// Scan `data`, the bytes of the file from `start` on, for new JPEG markers,
    /// updating internal state.
    ///
    /// Each call brings more of the file, and may leave out what lies before
    /// `needed_from`; scanning stops one byte short of the end (`end = len - 1`)
    /// and resumes there next call, so a marker pair straddling a chunk boundary
    /// (`0xFF` last, `0xD8`/`0xD9` first) is caught once the following byte
    /// arrives.
    ///
    /// Keeps the [`MAX_SPANS`] spans with the most pixels. At
    /// [`MAX_OPEN_SOIS`] open SOIs it forgets the older half. Ignores a span over
    /// `max_span`.
    fn scan(&mut self, data: &[u8], start: usize) {
        let end = (start + data.len()).saturating_sub(1);
        let resume = self.offset;
        if end <= resume {
            // Data that was scanned before, read again.
            return;
        }
        for i in memchr::memchr_iter(0xFF, &data[resume - start..end - start]) {
            let pos = resume + i;
            match data[pos + 1 - start] {
                0xD8 => {
                    if self.open_sois.len() == MAX_OPEN_SOIS {
                        self.open_sois.drain(..MAX_OPEN_SOIS.div_ceil(2));
                    }
                    self.open_sois.push(OpenSoi {
                        pos,
                        header: Header::Pending,
                    });
                }
                0xD9 => {
                    let eoi_end = pos + 2;
                    if let Some(soi) = self.open_sois.pop() {
                        let len = eoi_end - soi.pos;
                        if !(101..=self.max_span).contains(&len) {
                            continue;
                        }
                        let header = match soi.header {
                            Header::Pending => read_header(&data[soi.pos - start..eoi_end - start]),
                            header => header,
                        };
                        if let Header::Displayable {
                            width,
                            height,
                            header_len,
                        } = header
                            && header_len <= len
                        {
                            self.keep(Span {
                                start: soi.pos,
                                len,
                                width,
                                height,
                            });
                        }
                    }
                }
                _ => {}
            }
        }
        self.offset = end;

        // Read the headers that are complete, so that their data can be dropped.
        // Those of the SOIs further back already are.
        self.needed_from = end;
        for soi in self
            .open_sois
            .iter_mut()
            .rev()
            .take_while(|soi| soi.pos + MAX_HEADER_SIZE > resume)
        {
            if soi.header == Header::Pending {
                soi.header = read_header(&data[soi.pos - start..]);
                if soi.header == Header::Pending {
                    self.needed_from = soi.pos;
                }
            }
        }
    }

    /// Offset of the oldest byte that is part of a possible preview, or that the
    /// next [`Self::scan`] needs. Sensor data has next to no other SOI with a
    /// displayable frame header.
    fn wanted_from(&self) -> usize {
        self.open_sois
            .iter()
            .find(|soi| matches!(soi.header, Header::Displayable { .. }))
            .map_or(self.needed_from, |soi| soi.pos.min(self.needed_from))
    }

    fn keep(&mut self, span: Span) {
        self.spans.push(span);
        if self.spans.len() > MAX_SPANS {
            let (smallest, _) = self
                .spans
                .iter()
                .enumerate()
                .min_by_key(|(_, kept)| kept.pixels())
                .expect("no spans to drop one from");
            self.spans.remove(smallest);
        }
    }

    /// Return the first not-yet-attempted completed span whose pixel dimensions
    /// suffice for a `size`-pixel thumbnail (longest side >= `size`).
    /// `attempted` holds the spans already tried, so an incremental read tries
    /// each qualifying span at most once.
    ///
    /// The gate is pixels, not byte length: a heavily compressed preview can be
    /// a few tens of KB yet full thumbnail resolution, and rejecting it would
    /// force continuation reads deep into the file.
    fn next_preview_span(&self, size: u32, attempted: &[Span]) -> Option<Span> {
        self.spans
            .iter()
            .find(|span| !attempted.contains(span) && span.width.max(span.height) >= size)
            .copied()
    }

    fn largest_by_pixels(&self) -> Option<Span> {
        self.spans.iter().max_by_key(|span| span.pixels()).copied()
    }

    /// Return the spans sorted largest-in-pixels first, so fallback decoding
    /// tries the best candidate before lesser ones.
    fn sorted_spans(&self) -> Vec<Span> {
        let mut spans = self.spans.clone();
        spans.sort_by_key(|span| Reverse(span.pixels()));
        spans
    }
}

/// Most bytes of a RAW file that a search for its thumbnail holds as it reads
/// on. It drops what is not part of a possible preview, so this is room for one
/// of those: the largest are about 30 MB. A longer one is read again, into
/// memory of its own.
const SEARCH_WINDOW: usize = 64 * 1024 * 1024;
const _: () = assert!(
    SEARCH_WINDOW >= MAX_HEADER_SIZE + 1 + CHUNK_SIZE && SEARCH_WINDOW >= 2 * CHUNK_SIZE,
    "a frame header does not fit in the window"
);

/// The search for a decodable preview in a RAW file. Uses incremental JPEG
/// scanning to avoid re-scanning already-processed bytes.
///
/// Each qualifying span is decoded at most once: a span that fails to decode is
/// skipped on every later chunk and in the final pass. The last decode error is
/// kept so the caller surfaces the real cause.
struct PreviewSearch<'a> {
    path: &'a Path,
    window: FileWindow<'a>,
    orientation: Orientation,
    size: u32,
    scanner: JpegScanner,
    attempted: Vec<Span>,
    /// What is left of [`MAX_ATTEMPTED_PIXELS`].
    pixels_left: u64,
    last_error: Option<Error>,
}

/// Where a [`PreviewSearch`] stops.
enum Stop {
    Finished(Result<Vec<u8>, Error>),
    /// The next span to try is longer than what the window holds of it, and
    /// needs memory of its own.
    NeedsSpan(Span),
}

impl<'a> PreviewSearch<'a> {
    const fn new(
        path: &'a Path,
        window: FileWindow<'a>,
        orientation: Orientation,
        size: u32,
    ) -> Self {
        Self {
            path,
            window,
            orientation,
            size,
            scanner: JpegScanner::new(),
            attempted: Vec::new(),
            pixels_left: MAX_ATTEMPTED_PIXELS,
            last_error: None,
        }
    }

    fn io_error(&self, source: io::Error) -> Error {
        Error::Io {
            path: self.path.to_path_buf(),
            source,
        }
    }

    fn attempt(&mut self, span: Span) -> Option<Vec<u8>> {
        self.attempted.push(span);
        self.thumbnail_of(span)
            .map_err(|e| self.last_error = Some(e))
            .ok()
    }

    fn thumbnail_of(&mut self, span: Span) -> Result<Vec<u8>, Error> {
        let path = self.path;
        let jpeg = self
            .window
            .bytes(span.range())
            .map_err(|source| Error::Io {
                path: path.to_path_buf(),
                source,
            })?;
        let frame = JpegFrame::open(jpeg)?;
        let pixels = frame.pixels();
        self.pixels_left = self
            .pixels_left
            .checked_sub(pixels)
            .ok_or(Error::TooManyPixels {
                pixels,
                limit: MAX_ATTEMPTED_PIXELS,
            })?;
        let img = frame.decode_scaled(self.size)?;
        resize_orient_encode(img, self.orientation, self.size)
    }

    /// Try `span` if the window holds it. `None` if it does not decode.
    fn attempt_held(&mut self, span: Span) -> Option<Stop> {
        if !self.window.holds(&span.range()) {
            return Some(Stop::NeedsSpan(span));
        }
        let thumbnail = self.attempt(span)?;
        Some(Stop::Finished(Ok(thumbnail)))
    }

    /// Scan what was read since the last call, and try the new spans that are
    /// large enough for the thumbnail.
    fn try_new_spans(&mut self) -> Option<Stop> {
        self.scanner.scan(self.window.data(), self.window.start());
        while self.attempted.len() < MAX_SPANS
            && let Some(span) = self.scanner.next_preview_span(self.size, &self.attempted)
        {
            if let Some(stop) = self.attempt_held(span) {
                return Some(stop);
            }
        }
        None
    }

    /// Read on, trying the new spans after each chunk, and the others once the
    /// file ends.
    fn read_on(&mut self) -> Stop {
        if let Err(source) = self.window.reserve_all() {
            return Stop::Finished(Err(self.io_error(source)));
        }
        loop {
            if let Some(stop) = self.try_new_spans() {
                return stop;
            }
            if self.attempted.len() == MAX_SPANS {
                return self.finish();
            }
            // The window drops the start of a preview too long for it by itself.
            let wanted = self.scanner.wanted_from().max(self.window.start());
            self.window.drop_before(wanted);
            match self.window.read_chunk() {
                Ok(true) => {}
                Ok(false) => return self.finish(),
                Err(source) => return Stop::Finished(Err(self.io_error(source))),
            }
        }
    }

    /// Run `work` with `bytes` of [`FILE_BODIES`], and release the window before
    /// giving them back: a thread that waits for more must not hold any. The next
    /// [`Self::read_on`] reads what it needs of the window again.
    fn with_memory<T>(
        &mut self,
        bytes: usize,
        work: impl FnOnce(&mut Self) -> T,
    ) -> Result<T, Error> {
        FILE_BODIES.with(bytes, || {
            let result = work(self);
            self.window
                .restart_at(self.scanner.needed_from)
                .map_err(|source| self.io_error(source))?;
            Ok(result)
        })
    }

    /// Final pass: try the spans not yet attempted, best (most pixels) first.
    /// Fails with the last error, so the caller sees what actually went wrong;
    /// [`Error::NoEmbeddedPreview`] is reported only when no candidate span
    /// existed at all.
    fn finish(&mut self) -> Stop {
        for span in self.scanner.sorted_spans() {
            if self.attempted.len() == MAX_SPANS {
                break;
            }
            if !self.attempted.contains(&span)
                && let Some(stop) = self.attempt_held(span)
            {
                return stop;
            }
        }
        Stop::Finished(Err(self.last_error.take().unwrap_or(
            Error::NoEmbeddedPreview {
                path: self.path.to_path_buf(),
            },
        )))
    }
}

/// Generate a RAW thumbnail from the pre-read head, continuing to read from
/// `file` until a decodable embedded preview is found, with the memory for that
/// taken from [`FILE_BODIES`].
pub(crate) fn generate_raw_with_preread(
    head: Vec<u8>,
    file: &mut File,
    orientation: Orientation,
    size: u32,
    path: &Path,
) -> Result<Vec<u8>, Error> {
    let io_error = |source| Error::Io {
        path: path.to_path_buf(),
        source,
    };
    let file_len = file.metadata().map_err(io_error)?.len();
    let read = head.len() as u64;
    let window = FileWindow::new(head, file, SEARCH_WINDOW);
    let mut search = PreviewSearch::new(path, window, orientation, size);
    let mut stop = search.try_new_spans();
    if stop.is_none() && (read >= file_len || file_len > MAX_RAW_SIZE) {
        if file_len > MAX_RAW_SIZE {
            search.last_error = Some(io_error(bounded_read::too_large(file_len, MAX_RAW_SIZE)));
        }
        stop = Some(search.finish());
    }

    let window_len = usize::try_from(file_len).map_or(SEARCH_WINDOW, |len| len.min(SEARCH_WINDOW));
    loop {
        match stop {
            Some(Stop::Finished(result)) => return result,
            Some(Stop::NeedsSpan(span)) => {
                let thumbnail = search.with_memory(span.len, |search| search.attempt(span))?;
                if let Some(thumbnail) = thumbnail {
                    return Ok(thumbnail);
                }
            }
            None => {}
        }
        stop = Some(search.with_memory(window_len, PreviewSearch::read_on)?);
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::{
        fs,
        io::{Read, Write},
        time::{Duration, Instant},
    };

    use super::*;
    use crate::{
        memory_budget::tests::{reservations_of, reserved_by},
        thumbnail::{
            generate_photo_thumbnail, is_jpeg_magic,
            tests::{flat_sequential, progressive_header, real_jpeg, sof_header, temp_file},
        },
    };

    pub(crate) fn displayable_dimensions(data: &[u8]) -> Option<(u32, u32)> {
        match read_header(data) {
            Header::Displayable { width, height, .. } => Some((width, height)),
            Header::Pending | Header::Unusable => None,
        }
    }

    /// A minimal SOF0 frame header (baseline, 8-bit, one component) carrying
    /// `width` x `height`. `displayable_dimensions` reads the dimensions from
    /// this segment.
    fn sof0(width: u16, height: u16) -> Vec<u8> {
        let mut seg = vec![0xFF, 0xC0, 0x00, 0x0B, 0x08];
        seg.extend_from_slice(&height.to_be_bytes());
        seg.extend_from_slice(&width.to_be_bytes());
        seg.extend_from_slice(&[0x01, 0x00, 0x00, 0x00]);
        seg
    }

    /// Byte sequence that passes the scanner's filters: SOI, an APP0 padding
    /// segment of `pad` zero bytes (no stray 0xFF), an SOF0 frame header
    /// carrying `width` x `height`, then EOI.
    fn jpeg_with_dimensions(width: u16, height: u16, pad: usize) -> Vec<u8> {
        let app0_len = u16::try_from(pad + 2).expect("padding fits a JPEG segment length");
        let mut data = vec![0xFF, 0xD8, 0xFF, 0xE0];
        data.extend_from_slice(&app0_len.to_be_bytes());
        data.extend(std::iter::repeat_n(0x00, pad));
        data.extend(sof0(width, height));
        data.extend_from_slice(&[0xFF, 0xD9]);
        data
    }

    /// A well-formed span comfortably over the scanner's 100-byte floor.
    fn minimal_jpeg() -> Vec<u8> {
        jpeg_with_dimensions(64, 48, 0x60)
    }

    /// Shorthand [`Span`] constructor for assertions.
    const fn span(start: usize, len: usize, (width, height): (u32, u32)) -> Span {
        Span {
            start,
            len,
            width,
            height,
        }
    }

    #[test]
    fn scan_finds_span_in_single_pass() {
        let jpeg = minimal_jpeg();
        let mut scanner = JpegScanner::new();
        scanner.scan(&jpeg, 0);
        assert_eq!(scanner.spans, vec![span(0, jpeg.len(), (64, 48))]);
    }

    #[test]
    fn scan_catches_eoi_split_across_chunk_boundary() {
        let jpeg = minimal_jpeg();
        let split = jpeg.len() - 1; // 0xFF of EOI lands at the chunk edge.

        let mut scanner = JpegScanner::new();
        // First chunk withholds the trailing 0xD9; scan leaves the final 0xFF
        // unscanned, so no span completes yet.
        scanner.scan(&jpeg[..split], 0);
        assert_eq!(scanner.spans, Vec::<Span>::new());
        assert_eq!(scanner.open_sois.len(), 1);

        // Growing buffer delivers the 0xD9; the split EOI is now recognized.
        scanner.scan(&jpeg, 0);
        assert_eq!(scanner.spans, vec![span(0, jpeg.len(), (64, 48))]);
    }

    #[test]
    fn scan_rejects_span_with_undecodable_frame_header() {
        // A false span as found inside NEF raw sensor data: a stray SOI
        // immediately followed by a DAC marker (0xCC), closed by a stray EOI.
        let mut data = vec![0xFF, 0xD8, 0xFF, 0xCC];
        data.extend(std::iter::repeat_n(0x00, 100));
        data.extend_from_slice(&[0xFF, 0xD9]);

        let mut scanner = JpegScanner::new();
        scanner.scan(&data, 0);
        assert_eq!(scanner.spans, Vec::<Span>::new());
    }

    #[test]
    fn scan_accepts_span_with_dht_before_frame_header() {
        // C4 (DHT) sits inside the C0-CF block but is a length segment, not a
        // frame marker; the walk must skip it and accept the SOF0 behind it.
        let mut data = vec![0xFF, 0xD8, 0xFF, 0xC4, 0x00, 0x62];
        data.extend(std::iter::repeat_n(0x00, 0x60));
        data.extend(sof0(64, 48));
        data.extend_from_slice(&[0xFF, 0xD9]);

        let mut scanner = JpegScanner::new();
        scanner.scan(&data, 0);
        assert_eq!(scanner.spans, vec![span(0, data.len(), (64, 48))]);
    }

    #[test]
    fn displayable_dimensions_reads_sof_frame_size() {
        let jpeg = jpeg_with_dimensions(1920, 1280, 0x60);
        assert_eq!(displayable_dimensions(&jpeg), Some((1920, 1280)));
    }

    #[test]
    fn largest_by_pixels_prefers_resolution_over_byte_size() {
        // A byte-heavy low-res preview followed by a byte-light high-res one.
        // Selection must go by pixel count, not span length.
        let low_res = jpeg_with_dimensions(160, 120, 4000);
        let high_res = jpeg_with_dimensions(2000, 1500, 0x60);
        assert!(
            high_res.len() < low_res.len(),
            "high-res span must be smaller in bytes for this test to be meaningful"
        );

        let mut data = low_res;
        let high_start = data.len();
        data.extend_from_slice(&high_res);

        let mut scanner = JpegScanner::new();
        scanner.scan(&data, 0);
        assert_eq!(scanner.spans.len(), 2);
        assert_eq!(
            scanner.largest_by_pixels(),
            Some(span(high_start, high_res.len(), (2000, 1500)))
        );
    }

    #[test]
    fn displayable_dimensions_rejects_sof_length_inconsistent_with_components() {
        // The reported NEF failure class: a stray SOF whose length field (here
        // 12) doesn't equal 8 + 3 * component_count (8 + 3*1 = 11). A real
        // decoder rejects it, so the gate must too — otherwise the bogus span
        // outscores the genuine preview on its garbage dimensions.
        let data = [vec![0xFF, 0xD8], sof_header(12, 8, 100, 100, 1)].concat();
        assert_eq!(displayable_dimensions(&data), None);
    }

    #[test]
    fn displayable_dimensions_rejects_bad_precision_and_component_count() {
        // 12-bit precision: length 8 + 3*1 = 11 is self-consistent, but the
        // decode pipeline only handles 8-bit samples.
        let bad_precision = [vec![0xFF, 0xD8], sof_header(11, 12, 100, 100, 1)].concat();
        assert_eq!(displayable_dimensions(&bad_precision), None);

        // 189 components (0xBD) — the garbage count from the reported error;
        // outside the displayable set {1, 3, 4}. Length is consistent
        // (8 + 3*189 = 575) so only the component count is at fault.
        let bad_components = [vec![0xFF, 0xD8], sof_header(575, 8, 100, 100, 189)].concat();
        assert_eq!(displayable_dimensions(&bad_components), None);
    }

    #[test]
    fn displayable_dimensions_accepts_three_component_sof() {
        // A well-formed YCbCr frame (3 components, length 8 + 3*3 = 17, 8-bit):
        // the gate must still accept it, guarding against over-tightening.
        let data = [vec![0xFF, 0xD8], sof_header(17, 8, 1920, 1280, 3)].concat();
        assert_eq!(displayable_dimensions(&data), Some((1920, 1280)));
    }

    #[test]
    fn scan_excludes_bogus_span_so_selector_returns_genuine_preview() {
        // End-to-end reproduction of the reported bug: a genuine embedded
        // preview plus a bogus span whose fake SOF declares enormous
        // dimensions. Before the gate validated the SOF segment, the bogus
        // span was admitted and outscored the real preview on pixel count;
        // now it never enters the candidate set.
        let genuine = jpeg_with_dimensions(1024, 768, 0x60);

        // Bogus span: SOI, a malformed SOF claiming 9000x9000 with the reported
        // garbage length/component count, zero padding to clear the 100-byte
        // floor, then EOI.
        let mut bogus = vec![0xFF, 0xD8];
        bogus.extend(sof_header(0xBDC8, 8, 9000, 9000, 0xBD));
        bogus.extend(std::iter::repeat_n(0x00, 100));
        bogus.extend_from_slice(&[0xFF, 0xD9]);

        let mut data = bogus;
        let genuine_start = data.len();
        data.extend_from_slice(&genuine);

        let mut scanner = JpegScanner::new();
        scanner.scan(&data, 0);
        assert_eq!(
            scanner.spans,
            vec![span(genuine_start, genuine.len(), (1024, 768))],
            "only the genuine preview should be admitted as a candidate"
        );
        assert_eq!(
            scanner.largest_by_pixels(),
            Some(span(genuine_start, genuine.len(), (1024, 768)))
        );
    }

    #[test]
    fn next_preview_span_gates_on_pixels_not_bytes() {
        // A byte-heavy span below the requested size followed by a byte-light
        // span at full thumbnail resolution, the shape of a heavily compressed
        // RAW preview.
        let small = jpeg_with_dimensions(160, 120, 4000);
        let large = jpeg_with_dimensions(1620, 1080, 0x60);
        assert!(
            large.len() < small.len(),
            "the qualifying span must be the smaller one in bytes for this test to be meaningful"
        );

        let mut data = small;
        let large_start = data.len();
        data.extend_from_slice(&large);

        let mut scanner = JpegScanner::new();
        scanner.scan(&data, 0);
        assert_eq!(
            scanner.next_preview_span(512, &[]),
            Some(span(large_start, large.len(), (1620, 1080))),
            "the low-res span is skipped, the byte-light high-res one accepted"
        );
    }

    #[test]
    fn next_preview_span_skips_already_attempted_spans() {
        let first = jpeg_with_dimensions(1024, 768, 0x60);
        let second = jpeg_with_dimensions(1600, 1200, 0x60);

        let mut data = first.clone();
        let second_start = data.len();
        data.extend_from_slice(&second);

        let mut scanner = JpegScanner::new();
        scanner.scan(&data, 0);

        assert_eq!(
            scanner.next_preview_span(512, &[]),
            Some(span(0, first.len(), (1024, 768))),
            "the first qualifying span is offered when nothing has been tried"
        );
        assert_eq!(
            scanner.next_preview_span(512, &[span(0, first.len(), (1024, 768))]),
            Some(span(second_start, second.len(), (1600, 1200))),
            "a failed span is skipped, the next qualifying one is offered"
        );
        assert_eq!(
            scanner.next_preview_span(
                512,
                &[
                    span(0, first.len(), (1024, 768)),
                    span(second_start, second.len(), (1600, 1200))
                ]
            ),
            None,
            "no qualifying span remains once both have been attempted"
        );
    }

    #[test]
    fn next_preview_span_boundary_is_longest_side() {
        let jpeg = jpeg_with_dimensions(512, 340, 0x60);
        let mut scanner = JpegScanner::new();
        scanner.scan(&jpeg, 0);

        assert_eq!(
            scanner.next_preview_span(512, &[]),
            Some(span(0, jpeg.len(), (512, 340))),
            "a span whose longest side equals the requested size qualifies"
        );
        assert_eq!(
            scanner.next_preview_span(513, &[]),
            None,
            "one pixel short on the longest side does not"
        );
    }

    #[test]
    fn scan_time_is_linear_in_the_marker_count() {
        const DEPTH: usize = 512 * 1024;
        let mut data = [0xFF, 0xD8].repeat(DEPTH);
        data.extend([0xFF, 0xD9].repeat(DEPTH));

        let start = Instant::now();
        let mut scanner = JpegScanner::new();
        scanner.scan(&data, 0);
        assert_eq!(scanner.spans, Vec::<Span>::new());
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn scan_keeps_a_preview_nested_in_stray_sois() {
        let jpeg = minimal_jpeg();
        let strays = MAX_OPEN_SOIS + 1;
        let mut data = [0xFF, 0xD8].repeat(strays);
        data.extend_from_slice(&jpeg);

        let mut scanner = JpegScanner::new();
        scanner.scan(&data, 0);
        assert_eq!(scanner.spans, vec![span(2 * strays, jpeg.len(), (64, 48))]);
        assert!(scanner.open_sois.len() <= MAX_OPEN_SOIS);
    }

    #[test]
    fn scan_keeps_a_bounded_number_of_spans() {
        let mut scanner = JpegScanner::new();
        scanner.scan(&minimal_jpeg().repeat(MAX_SPANS + 1), 0);
        assert_eq!(scanner.spans.len(), MAX_SPANS);
    }

    #[test]
    fn scan_keeps_a_preview_behind_many_smaller_spans() {
        let mut data = minimal_jpeg().repeat(MAX_SPANS + 1);
        let start = data.len();
        let preview = jpeg_with_dimensions(1620, 1080, 0x60);
        data.extend_from_slice(&preview);
        data.extend(minimal_jpeg());

        let mut scanner = JpegScanner::new();
        scanner.scan(&data, 0);
        assert_eq!(
            scanner.largest_by_pixels(),
            Some(span(start, preview.len(), (1620, 1080)))
        );
    }

    #[test]
    fn displayable_dimensions_stops_at_a_second_soi() {
        let data = [vec![0xFF, 0xD8, 0xFF, 0xD8], sof0(64, 48)].concat();
        assert_eq!(displayable_dimensions(&data), None);
    }

    #[test]
    fn displayable_dimensions_rejects_reserved_markers() {
        for marker in [0x00, 0x02, 0xBF] {
            let data = [vec![0xFF, 0xD8, 0xFF, marker, 0, 2], sof0(64, 48)].concat();
            assert_eq!(displayable_dimensions(&data), None, "{marker:02X}");
        }
    }

    #[test]
    fn displayable_dimensions_bounds_the_header_walk() {
        let behind = |padding: Vec<u8>| {
            displayable_dimensions(&[vec![0xFF, 0xD8], padding, sof0(64, 48)].concat())
        };
        let frame = Some((64, 48));
        let segment = [0xFF, 0xE0, 0, 2];
        assert_eq!(behind(segment.repeat(MAX_HEADER_STEPS - 1)), frame);
        assert_eq!(behind(segment.repeat(MAX_HEADER_STEPS)), None);
        assert_eq!(behind(vec![0xFF; MAX_HEADER_FILL]), frame);
        assert_eq!(behind(vec![0xFF; MAX_HEADER_FILL + 1]), None);
        // The limit on fill bytes is for all runs together.
        let half = [vec![0xFF; MAX_HEADER_FILL.div_ceil(2)], segment.to_vec()].concat();
        assert_eq!(behind(half.repeat(2)), frame);
        assert_eq!(behind(half.repeat(3)), None);
    }

    #[test]
    fn oversized_raw_uses_the_preview_in_its_head() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("IMG_0001.NEF");
        let mut file = File::create_new(&path).expect("create fixture");
        file.set_len(MAX_RAW_SIZE + 1).expect("extend fixture");

        for (width, height) in [(640, 480), (160, 120)] {
            let head = real_jpeg(width, height);
            generate_raw_with_preread(head, &mut file, Orientation::Normal, 256, &path)
                .expect("decode the preview in the head");
        }
    }

    #[test]
    fn oversized_raw_without_a_preview_in_its_head_is_not_read_through() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("IMG_0001.NEF");
        let mut file = File::create_new(&path).expect("create fixture");
        file.set_len(MAX_RAW_SIZE + 1).expect("extend fixture");

        let error =
            generate_raw_with_preread(Vec::new(), &mut file, Orientation::Normal, 256, &path)
                .expect_err("search an oversized file");
        assert!(matches!(error, Error::Io { .. }), "{error}");
    }

    #[test]
    fn preread_decodes_a_bounded_number_of_spans() {
        // The head uses up half of the attempts, and the rest of the file holds
        // more damaged spans than are left before a good one.
        let head = jpeg_with_dimensions(800, 600, 0x60).repeat(MAX_SPANS.div_ceil(2));
        let mut file_bytes = head.clone();
        file_bytes.extend(jpeg_with_dimensions(1600, 1200, 0x60).repeat(MAX_SPANS - 1));
        file_bytes.extend(real_jpeg(1700, 1300));
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("shot.nef");
        fs::write(&path, &file_bytes).expect("write raw fixture");
        let mut file = File::open(&path).expect("open raw fixture");
        let mut preread = vec![0; head.len()];
        file.read_exact(&mut preread).expect("read preread head");

        generate_raw_with_preread(preread, &mut file, Orientation::Normal, 256, &path)
            .expect_err("give up after too many damaged spans");
    }

    #[test]
    fn preread_skips_corrupt_qualifying_span_for_a_good_one() {
        // A corrupt-but-displayable span (valid SOF header, no decodable
        // entropy) qualifies on pixels but fails to decode; a genuine preview
        // follows it.
        let bad = jpeg_with_dimensions(1600, 1200, 0x60);
        let good = real_jpeg(640, 480);

        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("shot.nef");
        let mut file_bytes = bad.clone();
        file_bytes.extend_from_slice(&good);
        fs::write(&path, &file_bytes).expect("write raw fixture");

        // The preread holds only the bad span, so the good one arrives through
        // a continuation read.
        let mut file = File::open(&path).expect("open raw fixture");
        let mut preread = vec![0u8; bad.len()];
        file.read_exact(&mut preread).expect("read preread head");

        let thumb = generate_raw_with_preread(preread, &mut file, Orientation::Normal, 256, &path)
            .expect("the genuine preview decodes despite the leading corrupt span");
        assert!(is_jpeg_magic(&thumb), "the generated thumbnail is a JPEG");
    }

    const RAW_PATH: &str = "IMG_0001.NEF";

    /// Generate a thumbnail from a RAW `file`, pre-read up to `head` bytes.
    fn raw_thumbnail(mut file: File, head: usize) -> Result<Vec<u8>, Error> {
        let mut data = vec![0; head];
        file.rewind().expect("rewind raw fixture");
        file.read_exact(&mut data).expect("read head");
        let path = Path::new(RAW_PATH);
        generate_raw_with_preread(data, &mut file, Orientation::Normal, 256, path)
    }

    #[test]
    fn raw_reserves_memory_only_to_read_past_its_head() {
        let raw = [real_jpeg(640, 480), vec![0; 1000]].concat();
        for (head, bytes) in [(10, raw.len()), (raw.len() - 1000, 0)] {
            let (thumbnail, reserved) =
                reserved_by(&FILE_BODIES, || raw_thumbnail(temp_file(&raw), head));
            thumbnail.expect("decode embedded preview");
            assert_eq!(reserved, bytes);
        }
    }

    /// A JPEG of at least `size` bytes, most of them in segments before its frame.
    fn padded(jpeg: &[u8], size: usize) -> Vec<u8> {
        let segment = [vec![0xFF, 0xEF, 0xFF, 0xFF], vec![0; 65_533]].concat();
        let segments = segment.repeat((size - jpeg.len()).div_ceil(segment.len()));
        [&jpeg[..2], &segments, &jpeg[2..]].concat()
    }

    #[test]
    fn raw_reserves_only_a_window_however_late_the_preview_is() {
        for offset in [CHUNK_SIZE, SEARCH_WINDOW + CHUNK_SIZE] {
            let mut file = temp_file(&[]);
            file.set_len(2 * SEARCH_WINDOW as u64)
                .expect("extend raw fixture");
            file.seek(io::SeekFrom::Start(offset as u64 + 1000))
                .and_then(|_| file.write_all(&real_jpeg(640, 480)))
                .expect("write preview");
            let (thumbnail, reserved) = reservations_of(&FILE_BODIES, || raw_thumbnail(file, 10));
            thumbnail.expect("decode embedded preview");
            assert_eq!(reserved, [SEARCH_WINDOW], "preview at {offset}");
        }
    }

    #[test]
    fn raw_search_holds_a_preview_that_comes_in_several_reads() {
        let jpeg = real_jpeg(640, 480);
        let scan = memchr::memmem::rfind(&jpeg, &[0xFF, 0xDA]).expect("find image data");
        let long = [
            &jpeg[..scan],
            &[vec![0xFF, 0xFE, 0xFF, 0xFF], vec![0; 65_533]]
                .concat()
                .repeat(100),
            &jpeg[scan..],
        ]
        .concat();
        assert!(long.len() > 3 * CHUNK_SIZE);
        let raw = [vec![0; 1000], long].concat();
        let (thumbnail, reserved) =
            reservations_of(&FILE_BODIES, || raw_thumbnail(temp_file(&raw), 10));
        thumbnail.expect("decode embedded preview");
        assert_eq!(reserved, [raw.len()], "read the preview again");
    }

    /// `jpeg` made longer than what a search holds, with comments at `at`.
    fn lengthened(mut jpeg: Vec<u8>, at: usize) -> Vec<u8> {
        let comment = [vec![0xFF, 0xFE, 0xFF, 0xFF], vec![0; 65_533]].concat();
        let count = SEARCH_WINDOW.div_ceil(comment.len());
        jpeg.splice(at..at, comment.repeat(count));
        jpeg
    }

    #[test]
    fn raw_search_goes_on_after_a_span_it_did_not_hold() {
        // Both are lengthened after their frame header.
        let small = real_jpeg(640, 480);
        let scan = memchr::memmem::rfind(&small, &[0xFF, 0xDA]).expect("find image data");
        let good = lengthened(small.clone(), scan);
        let no_image = jpeg_with_dimensions(800, 600, 0x60);
        let damaged = lengthened(no_image.clone(), no_image.len() - 2);
        let expected = generate_photo_thumbnail(&small, Orientation::Normal, 256)
            .expect("decode the preview alone");
        let raw = [vec![0; 1000], damaged.clone(), good.clone(), vec![0; 1000]].concat();
        let (thumbnail, reserved) =
            reservations_of(&FILE_BODIES, || raw_thumbnail(temp_file(&raw), 10));
        assert_eq!(thumbnail.expect("decode the good preview"), expected);
        assert_eq!(
            reserved,
            [SEARCH_WINDOW, damaged.len(), SEARCH_WINDOW, good.len()]
        );
    }

    #[test]
    fn raw_search_ends_with_a_small_preview_it_no_longer_holds() {
        let jpeg = real_jpeg(160, 120);
        let raw = [vec![0; 1000], jpeg.clone(), vec![0; 2 * CHUNK_SIZE]].concat();
        let (thumbnail, reserved) =
            reservations_of(&FILE_BODIES, || raw_thumbnail(temp_file(&raw), 10));
        thumbnail.expect("decode the small preview");
        assert_eq!(reserved, [raw.len(), jpeg.len()]);
    }

    #[test]
    fn raw_search_holds_nothing_once_it_gives_its_memory_back() {
        let mut file = temp_file(&[0; 100]);
        file.rewind().expect("rewind");
        let window = FileWindow::new(Vec::new(), &mut file, SEARCH_WINDOW);
        let mut search = PreviewSearch::new(Path::new(RAW_PATH), window, Orientation::Normal, 256);
        let read = search
            .with_memory(100, |search| {
                search.window.read_chunk().expect("read");
                search.window.data().len()
            })
            .expect("release the window");
        assert_eq!(read, 100);
        assert_eq!(search.window.data(), b"");
    }

    #[test]
    fn scan_finds_a_span_wherever_a_read_ends() {
        let app0 = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0, 0];
        let jpeg = [&app0, &minimal_jpeg()[2..]].concat();
        let mut whole = JpegScanner::new();
        whole.scan(&jpeg, 0);
        assert_eq!(whole.spans.len(), 1);
        for end in 1..jpeg.len() {
            let mut scanner = JpegScanner::new();
            scanner.scan(&jpeg[..end], 0);
            scanner.scan(&jpeg, 0);
            assert_eq!(scanner.spans, whole.spans, "first read of {end} bytes");
        }
    }

    #[test]
    fn scan_finds_the_same_spans_whatever_is_dropped() {
        // Headers that a chunk ends in, an EOI inside of a header, which leaves
        // its SOI without a frame, and spans within and across others.
        let thumbnail = minimal_jpeg();
        let mut cut_header = padded(&jpeg_with_dimensions(800, 600, 0x60), 200_000);
        cut_header.splice(100_000..100_002, [0xFF, 0xD9]);
        let mut nested = padded(&jpeg_with_dimensions(1600, 1200, 0x60), 300_000);
        nested.splice(80_000..80_000 + thumbnail.len(), thumbnail.clone());
        let data = [
            vec![0xFF, 0xD8, 0],
            nested,
            cut_header,
            vec![0xFF, 0xD8, 0xFF, 0xCC],
            padded(&thumbnail, 140_000),
            thumbnail,
            vec![0xFF; 5000],
            vec![0xFF, 0xD9, 0xFF, 0xD9, 0],
        ]
        .concat();
        let mut whole = JpegScanner::new();
        whole.scan(&data, 0);
        assert_eq!(whole.spans.len(), 4);

        for chunk in [1000, 4096, 65_537, 150_000] {
            let mut scanner = JpegScanner::new();
            let mut most_held = 0;
            for end in (chunk..data.len()).step_by(chunk).chain([data.len()]) {
                let from = scanner.needed_from;
                most_held = most_held.max(end - from);
                scanner.scan(&data[from..end], from);
            }
            assert_eq!(scanner.spans, whole.spans, "chunks of {chunk}");
            assert!(most_held < data.len(), "chunks of {chunk}");
        }
    }

    #[test]
    fn scan_ignores_a_span_over_the_size_limit() {
        let jpeg = minimal_jpeg();
        for (max_span, spans) in [(jpeg.len(), 1), (jpeg.len() - 1, 0)] {
            let mut scanner = JpegScanner::new();
            scanner.max_span = max_span;
            scanner.scan(&jpeg, 0);
            assert_eq!(scanner.spans.len(), spans);
        }
    }

    #[test]
    fn scan_ignores_a_span_over_the_size_of_the_largest_jpeg() {
        let mut scanner = JpegScanner::new();
        // As if it started with the file, whose start is no longer held.
        scanner.open_sois.push(OpenSoi {
            pos: 0,
            header: Header::Displayable {
                width: 64,
                height: 48,
                header_len: 100,
            },
        });
        scanner.offset = MAX_JPEG_SIZE;
        scanner.scan(&[0xFF, 0xD9, 0], MAX_JPEG_SIZE);
        assert_eq!(scanner.spans, []);
    }

    #[test]
    fn scan_goes_on_when_the_start_of_the_file_is_dropped() {
        let jpeg = minimal_jpeg();
        let mut data = vec![0; 1000];
        data.extend_from_slice(&jpeg);

        let mut scanner = JpegScanner::new();
        scanner.scan(&data[..1050], 0);
        scanner.scan(&data[1000..], 1000);
        assert_eq!(scanner.spans, vec![span(1000, jpeg.len(), (64, 48))]);
    }

    #[test]
    fn raw_search_decodes_a_bounded_number_of_pixels() {
        let search = |jpeg: &[u8], pixels_left| {
            let mut file = temp_file(&[]);
            let window = FileWindow::new(jpeg.to_vec(), &mut file, RAW_WINDOW);
            let path = Path::new(RAW_PATH);
            let mut search = PreviewSearch::new(path, window, Orientation::Normal, 256);
            search.pixels_left = pixels_left;
            let found = search.try_new_spans().is_some();
            (found, search.pixels_left)
        };
        let good = real_jpeg(640, 480);
        assert_eq!(search(&good, 640 * 480), (true, 0));
        assert_eq!(search(&good, 640 * 480 - 1), (false, 640 * 480 - 1));

        // A failed decode uses up the pixels of its frame.
        let mut damaged = flat_sequential(640, 480, 1);
        damaged.drain(damaged.len() - 300..damaged.len() - 2);
        assert_eq!(search(&damaged, 1_000_000), (false, 1_000_000 - 640 * 480));

        // A frame that is refused from its header uses none.
        let mut refused = progressive_header(1000, 1000);
        refused.splice(2..2, [vec![0xFF, 0xE0, 0, 98], vec![0; 96]].concat());
        assert_eq!(search(&refused, 1_000_000), (false, 1_000_000));
    }

    #[test]
    fn raw_search_counts_the_pixels_the_decoder_sees() {
        let jpeg = real_jpeg(640, 480);
        let mut file = temp_file(&[]);
        let window = FileWindow::new(jpeg.clone(), &mut file, RAW_WINDOW);
        let path = Path::new(RAW_PATH);
        let mut search = PreviewSearch::new(path, window, Orientation::Normal, 256);
        assert!(search.attempt(span(0, jpeg.len(), (8, 8))).is_some());
        assert_eq!(search.pixels_left, MAX_ATTEMPTED_PIXELS - 640 * 480);
    }
}
