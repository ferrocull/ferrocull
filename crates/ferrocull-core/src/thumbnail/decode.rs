//! Decoding of one image with its memory and time bounded.
//!
//! Every size is read from the header and checked before the pixels are decoded,
//! and the memory for the decode is taken from the budgets that all threads
//! share.

use std::{
    io::{self, BufRead, Read, Seek},
    sync::Arc,
    vec,
};

use image::{
    DynamicImage, ExtendedColorType, ImageDecoder, ImageError, ImageFormat, ImageReader, RgbImage,
    error::{DecodingError, LimitError, LimitErrorKind, UnsupportedError, UnsupportedErrorKind},
};
use sha2::{Digest, Sha256};
use tiff::{
    TiffError,
    decoder::{DecodingSampleType, ifd::Value},
    tags::{SampleFormat, Tag},
};
use zune_jpeg::{JpegDecoder, zune_core::bytestream::ZCursor};

use super::{Error, webp};
use crate::memory_budget::{COEFFICIENTS, PIXELS, Reservation};

/// Most bytes the `image` crate may allocate for the pixels and buffers of one
/// image that is not a TIFF. Its own default.
const MAX_IMAGE_MEMORY: u64 = 512 * 1024 * 1024;

/// Most bytes for the pixels of a TIFF. Photos are exported to it at 16 bits,
/// 6 bytes per pixel, so this is 178 megapixels, over the 151 of the largest
/// cameras. The decoder holds them twice, which fits [`PIXELS`].
const MAX_TIFF_MEMORY: u64 = 1024 * 1024 * 1024;

/// Most pixels along one side of an image. A JPEG has at most 65535, and stitched
/// panoramas a few hundred thousand.
const MAX_SIDE: u32 = 1_000_000;

/// Memory for the metadata of a PNG, which is read before the size of the image
/// is known. The largest color profiles, with tables for several inks, unpack
/// to a few megabytes, and so do text and XMP. A profile over the limit is left
/// out, as it has no part in the pixels. For other metadata over it, the file
/// is opened again with [`FullSize::open_large_png`].
pub(super) const PNG_METADATA_MEMORY: u64 = 16 * 1024 * 1024;

/// Most bytes that the Huffman tables of a WebP can take, with room to spare:
/// the 65536 groups that it can declare were measured at 671 MB with
/// `image-webp` 0.2.5.
const MAX_WEBP_TABLES: u64 = 1024 * 1024 * 1024;

/// Bytes that tell the format of an image.
pub(super) const FORMAT_HEAD_SIZE: u64 = 16;

/// The format of a photo that starts with `head`, whatever its extension says.
/// The `image` crate, as the app builds it, decodes more formats than photos
/// come in, some of them without a limit on memory. WebP has no extension of
/// its own here, but is what many downloads named `.jpg` hold.
fn photo_format(head: &[u8]) -> Result<ImageFormat, Error> {
    match image::guess_format(head)? {
        format @ (ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::Tiff | ImageFormat::WebP) => {
            Ok(format)
        }
        format => Err(Error::NotAPhotoFormat(format)),
    }
}

/// What is kept of the header of a photo when it is checked.
enum TiffHeader {
    NotTiff,
    /// What the decoder of a TIFF read of it.
    Read(Vec<u8>),
    /// The start of it, up to the end of its table at least, for a TIFF that
    /// the `image` crate cannot decode.
    NotDecodable(Vec<u8>),
}

/// The header of the JPEG in a strip or tile, as it was checked.
#[derive(PartialEq, Eq)]
struct StripHeader {
    offset: u64,
    length: usize,
    hash: [u8; 32],
}

/// What is known of a photo before any of it is decoded.
pub(super) struct Checked {
    format: ImageFormat,
    /// Most bytes that the decoder may read, counting again what it reads again.
    max_read: u64,
    /// Bytes that a TIFF decoder allocates for one strip or tile.
    strip_memory: u64,
    /// Bytes in it for a copy of the file: the longest strip, if it is a JPEG.
    strip_copy: u64,
    /// Whether [`is_stored_as_rgb`] is true of a TIFF.
    is_rgb: bool,
    header: TiffHeader,
    /// Those of the JPEGs in a TIFF that were checked, one for each offset and in
    /// order.
    strip_headers: Arc<[StripHeader]>,
    /// Whether a decoder without `max_read` may have the file too, and for a
    /// TIFF, whether one with the default limit of the `image` crate may.
    pub(super) is_safe_as_is: bool,
}

/// Check, before anything is decoded, that `source` is a photo that can be. Its
/// first bytes are in `head`.
pub(super) fn check_format(
    head: &[u8],
    source: &mut (impl BufRead + Seek),
) -> Result<Checked, Error> {
    let format = photo_format(head)?;
    if format == ImageFormat::Tiff {
        return check_tiff(source);
    }
    match format {
        ImageFormat::WebP => webp::check_frame_size(source)?,
        ImageFormat::Png => check_png_chunks(source)?,
        _ => {}
    }
    Ok(Checked {
        format,
        max_read: u64::MAX,
        strip_memory: 0,
        strip_copy: 0,
        is_rgb: false,
        header: TiffHeader::NotTiff,
        strip_headers: Arc::default(),
        is_safe_as_is: true,
    })
}

/// Most chunks in one PNG besides those of image data. Encoders write about
/// ten.
const MAX_PNG_CHUNKS: usize = 65_536;

/// Fail if the PNG in `source` has more than [`MAX_PNG_CHUNKS`]. The decoder
/// keeps each text, however short, in more memory than it counts for it.
fn check_png_chunks(source: &mut (impl BufRead + Seek)) -> Result<(), Error> {
    source
        .seek(io::SeekFrom::Start(8))
        .map_err(ImageError::from)?;
    let mut count = 0;
    let mut header = [0; 8];
    loop {
        match source.read_exact(&mut header) {
            Ok(()) => {}
            // What there is of a file that breaks off may still be decoded.
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(ImageError::from(e).into()),
        }
        let [a, b, c, d, name @ ..] = header;
        match &name {
            b"IEND" => return Ok(()),
            b"IDAT" | b"fdAT" => {}
            _ => {
                count += 1;
                if count > MAX_PNG_CHUNKS {
                    return Err(Error::TooManyPngChunks {
                        limit: MAX_PNG_CHUNKS,
                    });
                }
            }
        }
        // The checksum follows.
        let rest = i64::from(u32::from_be_bytes([a, b, c, d])) + 4;
        source.seek_relative(rest).map_err(ImageError::from)?;
    }
}

/// Most times the size of a TIFF that its strips may add up to. In a valid file
/// they add up to less than the file, even counting for each the tables that
/// JPEG strips share.
const MAX_TIFF_READS: u64 = 8;

/// Bytes that the decoder may read past the end of a strip, the size of its
/// buffer.
const MAX_STRIP_OVERREAD: u64 = 32 * 1024;

/// Most bytes that it may read past the end of all strips together. Enough for
/// 32768 strips, while a photo of 150 megapixels has about 10000 rows, or 2300
/// tiles of 256 pixels.
const MAX_OVERREAD: u64 = 1024 * 1024 * 1024;

/// Most bytes that the strips or tiles of a TIFF may unpack to, with what the
/// decoder leaves out of the image: padding and extra samples. It takes seconds
/// to unpack. A JPEG strip of 8 rows, the fewest there are, counts as 32.
const MAX_UNPACKED: u64 = 4 * MAX_IMAGE_MEMORY;

/// Bytes at the start of a JPEG strip in which its header is looked for. It takes
/// about 600, but a camera JPEG kept whole starts with its metadata.
const STRIP_HEAD_SIZE: u64 = 1024 * 1024;

/// Most values in one of the [`TIFF_LISTS`]: one for each row of a photo of
/// 130,000 rows. The decoder takes 32 bytes for each.
const MAX_TIFF_VALUES: u32 = 131_072;

/// Most bytes of a TIFF to keep of what the decoder reads with the header. All
/// of the [`TIFF_LISTS`] with [`MAX_TIFF_VALUES`] of 8 bytes, and a table of the
/// most entries there are, take 21 MB.
const MAX_TIFF_HEADER: usize = 32 * 1024 * 1024;

/// The tags that the decoder reads with the header, whatever their length.
const TIFF_LISTS: [Tag; 19] = [
    Tag::ImageWidth,
    Tag::ImageLength,
    Tag::BitsPerSample,
    Tag::Compression,
    Tag::PhotometricInterpretation,
    Tag::StripOffsets,
    Tag::SamplesPerPixel,
    Tag::RowsPerStrip,
    Tag::StripByteCounts,
    Tag::PlanarConfiguration,
    Tag::Predictor,
    Tag::TileWidth,
    Tag::TileLength,
    Tag::TileOffsets,
    Tag::TileByteCounts,
    Tag::ExtraSamples,
    Tag::SampleFormat,
    Tag::JPEGTables,
    Tag::ChromaSubsampling,
];

/// Fail if one of the [`TIFF_LISTS`] of the TIFF in `source` is longer than
/// [`MAX_TIFF_VALUES`]. The decoder has read them once it can be asked. Returns
/// what was read, which is what the decoder reads first.
fn check_tiff_lists(source: &mut (impl BufRead + Seek)) -> io::Result<Result<Vec<u8>, Error>> {
    let mut source = Recorded {
        source,
        read: Some(Vec::new()),
    };
    source.rewind()?;
    let mut header = [0; 8];
    source.read_exact(&mut header)?;
    // The format was told by an earlier read. A BigTIFF has another table.
    if !matches!(image::guess_format(&header), Ok(ImageFormat::Tiff)) {
        return Ok(Err(Error::ChangedWhileRead));
    }
    let is_little_endian = header.starts_with(b"II");
    let u16_of = |bytes: [u8; 2]| {
        if is_little_endian {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        }
    };
    let u32_of = |bytes: [u8; 4]| {
        if is_little_endian {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        }
    };
    let [_, _, _, _, offset @ ..] = header;
    source.seek(io::SeekFrom::Start(u32_of(offset).into()))?;
    let mut entries = [0; 2];
    source.read_exact(&mut entries)?;
    for _ in 0..u16_of(entries) {
        let mut entry = [0; 12];
        source.read_exact(&mut entry)?;
        let [t0, t1, _, _, c0, c1, c2, c3, ..] = entry;
        let tag = Tag::from_u16_exhaustive(u16_of([t0, t1]));
        let count = u32_of([c0, c1, c2, c3]);
        if TIFF_LISTS.contains(&tag) && count > MAX_TIFF_VALUES {
            return Ok(Err(Error::TiffListTooLong {
                count,
                limit: MAX_TIFF_VALUES,
            }));
        }
    }
    Ok(Ok(source.read.expect("table not kept")))
}

/// Fail if the strips or tiles of the TIFF in `source` overlap so much that the
/// decoder would read the file over and over, or if they unpack to much more
/// than the image.
fn check_tiff(source: &mut (impl BufRead + Seek)) -> Result<Checked, Error> {
    let table = check_tiff_lists(source).map_err(ImageError::from)??;
    let length = source
        .seek(io::SeekFrom::End(0))
        .map_err(ImageError::from)?;
    source.rewind().map_err(ImageError::from)?;
    let max_read = length.saturating_mul(MAX_TIFF_READS);
    let source = Recorded {
        source: Metered {
            source,
            left: u64::MAX,
            header: table.clone().into_iter(),
            strip_headers: Arc::default(),
            strip: None,
        },
        read: Some(Vec::new()),
    };
    let mut tiff = match tiff::decoder::Decoder::new(source) {
        Ok(tiff) => tiff,
        Err(e) => {
            let error = buffers_error(tiff_error(e), MAX_IMAGE_MEMORY);
            if matches!(error, Error::ChangedWhileRead) {
                return Err(error);
            }
            // The decoder of the image crate is this one, and refuses what this
            // cannot read, with an error of its own.
            return Ok(Checked {
                format: ImageFormat::Tiff,
                max_read,
                strip_memory: 0,
                strip_copy: 0,
                is_rgb: false,
                header: TiffHeader::NotDecodable(table),
                strip_headers: Arc::default(),
                is_safe_as_is: true,
            });
        }
    };
    // The `image` crate refuses floats of 16 bits by a tag that it reads again.
    let is_half_float = tiff
        .image_buffer_layout()
        .is_ok_and(|layout| layout.sample_type == Some(DecodingSampleType::F16));
    let kept = tiff.inner().read.take().expect("header not kept");
    let header = if is_half_float {
        TiffHeader::NotDecodable(kept)
    } else {
        TiffHeader::Read(kept)
    };
    let (width, height) = tiff.dimensions().map_err(tiff_error)?;
    check_sides(width, height)?;
    let color = tiff.colortype();
    // An error, such as of an unknown color type, leaves the file to the `image`
    // crate, which reports it.
    let is_rgb = is_stored_as_rgb(&mut tiff).unwrap_or(false);
    let (strip_width, strip_height) = tiff.chunk_dimensions();
    // The decoder has read these tags too, so an error is one of the source.
    let mut values = |tag| {
        tiff.find_tag_unsigned_vec::<u64>(tag)
            .map(Option::unwrap_or_default)
            .map_err(tiff_error)
    };
    // Fax, LZW, JPEG and PackBits, and uncompressed, which is read up to the size
    // of the image. The others are read to where the compressed data ends,
    // whatever size the strip is said to have.
    let compression = values(Tag::Compression)?;
    let is_size_kept = compression
        .iter()
        .all(|method| matches!(method, 1 | 4 | 5 | 7 | 32_773));
    let offsets = [values(Tag::StripOffsets)?, values(Tag::TileOffsets)?].concat();
    let sizes = [values(Tag::StripByteCounts)?, values(Tag::TileByteCounts)?].concat();

    // The decoder unpacks each row of a tile whole, with what is past the edge
    // of the image, and with the samples that the image leaves out.
    let samples = values(Tag::SamplesPerPixel)?.first().copied().unwrap_or(1);
    let bits = values(Tag::BitsPerSample)?.first().copied().unwrap_or(1);
    let row = |pixels: u64| {
        pixels
            .saturating_mul(samples)
            .saturating_mul(bits)
            .div_ceil(8)
    };
    let strip_row = row(strip_width.into());
    let bytes =
        row(u64::from(width).next_multiple_of(strip_width.into())).saturating_mul(height.into());
    for (size, limit) in [(strip_row, MAX_IMAGE_MEMORY), (bytes, MAX_UNPACKED)] {
        if size > limit {
            return Err(Error::TiffUnpacksTooLarge { bytes: size, limit });
        }
    }

    // The decoder crops the last row of tiles to the image in the first plane
    // only, so the tiles of the others have to end with the image.
    let has_planes = values(Tag::PlanarConfiguration)? == [2] && samples > 1;
    let is_tiled = tiff.get_chunk_type() == tiff::decoder::ChunkType::Tile;
    if has_planes && is_tiled && !height.is_multiple_of(strip_height) {
        return Err(Error::PlanarTiffTiles {
            height,
            tile_height: strip_height,
        });
    }

    // The caller of a preview decodes with the default limit of the `image`
    // crate, for the pixels, the buffer that they are decoded into, and the
    // longest strip. Both have the samples of the color, and no extra ones.
    let color_samples = match color {
        Ok(tiff::ColorType::Gray(_)) => 1 + 1,
        Ok(tiff::ColorType::GrayA(_)) => 2 + 2,
        Ok(tiff::ColorType::RGB(_)) => 3 + 3,
        Ok(tiff::ColorType::RGBA(_)) => 4 + 4,
        // Decoded as it is, and then to RGB.
        Ok(tiff::ColorType::CMYK(_)) => 4 + 3,
        // Refused by the `image` crate.
        _ => 2 * samples,
    };
    let decoded = u64::from(width)
        .saturating_mul(height.into())
        .saturating_mul(color_samples)
        .saturating_mul(bits.div_ceil(8));
    let longest = sizes.iter().max().copied().unwrap_or(0);
    let is_within_default = decoded.saturating_add(longest) <= MAX_IMAGE_MEMORY;

    let is_jpeg = compression == [7];
    let tables = if is_jpeg {
        tiff.find_tag(Tag::JPEGTables)
            .and_then(|tables| tables.map_or_else(|| Ok(Vec::new()), Value::into_u8_vec))
            .map_err(tiff_error)?
    } else {
        Vec::new()
    };
    let shared = tables.len() as u64;
    // A strip said to go past the end is read up to it.
    let read_of = |size: u64| size.min(length) + shared;
    let read = sizes
        .iter()
        .map(|size| read_of(*size))
        .fold(0, u64::saturating_add);
    if read > max_read {
        return Err(Error::TiffStripsTooLarge { read, length });
    }
    let mut strip_memory = strip_row;
    let mut strip_copy = 0;
    let mut strip_headers = Vec::new();
    if is_jpeg {
        // Only a JPEG is copied to memory to be decoded.
        strip_copy = read_of(longest);
        // Some encoders pad a strip to whole blocks.
        let padded = |side: u32| side.checked_next_multiple_of(32).unwrap_or(side);
        let limits = (padded(strip_width), padded(strip_height));
        let mut unpacked = 0;
        strip_headers.reserve_exact(offsets.len().min(sizes.len()));
        for (offset, size) in offsets.iter().zip(&sizes) {
            let (frame, strip_header) =
                check_strip_jpeg(tiff.inner(), *offset, *size, &tables, limits)?;
            strip_headers.push(strip_header);
            unpacked += frame;
            if unpacked > MAX_UNPACKED {
                return Err(Error::TiffUnpacksTooLarge {
                    bytes: unpacked,
                    limit: MAX_UNPACKED,
                });
            }
            // The pixels, and at most 4 bytes for the coefficient of each sample.
            // The buffer of the copy doubles as it grows.
            strip_memory = strip_memory.max(strip_row + 2 * strip_copy + 5 * frame);
        }
        // Strips may share their data, and with it their header.
        strip_headers.sort_unstable_by_key(|strip| strip.offset);
        strip_headers.dedup_by_key(|strip| strip.offset);
    }
    Ok(Checked {
        format: ImageFormat::Tiff,
        max_read: max_read
            .saturating_add((MAX_STRIP_OVERREAD * sizes.len() as u64).min(MAX_OVERREAD)),
        strip_memory,
        strip_copy,
        is_rgb,
        header,
        strip_headers: strip_headers.into(),
        is_safe_as_is: is_size_kept && is_within_default,
    })
}

/// Samples in the JPEG of a strip or tile, which has `size` bytes at `offset` and
/// is completed by `tables`, and its header. Fail if it is larger than `limits`,
/// as it is decoded at its own size, whatever the size of the strip.
fn check_strip_jpeg(
    source: &mut (impl Read + Seek),
    offset: u64,
    size: u64,
    tables: &[u8],
    limits: (u32, u32),
) -> Result<(u64, StripHeader), Error> {
    source
        .seek(io::SeekFrom::Start(offset))
        .map_err(ImageError::from)?;
    let mut strip = Vec::new();
    source
        .take(size.min(STRIP_HEAD_SIZE))
        .read_to_end(&mut strip)
        .map_err(ImageError::from)?;
    // Put together as the decoder does: the tables without their end marker, and
    // the strip without its start marker.
    let joined;
    let (jpeg, strip_start, left_out) = match tables {
        [shared @ .., _, _] => {
            let left_out = strip.len().min(2);
            joined = [shared, &strip[left_out..]].concat();
            (&joined, shared.len(), left_out)
        }
        _ => (&strip, 0, 0),
    };
    let mut decoder = JpegDecoder::new(ZCursor::new(jpeg));
    decoder
        .decode_headers()
        .map_err(|e| Error::JpegDecode(format!("in a strip of a TIFF: {e:?}")))?;
    let info = decoder.info().expect("no size after the JPEG header");
    let frame = (u32::from(info.width), u32::from(info.height));
    // A height of zero stands for one that comes after the image data.
    if frame.0 > limits.0 || frame.1 > limits.1 || frame.1 == 0 {
        return Err(Error::TiffJpegSize { frame, limits });
    }
    let samples = u64::from(info.components)
        * u64::from(frame.0.next_multiple_of(32))
        * u64::from(frame.1.next_multiple_of(32));
    check_memory(frame, samples, MAX_IMAGE_MEMORY)?;
    let end = decoder
        .inner_reader()
        .position()
        .expect("no position in the JPEG");
    let end = usize::try_from(end).expect("JPEG position over usize");
    // What was left out is read with the header.
    let length = end.saturating_sub(strip_start) + left_out;
    let header = StripHeader {
        offset,
        length,
        hash: Sha256::digest(&strip[..length]).into(),
    };
    Ok((samples, header))
}

/// Fail if an image is empty, or longer than any photo. Resizing takes memory for
/// each pixel of a side, which is not counted.
fn check_sides(width: u32, height: u32) -> Result<(), Error> {
    if width == 0 || height == 0 {
        return Err(Error::EmptyImage { width, height });
    }
    if width.max(height) > MAX_SIDE {
        return Err(Error::ImageTooLong {
            width,
            height,
            limit: MAX_SIDE,
        });
    }
    Ok(())
}

/// Fail if an image takes more than `limit` bytes.
fn check_memory((width, height): (u32, u32), bytes: u64, limit: u64) -> Result<(), Error> {
    if bytes > limit {
        return Err(Error::ImageTooLarge {
            width,
            height,
            bytes,
            limit,
        });
    }
    Ok(())
}

/// The error that the `image` crate makes of one of its TIFF decoder.
fn tiff_error(error: TiffError) -> ImageError {
    let format = ImageFormat::Tiff.into();
    match error {
        TiffError::IoError(e) => ImageError::IoError(e),
        TiffError::LimitsExceeded => {
            ImageError::Limits(LimitError::from_kind(LimitErrorKind::InsufficientMemory))
        }
        TiffError::UnsupportedError(e) => {
            ImageError::Unsupported(UnsupportedError::from_format_and_kind(
                format,
                UnsupportedErrorKind::GenericFeature(e.to_string()),
            ))
        }
        e => ImageError::Decoding(DecodingError::new(format, e)),
    }
}

/// A source that keeps what is read from it, until that is taken, and fails once
/// it is more than [`MAX_TIFF_HEADER`].
struct Recorded<R> {
    source: R,
    read: Option<Vec<u8>>,
}

impl<R: Read> Read for Recorded<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let count = self.source.read(buf)?;
        if let Some(read) = &mut self.read {
            if read.len() + count > MAX_TIFF_HEADER {
                return Err(io::Error::other("the header of the image is too long"));
            }
            read.extend_from_slice(&buf[..count]);
        }
        Ok(count)
    }
}

impl<R: Seek> Seek for Recorded<R> {
    fn seek(&mut self, to: io::SeekFrom) -> io::Result<u64> {
        self.source.seek(to)
    }
}

/// A source that fails once more than `left` bytes were read from it, or if what
/// is read first is not `header`. It also fails if as many bytes as one of
/// `strip_headers` has are read from its offset on, and are not that one, or if
/// the source ends within either.
struct Metered<R> {
    source: R,
    left: u64,
    /// As in [`TiffHeader::Read`]. A decoder that reads the same header decodes
    /// by the same layout.
    header: vec::IntoIter<u8>,
    /// As in [`Checked`]. The decoder reads a strip whole before it decodes it.
    strip_headers: Arc<[StripHeader]>,
    /// The one of them that is being read.
    strip: Option<StripRead>,
}

/// A [`StripHeader`] of which `left` bytes are still to be read.
struct StripRead {
    left: usize,
    read: Sha256,
    hash: [u8; 32],
}

impl<R> Metered<R> {
    fn count(&mut self, read: usize) -> io::Result<()> {
        self.left = self
            .left
            .checked_sub(read as u64)
            .ok_or_else(|| io::Error::other("the parts of the image are read over and over"))?;
        Ok(())
    }
}

impl<R: Read> Read for Metered<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.source.read(buf)?;
        self.count(read)?;
        let has_ended = read == 0 && !buf.is_empty();
        let is_in_strip_header = self.strip.as_ref().is_some_and(|strip| strip.left > 0);
        if has_ended && (self.header.len() > 0 || is_in_strip_header) {
            return Err(io::Error::other(Error::ChangedWhileRead));
        }
        let mut header = buf[..read].iter().zip(self.header.by_ref());
        if header.any(|(byte, checked)| *byte != checked) {
            return Err(io::Error::other(Error::ChangedWhileRead));
        }
        if let Some(strip) = &mut self.strip {
            let part = &buf[..read.min(strip.left)];
            strip.read.update(part);
            strip.left -= part.len();
        }
        if let Some(strip) = self.strip.take_if(|strip| strip.left == 0)
            && strip.read.finalize()[..] != strip.hash
        {
            return Err(io::Error::other(Error::ChangedWhileRead));
        }
        Ok(read)
    }
}

impl<R: BufRead> BufRead for Metered<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        // Nothing is left when `consume`, which cannot fail, took too much.
        self.count(usize::from(self.left == 0))?;
        self.source.fill_buf()
    }

    fn consume(&mut self, amount: usize) {
        self.left = self.left.saturating_sub(amount as u64);
        self.source.consume(amount);
    }
}

impl<R: Seek> Seek for Metered<R> {
    fn seek(&mut self, to: io::SeekFrom) -> io::Result<u64> {
        let position = self.source.seek(to)?;
        self.strip = self
            .strip_headers
            .binary_search_by_key(&position, |header| header.offset)
            .ok()
            .map(|at| StripRead {
                left: self.strip_headers[at].length,
                read: Sha256::new(),
                hash: self.strip_headers[at].hash,
            });
        Ok(position)
    }
}

/// The first bytes of `source`, which tell its format.
fn read_head(source: &mut (impl BufRead + Seek)) -> Result<Vec<u8>, ImageError> {
    let mut head = Vec::new();
    source.rewind()?;
    source.take(FORMAT_HEAD_SIZE).read_to_end(&mut head)?;
    Ok(head)
}

/// Open `source` with the `image` crate. For a JPEG this copies all of it. For
/// a PNG, `png_metadata` is the most bytes to take.
fn open_image(
    source: &mut (impl BufRead + Seek),
    png_metadata: u64,
) -> Result<Opened<impl ImageDecoder>, Error> {
    let head = read_head(source)?;
    let Checked {
        format,
        max_read,
        strip_memory,
        strip_copy,
        is_rgb,
        header,
        strip_headers,
        ..
    } = check_format(&head, source)?;
    source.rewind().map_err(ImageError::from)?;
    let source = Metered {
        source,
        left: max_read,
        header: match &header {
            TiffHeader::Read(read) | TiffHeader::NotDecodable(read) => read.clone(),
            TiffHeader::NotTiff => Vec::new(),
        }
        .into_iter(),
        strip_headers: Arc::clone(&strip_headers),
        strip: None,
    };
    let mut reader = ImageReader::with_format(source, format);

    let max_header = if format == ImageFormat::Png {
        png_metadata
    } else {
        MAX_IMAGE_MEMORY
    };
    reader.limits(image_limits(max_header));
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| buffers_error(e, max_header))?;
    if matches!(header, TiffHeader::NotDecodable(_)) {
        return Err(Error::ChangedWhileRead);
    }

    let (width, height) = decoder.dimensions();
    check_sides(width, height)?;
    let bytes = decoder.total_bytes();
    let (tiff_buffers, max_alloc) = if format == ImageFormat::Tiff {
        check_memory((width, height), bytes, MAX_TIFF_MEMORY)?;
        // The decoder unpacks to a buffer of the size of the image, with four
        // samples for the three of an image in CMYK.
        let buffer = match decoder.original_color_type() {
            ExtendedColorType::Cmyk8 | ExtendedColorType::Cmyk16 => {
                bytes.saturating_mul(4).div_ceil(3)
            }
            _ => bytes,
        };
        let buffers = buffer.saturating_add(strip_memory);
        // Once the decoder is gone, the image is copied as RGB.
        let rgb = u64::from(width)
            .saturating_mul(height.into())
            .saturating_mul(3);
        // What a JPEG strip unpacks to is counted as the most that it can take,
        // and few do. An image that is within the limit of other formats without
        // it runs alone instead.
        let without_unpacked = bytes.saturating_add(buffer).saturating_add(strip_copy);
        if without_unpacked > MAX_IMAGE_MEMORY {
            check_memory(
                (width, height),
                bytes.saturating_add(buffers.max(rgb)),
                PIXELS.total() as u64,
            )?;
        }
        // It takes the rest of its limit for the most that a strip may be said
        // to have, and allocates none of it. An uncompressed image can be one
        // strip.
        (buffers, buffer + MAX_UNPACKED)
    } else {
        check_memory((width, height), bytes, MAX_IMAGE_MEMORY)?;
        (0, MAX_IMAGE_MEMORY - bytes)
    };
    decoder.set_limits(image_limits(max_alloc))?;
    // Two are held at most: a [`RgbTiff`] has one while its file is checked again.
    // Reserved, but no reason to refuse an image.
    let headers_memory = 2 * size_of_val(&*strip_headers) as u64;
    Ok(Opened {
        decoder,
        format,
        max_read,
        strip_memory: strip_memory + headers_memory,
        is_rgb,
        header,
        strip_headers,
        tiff_buffers: tiff_buffers + headers_memory,
        max_alloc,
    })
}

/// An image that [`open_image`] found within the limits.
struct Opened<D> {
    decoder: D,
    format: ImageFormat,
    /// As in [`Checked`].
    max_read: u64,
    /// As in [`Checked`], with the memory for `strip_headers`.
    strip_memory: u64,
    is_rgb: bool,
    header: TiffHeader,
    strip_headers: Arc<[StripHeader]>,
    /// Bytes that the decoder of a TIFF allocates besides the pixels, with the
    /// memory for `strip_headers`.
    tiff_buffers: u64,
    /// The limit given to the decoder for all but the pixels.
    max_alloc: u64,
}

fn image_limits(max_alloc: u64) -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(max_alloc);
    limits
}

/// Name the `limit` in an error that says only that one was exceeded, and take
/// out the error of a [`Metered`] source.
fn buffers_error(error: ImageError, limit: u64) -> Error {
    match error {
        ImageError::Limits(_) => Error::ImageBuffersTooLarge { limit },
        ImageError::IoError(e) => e
            .downcast()
            .unwrap_or_else(|e| Error::Image(ImageError::IoError(e))),
        _ => Error::Image(error),
    }
}

/// What decoding an image at full size takes.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct FullSize {
    format: ImageFormat,
    pub(super) dimensions: (u32, u32),
    /// Bytes of the decoded image.
    pub(super) stored: usize,
    /// Bytes that the decoder allocates besides.
    pub(super) buffers: usize,
    /// Most bytes to take for the metadata of a PNG.
    pub(super) png_metadata: u64,
    /// Bytes for DCT coefficients.
    pub(super) coefficients: usize,
}

impl FullSize {
    /// Read the size from the header of `source`. Leaves out the coefficients of
    /// a JPEG, for which there is [`Self::of_jpeg`].
    pub(super) fn of(source: &mut (impl BufRead + Seek)) -> Result<Self, Error> {
        match Self::open(source, PNG_METADATA_MEMORY) {
            Err(Error::ImageBuffersTooLarge { .. }) => Self::open_large_png(source),
            result => result,
        }
    }

    /// Read the size of a PNG with more metadata than [`PNG_METADATA_MEMORY`].
    fn open_large_png(source: &mut (impl BufRead + Seek)) -> Result<Self, Error> {
        // Held in a buffer that doubles, and in a copy: at most three times
        // what the file has.
        let length = source
            .seek(io::SeekFrom::End(0))
            .map_err(ImageError::from)?;
        let metadata = length
            .saturating_mul(3)
            .saturating_add(PNG_METADATA_MEMORY)
            .min(MAX_IMAGE_MEMORY);
        let buffers = usize::try_from(metadata).expect("PNG metadata over usize");
        PIXELS.with(buffers, || Self::open(source, metadata))
    }

    fn open(source: &mut (impl BufRead + Seek), png_metadata: u64) -> Result<Self, Error> {
        let length = source
            .seek(io::SeekFrom::End(0))
            .map_err(ImageError::from)?;
        let Opened {
            decoder,
            format,
            tiff_buffers,
            ..
        } = open_image(source, png_metadata)?;
        let stored = decoder.total_bytes();
        let buffers = match format {
            ImageFormat::Png => png_metadata,
            ImageFormat::Jpeg => length,
            // Two copies of a lossy frame, which can be all of the file. A frame
            // and the canvas of an animation at 4 bytes per pixel, and up to
            // 65536 groups of Huffman tables of 10 KB each, whatever the
            // size of the image. A group takes at least a 200th of that in the
            // file.
            ImageFormat::WebP => {
                let (width, height) = decoder.dimensions();
                let canvas = 8 * u64::from(width) * u64::from(height);
                let tables = length.saturating_mul(200).min(MAX_WEBP_TABLES);
                length
                    .saturating_mul(2)
                    .saturating_add(canvas)
                    .saturating_add(tables)
            }
            _ => tiff_buffers,
        };
        let bytes = |size| usize::try_from(size).expect("image size over usize");
        Ok(Self {
            format,
            dimensions: decoder.dimensions(),
            stored: bytes(stored),
            buffers: bytes(buffers),
            png_metadata,
            coefficients: 0,
        })
    }

    /// Read the size from the header of a JPEG.
    pub(super) fn of_jpeg(jpeg: &[u8]) -> Result<Self, Error> {
        check_profile_segments(jpeg)?;
        // The copy that the `image` crate makes to read the header.
        let full = PIXELS.with(jpeg.len(), || Self::of(&mut io::Cursor::new(jpeg)))?;
        let coefficients = full.jpeg_coefficients(jpeg);
        Ok(Self {
            coefficients,
            ..full
        })
    }

    /// Bytes that the `image` crate takes for the coefficients of `jpeg`, at
    /// most. It stops at 100 scans by itself.
    ///
    /// Never a reason to refuse the file. The crate shows what there is of a
    /// JPEG that breaks off, so one too short for its size is a photo too. It
    /// decodes at most [`MAX_IMAGE_MEMORY`] of samples, which take 4 bytes each:
    /// about all of [`COEFFICIENTS`], so a larger count is only an estimate.
    fn jpeg_coefficients(&self, jpeg: &[u8]) -> usize {
        let (width, height) = (self.dimensions.0 as usize, self.dimensions.1 as usize);
        let header = turbojpeg::Decompressor::new()
            .and_then(|mut decompressor| {
                // Such as stray bytes before a marker, which `image` skips.
                decompressor.set_accept_warnings(true);
                decompressor.read_header(jpeg)
            })
            .ok()
            .filter(|header| (header.width, header.height) == (width, height));
        match header {
            Some(header) if header.is_progressive => coefficient_bytes(&header),
            // It keeps 4 bytes per sample, not 2, for a sequential JPEG in
            // several scans, which the header does not tell from one in a
            // single scan.
            Some(header) => 2 * coefficient_bytes(&header),
            // libjpeg-turbo cannot read this one, so count the most: four
            // samples per pixel, padded to the largest MCU.
            None => 4 * 4 * width.next_multiple_of(32) * height.next_multiple_of(32),
        }
    }

    /// Fail if a JPEG of the image would be over the limit of the caller of a
    /// preview, which decodes it to RGB with the default of the `image` crate.
    pub(super) fn check_viewable(&self) -> Result<(), Error> {
        check_memory(self.dimensions, self.rgb() as u64, MAX_IMAGE_MEMORY)
    }

    /// Bytes of the image as RGB.
    pub(super) const fn rgb(&self) -> usize {
        3 * self.dimensions.0 as usize * self.dimensions.1 as usize
    }

    /// Decode `source`, of which this is the size, and run `work` on the image,
    /// with the memory for both taken from the shared budgets. `work` may take
    /// `extra` bytes, which can be those of the decoder: it is gone by then. It
    /// can shrink the reservation of the pixels once it needs less.
    pub(super) fn decode<T>(
        &self,
        source: &mut (impl BufRead + Seek),
        extra: usize,
        work: impl FnOnce(DynamicImage, &mut Reservation) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut pixels = PIXELS.reserve(self.stored + self.buffers.max(extra));
        let Opened {
            decoder,
            format,
            tiff_buffers,
            max_alloc,
            ..
        } = open_image(source, self.png_metadata)?;
        // A file on disk may have changed while this waited for memory.
        if (format, decoder.dimensions(), decoder.total_bytes())
            != (self.format, self.dimensions, self.stored as u64)
            || (format == ImageFormat::Tiff && tiff_buffers != self.buffers as u64)
        {
            return Err(Error::ChangedWhileRead);
        }
        let img = COEFFICIENTS
            .with(self.coefficients, || DynamicImage::from_decoder(decoder))
            .map_err(|e| buffers_error(e, max_alloc))?;
        work(img, &mut pixels)
    }
}

/// A TIFF whose pixels are stored as RGB of 8 bits, which needs no conversion.
/// It is decoded straight into the image, while the `image` crate decodes every
/// TIFF into a buffer and then copies it.
#[derive(PartialEq, Eq)]
pub(super) struct RgbTiff {
    dimensions: (u32, u32),
    /// Bytes that the decoder allocates besides the image, with the memory for
    /// `strip_headers`.
    strip_memory: usize,
    /// As in [`Opened`].
    max_read: u64,
    header: Vec<u8>,
    strip_headers: Arc<[StripHeader]>,
    max_alloc: u64,
}

impl RgbTiff {
    /// Check the image in `source` as [`FullSize::of`] does. `None` if it is
    /// anything else than such a TIFF.
    pub(super) fn of(source: &mut (impl BufRead + Seek)) -> Result<Option<Self>, Error> {
        if photo_format(&read_head(source)?)? != ImageFormat::Tiff {
            return Ok(None);
        }
        let opened = open_image(source, PNG_METADATA_MEMORY)?;
        let (TiffHeader::Read(header), true) = (opened.header, opened.is_rgb) else {
            return Ok(None);
        };
        Ok(Some(Self {
            dimensions: opened.decoder.dimensions(),
            strip_memory: usize::try_from(opened.strip_memory).expect("strip size over usize"),
            max_read: opened.max_read,
            header,
            strip_headers: opened.strip_headers,
            max_alloc: opened.max_alloc,
        }))
    }

    /// Decode `source`, of which this is the size, and run `work` on the image,
    /// with the memory for it taken from [`PIXELS`].
    pub(super) fn decode<T>(
        &self,
        source: &mut (impl BufRead + Seek),
        work: impl FnOnce(RgbImage) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let (width, height) = self.dimensions;
        let bytes = 3 * width as usize * height as usize;
        // Four fifths more than the image takes. Through the `image` crate, a
        // decode reserves the image twice but has filled only part of that at
        // most times, while this one fills all it needs. With less reserved, so
        // many run at once that they peak at more memory than through the crate:
        // a fifth more for 48 JPEG TIFFs of 45 megapixels with nothing added, and
        // a twentieth for 64 LZW TIFFs of 24 megapixels with half as much again.
        let reserved = bytes + (4 * bytes).div_ceil(5) + self.strip_memory;
        PIXELS.with(reserved, || {
            // A file on disk may have changed while this waited for memory, and
            // an image that fits in the buffer would decode to a wrong one.
            if Self::of(source)?.as_ref() != Some(self) {
                return Err(Error::ChangedWhileRead);
            }
            let mut pixels = vec![0; bytes];
            read_tiff(source, self, &mut pixels)?;
            work(RgbImage::from_raw(width, height, pixels).expect("buffer of another size"))
        })
    }
}

/// Whether the pixels are whole numbers of 8 bits, with the three samples of
/// each next to each other. Both the decoder and the tags have to say so, as the
/// decoder goes by what it read of them when it was made.
fn is_stored_as_rgb(
    tiff: &mut tiff::decoder::Decoder<impl Read + Seek>,
) -> Result<bool, TiffError> {
    let formats = tiff.find_tag_unsigned_vec::<u16>(Tag::SampleFormat)?;
    let planes = tiff.find_tag_unsigned_vec::<u16>(Tag::PlanarConfiguration)?;
    let layout = tiff.image_buffer_layout()?;
    Ok(tiff.colortype()? == tiff::ColorType::RGB(8)
        && layout.sample_format == SampleFormat::Uint
        && layout.planes == 1
        && formats.is_none_or(|formats| formats.iter().all(|format| *format == 1))
        && planes.is_none_or(|planes| planes == [1]))
}

/// Decode the TIFF in `source` into `pixels`. Fails if its header is read again
/// as another than the one of `tiff`, and for its `strip_headers` as [`Metered`]
/// does.
fn read_tiff(
    source: &mut (impl BufRead + Seek),
    tiff: &RgbTiff,
    pixels: &mut [u8],
) -> Result<(), Error> {
    let error = |e| buffers_error(tiff_error(e), tiff.max_alloc);
    source.rewind().map_err(ImageError::from)?;
    let source = Metered {
        source,
        left: tiff.max_read,
        header: tiff.header.clone().into_iter(),
        strip_headers: Arc::clone(&tiff.strip_headers),
        strip: None,
    };
    // What `open_image` leaves the decoder besides the pixels.
    let max_strip = usize::try_from(MAX_UNPACKED).expect("limit over usize");
    let mut limits = tiff::decoder::Limits::default();
    limits.intermediate_buffer_size = max_strip;
    limits.ifd_value_size = max_strip;
    let mut decoder = tiff::decoder::Decoder::new(source)
        .map_err(error)?
        .with_limits(limits);
    if !is_stored_as_rgb(&mut decoder).map_err(error)? {
        return Err(Error::ChangedWhileRead);
    }
    decoder.read_image_bytes(pixels).map_err(error)
}

/// Most pixels a JPEG may declare. Decode time grows with the declared size,
/// whatever the scale. The largest composites, from sensor-shift modes, are
/// about 400 megapixels.
pub(super) const MAX_JPEG_PIXELS: usize = 1 << 29;

/// Most scans in one JPEG. Encoders write about ten, and each one is another
/// pass over the whole frame.
const MAX_JPEG_SCANS: u32 = 100;

/// Most APP2 segments in one JPEG: what a color profile may be split into. The
/// ones of other uses, such as an index of several pictures, are a few.
const MAX_PROFILE_SEGMENTS: usize = 255;

/// Fail if `jpeg` has more than [`MAX_PROFILE_SEGMENTS`]. libjpeg-turbo keeps a
/// copy of each, empty ones included, and takes no limit on them.
fn check_profile_segments(jpeg: &[u8]) -> Result<(), Error> {
    let mut count = 0;
    let mut pos = 2; // past SOI
    // As libjpeg-turbo does, skip what is not a marker, such as image data.
    while let Some(skipped) = memchr::memchr(0xFF, jpeg.get(pos..).unwrap_or_default()) {
        pos += skipped;
        pos += jpeg[pos..].iter().take_while(|byte| **byte == 0xFF).count();
        let Some(marker) = jpeg.get(pos) else {
            break;
        };
        pos += 1;
        match marker {
            // 02 to BF are not markers either: libjpeg-turbo looks on from there
            // in image data, and refuses the file elsewhere.
            0x00..=0xBF | 0xD0..=0xD7 => {}
            0xD8 | 0xD9 => break,
            _ => {
                if *marker == 0xE2 {
                    count += 1;
                    if count > MAX_PROFILE_SEGMENTS {
                        return Err(Error::TooManyProfileSegments {
                            limit: MAX_PROFILE_SEGMENTS,
                        });
                    }
                }
                let Some(&[high, low]) = jpeg.get(pos..pos + 2) else {
                    break;
                };
                pos += usize::from(u16::from_be_bytes([high, low])).max(2);
            }
        }
    }
    Ok(())
}

/// What libjpeg-turbo may allocate besides the coefficients, in bytes. A color
/// profile has at most [`MAX_PROFILE_SEGMENTS`] of 64 KB, 16 MB in all, and the rows it
/// works on take a few megabytes at the largest width of 65535 pixels.
const JPEG_WORKING_MEMORY: usize = 32 * 1024 * 1024;

/// Bytes that the DCT coefficients of a whole frame take: 2 per sample, with
/// each component padded to whole MCUs.
#[expect(
    clippy::integer_division,
    reason = "an MCU is a whole number of 8x8 blocks"
)]
fn coefficient_bytes(header: &turbojpeg::DecompressHeader) -> usize {
    use turbojpeg::Colorspace;

    // Factors TurboJPEG has no name for count as unsubsampled, the most the
    // chroma can take.
    let (h, v) = header.subsamp.size();
    let full = header.width.next_multiple_of(8 * h) * header.height.next_multiple_of(8 * v);
    let samples = match header.colorspace {
        Colorspace::Gray => full,
        Colorspace::RGB | Colorspace::YCbCr => full + 2 * full / (h * v),
        _ => 2 * full + 2 * full / (h * v),
    };
    2 * samples
}

/// A JPEG whose header has been read and is within the limits.
pub(super) struct JpegFrame<'a> {
    jpeg: &'a [u8],
    header: turbojpeg::DecompressHeader,
    decompressor: turbojpeg::Decompressor,
}

impl<'a> JpegFrame<'a> {
    /// Read the header of `jpeg`. Fails if the frame is too large to decode,
    /// or cannot be complete.
    pub(super) fn open(jpeg: &'a [u8]) -> Result<Self, Error> {
        check_profile_segments(jpeg)?;
        let mut decompressor =
            turbojpeg::Decompressor::new().map_err(|e| Error::JpegDecode(e.to_string()))?;
        let header = decompressor
            .read_header(jpeg)
            .map_err(|e| Error::JpegDecode(e.to_string()))?;

        let (width, height) = (header.width, header.height);
        if width * height > MAX_JPEG_PIXELS {
            return Err(Error::JpegTooLarge { width, height });
        }
        // A Huffman code is at least one bit, so a complete JPEG has at least
        // one bit for each 128-byte block of coefficients. Arithmetic coding
        // can go lower, but only on a flat frame, not on a photograph.
        if coefficient_bytes(&header).div_ceil(128 * 8) > jpeg.len() {
            return Err(Error::JpegTooShort {
                size: jpeg.len(),
                width,
                height,
            });
        }
        Ok(Self {
            jpeg,
            header,
            decompressor,
        })
    }

    /// Pixels to decode. Not `raw_preview::Span::pixels`, which is what the scanner
    /// made of the same header.
    pub(super) const fn pixels(&self) -> u64 {
        self.header.width as u64 * self.header.height as u64
    }

    /// Width and height as they are stored.
    pub(super) fn dimensions(&self) -> (u32, u32) {
        let to_u32 = |side| u32::try_from(side).expect("JPEG side over u32");
        (to_u32(self.header.width), to_u32(self.header.height))
    }

    /// Decode with libjpeg-turbo, downscaling during decode to the smallest
    /// DCT scaling factor whose output still covers `target` on its longer edge.
    ///
    /// This avoids fully decoding a 45MP JPEG to build a 256px thumbnail; the
    /// remaining fractional resize is left to `resize_fast`. Returns an
    /// `ImageRgb8`, so downstream `into_rgb8` is a no-op move.
    ///
    /// libjpeg-turbo rather than the `image` crate: `image` decodes JPEG through
    /// zune-jpeg, and although zune-jpeg 0.5.17 has a scaled decode, `image`
    /// 0.25.10 never uses it and always decodes at full size.
    ///
    /// A JPEG with several scans keeps the coefficients of the whole frame in
    /// memory, whatever the scale: see [`Self::decompress`].
    pub(super) fn decode_scaled(mut self, target: u32) -> Result<DynamicImage, Error> {
        self.decompressor
            .set_scan_limit(MAX_JPEG_SCANS)
            .map_err(|e| Error::JpegDecode(e.to_string()))?;

        let target = target as usize;
        // Factors ascending, so the first match is the largest downscale
        // (smallest output) that still covers the target; fall back to 1:1 for
        // tiny images.
        let factor = [
            turbojpeg::ScalingFactor::ONE_EIGHTH,
            turbojpeg::ScalingFactor::ONE_QUARTER,
            turbojpeg::ScalingFactor::ONE_HALF,
            turbojpeg::ScalingFactor::ONE,
        ]
        .into_iter()
        .find(|f| {
            let s = self.header.scaled(*f);
            s.width.max(s.height) >= target
        })
        .unwrap_or(turbojpeg::ScalingFactor::ONE);

        self.decompressor
            .set_scaling_factor(factor)
            .map_err(|e| Error::JpegDecode(e.to_string()))?;

        let scaled = self.header.scaled(factor);
        let mut output = turbojpeg::Image {
            pixels: vec![0u8; scaled.width * scaled.height * 3],
            width: scaled.width,
            pitch: scaled.width * 3,
            height: scaled.height,
            format: turbojpeg::PixelFormat::RGB,
        };
        self.decompress(&mut output)?;

        let rgb = RgbImage::from_raw(
            u32::try_from(scaled.width).expect("scaled width fits u32"),
            u32::try_from(scaled.height).expect("scaled height fits u32"),
            output.pixels,
        )
        .expect("turbojpeg buffer matches scaled dimensions");
        Ok(DynamicImage::ImageRgb8(rgb))
    }

    /// Decompress into `output`. Coefficients that do not fit in
    /// [`JPEG_WORKING_MEMORY`] take their memory from [`COEFFICIENTS`].
    fn decompress(&mut self, output: &mut turbojpeg::Image<Vec<u8>>) -> Result<(), Error> {
        let mut decompress = |max_memory| {
            self.decompressor
                .set_max_memory(Some(max_memory))
                .and_then(|()| {
                    self.decompressor
                        .decompress(self.jpeg, output.as_deref_mut())
                })
                .map_err(|e| Error::JpegDecode(e.to_string()))
        };

        // A camera JPEG is sequential, in one scan, and buffers no coefficients.
        // The header does not tell it from a sequential one in several scans,
        // which fails here, before decoding anything, if its coefficients do not
        // fit in the working memory. A damaged file fails too, and its error
        // comes from the second attempt.
        if !self.header.is_progressive && decompress(JPEG_WORKING_MEMORY).is_ok() {
            return Ok(());
        }

        let coefficients = coefficient_bytes(&self.header);
        if coefficients > COEFFICIENTS.total() {
            return Err(Error::JpegTooLarge {
                width: self.header.width,
                height: self.header.height,
            });
        }
        COEFFICIENTS.with(coefficients, || {
            decompress(coefficients + JPEG_WORKING_MEMORY)
        })
    }
}

#[cfg(test)]
mod tests {
    use image::ImageEncoder;

    use super::*;
    use crate::{
        memory_budget::tests::{reservations_of, reserved_by},
        thumbnail::tests::{
            encoded, flat_sequential, gray_with_ac_scans, png_chunk, progressive_header, real_jpeg,
            tiff_data_offset, tiff_header, tiff_with_depth_without_pixels, tiff_with_jpeg,
            tiff_with_jpeg_tiles, tiff_with_shared_streams, tiff_with_tile,
        },
        thumbnail::{Orientation, generate_photo_thumbnail},
    };

    #[test]
    fn jpeg_over_the_coefficient_budget_is_too_large() {
        let mut jpeg = progressive_header(20_000, 20_000);
        // Long enough for its dimensions.
        jpeg.resize(jpeg.len() + (3 << 20), 0);
        let error = decode_scaled(&jpeg, 256).expect_err("decode an oversized frame");
        assert!(
            matches!(
                error,
                Error::JpegTooLarge {
                    width: 20_000,
                    height: 20_000
                }
            ),
            "{error}"
        );
    }

    fn decode_scaled(jpeg: &[u8], target: u32) -> Result<DynamicImage, Error> {
        JpegFrame::open(jpeg)?.decode_scaled(target)
    }

    #[test]
    fn jpeg_over_the_pixel_limit_is_too_large() {
        let error = decode_scaled(&flat_sequential(40_000, 40_000, 1), 256)
            .expect_err("decode an oversized frame");
        assert!(matches!(error, Error::JpegTooLarge { .. }), "{error}");
    }

    #[test]
    fn jpeg_too_short_for_its_dimensions_is_refused_before_decoding() {
        let error = decode_scaled(&progressive_header(4000, 4000), 256)
            .expect_err("decode a frame without its data");
        assert!(matches!(error, Error::JpegTooShort { .. }), "{error}");
    }

    #[test]
    fn jpeg_scan_count_is_limited() {
        decode_scaled(&gray_with_ac_scans(63), 8).expect("decode 64 scans");
        decode_scaled(&gray_with_ac_scans(126), 8).expect_err("decode 127 scans");
    }

    /// The header calls this JPEG sequential, so it is first decoded with no
    /// memory set aside for the coefficients, which it needs all the same.
    #[test]
    fn sequential_jpeg_in_several_scans_decodes() {
        for (width, height) in [
            (4000, 3000),
            // Coefficients just under the memory of the first attempt.
            (3640, 1536),
        ] {
            let decoded = decode_scaled(&flat_sequential(width, height, 3), 256)
                .expect("decode sequential jpeg");
            assert_eq!(decoded.width(), u32::from(width).div_ceil(8));
        }
    }

    #[test]
    fn large_progressive_jpeg_decodes() {
        let pixels = vec![128; 4000 * 3000 * 3];
        let image = turbojpeg::Image {
            pixels: pixels.as_slice(),
            width: 4000,
            pitch: 4000 * 3,
            height: 3000,
            format: turbojpeg::PixelFormat::RGB,
        };
        let mut compressor = turbojpeg::Compressor::new().expect("create compressor");
        compressor
            .set_subsamp(turbojpeg::Subsamp::None)
            .expect("set subsampling");
        compressor.set_progressive(true).expect("set progressive");
        let jpeg = compressor.compress_to_vec(image).expect("encode test jpeg");

        let decoded = decode_scaled(&jpeg, 256).expect("decode progressive jpeg");
        assert_eq!((decoded.width(), decoded.height()), (500, 375));
    }

    #[test]
    fn decode_in_several_scans_reserves_its_coefficients() {
        // The second one is sequential, which the header does not tell.
        for (jpeg, coefficients) in [
            (gray_with_ac_scans(63), 2 * 8 * 8),
            (flat_sequential(4000, 3000, 3), 2 * 4000 * 3000 * 3),
        ] {
            let (decoded, reserved) = reserved_by(&COEFFICIENTS, || decode_scaled(&jpeg, 8));
            decoded.expect("decode test jpeg");
            assert_eq!(reserved, coefficients);
        }
    }

    #[test]
    fn coefficients_take_two_bytes_per_padded_sample() {
        let header = |jpeg: &[u8]| {
            turbojpeg::Decompressor::new()
                .and_then(|mut decompressor| decompressor.read_header(jpeg))
                .expect("read header")
        };
        for (components, expected) in [
            (1, 2 * 104 * 56),
            (3, 2 * 104 * 56 * 3),
            (4, 2 * 104 * 56 * 4),
        ] {
            let header = header(&flat_sequential(100, 50, components));
            assert_eq!(coefficient_bytes(&header), expected, "{header:?}");
        }

        // The luma factors of the first component subsample the other two.
        for (factors, expected) in [(0x21, 2 * 112 * 56 * 2), (0x22, 112 * 64 * 3)] {
            let mut jpeg = progressive_header(100, 50);
            let component = jpeg
                .windows(2)
                .position(|bytes| bytes == [1, 0x11])
                .expect("find first component");
            jpeg[component + 1] = factors;
            let header = header(&jpeg);
            assert_eq!(coefficient_bytes(&header), expected, "{header:?}");
        }
    }

    #[test]
    fn full_size_counts_everything_a_jpeg_decode_allocates() {
        let progressive = gray_with_ac_scans(63);
        let sequential = real_jpeg(64, 48);
        for (jpeg, dimensions, samples, bytes_per_sample) in
            [(progressive, (8, 8), 1, 2), (sequential, (64, 48), 3, 4)]
        {
            let stored = samples * dimensions.0 as usize * dimensions.1 as usize;
            assert_eq!(
                FullSize::of_jpeg(&jpeg).expect("read size"),
                FullSize {
                    format: ImageFormat::Jpeg,
                    dimensions,
                    stored,
                    buffers: jpeg.len(),
                    png_metadata: PNG_METADATA_MEMORY,
                    coefficients: bytes_per_sample * stored,
                }
            );
        }
    }

    #[test]
    fn a_header_only_the_decoder_reads_counts_as_the_largest_frame() {
        let full = FullSize::of_jpeg(&real_jpeg(64, 48)).expect("read size");
        assert_eq!(full.jpeg_coefficients(&[]), 16 * 64 * 64);
        // Another size than the one the decoder reads.
        assert_eq!(full.jpeg_coefficients(&real_jpeg(8, 8)), 16 * 64 * 64);
    }

    #[test]
    fn full_size_counts_the_buffers_of_a_tiff() {
        let tiff = encoded(&DynamicImage::new_rgb8(64, 48), ImageFormat::Tiff);
        let stored = 3 * 64 * 48;
        let full = FullSize::of(&mut io::Cursor::new(&tiff)).expect("read size");
        assert_eq!(full.stored, stored);
        let row = 3 * 64;
        assert_eq!(full.buffers, stored + row);
    }

    #[test]
    fn full_size_counts_the_cmyk_that_a_tiff_is_decoded_to() {
        for depth in [1, 2] {
            let tiff = tiff_with_depth_without_pixels(64, 48, 4, depth);
            let full = FullSize::of(&mut io::Cursor::new(&tiff)).expect("read size");
            let sample = depth as usize;
            assert_eq!(full.stored, sample * 3 * 64 * 48);
            let row = sample * 4 * 64;
            assert_eq!(full.buffers, sample * 4 * 64 * 48 + row);
        }
    }

    #[test]
    fn full_size_counts_the_jpeg_in_a_strip_of_a_tiff() {
        let tiff = tiff_with_jpeg(1);
        let full = FullSize::of(&mut io::Cursor::new(&tiff)).expect("read size");
        // A gray row, the grown copy, and 32x32 pixels with their coefficients.
        let jpeg = encoded(&DynamicImage::new_luma8(1, 1), ImageFormat::Jpeg);
        let strip = 1 + 2 * jpeg.len() + 5 * 32 * 32;
        // The strips share one header, which can be held twice.
        assert_eq!(full.buffers, 2 + strip + 2 * size_of::<StripHeader>());
    }

    /// An uncompressed RGB TIFF, its bytes counting up: 21x3 pixels in tiles of
    /// 16x16, or 5x3 in strips of 2 rows, planar or not.
    fn rgb_tiff(is_tiled: bool, is_planar: bool) -> Vec<u8> {
        let (chunks, size): (u32, u32) = match (is_tiled, is_planar) {
            (true, _) => (2, 3 * 16 * 16),
            (false, true) => (6, 5 * 2),
            (false, false) => (2, 3 * 5 * 2),
        };
        let width = if is_tiled { 21 } else { 5 };
        let lists = tiff_data_offset(if is_tiled { 11 } else { 10 });
        let bits = lists + 8 * chunks;
        let mut entries = vec![
            (256, 4, 1, width),
            (257, 4, 1, 3),
            (258, 3, 3, bits),
            (259, 3, 1, 1),
            (262, 3, 1, 2),
        ];
        if is_tiled {
            entries.extend([
                (277, 3, 1, 3),
                (284, 3, 1, 1),
                (322, 4, 1, 16),
                (323, 4, 1, 16),
                (324, 4, chunks, lists),
                (325, 4, chunks, lists + 4 * chunks),
            ]);
        } else {
            entries.extend([
                (273, 4, chunks, lists),
                (277, 3, 1, 3),
                (278, 4, 1, 2),
                (279, 4, chunks, lists + 4 * chunks),
                (284, 3, 1, 1 + u32::from(is_planar)),
            ]);
        }
        let mut tiff = tiff_header(&entries);
        let data = bits + 6;
        tiff.extend((0..chunks).flat_map(|chunk| (data + chunk * size).to_le_bytes()));
        tiff.extend(size.to_le_bytes().repeat(chunks as usize));
        tiff.extend([8, 0].repeat(3));
        tiff.extend((0..chunks * size).map(|at| (at % 251) as u8));
        tiff
    }

    #[test]
    fn an_rgb_tiff_decodes_to_what_the_image_crate_makes_of_it() {
        for tiff in [rgb_tiff(false, false), rgb_tiff(true, false)] {
            let mut source = io::Cursor::new(&tiff);
            let rgb = RgbTiff::of(&mut source)
                .expect("read size")
                .expect("not taken for an RGB TIFF");
            let decoded = rgb.decode(&mut source, Ok).expect("decode rgb tiff");
            let expected = image::load_from_memory(&tiff).expect("decode with image");
            assert_eq!(DynamicImage::ImageRgb8(decoded), expected);
        }
    }

    #[test]
    fn a_tiff_that_is_not_stored_as_rgb_is_left_to_the_image_crate() {
        let encoded = |image: DynamicImage, format| encoded(&image, format);
        for data in [
            rgb_tiff(false, true),
            tiff_with_jpeg(1),
            tiff_with_depth_without_pixels(64, 48, 4, 1),
            encoded(DynamicImage::new_rgb16(64, 48), ImageFormat::Tiff),
            encoded(DynamicImage::new_rgba8(64, 48), ImageFormat::Tiff),
            encoded(DynamicImage::new_rgb8(64, 48), ImageFormat::Png),
        ] {
            let rgb = RgbTiff::of(&mut io::Cursor::new(&data)).expect("read size");
            assert!(rgb.is_none());
        }
    }

    #[test]
    fn a_compressed_rgb_tiff_is_read_only_up_to_a_limit() {
        let mut tiff = tiff_with_shared_streams(100, 200_000);
        // The values of the fifth and seventh tags: RGB, in three samples.
        for (tag, value) in [(4, 2), (6, 3)] {
            tiff[10 + tag * 12 + 8] = value;
        }
        // A last block of the three bytes of a row, and the checksum.
        tiff.truncate(tiff.len() - 10);
        tiff.extend([1, 3, 0, 0xFC, 0xFF, 0, 0, 0, 0, 3, 0, 1]);
        let mut source = io::Cursor::new(&tiff);
        let rgb = RgbTiff::of(&mut source)
            .expect("read size")
            .expect("not taken for an RGB TIFF");
        let error = rgb
            .decode(&mut source, Ok)
            .expect_err("read the same data for each strip");
        assert!(error.to_string().contains("over and over"), "{error}");
    }

    #[test]
    fn an_rgb_tiff_that_changed_since_it_was_checked_is_an_error() {
        let tiff =
            |width, height| encoded(&DynamicImage::new_rgb8(width, height), ImageFormat::Tiff);
        let rgb = RgbTiff::of(&mut io::Cursor::new(tiff(64, 48)))
            .expect("read size")
            .expect("not taken for an RGB TIFF");
        let error = rgb
            .decode(&mut io::Cursor::new(tiff(48, 64)), Ok)
            .expect_err("decode another image");
        assert!(matches!(error, Error::ChangedWhileRead), "{error}");
    }

    #[test]
    fn an_rgb_tiff_of_another_length_since_it_was_checked_is_an_error() {
        let mut tiff = rgb_tiff(false, false);
        let rgb = RgbTiff::of(&mut io::Cursor::new(&tiff))
            .expect("read size")
            .expect("not taken for an RGB TIFF");
        tiff.push(0);
        let error = rgb
            .decode(&mut io::Cursor::new(tiff), Ok)
            .expect_err("decode a longer file");
        assert!(matches!(error, Error::ChangedWhileRead), "{error}");
    }

    #[test]
    fn an_rgb_tiff_with_another_layout_since_it_was_checked_is_an_error() {
        let other = encoded(&DynamicImage::new_rgb8(5, 3), ImageFormat::Tiff);
        let rgb = RgbTiff::of(&mut io::Cursor::new(rgb_tiff(false, false)))
            .expect("read size")
            .expect("not taken for an RGB TIFF");
        let error = rgb
            .decode(&mut io::Cursor::new(other), Ok)
            .expect_err("decode another layout");
        assert!(matches!(error, Error::ChangedWhileRead), "{error}");
    }

    #[test]
    fn an_rgb_tiff_that_is_no_longer_one_is_an_error() {
        let rgb = RgbTiff::of(&mut io::Cursor::new(rgb_tiff(false, false)))
            .expect("read size")
            .expect("not taken for an RGB TIFF");
        let png = encoded(&DynamicImage::new_rgb8(5, 3), ImageFormat::Png);
        for other in [rgb_tiff(false, true), png] {
            let error = rgb
                .decode(&mut io::Cursor::new(other), Ok)
                .expect_err("decode another kind of image");
            assert!(matches!(error, Error::ChangedWhileRead), "{error}");
        }
    }

    #[test]
    fn an_rgb_tiff_of_an_unknown_compression_fails_as_in_the_image_crate() {
        let mut tiff = rgb_tiff(false, false);
        // The value of the fourth tag, the compression.
        tiff[10 + 3 * 12 + 8..10 + 3 * 12 + 10].copy_from_slice(&34_712_u16.to_le_bytes());
        let mut source = io::Cursor::new(&tiff);
        let rgb = RgbTiff::of(&mut source)
            .expect("read size")
            .expect("not taken for an RGB TIFF");
        let error = rgb
            .decode(&mut source, Ok)
            .expect_err("decode an unknown compression");
        let expected = image::load_from_memory(&tiff).expect_err("decode with image");
        assert_eq!(error.to_string(), Error::from(expected).to_string());
    }

    #[test]
    fn a_tiff_that_changed_after_the_last_check_is_an_error() {
        let rgb = RgbTiff::of(&mut io::Cursor::new(rgb_tiff(false, false)))
            .expect("read size")
            .expect("not taken for an RGB TIFF");
        // The last tag, the planar configuration, as a sample format: float.
        let mut float = rgb_tiff(false, false);
        float[10 + 9 * 12..10 + 9 * 12 + 2].copy_from_slice(&339_u16.to_le_bytes());
        float[10 + 9 * 12 + 8] = 3;
        // All fit in the buffer.
        for other in [
            encoded(&DynamicImage::new_rgb8(3, 3), ImageFormat::Tiff),
            encoded(&DynamicImage::new_luma8(5, 3), ImageFormat::Tiff),
            float,
            rgb_tiff(false, true),
        ] {
            let error = read_tiff(&mut io::Cursor::new(other), &rgb, &mut [0; 3 * 5 * 3])
                .expect_err("decode another image");
            assert!(matches!(error, Error::ChangedWhileRead), "{error}");
        }
    }

    /// A file that becomes `after` at the `seeks`th seek to `at`.
    struct Changing {
        file: io::Cursor<Vec<u8>>,
        after: Vec<u8>,
        at: u64,
        seeks: usize,
    }

    impl Read for Changing {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.file.read(buf)
        }
    }

    impl BufRead for Changing {
        fn fill_buf(&mut self) -> io::Result<&[u8]> {
            self.file.fill_buf()
        }

        fn consume(&mut self, amount: usize) {
            self.file.consume(amount);
        }
    }

    impl Seek for Changing {
        fn seek(&mut self, to: io::SeekFrom) -> io::Result<u64> {
            let position = self.file.seek(to)?;
            if position == self.at && self.seeks > 0 {
                self.seeks -= 1;
                if self.seeks == 0 {
                    self.file.get_mut().clone_from(&self.after);
                }
            }
            Ok(position)
        }
    }

    /// [`rgb_tiff`] in strips with the value of `tag`, which takes the place of
    /// the planar configuration, at the end of the file, and that offset.
    fn rgb_tiff_with(tag: u16, kind: u16, count: u32, value: &[u8]) -> (Vec<u8>, u64) {
        let mut tiff = rgb_tiff(false, false);
        let at = u32::try_from(tiff.len()).expect("offset over u32");
        let entry = 10 + 9 * 12;
        tiff[entry..entry + 2].copy_from_slice(&tag.to_le_bytes());
        tiff[entry + 2..entry + 4].copy_from_slice(&kind.to_le_bytes());
        tiff[entry + 4..entry + 8].copy_from_slice(&count.to_le_bytes());
        tiff[entry + 8..entry + 12].copy_from_slice(&at.to_le_bytes());
        tiff.extend(value);
        (tiff, at.into())
    }

    /// An RGB TIFF with a `format` for each sample and the predictor of floats.
    fn rgb_tiff_with_formats(format: u8) -> (Vec<u8>, u64) {
        let (mut tiff, at) = rgb_tiff_with(339, 3, 3, &[format, 0].repeat(3));
        // The fourth tag, the compression, which is none without it.
        let entry = 10 + 3 * 12;
        tiff[entry..entry + 2].copy_from_slice(&317_u16.to_le_bytes());
        tiff[entry + 8] = 3;
        (tiff, at)
    }

    #[test]
    fn a_tiff_is_stored_as_rgb_only_if_the_decoder_reads_it_so() {
        let ((float, formats), (integer, _)) = (rgb_tiff_with_formats(3), rgb_tiff_with_formats(1));
        let planes = |count: u64| rgb_tiff_with(284, 16, 1, &count.to_le_bytes());
        let ((mut planar, planar_at), (chunky, _)) = (planes(2), planes(1));
        // One strip for each of the three planes, not two for all: rows per strip.
        planar[10 + 7 * 12 + 8] = 3;
        for entry in [5, 8] {
            planar[10 + entry * 12 + 4] = 3;
        }
        for (before, after, at) in [(float, integer, formats), (planar, chunky, planar_at)] {
            let mut decoder = tiff::decoder::Decoder::new(Changing {
                file: io::Cursor::new(before),
                after,
                at,
                seeks: 2,
            })
            .expect("read header");
            assert!(!is_stored_as_rgb(&mut decoder).expect("read layout"));
            assert_eq!(decoder.inner().seeks, 0, "the tag is not read again");
        }
    }

    #[test]
    fn an_rgb_tiff_is_decoded_only_with_the_header_that_was_checked() {
        let ((float, formats), (integer, _)) = (rgb_tiff_with_formats(3), rgb_tiff_with_formats(1));
        // Read with the header, and again as a tag.
        let [header, tag] =
            [(&float, &integer), (&integer, &float)].map(|(before, after)| Changing {
                file: io::Cursor::new(before.clone()),
                after: after.clone(),
                at: formats,
                seeks: 2,
            });
        // Of the same size, with other tiles and with more samples.
        let [tiles, samples] = [(1, 48), (2, 32)].map(|(extra, tile_width)| Changing {
            file: io::Cursor::new(tiff_with_tile(20, extra, tile_width)),
            after: Vec::new(),
            at: 0,
            seeks: 0,
        });
        let checked_tiff = tiff_with_tile(20, 1, 32);
        for (checked, mut source) in [
            (&integer, header),
            (&integer, tag),
            (&checked_tiff, tiles),
            (&checked_tiff, samples),
        ] {
            let rgb = RgbTiff::of(&mut io::Cursor::new(checked))
                .expect("read size")
                .expect("not taken for an RGB TIFF");
            let (width, height) = rgb.dimensions;
            let error = read_tiff(
                &mut source,
                &rgb,
                &mut vec![0; (3 * width * height) as usize],
            )
            .expect_err("decode with another header");
            assert!(matches!(error, Error::ChangedWhileRead), "{error}");
        }
    }

    #[test]
    fn the_image_crate_decodes_a_tiff_only_with_the_header_that_was_checked() {
        let tiff = tiff_with_tile(20, 1, 32);
        // The first tag, the width, as one that is not known.
        let mut unreadable = tiff.clone();
        unreadable[10..12].copy_from_slice(&65_000_u16.to_le_bytes());
        for (before, after) in [
            (&tiff, tiff_with_tile(20, 1, 48)),
            (&tiff, tiff_with_tile(20, 2, 32)),
            (&unreadable, tiff.clone()),
        ] {
            // The `image` crate is the fourth to read from the start.
            let error = FullSize::of(&mut Changing {
                file: io::Cursor::new(before.clone()),
                after,
                at: 0,
                seeks: 4,
            })
            .expect_err("open another layout");
            assert!(matches!(error, Error::ChangedWhileRead), "{error}");
        }
    }

    /// A TIFF of 64x32 pixels in two tiles that share one JPEG, in gray or RGB,
    /// and the offset of that JPEG.
    fn tiff_with_shared_jpeg(jpeg: &[u8], is_rgb: bool) -> (Vec<u8>, u64) {
        let mut tiff = tiff_with_jpeg_tiles((64, 32), (32, 32), jpeg);
        if is_rgb {
            // The values of the fifth and sixth tags: RGB, in three samples.
            tiff[10 + 4 * 12 + 8] = 2;
            tiff[10 + 5 * 12 + 8] = 3;
        }
        let at = (tiff.len() - jpeg.len()) as u64;
        (tiff, at)
    }

    #[test]
    fn a_jpeg_in_a_tiff_is_compared_with_the_header_that_was_checked() {
        for is_rgb in [false, true] {
            let jpeg = |side| {
                let image = if is_rgb {
                    DynamicImage::new_rgb8(side, side)
                } else {
                    DynamicImage::new_luma8(side, side)
                };
                encoded(&image, ImageFormat::Jpeg)
            };
            // A comment makes the checked header longer than the other file.
            let other = jpeg(64);
            let length = u16::try_from(other.len()).expect("length over u16");
            let mut checked = jpeg(32);
            let mut comment = vec![0xFF, 0xFE];
            comment.extend(length.to_be_bytes());
            comment.resize(2 + usize::from(length), 0);
            checked.splice(2..2, comment);
            let mut padded = other.clone();
            padded.resize(checked.len(), 0);

            let (before, at) = tiff_with_shared_jpeg(&checked, is_rgb);
            let (same_length, _) = tiff_with_shared_jpeg(&padded, is_rgb);
            let mut shorter = same_length.clone();
            shorter.truncate(same_length.len() - padded.len() + other.len());
            for (after, is_changed) in [
                (before.clone(), false),
                (same_length, true),
                (shorter, true),
            ] {
                // The check reads it for each tile, and then the decoder does.
                let mut source = Changing {
                    file: io::Cursor::new(before.clone()),
                    after,
                    at,
                    seeks: 3,
                };
                let start = &mut io::Cursor::new(&before);
                let result = match RgbTiff::of(start).expect("read size") {
                    Some(rgb) => rgb.decode(&mut source, |_| Ok(())),
                    None => FullSize::of(start).expect("read size").decode(
                        &mut source,
                        0,
                        |_, _| Ok(()),
                    ),
                };
                assert_eq!(source.seeks, 0, "the jpeg is not read again");
                if is_changed {
                    let error = result.expect_err("decode another jpeg");
                    assert!(matches!(error, Error::ChangedWhileRead), "{error}");
                } else {
                    result.expect("decode an unchanged file");
                }
            }
        }
    }

    #[test]
    fn each_jpeg_in_a_tiff_is_compared_with_its_own_header() {
        // The header has the quality in its tables.
        let jpeg = |side, quality| {
            let mut jpeg = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, quality)
                .encode_image(&DynamicImage::new_luma8(side, side))
                .expect("encode test jpeg");
            jpeg.resize(1000, 0);
            jpeg
        };
        // The data of the first tile comes last.
        let with_tiles = |first: &[u8], second: &[u8]| {
            let (mut tiff, at) = tiff_with_shared_jpeg(&[second, first].concat(), false);
            let lists = tiff_data_offset(10) as usize;
            let at = u32::try_from(at).expect("offset over u32");
            let values = [at + 1000, at, 1000, 1000].map(u32::to_le_bytes);
            tiff[lists..lists + 16].copy_from_slice(values.as_flattened());
            (tiff, at.into())
        };
        let (tiff, second) = with_tiles(&jpeg(32, 90), &jpeg(32, 50));
        let full = FullSize::of(&mut io::Cursor::new(&tiff)).expect("read size");
        full.decode(&mut io::Cursor::new(&tiff), 0, |_, _| Ok(()))
            .expect("decode an unchanged file");

        for (after, at) in [
            (with_tiles(&jpeg(64, 90), &jpeg(32, 50)).0, second + 1000),
            (with_tiles(&jpeg(32, 90), &jpeg(64, 50)).0, second),
        ] {
            // The check reads each once, and then the decoder does.
            let mut source = Changing {
                file: io::Cursor::new(tiff.clone()),
                after,
                at,
                seeks: 2,
            };
            let error = full
                .decode(&mut source, 0, |_, _| Ok(()))
                .expect_err("decode another jpeg");
            assert!(matches!(error, Error::ChangedWhileRead), "{error}");
        }
    }

    #[test]
    fn a_jpeg_in_a_tiff_can_have_its_tables_apart() {
        let pixels = image::GrayImage::from_pixel(32, 32, image::Luma([100]));
        let jpeg = encoded(&pixels.into(), ImageFormat::Jpeg);
        let (whole, _) = tiff_with_shared_jpeg(&jpeg, false);
        let segment = |marker| {
            jpeg.windows(2)
                .position(|bytes| bytes == [0xFF, marker])
                .expect("no such segment")
        };
        let scan = segment(0xDA);
        // With a marker, the length and the size, and three bytes per component.
        let (before, rest) = jpeg.split_at(segment(0xC0));
        let (frame, after) = rest.split_at(2 + 8 + 3);
        let after = &after[..scan - before.len() - frame.len()];
        let tables = [before, after, &[0xFF, 0xD9]].concat();
        let strip = [&[0xFF, 0xD8], frame, &jpeg[scan..]].concat();
        assert!(strip.len() < tables.len(), "a long strip");
        let (mut apart, _) = tiff_with_shared_jpeg(&strip, false);
        // In place of the samples per pixel, which are one without it.
        let entry = 10 + 5 * 12;
        let at = u32::try_from(apart.len()).expect("offset over u32");
        let length = u32::try_from(tables.len()).expect("length over u32");
        apart[entry..entry + 2].copy_from_slice(&347_u16.to_le_bytes());
        apart[entry + 2..entry + 4].copy_from_slice(&7_u16.to_le_bytes());
        apart[entry + 4..entry + 8].copy_from_slice(&length.to_le_bytes());
        apart[entry + 8..entry + 12].copy_from_slice(&at.to_le_bytes());
        apart.extend(tables);

        let decoded = |tiff| {
            let mut source = io::Cursor::new(tiff);
            FullSize::of(&mut source)
                .expect("read size")
                .decode(&mut source, 0, |image, _| Ok(image))
                .expect("decode jpeg in tiff")
        };
        assert_eq!(decoded(apart.clone()), decoded(whole));

        // The last byte of the header, before the image data.
        let strip_at = apart
            .windows(strip.len())
            .position(|bytes| bytes == strip)
            .expect("no strip");
        let scan_at = 2 + frame.len();
        let end = scan_at + 2 + usize::from(strip[scan_at + 3]);
        let mut other = apart.clone();
        other[strip_at + end - 1] ^= 1;
        let full = FullSize::of(&mut io::Cursor::new(&apart)).expect("read size");
        // The check reads it for each tile, and then the decoder does.
        let mut source = Changing {
            file: io::Cursor::new(apart),
            after: other,
            at: strip_at as u64,
            seeks: 3,
        };
        let error = full
            .decode(&mut source, 0, |_, _| Ok(()))
            .expect_err("decode another jpeg");
        assert!(matches!(error, Error::ChangedWhileRead), "{error}");
        assert_eq!(source.seeks, 0, "the jpeg is not read again");
    }

    #[test]
    fn an_rgb_tiff_counts_the_jpeg_in_its_tiles() {
        let jpeg = encoded(&DynamicImage::new_rgb8(32, 32), ImageFormat::Jpeg);
        let (tiff, _) = tiff_with_shared_jpeg(&jpeg, true);
        let rgb = RgbTiff::of(&mut io::Cursor::new(tiff))
            .expect("read size")
            .expect("not taken for an RGB TIFF");
        // A row, the grown copy, the pixels with their coefficients, and the
        // header that the tiles share, which can be held twice.
        let tile = 3 * 32 + 2 * jpeg.len() + 5 * 3 * 32 * 32;
        assert_eq!(rgb.strip_memory, tile + 2 * size_of::<StripHeader>());
    }

    #[test]
    fn a_tiff_is_opened_only_with_the_lists_that_were_checked() {
        let count = MAX_TIFF_VALUES + 1;
        let (long, list) = rgb_tiff_with(339, 1, count, &vec![1; count as usize]);
        let mut tiff = rgb_tiff(false, false);
        tiff.resize(long.len(), 0);
        // The first tag, the width, as one that is not known.
        let mut unreadable = tiff.clone();
        unreadable[10..12].copy_from_slice(&65_000_u16.to_le_bytes());
        // Of 16 bits, which follow the lists of the two strips.
        let (mut float, _) = rgb_tiff_with_formats(3);
        let bits = tiff_data_offset(10) as usize + 16;
        float[bits..bits + 6].copy_from_slice(&[16, 0].repeat(3));
        float.resize(long.len(), 0);
        // The third to read from the start is the decoder that the check uses,
        // and the fourth the `image` crate.
        for (before, seeks) in [(tiff, 3), (unreadable, 4), (float, 4)] {
            let mut source = Changing {
                file: io::Cursor::new(before),
                after: long.clone(),
                at: 0,
                seeks,
            };
            let error = FullSize::of(&mut source).expect_err("open with a longer list");
            assert!(matches!(error, Error::ChangedWhileRead), "{error}");
            assert_eq!(source.seeks, 0, "the header is not read again");
            assert!(source.file.position() < list, "the list is read");
        }
    }

    #[test]
    fn a_tag_that_the_check_cannot_read_is_an_error() {
        let jpeg = encoded(&DynamicImage::new_luma8(32, 32), ImageFormat::Jpeg);
        let (tiles, jpeg_at) = tiff_with_shared_jpeg(&jpeg, false);
        let strips = rgb_tiff(false, false);
        let number = |value: u64| (16_u16, 1_u32, value.to_le_bytes().to_vec());
        let list = |tiff: &[u8], entry: usize| {
            let at = &tiff[10 + entry * 12 + 8..][..4];
            let at = u32::from_le_bytes(at.try_into().expect("not an offset")) as usize;
            (4, 2, tiff[at..at + 8].to_vec())
        };
        let tables = (7, 5, b"\xFF\xD8\0\xFF\xD9".to_vec());
        assert_eq!(list(&tiles, 8).2[..4], jpeg_at.to_le_bytes()[..4]);
        // The planar configuration and the tables take the place of the samples
        // per pixel, which are one without it.
        for (tiff, entry, tag, (kind, count, value)) in [
            (&tiles, 2, 258_u16, number(8)),
            (&tiles, 3, 259, number(7)),
            (&tiles, 5, 277, number(1)),
            (&tiles, 5, 284, number(1)),
            (&tiles, 5, 347, tables),
            (&tiles, 8, 324, list(&tiles, 8)),
            (&tiles, 9, 325, list(&tiles, 9)),
            (&strips, 5, 273, list(&strips, 5)),
            (&strips, 8, 279, list(&strips, 8)),
        ] {
            // At the end of the file, which the decoder still finds there.
            let at = u32::try_from(tiff.len()).expect("offset over u32");
            let mut whole = tiff.clone();
            let field = &mut whole[10 + entry * 12..][..12];
            field[..2].copy_from_slice(&tag.to_le_bytes());
            field[2..4].copy_from_slice(&kind.to_le_bytes());
            field[4..8].copy_from_slice(&count.to_le_bytes());
            field[8..].copy_from_slice(&at.to_le_bytes());
            whole.extend(value);
            check_tiff(&mut io::Cursor::new(&whole))
                .map(|_| ())
                .expect("check an unchanged file");
            let result = check_tiff(&mut Changing {
                file: io::Cursor::new(whole),
                after: tiff.clone(),
                at: at.into(),
                seeks: 2,
            });
            let is_read_error = matches!(result, Err(Error::Image(ImageError::IoError(_))));
            assert!(is_read_error, "tag {tag}");
        }
    }

    #[test]
    fn a_tiff_that_changed_during_its_check_is_an_error() {
        let tiff = rgb_tiff(false, false);
        // A BigTIFF, whose table at 16 can also be read as the end of one at 8.
        let mut big = b"II+\0\x08\0\0\0\x10".to_vec();
        big.resize(tiff.len(), 0);
        let mut other = tiff.clone();
        other[10..12].copy_from_slice(&65_000_u16.to_le_bytes());
        // Before the lists are checked, and after.
        for (after, seeks) in [(big, 1), (other, 2)] {
            let result = check_tiff(&mut Changing {
                file: io::Cursor::new(tiff.clone()),
                after,
                at: 0,
                seeks,
            });
            assert!(matches!(result, Err(Error::ChangedWhileRead)));
        }
    }

    #[test]
    fn the_image_crate_never_opens_a_tiff_of_16_bit_floats() {
        let [(float, formats), (integer, _)] = [3, 1].map(|format| {
            let (mut tiff, at) = rgb_tiff_with_formats(format);
            // The bits of each sample follow the lists of the two strips.
            let bits = tiff_data_offset(10) as usize + 16;
            tiff[bits..bits + 6].copy_from_slice(&[16, 0].repeat(3));
            (tiff, at)
        });
        let error = FullSize::of(&mut io::Cursor::new(&float)).expect_err("open floats of 16 bits");
        assert!(
            matches!(error, Error::Image(ImageError::Unsupported(_))),
            "{error}"
        );

        let mut source = Changing {
            file: io::Cursor::new(float),
            after: integer,
            at: formats,
            seeks: 4,
        };
        let changed = FullSize::of(&mut source).expect_err("open floats as integers");
        assert!(matches!(changed, Error::ChangedWhileRead), "{changed}");
        assert_eq!(source.seeks, 0, "the tag is not read again");
    }

    #[test]
    fn a_long_tiff_header_is_not_kept() {
        let mut source = Recorded {
            source: io::repeat(0).take(MAX_TIFF_HEADER as u64 + 1),
            read: Some(Vec::new()),
        };
        io::copy(&mut source, &mut io::sink()).expect_err("read a header over the limit");
        let kept = source.read.expect("nothing kept").len();
        assert!(kept <= MAX_TIFF_HEADER, "{kept}");
    }

    #[test]
    fn a_tiff_that_ends_in_its_header_has_changed() {
        let tiff = tiff_with_tile(20, 1, 32);
        let rgb = RgbTiff::of(&mut io::Cursor::new(&tiff))
            .expect("read size")
            .expect("not taken for an RGB TIFF");
        for length in [0, 1, 4, 20, 100] {
            let error = read_tiff(
                &mut io::Cursor::new(&tiff[..length]),
                &rgb,
                &mut [0; 3 * 20 * 20],
            )
            .expect_err("decode part of a header");
            assert!(
                matches!(error, Error::ChangedWhileRead),
                "{length}: {error}"
            );
        }
    }

    #[test]
    fn an_image_that_takes_other_memory_than_was_reserved_is_an_error() {
        let tile = tiff_with_tile(20, 1, 32);
        // As many bytes in each row, but not as many as RGB.
        let rgb = encoded(&DynamicImage::new_rgb8(16, 8), ImageFormat::Tiff);
        let gray = encoded(&DynamicImage::new_luma8(48, 8), ImageFormat::Tiff);
        let cmyk = tiff_with_depth_without_pixels(16, 8, 4, 1);
        // The value of the fifth tag: RGB, which has an alpha with four samples.
        let mut rgba = cmyk.clone();
        rgba[10 + 4 * 12 + 8] = 2;
        let png = |side| encoded(&DynamicImage::new_rgb8(side, side), ImageFormat::Png);
        for (tiff, other) in [
            (&tile, tiff_with_tile(20, 1, 48)),
            (&tile, tiff_with_tile(20, 2, 32)),
            (&tile, tiff_with_tile(21, 1, 32)),
            (&rgb, gray),
            (&cmyk, rgba),
            (&tile, png(20)),
            (&png(20), png(21)),
        ] {
            let full = FullSize::of(&mut io::Cursor::new(tiff)).expect("read size");
            let error = full
                .decode(&mut io::Cursor::new(other), 0, |_, _| Ok(()))
                .expect_err("decode another layout");
            assert!(matches!(error, Error::ChangedWhileRead), "{error}");
        }
    }

    #[test]
    fn an_rgb_tiff_with_a_strip_over_the_limit_is_refused() {
        let mut tiff = rgb_tiff(false, false);
        // The list of byte counts follows the list of the two offsets.
        let counts = tiff_data_offset(10) as usize + 8;
        let over = u32::try_from(MAX_UNPACKED + 1).expect("limit over u32");
        tiff[counts..counts + 4].copy_from_slice(&over.to_le_bytes());
        let mut source = io::Cursor::new(&tiff);
        let rgb = RgbTiff::of(&mut source)
            .expect("read size")
            .expect("not taken for an RGB TIFF");
        let error = rgb
            .decode(&mut source, Ok)
            .expect_err("accept a long strip");
        assert!(
            matches!(error, Error::ImageBuffersTooLarge { .. }),
            "{error}"
        );
    }

    #[test]
    fn an_rgb_tiff_of_a_large_camera_can_be_one_strip() {
        // 136 MB, over the default limit of the decoder. Fails at the missing
        // pixels, so past the limits.
        let tiff = tiff_with_depth_without_pixels(8256, 5504, 3, 1);
        let error = generate_photo_thumbnail(&tiff, Orientation::Normal, 32)
            .expect_err("decode missing pixels");
        assert!(
            matches!(&error, Error::Image(ImageError::IoError(e))
                if e.kind() == io::ErrorKind::UnexpectedEof),
            "{error}"
        );
    }

    #[test]
    fn an_rgb_tiff_reserves_less_than_its_pixels_twice() {
        let tiff = encoded(&DynamicImage::new_rgb8(64, 48), ImageFormat::Tiff);
        let (thumbnail, reserved) = reservations_of(&PIXELS, || {
            generate_photo_thumbnail(&tiff, Orientation::Normal, 32)
        });
        thumbnail.expect("decode test tiff");
        // With one row of a strip.
        let pixels: usize = 3 * 64 * 48;
        assert_eq!(reserved, [pixels + (4 * pixels).div_ceil(5) + 3 * 64]);
    }

    #[test]
    fn full_size_counts_the_canvas_and_tables_of_a_webp() {
        let webp = encoded(&DynamicImage::new_rgb8(64, 48), ImageFormat::WebP);
        let full = FullSize::of(&mut io::Cursor::new(&webp)).expect("read size");
        assert_eq!(full.buffers, 202 * webp.len() + 8 * 64 * 48);
    }

    #[test]
    fn full_size_counts_no_more_than_the_limits() {
        let limit = usize::try_from(MAX_IMAGE_MEMORY).expect("limit fits usize");
        let tables = usize::try_from(MAX_WEBP_TABLES).expect("limit fits usize");
        let pixels = DynamicImage::new_rgb8(64, 48);
        let mut png = encoded(&pixels, ImageFormat::Png);
        // After the signature and the header chunk.
        png.splice(33..33, png_chunk(*b"tEXt", &vec![b'a'; 20 << 20]));
        for (mut data, length, expected) in [
            (png, 200 << 20, limit),
            (
                encoded(&pixels, ImageFormat::WebP),
                6 << 20,
                2 * (6 << 20) + 8 * 64 * 48 + tables,
            ),
        ] {
            data.resize(length, 0);
            let full = FullSize::of(&mut io::Cursor::new(&data)).expect("read size");
            assert_eq!(full.buffers, expected);
        }
    }

    #[test]
    fn reading_a_header_reserves_what_it_copies() {
        let jpeg = real_jpeg(64, 48);
        let mut png = encoded(&DynamicImage::new_rgb8(64, 48), ImageFormat::Png);
        // After the signature and the header chunk.
        png.splice(33..33, png_chunk(*b"tEXt", &vec![b'a'; 20 << 20]));
        let metadata = usize::try_from(PNG_METADATA_MEMORY).expect("limit fits usize");

        let of_jpeg = || FullSize::of_jpeg(&jpeg).expect("read jpeg size");
        assert_eq!(reservations_of(&PIXELS, of_jpeg).1, [jpeg.len()]);
        let of_png = || FullSize::of(&mut io::Cursor::new(&png)).expect("read png size");
        assert_eq!(
            reservations_of(&PIXELS, of_png).1,
            [3 * png.len() + metadata]
        );
    }

    #[test]
    fn a_large_color_profile_is_dropped_without_failing_the_png() {
        let limit = usize::try_from(PNG_METADATA_MEMORY).expect("limit fits usize");
        for (size, kept) in [(1000, true), (limit + (4 << 20), false)] {
            let mut png = Vec::new();
            let mut encoder = image::codecs::png::PngEncoder::new(&mut png);
            encoder
                .set_icc_profile(vec![0; size])
                .expect("set color profile");
            encoder
                .write_image(&[0; 3], 1, 1, ExtendedColorType::Rgb8)
                .expect("encode test png");

            let mut source = io::Cursor::new(&png);
            let Opened { mut decoder, .. } =
                open_image(&mut source, PNG_METADATA_MEMORY).expect("open png");
            let profile = decoder.icc_profile().expect("read color profile");
            assert_eq!(profile.is_some(), kept, "{size} bytes");
        }
    }
}
