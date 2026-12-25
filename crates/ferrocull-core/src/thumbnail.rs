//! Thumbnail generation for images and RAW files.
//!
//! Strategy:
//! - JPEG: Downscale during decode with libjpeg-turbo, then resize the rest of
//!   the way with `fast_image_resize` (SIMD, RGB/U8x3)
//! - PNG: Load with the image crate, same `fast_image_resize` path
//! - RAW files: Extract embedded JPEG preview, same decode/resize path
//!
//! All public functions return JPEG bytes (`Vec<u8>`), suitable for both
//! disk caching and `iced::widget::image::Handle::from_bytes()`.
//!
//! RAW sensor data is never decoded, for the thumbnail or for the preview
//! ([`extract_largest_preview`]): decoding is an order of magnitude slower
//! than reading the camera's embedded JPEG, and that speed is what Photo
//! Mechanic users expect. The cost is a ceiling: a preview is only as large
//! as the JPEG the firmware embedded. A feature that needs real RAW pixels
//! (focus peaking, a pixel-accurate view) gets its own path, not this one.

use std::{
    cmp::Reverse,
    ffi::OsStr,
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek},
    ops::Range,
    path::{Path, PathBuf},
};

use fast_image_resize::{PixelType, ResizeAlg, ResizeOptions, Resizer, images::Image};
use ferrocull_media::{FileCategory, categorize_extension};
use image::{
    DynamicImage, ImageDecoder, ImageEncoder, ImageError, ImageFormat, ImageReader, RgbImage,
};
use jiff::{civil, tz::TimeZone};

use crate::{
    bounded_read,
    file_window::{CHUNK_SIZE, FileWindow},
    media::{CaptureSettings, CaptureTime},
    memory_budget::{COEFFICIENTS, FILE_BODIES, PIXELS},
    webp,
};

/// Bytes at the head of a file in which its EXIF is looked for. The parser
/// takes many times the size of a malformed tag, so it never gets more.
pub(crate) const EXIF_HEAD_SIZE: usize = 512 * 1024;

/// Largest photo read into memory, and largest JPEG in any file, in bytes. A
/// 150-megapixel JPEG at the highest quality is under 200 MB. A larger file of
/// another format, such as a TIFF with layers, is decoded from disk.
pub(crate) const MAX_PHOTO_SIZE: u64 = MAX_JPEG_SIZE as u64;
const MAX_JPEG_SIZE: usize = 512 * 1024 * 1024;

/// Largest RAW file searched to its end for a preview, in bytes. A single
/// exposure is at most about 300 MB, but a sensor-shift composite of 400
/// megapixels, stored as three uncompressed 16-bit samples per pixel, is 2.4 GB.
const MAX_RAW_SIZE: u64 = 3 * 1024 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error reading {}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("image processing error: {0}")]
    Image(#[from] ImageError),
    #[error("JPEG decode error: {0}")]
    JpegDecode(String),
    #[error("JPEG of {width}x{height} pixels is too large to decode")]
    JpegTooLarge { width: usize, height: usize },
    #[error("JPEG of {size} bytes is too short for its {width}x{height} pixels")]
    JpegTooShort {
        size: usize,
        width: usize,
        height: usize,
    },
    #[error(
        "embedded preview of {pixels} pixels exceeds what is left of the {limit} decoded per RAW file"
    )]
    TooManyPixels { pixels: u64, limit: u64 },
    #[error(
        "image of {width}x{height} pixels takes {bytes} bytes, over the limit of {limit} bytes"
    )]
    ImageTooLarge {
        width: u32,
        height: u32,
        bytes: u64,
        limit: u64,
    },
    #[error("image of {width}x{height} pixels is empty")]
    EmptyImage { width: u32, height: u32 },
    #[error(
        "WebP frame of {}x{} pixels where the file declares {}x{} pixels",
        frame.0, frame.1, expected.0, expected.1
    )]
    WebpFrameSize {
        frame: (u32, u32),
        expected: (u32, u32),
    },
    #[error("a photo cannot be in the {0:?} format")]
    NotAPhotoFormat(ImageFormat),
    #[error("image takes over {limit} bytes besides its pixels")]
    ImageBuffersTooLarge { limit: u64 },
    #[error("resize failed: {0}")]
    Resize(String),
    #[error("unsupported file format: {}", path.display())]
    UnsupportedFormat { path: PathBuf },
    #[error("no embedded preview in RAW file: {}", path.display())]
    NoEmbeddedPreview { path: PathBuf },
}

/// Extract the largest embedded JPEG from a file for full-screen preview.
///
/// Returns JPEG bytes. For JPEG/PNG with orientation == 1, returns the original
/// file bytes directly (zero decode). Otherwise decodes, orients, and re-encodes,
/// as it does with a file too large to return.
///
/// For RAW files, extracts the largest embedded JPEG preview.
pub fn extract_largest_preview(path: &Path) -> Result<Vec<u8>, Error> {
    let ext = path.extension().and_then(OsStr::to_str);
    let category = ext
        .and_then(categorize_extension)
        .ok_or_else(|| Error::UnsupportedFormat {
            path: path.to_path_buf(),
        })?;

    let io_error = |source| Error::Io {
        path: path.to_path_buf(),
        source,
    };
    match category {
        FileCategory::Photo => {
            let mut file = File::open(path).map_err(io_error)?;
            let size = file.metadata().map_err(io_error)?.len();
            let mut head = Vec::new();
            (&mut file)
                .take(FORMAT_HEAD_SIZE)
                .read_to_end(&mut head)
                .map_err(io_error)?;
            // The caller decodes the bytes returned here, by their content too.
            if photo_format(&head)? == ImageFormat::WebP {
                webp::check_frame_size(&mut BufReader::new(&file))?;
            }
            file.rewind().map_err(io_error)?;
            if !is_read_whole(size, &head) {
                let mut file = BufReader::new(file);
                let orientation = Orientation::read(&mut file);
                return reorient(&mut file, orientation);
            }
            let body = bounded_read::size_within(&file, MAX_PHOTO_SIZE).map_err(io_error)?;
            FILE_BODIES.with(body, || {
                let mut data = Vec::new();
                bounded_read::read_rest(&mut file, &mut data, MAX_PHOTO_SIZE).map_err(io_error)?;
                match Orientation::of(&data) {
                    Orientation::Normal => Ok(data),
                    orientation => reorient_bytes(&data, orientation),
                }
            })
        }
        FileCategory::Raw => extract_raw_largest_preview(path),
        FileCategory::Video | FileCategory::Sidecar => Err(Error::UnsupportedFormat {
            path: path.to_path_buf(),
        }),
    }
}

/// Whether a photo of `size` bytes that starts with `head` is to be read whole:
/// any photo within [`MAX_PHOTO_SIZE`], and a JPEG over it, which is an error.
/// The others are decoded from disk.
pub(crate) fn is_read_whole(size: u64, head: &[u8]) -> bool {
    size <= MAX_PHOTO_SIZE || is_jpeg_magic(head)
}

/// Most bytes of a RAW file held while searching it. Half of it holds the
/// longest span that is looked for.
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
fn extract_raw_largest_preview(path: &Path) -> Result<Vec<u8>, Error> {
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

/// Decode an image in memory, apply `orientation`, and encode the result as a
/// JPEG. Orients at full resolution: previews keep their native size for
/// full-screen display.
fn reorient_bytes(data: &[u8], orientation: Orientation) -> Result<Vec<u8>, Error> {
    if !is_jpeg_magic(data) {
        return reorient(&mut io::Cursor::new(data), orientation);
    }
    reorient_sized(
        &mut io::Cursor::new(data),
        &FullSize::of_jpeg(data)?,
        orientation,
    )
}

/// As [`reorient_bytes`], for a `source` that is not a JPEG.
fn reorient(
    source: &mut (impl BufRead + Seek),
    orientation: Orientation,
) -> Result<Vec<u8>, Error> {
    let full = FullSize::of(source)?;
    reorient_sized(source, &full, orientation)
}

fn reorient_sized(
    source: &mut (impl BufRead + Seek),
    full: &FullSize,
    orientation: Orientation,
) -> Result<Vec<u8>, Error> {
    // The rotated image exists next to the stored one, then next to its own
    // RGB copy.
    full.decode(source, full.stored.max(full.rgb()), |img| {
        encode_jpeg(&orientation.apply(img).into_rgb8(), PREVIEW_JPEG_QUALITY)
    })
}

/// JPEG quality for thumbnails (small images, size matters more than quality).
const THUMBNAIL_JPEG_QUALITY: u8 = 80;

/// JPEG quality for full-screen previews (quality matters).
const PREVIEW_JPEG_QUALITY: u8 = 92;

/// EXIF orientation (TIFF 6.0 tag 0x0112): the transform that takes stored
/// pixels to display orientation. Absent, unreadable, or out-of-range tag
/// values are [`Orientation::Normal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Orientation {
    #[default]
    Normal,
    FlipHorizontal,
    Rotate180,
    FlipVertical,
    Transpose,
    Rotate90,
    Transverse,
    Rotate270,
}

impl Orientation {
    /// Read from the photo `data`: as [`Self::read`] does, or else from a chunk
    /// further on.
    fn of(data: &[u8]) -> Self {
        Self::tag_of(&mut io::Cursor::new(data))
            .or_else(|| orientation_tag(&read_chunk_exif(data)?))
            .map_or(Self::Normal, Self::from_tag)
    }

    /// Read from `file`: from the head that the scan parses too, or else from
    /// a tag table further on.
    fn read(file: &mut (impl Read + Seek)) -> Self {
        // A file that cannot be read here is an error where it is decoded.
        Self::tag_of(file).map_or(Self::Normal, Self::from_tag)
    }

    fn tag_of(file: &mut (impl Read + Seek)) -> Option<u32> {
        let mut head = Vec::new();
        file.rewind().ok()?;
        file.take(EXIF_HEAD_SIZE as u64)
            .read_to_end(&mut head)
            .ok()?;
        read_exif(&head)
            .as_ref()
            .and_then(orientation_tag)
            .or_else(|| orientation_tag(&read_late_table(file, &head).ok()??))
    }

    const fn from_tag(tag: u32) -> Self {
        match tag {
            2 => Self::FlipHorizontal,
            3 => Self::Rotate180,
            4 => Self::FlipVertical,
            5 => Self::Transpose,
            6 => Self::Rotate90,
            7 => Self::Transverse,
            8 => Self::Rotate270,
            _ => Self::Normal,
        }
    }

    /// Apply the transform. Allocates at most one other image of the same size.
    fn apply(self, mut img: DynamicImage) -> DynamicImage {
        use image::metadata::Orientation as Transform;

        img.apply_orientation(match self {
            Self::Normal => Transform::NoTransforms,
            Self::FlipHorizontal => Transform::FlipHorizontal,
            Self::Rotate180 => Transform::Rotate180,
            Self::FlipVertical => Transform::FlipVertical,
            Self::Transpose => Transform::Rotate90FlipH,
            Self::Rotate90 => Transform::Rotate90,
            Self::Transverse => Transform::Rotate270FlipH,
            Self::Rotate270 => Transform::Rotate270,
        });
        img
    }
}

/// Parse the EXIF of the head of a file. Skips a value that is damaged or lies
/// past the head, and keeps the others.
fn read_exif(head: &[u8]) -> Option<exif::Exif> {
    exif::Reader::new()
        .continue_on_error(true)
        .read_from_container(&mut io::Cursor::new(head))
        .or_else(|e| e.distill_partial_result(|_| ()))
        .ok()
}

/// Parse the first tag table of a TIFF, which many programs write after the
/// pixels, when it lies past the head of `file`. The parser gets no more than
/// from a head. Only the values stored in the table itself, such as the
/// orientation, are right.
fn read_late_table(file: &mut (impl Read + Seek), head: &[u8]) -> io::Result<Option<exif::Exif>> {
    let (table, header) = match *head {
        [b'I', b'I', b'*', 0, a, b, c, d, ..] => {
            (u32::from_le_bytes([a, b, c, d]), b"II*\0\x08\0\0\0")
        }
        [b'M', b'M', 0, b'*', a, b, c, d, ..] => {
            (u32::from_be_bytes([a, b, c, d]), b"MM\0*\0\0\0\x08")
        }
        _ => return Ok(None),
    };
    let mut data = header.to_vec();
    file.seek(io::SeekFrom::Start(table.into()))?;
    file.take(EXIF_HEAD_SIZE as u64).read_to_end(&mut data)?;
    Ok(read_exif(&data))
}

/// Parse the EXIF chunk of a PNG or WebP, wherever in `data` it lies. The
/// parser gets no more than from a head.
fn read_chunk_exif(data: &[u8]) -> Option<exif::Exif> {
    let (name, skipped) = match data {
        [0x89, b'P', b'N', b'G', ..] => (b"eXIf", 4),
        // The length of the chunk comes between its name and its data.
        [b'R', b'I', b'F', b'F', ..] => (b"EXIF", 8),
        _ => return None,
    };
    // Pixels contain the name too, by chance, about once in 4 GiB.
    memchr::memmem::rfind_iter(data, name)
        .take(8)
        .find_map(|at| {
            let rest = data.get(at + skipped..)?;
            read_exif(&rest[..rest.len().min(EXIF_HEAD_SIZE)])
        })
}

fn orientation_tag(exif: &exif::Exif) -> Option<u32> {
    exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)?
        .value
        .get_uint(0)
}

/// Shared EXIF capture time parsing from parsed Exif data.
fn parse_capture_time_from_exif(exif: &exif::Exif) -> Option<CaptureTime> {
    let datetime_str = exif
        .get_field(exif::Tag::DateTimeOriginal, exif::In::PRIMARY)
        .or_else(|| exif.get_field(exif::Tag::DateTime, exif::In::PRIMARY))?
        .display_value()
        .to_string();

    let subsec_str = exif
        .get_field(exif::Tag::SubSecTimeOriginal, exif::In::PRIMARY)
        .and_then(|f| match &f.value {
            exif::Value::Ascii(v) if !v.is_empty() => {
                std::str::from_utf8(&v[0]).ok().map(str::to_owned)
            }
            _ => None,
        });

    let local = civil::DateTime::strptime("%Y-%m-%d %H:%M:%S", &datetime_str)
        .or_else(|_| civil::DateTime::strptime("%Y:%m:%d %H:%M:%S", &datetime_str))
        .ok()?;

    // Parse subseconds - normalize to nanoseconds (max 9 digits)
    let nanos = subsec_str
        .and_then(|s| {
            let s = s.trim();
            let digits: u32 = s.len().try_into().expect("subsec string length fits u32");
            s.parse::<u32>()
                .ok()
                .map(|v| v * 10u32.pow(9u32.saturating_sub(digits)))
        })
        .unwrap_or(0);

    let second = TimeZone::system()
        .to_ambiguous_timestamp(local)
        .compatible()
        .ok()?;

    Some(CaptureTime::new(second, nanos))
}

/// Read the exposure and lens settings the compare-mode info strip displays,
/// plus the camera identity the rename tokens use. Each tag is independent: a
/// file carrying only some of them yields the rest as `None`.
fn parse_capture_settings_from_exif(exif: &exif::Exif) -> CaptureSettings {
    // Both rational flavours are accepted: the spec says unsigned, but some
    // camera writers emit these tags as SRational.
    let rational = |tag| {
        exif.get_field(tag, exif::In::PRIMARY)
            .and_then(|field| match field.value {
                exif::Value::Rational(ref values) => values.first().map(exif::Rational::to_f64),
                exif::Value::SRational(ref values) => values.first().map(exif::SRational::to_f64),
                _ => None,
            })
    };

    CaptureSettings {
        // A zero or negative exposure time is malformed EXIF: it divides into
        // an infinite shutter fraction downstream, so it never leaves the parse.
        exposure_time: rational(exif::Tag::ExposureTime).filter(|seconds| *seconds > 0.0),
        aperture: rational(exif::Tag::FNumber),
        iso: exif
            .get_field(exif::Tag::PhotographicSensitivity, exif::In::PRIMARY)
            .and_then(|field| field.value.get_uint(0)),
        focal_length: rational(exif::Tag::FocalLength),
        make: ascii_field(exif, exif::Tag::Make),
        model: ascii_field(exif, exif::Tag::Model),
    }
}

/// Read an ASCII EXIF tag as a clean string, or `None` when it carries nothing
/// usable.
fn ascii_field(exif: &exif::Exif, tag: exif::Tag) -> Option<String> {
    let field = exif.get_field(tag, exif::In::PRIMARY)?;
    let exif::Value::Ascii(ref values) = field.value else {
        return None;
    };
    clean_ascii(&String::from_utf8_lossy(values.first()?))
}

/// Strip the padding firmware writes around ASCII tags (trailing spaces and
/// NULs), rejecting what is left if it is empty or spans lines — a multi-line
/// value would corrupt the line-per-field cache sidecar it is persisted in.
fn clean_ascii(text: &str) -> Option<String> {
    let trimmed = text.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    (!trimmed.is_empty() && !trimmed.contains(['\n', '\r'])).then(|| trimmed.to_owned())
}

/// Encode an RGB image as JPEG bytes.
fn encode_jpeg(img: &RgbImage, quality: u8) -> Result<Vec<u8>, Error> {
    let mut buf = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality).write_image(
        img.as_raw(),
        img.width(),
        img.height(),
        image::ExtendedColorType::Rgb8,
    )?;
    Ok(buf)
}

/// True if `data` starts with the JPEG SOI + marker prefix (`FF D8 FF`).
fn is_jpeg_magic(data: &[u8]) -> bool {
    matches!(data, [0xFF, 0xD8, 0xFF, ..])
}

/// Most bytes the `image` crate may allocate for the pixels and buffers of one
/// image. Its own default, which the size of all images has to fit.
const MAX_IMAGE_MEMORY: u64 = 512 * 1024 * 1024;

/// Memory for the metadata of a PNG, which is read before the size of the image
/// is known. The largest color profiles, with tables for several inks, unpack
/// to a few megabytes, and so do text and XMP. A profile over the limit is left
/// out, as it has no part in the pixels. For other metadata over it, the file
/// is opened again with [`FullSize::open_large_png`].
const PNG_METADATA_MEMORY: u64 = 16 * 1024 * 1024;

/// Most bytes that the Huffman tables of a WebP can take, with room to spare:
/// the 65536 groups that it can declare were measured at 671 MB with
/// `image-webp` 0.2.5.
const MAX_WEBP_TABLES: u64 = 1024 * 1024 * 1024;

/// Bytes that tell the format of an image.
const FORMAT_HEAD_SIZE: u64 = 16;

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

/// Open `source` with the `image` crate. For a JPEG this copies all of it. For
/// a PNG, `png_metadata` is the most bytes to take.
fn open_image(
    source: &mut (impl BufRead + Seek),
    png_metadata: u64,
) -> Result<(impl ImageDecoder, ImageFormat), Error> {
    source.rewind().map_err(ImageError::from)?;
    let mut head = Vec::new();
    source
        .take(FORMAT_HEAD_SIZE)
        .read_to_end(&mut head)
        .map_err(ImageError::from)?;
    let format = photo_format(&head)?;
    if format == ImageFormat::WebP {
        webp::check_frame_size(source)?;
    }
    source.rewind().map_err(ImageError::from)?;
    let mut reader = ImageReader::with_format(source, format);

    let max_alloc = if format == ImageFormat::Png {
        png_metadata
    } else {
        MAX_IMAGE_MEMORY
    };
    reader.limits(image_limits(max_alloc));
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| buffers_error(e, max_alloc))?;

    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Err(Error::EmptyImage { width, height });
    }
    let bytes = decoder.total_bytes();
    let Some(left) = MAX_IMAGE_MEMORY.checked_sub(bytes) else {
        return Err(Error::ImageTooLarge {
            width,
            height,
            bytes,
            limit: MAX_IMAGE_MEMORY,
        });
    };
    // What the pixels leave is for the buffers of the decoder, which matters to
    // a TIFF: it is decoded into one of the size of the image.
    decoder.set_limits(image_limits(left))?;
    Ok((decoder, format))
}

fn image_limits(max_alloc: u64) -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(max_alloc);
    limits
}

/// Name the `limit` in an error that says only that one was exceeded.
fn buffers_error(error: ImageError, limit: u64) -> Error {
    match error {
        ImageError::Limits(_) => Error::ImageBuffersTooLarge { limit },
        _ => Error::Image(error),
    }
}

/// What decoding an image at full size takes.
#[derive(Debug, PartialEq, Eq)]
struct FullSize {
    dimensions: (u32, u32),
    /// Bytes of the decoded image.
    stored: usize,
    /// Bytes that the decoder allocates besides.
    buffers: usize,
    /// Most bytes to take for the metadata of a PNG.
    png_metadata: u64,
    /// Bytes for DCT coefficients.
    coefficients: usize,
}

impl FullSize {
    /// Read the size from the header of `source`. Leaves out the coefficients of
    /// a JPEG, for which there is [`Self::of_jpeg`].
    fn of(source: &mut (impl BufRead + Seek)) -> Result<Self, Error> {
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
        let (decoder, format) = open_image(source, png_metadata)?;
        let stored = decoder.total_bytes();
        let buffers = match format {
            ImageFormat::Png => png_metadata,
            ImageFormat::Jpeg => length,
            // A frame and the canvas of an animation at 4 bytes per pixel, and
            // up to 65536 groups of Huffman tables of 10 KB each, whatever the
            // size of the image. A group takes at least a 200th of that in the
            // file.
            ImageFormat::WebP => {
                let (width, height) = decoder.dimensions();
                let canvas = 8 * u64::from(width) * u64::from(height);
                let tables = length.saturating_mul(200).min(MAX_WEBP_TABLES);
                length.saturating_add(canvas).saturating_add(tables)
            }
            // A TIFF is decoded into a buffer, which has four samples for the
            // three of an image in CMYK, and may be unpacked from a copy of the
            // file.
            _ => stored
                .saturating_mul(4)
                .div_ceil(3)
                .saturating_add(length)
                .min(MAX_IMAGE_MEMORY),
        };
        let bytes = |size| usize::try_from(size).expect("image size over usize");
        Ok(Self {
            dimensions: decoder.dimensions(),
            stored: bytes(stored),
            buffers: bytes(buffers),
            png_metadata,
            coefficients: 0,
        })
    }

    /// Read the size from the header of a JPEG.
    fn of_jpeg(jpeg: &[u8]) -> Result<Self, Error> {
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

    /// Bytes of the image as RGB.
    const fn rgb(&self) -> usize {
        3 * self.dimensions.0 as usize * self.dimensions.1 as usize
    }

    /// Decode `source`, of which this is the size, and run `work` on the image,
    /// with the memory for both taken from the shared budgets. `work` may take
    /// `extra` bytes.
    fn decode<T>(
        &self,
        source: &mut (impl BufRead + Seek),
        extra: usize,
        work: impl FnOnce(DynamicImage) -> Result<T, Error>,
    ) -> Result<T, Error> {
        PIXELS.with(self.buffers + self.stored + extra, || {
            let (decoder, _) = open_image(source, self.png_metadata)?;
            let left = MAX_IMAGE_MEMORY - decoder.total_bytes();
            let img = COEFFICIENTS
                .with(self.coefficients, || DynamicImage::from_decoder(decoder))
                .map_err(|e| buffers_error(e, left))?;
            work(img)
        })
    }
}

/// Most pixels a JPEG may declare. Decode time grows with the declared size,
/// whatever the scale. The largest composites, from sensor-shift modes, are
/// about 400 megapixels.
const MAX_JPEG_PIXELS: usize = 1 << 29;

/// Most scans in one JPEG. Encoders write about ten, and each one is another
/// pass over the whole frame.
const MAX_JPEG_SCANS: u32 = 100;

/// What libjpeg-turbo may allocate besides the coefficients, in bytes. A color
/// profile has at most 255 segments of 64 KB, 16 MB in all, and the rows it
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
struct JpegFrame<'a> {
    jpeg: &'a [u8],
    header: turbojpeg::DecompressHeader,
    decompressor: turbojpeg::Decompressor,
}

impl<'a> JpegFrame<'a> {
    /// Read the header of `jpeg`. Fails if the frame is too large to decode,
    /// or cannot be complete.
    fn open(jpeg: &'a [u8]) -> Result<Self, Error> {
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

    /// Pixels to decode. Not [`Span::pixels`], which is what the scanner made
    /// of the same header.
    const fn pixels(&self) -> u64 {
        self.header.width as u64 * self.header.height as u64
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
    /// memory, whatever the scale. That memory comes out of [`COEFFICIENTS`].
    fn decode_scaled(mut self, target: u32) -> Result<DynamicImage, Error> {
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

    /// Decompress into `output`, with the memory for the coefficients, if there
    /// are any, taken from [`COEFFICIENTS`].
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
        // which fails here for lack of memory before decoding anything. A damaged
        // file fails too, and its error comes from the second attempt.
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

/// Resize image using `fast_image_resize` (SIMD accelerated, RGB/U8x3).
///
/// Takes ownership so an already-`ImageRgb8` decode (the common JPEG case) is
/// unwrapped with `into_rgb8` instead of cloned via `to_rgb8`.
fn resize_fast(img: DynamicImage, target_size: u32) -> Result<RgbImage, Error> {
    let src = img.into_rgb8();
    let (src_w, src_h) = (src.width(), src.height());

    let (dst_w, dst_h) = scale_dimensions(src_w, src_h, target_size);

    let src_image = Image::from_vec_u8(src_w, src_h, src.into_raw(), PixelType::U8x3)
        .map_err(|e| Error::Resize(e.to_string()))?;

    let mut dst_image = Image::new(dst_w, dst_h, PixelType::U8x3);

    let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(
        fast_image_resize::FilterType::Bilinear,
    ));
    let mut resizer = Resizer::new();
    resizer
        .resize(&src_image, &mut dst_image, &options)
        .map_err(|e| Error::Resize(e.to_string()))?;

    Ok(RgbImage::from_raw(dst_w, dst_h, dst_image.into_vec())
        .expect("resize preserves buffer dimensions"))
}

/// Calculate scaled dimensions that fit within `target_size`, preserving aspect ratio.
#[expect(
    clippy::integer_division,
    reason = "pixel dimensions are integers, truncation is correct"
)]
#[expect(
    clippy::cast_possible_truncation,
    reason = "result <= target (u32): dividing by the larger dimension guarantees the quotient fits"
)]
fn scale_dimensions(src_w: u32, src_h: u32, target: u32) -> (u32, u32) {
    if src_w > src_h {
        let h = u64::from(target) * u64::from(src_h) / u64::from(src_w);
        (target, (h as u32).max(1))
    } else {
        let w = u64::from(target) * u64::from(src_w) / u64::from(src_h);
        ((w as u32).max(1), target)
    }
}

/// Walk the JPEG marker stream and return the frame's `(width, height)` in
/// pixels if it is a displayable Huffman baseline/extended/progressive frame
/// (SOF0/1/2), else `None`. The SOF segment is validated the way a conformant
/// decoder does (length against component count, precision, component count),
/// so garbage spans are rejected here rather than at decode time. The walk
/// gives up after [`MAX_HEADER_STEPS`] or [`MAX_HEADER_FILL`]. Expects `data`
/// to start with SOI, which the scanner guarantees by construction.
///
/// RAW files embed their sensor data as JPEG-framed streams too (lossless
/// SOF3, arithmetic-coded variants), and stray `FFD8`/`FFD9` pairs inside
/// compressed data produce garbage spans. The full-screen preview path
/// returns span bytes without decoding them, so the scanner is the only gate.
fn displayable_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    let mut pos = 2; // past SOI
    let mut fill_left = MAX_HEADER_FILL;
    for _ in 0..MAX_HEADER_STEPS {
        let (Some(&0xFF), Some(&marker)) = (data.get(pos), data.get(pos + 1)) else {
            return None;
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
                fill_left = fill_left.checked_sub(run)?;
                pos += run;
            }
            // SOF layout after the marker: length(2), precision(1),
            // height(2), width(2), component_count(1), then 3 bytes per
            // component. A truncated header yields None, rejecting the span.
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
                let length = u16::from_be_bytes([*data.get(pos + 2)?, *data.get(pos + 3)?]);
                let precision = *data.get(pos + 4)?;
                let height = u16::from_be_bytes([*data.get(pos + 5)?, *data.get(pos + 6)?]);
                let width = u16::from_be_bytes([*data.get(pos + 7)?, *data.get(pos + 8)?]);
                let components = *data.get(pos + 9)?;
                if precision != 8
                    || !matches!(components, 1 | 3 | 4)
                    || usize::from(length) != 8 + 3 * usize::from(components)
                {
                    return None;
                }
                return Some((u32::from(width), u32::from(height)));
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
            0x00 | 0x02..=0xBF | 0xC3 | 0xC5..=0xC7 | 0xC9..=0xCF | 0xD8..=0xDA => return None,
            // Standalone markers (no length segment).
            0x01 | 0xD0..=0xD7 => pos += 2,
            _ => {
                let seg = data.get(pos + 2..pos + 4)?;
                pos += 2 + usize::from(u16::from_be_bytes([seg[0], seg[1]]));
            }
        }
    }
    None
}

/// What a single EXIF pass over a file header yields. A file with no readable
/// EXIF parses to [`Orientation::Normal`], no capture time, and empty
/// settings; the caller decides how to fill the gaps.
#[derive(Debug, Default)]
pub(crate) struct ExifMetadata {
    pub(crate) orientation: Orientation,
    pub(crate) capture_time: Option<CaptureTime>,
    pub(crate) capture_settings: CaptureSettings,
}

impl ExifMetadata {
    /// Parse from file bytes, reading only the header portion.
    #[must_use]
    pub(crate) fn parse(data: &[u8]) -> Self {
        let Some(exif) = read_exif(data) else {
            return Self::default();
        };
        Self {
            orientation: orientation_tag(&exif).map_or(Orientation::Normal, Orientation::from_tag),
            capture_time: parse_capture_time_from_exif(&exif),
            capture_settings: parse_capture_settings_from_exif(&exif),
        }
    }
}

/// Generate thumbnail JPEG bytes from a fully-read Photo.
pub(crate) fn generate_photo_thumbnail(
    data: &[u8],
    orientation: Orientation,
    size: u32,
) -> Result<Vec<u8>, Error> {
    if is_jpeg_magic(data) {
        let img = JpegFrame::open(data)?.decode_scaled(size)?;
        return resize_orient_encode(img, orientation, size);
    }
    generate_thumbnail_from(&mut io::Cursor::new(data), orientation, size)
}

/// Generate thumbnail JPEG bytes from a Photo that is not a JPEG, decoding it
/// at full size as it is read.
pub(crate) fn generate_thumbnail_from(
    source: &mut (impl BufRead + Seek),
    orientation: Orientation,
    size: u32,
) -> Result<Vec<u8>, Error> {
    let full = FullSize::of(source)?;
    // The resize takes RGB, so any other image is copied.
    let rgb_copy = if full.stored == full.rgb() {
        0
    } else {
        full.rgb()
    };
    full.decode(source, rgb_copy, |img| {
        resize_orient_encode(img, orientation, size)
    })
}

/// Shared tail of thumbnail generation: resize to `size`, apply the EXIF
/// orientation, and encode at thumbnail quality.
fn resize_orient_encode(
    img: DynamicImage,
    orientation: Orientation,
    size: u32,
) -> Result<Vec<u8>, Error> {
    let resized = resize_fast(img, size)?;
    let oriented = orientation.apply(DynamicImage::ImageRgb8(resized));
    encode_jpeg(&oriented.into_rgb8(), THUMBNAIL_JPEG_QUALITY)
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

/// Incremental JPEG span scanner. Tracks open SOI markers across multiple `scan()` calls
/// so that [`PreviewSearch`] only scans newly-read bytes each iteration.
struct JpegScanner {
    /// Byte offset to resume scanning from.
    offset: usize,
    /// SOI positions that haven't found their EOI yet.
    open_sois: Vec<usize>,
    /// Completed spans.
    spans: Vec<Span>,
    /// Longest span to keep, in bytes. The caller of [`Self::scan`] provides
    /// at least this much data before the newest byte.
    max_span: usize,
}

impl JpegScanner {
    const fn new() -> Self {
        Self {
            offset: 0,
            open_sois: Vec::new(),
            spans: Vec::new(),
            max_span: MAX_JPEG_SIZE,
        }
    }

    /// Scan `data`, the bytes of the file from `start` on, for new JPEG markers,
    /// updating internal state.
    ///
    /// Each call brings more of the file, and may leave out some of its start; scanning stops one byte
    /// short of the end (`end = len - 1`) and resumes there next call, so a
    /// marker pair straddling a chunk boundary (`0xFF` last, `0xD8`/`0xD9`
    /// first) is caught once the following byte arrives.
    ///
    /// Keeps the [`MAX_SPANS`] spans with the most pixels. At
    /// [`MAX_OPEN_SOIS`] open SOIs it forgets the older half. Ignores a span over
    /// [`MAX_JPEG_SIZE`].
    fn scan(&mut self, data: &[u8], start: usize) {
        let end = (start + data.len()).saturating_sub(1);
        let resume = self.offset;
        for i in memchr::memchr_iter(0xFF, &data[resume - start..end - start]) {
            let pos = resume + i;
            match data[pos + 1 - start] {
                0xD8 => {
                    if self.open_sois.len() == MAX_OPEN_SOIS {
                        self.open_sois.drain(..MAX_OPEN_SOIS.div_ceil(2));
                    }
                    self.open_sois.push(pos);
                }
                0xD9 => {
                    let eoi_end = pos + 2;
                    if let Some(soi) = self.open_sois.pop() {
                        let len = eoi_end - soi;
                        if (101..=self.max_span).contains(&len)
                            && let Some((width, height)) =
                                displayable_dimensions(&data[soi - start..eoi_end - start])
                        {
                            self.keep(Span {
                                start: soi,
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
    }

    /// Add `span`, dropping the smallest one when there are too many.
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

    /// Return the completed span with the most pixels.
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

/// Bytes of a RAW file read before it is given memory for all of it. Previews
/// lie before the sensor data, except in a few formats that put them last, and
/// the largest are about 30 MB.
const FIRST_READ: usize = 64 * 1024 * 1024;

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

impl<'a> PreviewSearch<'a> {
    fn new(path: &'a Path, window: FileWindow<'a>, orientation: Orientation, size: u32) -> Self {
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

    /// Make a thumbnail of `span`, or keep the error and return `None`.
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

    /// Scan what was read since the last call, and try the new spans that are
    /// large enough for the thumbnail.
    fn try_new_spans(&mut self) -> Option<Vec<u8>> {
        self.scanner.scan(self.window.data(), self.window.start());
        while self.attempted.len() < MAX_SPANS
            && let Some(span) = self.scanner.next_preview_span(self.size, &self.attempted)
        {
            if let Some(thumbnail) = self.attempt(span) {
                return Some(thumbnail);
            }
        }
        None
    }

    /// Read on until `end` bytes into the file, trying the new spans after each
    /// chunk, and the others if the file ends or no more spans may be tried.
    /// Returns `None` if there is more to read.
    fn read_on(&mut self, end: usize) -> Option<Result<Vec<u8>, Error>> {
        while self.attempted.len() < MAX_SPANS {
            if self.window.end() >= end {
                return None;
            }
            match self.window.read_chunk() {
                Ok(true) => {}
                Ok(false) => break,
                Err(e) => return Some(Err(self.io_error(e))),
            }
            if let Some(thumbnail) = self.try_new_spans() {
                return Some(Ok(thumbnail));
            }
        }
        Some(self.finish())
    }

    /// Start again from the start of the file, with nothing in memory. Spans
    /// already tried are not tried again.
    fn restart(&mut self) -> io::Result<()> {
        self.scanner = JpegScanner::new();
        self.window.restart()
    }

    /// Final pass: try the spans not yet attempted, best (most pixels) first.
    /// Fails with the last error, so the caller sees what actually went wrong;
    /// [`Error::NoEmbeddedPreview`] is reported only when no candidate span
    /// existed at all.
    fn finish(&mut self) -> Result<Vec<u8>, Error> {
        for span in self.scanner.sorted_spans() {
            if self.attempted.len() == MAX_SPANS {
                break;
            }
            if !self.attempted.contains(&span)
                && let Some(thumbnail) = self.attempt(span)
            {
                return Ok(thumbnail);
            }
        }
        Err(self.last_error.take().unwrap_or(Error::NoEmbeddedPreview {
            path: self.path.to_path_buf(),
        }))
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
    let window = FileWindow::new(head, file, RAW_WINDOW);
    let mut search = PreviewSearch::new(path, window, orientation, size);
    if let Some(thumbnail) = search.try_new_spans() {
        return Ok(thumbnail);
    }
    if read >= file_len {
        return search.finish();
    }
    if file_len > MAX_RAW_SIZE {
        search.last_error = Some(io_error(bounded_read::too_large(file_len, MAX_RAW_SIZE)));
        return search.finish();
    }
    let file_len = usize::try_from(file_len).expect("RAW size over usize");

    // A thread that waits for more memory must not hold any, so the few files
    // that need more than this are read again, mostly from the system's cache.
    let end = if file_len > FIRST_READ {
        FIRST_READ
    } else {
        usize::MAX
    };
    let found = FILE_BODIES.with(file_len.min(FIRST_READ + CHUNK_SIZE), || {
        let found = search.read_on(end);
        search.restart().map_err(io_error)?;
        found.transpose()
    })?;
    if let Some(thumbnail) = found {
        return Ok(thumbnail);
    }
    FILE_BODIES.with(file_len, move || {
        search
            .read_on(usize::MAX)
            .expect("search stopped before the end of the file")
    })
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        io::{Seek, Write},
        time::{Duration, Instant},
    };

    use super::*;
    use crate::memory_budget::tests::reserved_by;

    #[test]
    fn camera_identity_keeps_its_spaces_and_case() {
        assert_eq!(
            clean_ascii("Canon EOS R5").as_deref(),
            Some("Canon EOS R5"),
            "the value renders as the camera reports it"
        );
    }

    #[test]
    fn camera_identity_is_stripped_of_firmware_padding() {
        assert_eq!(
            clean_ascii("NIKON CORPORATION  \0\0").as_deref(),
            Some("NIKON CORPORATION")
        );
    }

    #[test]
    fn padding_only_camera_identity_is_absent() {
        assert_eq!(clean_ascii("   \0").as_deref(), None);
    }

    #[test]
    fn multiline_camera_identity_is_absent() {
        assert_eq!(
            clean_ascii("Canon\nEOS R5").as_deref(),
            None,
            "a newline would corrupt the line-per-field sidecar"
        );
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

    /// A SOF0 marker + header with caller-chosen field values, for driving the
    /// displayability gate against malformed frames. A conformant frame has
    /// `length == 8 + 3 * components`, `precision == 8`, and `components` in
    /// {1, 3, 4}. The gate inspects only these header bytes, so no per-component
    /// descriptors are appended.
    fn sof_header(length: u16, precision: u8, width: u16, height: u16, components: u8) -> Vec<u8> {
        let mut seg = vec![0xFF, 0xC0];
        seg.extend_from_slice(&length.to_be_bytes());
        seg.push(precision);
        seg.extend_from_slice(&height.to_be_bytes());
        seg.extend_from_slice(&width.to_be_bytes());
        seg.push(components);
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
        assert_eq!(scanner.open_sois, vec![0]);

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
    fn orientation_applied_after_resize_swaps_dimensions() {
        // 400x200 landscape -> resized to a 100px box -> 100x50.
        let img = DynamicImage::ImageRgb8(RgbImage::new(400, 200));
        let resized = resize_fast(img, 100).expect("resize succeeds");
        assert_eq!((resized.width(), resized.height()), (100, 50));

        // Rotating the small image 90 degrees swaps it to portrait 50x100.
        let oriented = Orientation::Rotate90.apply(DynamicImage::ImageRgb8(resized));
        assert_eq!((oriented.width(), oriented.height()), (50, 100));
    }

    /// A genuinely decodable JPEG of `width` x `height`, encoded by the `image`
    /// crate, for exercising the full decode path rather than only the scanner.
    fn real_jpeg(width: u32, height: u32) -> Vec<u8> {
        let img = RgbImage::from_pixel(width, height, image::Rgb([90, 140, 200]));
        let mut buf = Vec::new();
        DynamicImage::ImageRgb8(img)
            .write_to(&mut io::Cursor::new(&mut buf), ImageFormat::Jpeg)
            .expect("encode test jpeg");
        buf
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

    /// The headers of a progressive YCbCr 4:4:4 JPEG, with no image data.
    fn progressive_header(width: u16, height: u16) -> Vec<u8> {
        let mut data = vec![0xFF, 0xD8];
        let mut sof = sof_header(17, 8, width, height, 3);
        sof[1] = 0xC2;
        data.extend(sof);
        data.extend_from_slice(&[1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0]);
        data.extend_from_slice(&[0xFF, 0xDA, 0, 12, 3, 1, 0, 2, 0, 3, 0, 0, 0, 0]);
        data.extend_from_slice(&[0xFF, 0xD9]);
        data
    }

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

    /// A complete flat gray sequential JPEG, with each of its `components` in
    /// a scan of its own.
    fn flat_sequential(width: u16, height: u16, components: u8) -> Vec<u8> {
        let mut data = vec![0xFF, 0xD8, 0xFF, 0xDB, 0, 67, 0];
        data.extend([1; 64]);
        let length = 8 + 3 * u16::from(components);
        data.extend(sof_header(length, 8, width, height, components));
        for component in 1..=components {
            data.extend_from_slice(&[component, 0x11, 0]);
        }
        // Both tables hold one code, a single 0 bit for symbol 0.
        for table in [0x00, 0x10] {
            data.extend_from_slice(&[0xFF, 0xC4, 0, 20, table, 1]);
            data.extend([0; 16]);
        }
        let blocks = usize::from(width).div_ceil(8) * usize::from(height).div_ceil(8);
        for component in 1..=components {
            data.extend_from_slice(&[0xFF, 0xDA, 0, 8, 1, component, 0, 0, 63, 0]);
            // Two bits for each block.
            data.extend(std::iter::repeat_n(0, blocks.div_ceil(4)));
        }
        data.extend_from_slice(&[0xFF, 0xD9]);
        data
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

    /// A gray 8x8 progressive JPEG whose coefficients are all zero, coded in
    /// one DC scan and then `ac_scans` AC scans: a first pass over each of the
    /// 63 coefficients, then their refinements.
    fn gray_with_ac_scans(ac_scans: u8) -> Vec<u8> {
        let mut data = vec![0xFF, 0xD8, 0xFF, 0xDB, 0, 67, 0];
        data.extend([1; 64]);
        data.extend_from_slice(&[0xFF, 0xC2, 0, 11, 8, 0, 8, 0, 8, 1, 1, 0x11, 0]);
        // Both tables hold one code, a single 0 bit for symbol 0.
        for table in [0x00, 0x10] {
            data.extend_from_slice(&[0xFF, 0xC4, 0, 20, table, 1]);
            data.extend([0; 16]);
        }
        let mut scan = |start: u8, end: u8, approximation: u8| {
            data.extend_from_slice(&[0xFF, 0xDA, 0, 8, 1, 1, 0, start, end, approximation, 0x7F]);
        };
        scan(0, 0, 0);
        for i in 0..ac_scans {
            let coefficient = i % 63 + 1;
            let approximation = if i < 63 { 0x01 } else { 0x10 };
            scan(coefficient, coefficient, approximation);
        }
        data.extend_from_slice(&[0xFF, 0xD9]);
        data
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
    fn preview_of_an_oversized_file_names_the_file_and_its_size() {
        let dir = tempfile::tempdir().expect("create tempdir");
        for (name, limit) in [
            ("IMG_0001.JPG", MAX_PHOTO_SIZE),
            ("IMG_0001.NEF", MAX_RAW_SIZE),
        ] {
            let path = dir.path().join(name);
            let mut file = File::create_new(&path).expect("create fixture");
            file.write_all(&[0xFF, 0xD8, 0xFF]).expect("write fixture");
            file.set_len(limit + 1).expect("extend fixture");

            let error = extract_largest_preview(&path).expect_err("read an oversized file");
            let message = error.to_string();
            assert!(message.contains(name), "{message}");
            assert!(
                message.contains(&format!("{} bytes", limit + 1)),
                "{message}"
            );
        }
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

    /// A little-endian TIFF header with one IFD0 entry, the orientation.
    fn tiff_with_orientation(kind: u16, count: u32, value: u32) -> Vec<u8> {
        let mut data = b"II*\0\x08\0\0\0\x01\0\x12\x01".to_vec();
        data.extend_from_slice(&kind.to_le_bytes());
        data.extend_from_slice(&count.to_le_bytes());
        data.extend_from_slice(&value.to_le_bytes());
        data.extend_from_slice(&[0; 4]);
        data
    }

    fn orientation_of(data: &[u8]) -> Orientation {
        Orientation::of(data)
    }

    #[test]
    fn orientation_is_read_despite_a_value_past_the_head() {
        // A second entry, whose value of 100 bytes is near the end of the file.
        let mut data = tiff_with_orientation(3, 1, 6);
        data[8] = 2;
        data.truncate(22);
        let offset = u32::try_from(EXIF_HEAD_SIZE + 1000).expect("offset fits u32");
        data.extend([0xBC, 0x02, 1, 0, 100, 0, 0, 0]);
        data.extend(offset.to_le_bytes());
        data.resize(EXIF_HEAD_SIZE + 2000, 0);

        assert_eq!(orientation_of(&data), Orientation::Rotate90);
        assert_eq!(
            ExifMetadata::parse(&data[..EXIF_HEAD_SIZE]).orientation,
            Orientation::Rotate90
        );
    }

    #[test]
    fn orientation_is_read_from_a_table_past_the_head() {
        let offset = u32::try_from(EXIF_HEAD_SIZE + 1000).expect("offset fits u32");
        let little = [
            b"II*\0".as_slice(),
            &offset.to_le_bytes(),
            &vec![0; EXIF_HEAD_SIZE + 992],
            &tiff_with_orientation(3, 1, 6)[8..],
        ];
        let big = [
            b"MM\0*".as_slice(),
            &offset.to_be_bytes(),
            &vec![0; EXIF_HEAD_SIZE + 992],
            &[0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 0, 0],
        ];
        for data in [little, big] {
            assert_eq!(orientation_of(&data.concat()), Orientation::Rotate90);
        }
    }

    #[test]
    fn orientation_is_read_from_a_chunk_past_the_head() {
        let exif = tiff_with_orientation(3, 1, 6);
        let size = u32::try_from(exif.len()).expect("EXIF over 4 GiB");
        let png = [
            b"\x89PNG\r\n\x1a\n".to_vec(),
            png_chunk(*b"IDAT", &vec![0; EXIF_HEAD_SIZE]),
            png_chunk(*b"eXIf", &exif),
            png_chunk(*b"IDAT", &vec![0; EXIF_HEAD_SIZE]),
        ];
        let webp = [
            b"RIFF\0\0\0\0WEBPVP8 \0\0\x08\0".to_vec(),
            vec![0; EXIF_HEAD_SIZE],
            [b"EXIF".as_slice(), &size.to_le_bytes()].concat(),
            exif,
        ];
        for data in [png, webp] {
            assert_eq!(orientation_of(&data.concat()), Orientation::Rotate90);
        }
    }

    /// The parser copies each text of a value, at 24 bytes and more for an
    /// empty one, so it must not get a value of any length.
    #[test]
    fn exif_parser_gets_only_the_head() {
        let count = u32::try_from(EXIF_HEAD_SIZE).expect("count fits u32");
        let mut data = tiff_with_orientation(2, count, 26);
        data.resize(2 * EXIF_HEAD_SIZE, 0);
        assert!(
            read_exif(&data)
                .as_ref()
                .and_then(orientation_field)
                .is_some()
        );

        let mut source = CountingReader {
            data: io::Cursor::new(data),
            longest_run: 0,
            run: 0,
        };
        assert_eq!(Orientation::read(&mut source), Orientation::Normal);
        assert!(source.longest_run <= EXIF_HEAD_SIZE);
    }

    /// Counts the bytes read without a seek in between.
    struct CountingReader {
        data: io::Cursor<Vec<u8>>,
        run: usize,
        longest_run: usize,
    }

    impl Read for CountingReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let n = self.data.read(buf)?;
            self.run += n;
            self.longest_run = self.longest_run.max(self.run);
            Ok(n)
        }
    }

    impl Seek for CountingReader {
        fn seek(&mut self, to: io::SeekFrom) -> io::Result<u64> {
            self.run = 0;
            self.data.seek(to)
        }
    }

    fn orientation_field(exif: &exif::Exif) -> Option<&exif::Field> {
        exif.get_field(exif::Tag::Orientation, exif::In::PRIMARY)
    }

    /// `jpeg` with an EXIF segment that asks for a quarter turn.
    fn rotated(jpeg: &[u8]) -> Vec<u8> {
        let exif = [b"Exif\0\0".to_vec(), tiff_with_orientation(3, 1, 6)].concat();
        let length = u16::try_from(exif.len() + 2).expect("EXIF fits a segment");
        let mut data = vec![0xFF, 0xD8, 0xFF, 0xE1];
        data.extend_from_slice(&length.to_be_bytes());
        data.extend(exif);
        data.extend_from_slice(&jpeg[2..]);
        data
    }

    /// Write `data` as a file called `name` and extract its preview.
    fn preview_of(name: &str, data: &[u8]) -> Result<Vec<u8>, Error> {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join(name);
        fs::write(&path, data).expect("write fixture");
        extract_largest_preview(&path)
    }

    fn dimensions(jpeg: &[u8]) -> (u32, u32) {
        displayable_dimensions(jpeg).expect("read frame size")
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

    fn encoded(img: &DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut data = Vec::new();
        img.write_to(&mut io::Cursor::new(&mut data), format)
            .expect("encode test image");
        data
    }

    #[test]
    fn full_size_counts_the_buffers_of_a_tiff() {
        let tiff = encoded(&DynamicImage::new_rgb8(64, 48), ImageFormat::Tiff);
        let stored = 3 * 64 * 48;
        let full = FullSize::of(&mut io::Cursor::new(&tiff)).expect("read size");
        assert_eq!(full.stored, stored);
        assert_eq!(full.buffers, 4 * 64 * 48 + tiff.len());
    }

    #[test]
    fn every_photo_format_gets_a_thumbnail() {
        let rgb = DynamicImage::new_rgb8(64, 48);
        for (img, format) in [
            (&rgb, ImageFormat::Jpeg),
            (&rgb, ImageFormat::Png),
            (&DynamicImage::new_rgba16(64, 48), ImageFormat::Png),
            (&rgb, ImageFormat::Tiff),
            (&DynamicImage::new_rgb16(64, 48), ImageFormat::Tiff),
            (&DynamicImage::new_rgb32f(64, 48), ImageFormat::Tiff),
            (&rgb, ImageFormat::WebP),
        ] {
            let data = encoded(img, format);
            let thumbnail = generate_photo_thumbnail(&data, Orientation::Normal, 32)
                .unwrap_or_else(|e| panic!("no thumbnail of a {format:?}: {e}"));
            assert_eq!(dimensions(&thumbnail), (32, 24), "{format:?}");
            // Shown as it is.
            let preview = preview_of("IMG_0001.JPG", &data)
                .unwrap_or_else(|e| panic!("no preview of a {format:?}: {e}"));
            assert_eq!(preview, data, "{format:?}");
        }
    }

    #[test]
    fn other_formats_are_refused_by_name() {
        for (start, format) in [
            (b"GIF89a".as_slice(), "Gif"),
            (b"\0\0\x01\0", "Ico"),
            (b"\x76\x2F\x31\x01", "OpenExr"),
            (b"BM", "Bmp"),
            (b"P6", "Pnm"),
        ] {
            let data = [start, &[0; 100]].concat();
            let expected = format!("a photo cannot be in the {format} format");
            for result in [
                generate_photo_thumbnail(&data, Orientation::Normal, 32),
                preview_of("IMG_0001.JPG", &data),
            ] {
                let error = result.expect_err("accept another format");
                assert_eq!(error.to_string(), expected);
            }
        }
    }

    #[test]
    fn full_size_counts_the_canvas_and_tables_of_a_webp() {
        let webp = encoded(&DynamicImage::new_rgb8(64, 48), ImageFormat::WebP);
        let full = FullSize::of(&mut io::Cursor::new(&webp)).expect("read size");
        assert_eq!(full.buffers, 201 * webp.len() + 8 * 64 * 48);
    }

    #[test]
    fn an_image_without_pixels_is_an_error() {
        // The size is in the first two tags of the table: number(2), type(2),
        // count(4), value(4).
        let mut tiff = encoded(&DynamicImage::new_rgb8(1, 1), ImageFormat::Tiff);
        let table = u32::from_le_bytes(tiff[4..8].try_into().expect("four bytes"));
        let table = usize::try_from(table).expect("offset fits usize");
        for tag in [table + 2, table + 14] {
            tiff[tag + 8..tag + 12].fill(0);
        }
        // A lossy WebP: the size ends the ten bytes of its frame header.
        let frame = [0x10, 0, 0, 0x9D, 0x01, 0x2A, 0, 0, 0, 0];
        let webp = [b"RIFF\x16\0\0\0WEBPVP8 \x0A\0\0\0".as_slice(), &frame].concat();
        for data in [tiff, webp, progressive_header(0, 0)] {
            let error = generate_photo_thumbnail(&data, Orientation::Normal, 32)
                .expect_err("decode an empty image");
            assert!(
                matches!(error, Error::Image(_) | Error::JpegDecode(_)),
                "{error}"
            );
        }

        // Full size, where the decoder takes the height from a later marker.
        let error = preview_of("IMG_0001.JPG", &rotated(&progressive_header(64, 0)))
            .expect_err("decode an empty image");
        assert_eq!(error.to_string(), "image of 64x0 pixels is empty");
    }

    /// A lossy WebP frame of one color, for any size up to 16x16: a single
    /// macroblock.
    fn lossy_frame(width: u16, height: u16) -> Vec<u8> {
        let mut frame = vec![
            0xD0, 0x01, 0x00, 0x9D, 0x01, 0x2A, 0, 0, 0, 0, 0x02, 0x00, 0x34, 0x25, 0xA0, 0x02,
            0x74, 0xBA, 0x01, 0xF8, 0x00, 0x03, 0xB0, 0x00, 0xFE, 0xF0, 0xC4, 0x0B, 0xFF, 0x20,
            0xB9, 0x61, 0x75, 0xC8, 0xD7, 0xFF, 0x20, 0x3F, 0xE4, 0x07, 0xFC, 0x80, 0xFF, 0xF8,
            0xF2, 0x00, 0x00, 0x00,
        ];
        frame[6..8].copy_from_slice(&width.to_le_bytes());
        frame[8..10].copy_from_slice(&height.to_le_bytes());
        frame
    }

    /// A chunk with padding to an even size.
    fn webp_chunk(name: [u8; 4], contents: &[u8]) -> Vec<u8> {
        let size = u32::try_from(contents.len()).expect("chunk size over u32");
        let mut chunk = [&name, &size.to_le_bytes(), contents].concat();
        chunk.resize(chunk.len().next_multiple_of(2), 0);
        chunk
    }

    /// An 8x8 WebP with a lossy frame of its own size. An odd chunk to skip
    /// comes before the frame.
    fn extended_webp(flags: u8, chunks: &[Vec<u8>]) -> Vec<u8> {
        let header = webp_chunk(*b"VP8X", &[flags, 0, 0, 0, 7, 0, 0, 7, 0, 0]);
        let contents = [
            b"WEBP".to_vec(),
            header,
            webp_chunk(*b"ICCP", &[0; 3]),
            chunks.concat(),
        ]
        .concat();
        webp_chunk(*b"RIFF", &contents)
    }

    fn still_webp(frame: &[u8]) -> Vec<u8> {
        extended_webp(0, &[webp_chunk(*b"VP8 ", frame)])
    }

    /// The frame has a place of 6x6 in the image of 8x8.
    fn animated_webp(frame: &[u8], alpha: bool) -> Vec<u8> {
        let alpha = alpha.then(|| webp_chunk(*b"ALPH", &[0; 1 + 6 * 6]));
        let animation_frame = [
            vec![0, 0, 0, 0, 0, 0, 5, 0, 0, 5, 0, 0, 0, 0, 0, 0],
            alpha.unwrap_or_default(),
            webp_chunk(*b"VP8 ", frame),
        ]
        .concat();
        extended_webp(
            0b10,
            &[
                webp_chunk(*b"ANIM", &[0; 6]),
                webp_chunk(*b"ANMF", &animation_frame),
            ],
        )
    }

    #[test]
    fn a_webp_frame_of_its_expected_size_gets_a_thumbnail() {
        for (webp, case) in [
            (still_webp(&lossy_frame(8, 8)), "still"),
            (animated_webp(&lossy_frame(6, 6), false), "animated"),
            (animated_webp(&lossy_frame(6, 6), true), "with alpha"),
        ] {
            let thumbnail = generate_photo_thumbnail(&webp, Orientation::Normal, 32)
                .unwrap_or_else(|e| panic!("no thumbnail of {case}: {e}"));
            assert_eq!(dimensions(&thumbnail), (32, 32), "{case}");
            let preview = preview_of("IMG_0001.JPG", &webp)
                .unwrap_or_else(|e| panic!("no preview of {case}: {e}"));
            assert_eq!(preview, webp, "{case}");
        }
    }

    #[test]
    fn a_webp_frame_of_another_size_is_refused_before_decoding() {
        for (webp, sizes) in [
            (
                still_webp(&lossy_frame(0x3FFF, 0x3FFF)),
                ("16383x16383", "8x8"),
            ),
            (still_webp(&lossy_frame(7, 8)), ("7x8", "8x8")),
            (animated_webp(&lossy_frame(8, 6), false), ("8x6", "6x6")),
            (animated_webp(&lossy_frame(3, 6), false), ("3x6", "6x6")),
            (animated_webp(&lossy_frame(0, 0), true), ("0x0", "6x6")),
            (animated_webp(&lossy_frame(3, 5), true), ("3x5", "6x6")),
            (animated_webp(&lossy_frame(7, 6), true), ("7x6", "6x6")),
            (animated_webp(&lossy_frame(6, 7), true), ("6x7", "6x6")),
        ] {
            let (frame, expected) = sizes;
            let message =
                format!("WebP frame of {frame} pixels where the file declares {expected} pixels");
            for result in [
                generate_photo_thumbnail(&webp, Orientation::Normal, 32),
                preview_of("IMG_0001.JPG", &webp),
            ] {
                let error = result.expect_err("accept a frame of another size");
                assert_eq!(error.to_string(), message);
            }
        }
    }

    #[test]
    fn a_webp_is_searched_only_up_to_a_limit() {
        let still = webp_chunk(*b"VP8 ", &lossy_frame(8, 8));
        let empty = webp_chunk(*b"JUNK", &[]).repeat(1 << 16);
        let many = extended_webp(0, &[still.clone(), empty.clone()]);
        for result in [
            generate_photo_thumbnail(&many, Orientation::Normal, 32),
            preview_of("IMG_0001.JPG", &many),
        ] {
            let error = result.expect_err("accept too many chunks").to_string();
            assert!(error.contains("more than 65536 chunks"), "{error}");
        }

        // Past the end that the file declares, nothing is read.
        let trailing = [extended_webp(0, &[still]), empty].concat();
        generate_photo_thumbnail(&trailing, Orientation::Normal, 32)
            .expect("decode a WebP with trailing data");
    }

    #[test]
    fn a_large_tiff_gets_a_thumbnail() {
        // Over 64 MiB, in one strip.
        let tiff = encoded(&DynamicImage::new_rgb8(4800, 4800), ImageFormat::Tiff);
        generate_photo_thumbnail(&tiff, Orientation::Normal, 32).expect("decode large tiff");
    }

    #[test]
    fn a_tiff_too_large_to_hold_has_a_preview() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("IMG_0001.TIF");
        fs::write(
            &path,
            encoded(&DynamicImage::new_rgb8(64, 48), ImageFormat::Tiff),
        )
        .expect("write fixture");
        File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_len(MAX_PHOTO_SIZE + 1))
            .expect("extend fixture");
        let preview = extract_largest_preview(&path).expect("decode from disk");
        assert_eq!(dimensions(&preview), (64, 48));
    }

    #[test]
    fn png_with_too_many_pixels_is_an_error_with_its_size() {
        let mut png = encoded(&DynamicImage::new_rgba8(1, 1), ImageFormat::Png);
        // The header chunk: length(4), name(4), width(4), height(4), five more
        // bytes, and a checksum over all but the length.
        png[16..20].copy_from_slice(&30_000_u32.to_be_bytes());
        png[20..24].copy_from_slice(&30_000_u32.to_be_bytes());
        let checksum = crc32(&png[12..29]);
        png[29..33].copy_from_slice(&checksum.to_be_bytes());

        let error = generate_photo_thumbnail(&png, Orientation::Normal, 32)
            .expect_err("decode an oversized png");
        assert_eq!(
            error.to_string(),
            "image of 30000x30000 pixels takes 3600000000 bytes, over the limit of 536870912 bytes"
        );
    }

    /// A PNG chunk, with its length and checksum.
    fn png_chunk(name: [u8; 4], data: &[u8]) -> Vec<u8> {
        let length = u32::try_from(data.len()).expect("chunk over 4 GiB");
        let named = [name.as_slice(), data].concat();
        [
            &length.to_be_bytes(),
            named.as_slice(),
            &crc32(&named).to_be_bytes(),
        ]
        .concat()
    }

    #[test]
    fn png_with_large_metadata_is_counted_and_decoded() {
        let mut png = encoded(&DynamicImage::new_rgb8(64, 48), ImageFormat::Png);
        let text = [b"Comment\0".to_vec(), vec![b'a'; 20 << 20]].concat();
        // After the signature and the header chunk.
        png.splice(33..33, png_chunk(*b"tEXt", &text));

        let (thumbnail, reserved) = reserved_by(&PIXELS, || {
            generate_photo_thumbnail(&png, Orientation::Normal, 32)
        });
        thumbnail.expect("decode png with a long text");
        assert!(reserved >= 3 * png.len(), "reserved {reserved} bytes");
    }

    /// The checksum of a PNG chunk.
    fn crc32(data: &[u8]) -> u32 {
        !data.iter().fold(u32::MAX, |crc, byte| {
            (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
                (crc >> 1) ^ (0xEDB8_8320 * (crc & 1))
            })
        })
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
                .write_image(&[0; 3], 1, 1, image::ExtendedColorType::Rgb8)
                .expect("encode test png");

            let mut source = io::Cursor::new(&png);
            let (mut decoder, _) = open_image(&mut source, PNG_METADATA_MEMORY).expect("open png");
            let profile = decoder.icc_profile().expect("read color profile");
            assert_eq!(profile.is_some(), kept, "{size} bytes");
        }
    }

    #[test]
    fn orientation_puts_each_pixel_in_its_place() {
        // 1 2 3
        // 4 5 6
        let stored = image::GrayImage::from_raw(3, 2, vec![1, 2, 3, 4, 5, 6]).expect("build image");
        for (orientation, width, pixels) in [
            (Orientation::Normal, 3, [1, 2, 3, 4, 5, 6]),
            (Orientation::FlipHorizontal, 3, [3, 2, 1, 6, 5, 4]),
            (Orientation::Rotate180, 3, [6, 5, 4, 3, 2, 1]),
            (Orientation::FlipVertical, 3, [4, 5, 6, 1, 2, 3]),
            (Orientation::Transpose, 2, [1, 4, 2, 5, 3, 6]),
            (Orientation::Rotate90, 2, [4, 1, 5, 2, 6, 3]),
            (Orientation::Transverse, 2, [6, 3, 5, 2, 4, 1]),
            (Orientation::Rotate270, 2, [3, 6, 2, 5, 1, 4]),
        ] {
            let shown = orientation.apply(DynamicImage::ImageLuma8(stored.clone()));
            assert_eq!(shown.width(), width, "{orientation:?}");
            assert_eq!(shown.as_bytes(), pixels, "{orientation:?}");
        }
    }

    #[test]
    fn rotated_preview_swaps_dimensions() {
        for jpeg in [real_jpeg(64, 48), flat_sequential(64, 48, 3)] {
            let preview = preview_of("IMG_0001.JPG", &rotated(&jpeg)).expect("rotate preview");
            assert_eq!(dimensions(&preview), (48, 64));
        }
    }

    #[test]
    fn preview_reserves_what_it_holds() {
        let jpeg = real_jpeg(64, 48);
        let pixels = 3 * 64 * 48;
        let raw = [tiff_with_orientation(3, 1, 6), jpeg.clone()].concat();
        for (name, data, jpeg_size) in [
            ("IMG_0001.JPG", rotated(&jpeg), rotated(&jpeg).len()),
            ("IMG_0001.NEF", raw, jpeg.len()),
        ] {
            for (budget, bytes) in [
                (&FILE_BODIES, data.len()),
                (&PIXELS, jpeg_size + 2 * pixels),
                (&COEFFICIENTS, 4 * pixels),
            ] {
                let (preview, reserved) = reserved_by(budget, || preview_of(name, &data));
                assert_eq!(dimensions(&preview.expect("rotate preview")), (48, 64));
                assert_eq!(reserved, bytes, "{name}");
            }
        }
        let (preview, reserved) = reserved_by(&FILE_BODIES, || preview_of("IMG_0001.JPG", &jpeg));
        preview.expect("read preview");
        assert_eq!(reserved, jpeg.len());
    }

    #[test]
    fn rotated_preview_skips_stray_bytes_between_segments() {
        let jpeg = rotated(&real_jpeg(64, 48));
        let expected = preview_of("IMG_0001.JPG", &jpeg).expect("rotate preview");
        let mut marker = 2;
        while jpeg[marker + 1] != 0xDA {
            marker += 2 + usize::from(u16::from_be_bytes([jpeg[marker + 2], jpeg[marker + 3]]));
            let mut stray = jpeg.clone();
            stray.splice(marker..marker, [0; 3]);
            let preview = preview_of("IMG_0001.JPG", &stray)
                .unwrap_or_else(|e| panic!("stray bytes at {marker}: {e}"));
            assert_eq!(preview, expected, "stray bytes at {marker}");
            // Not counted as the largest frame.
            let full = FullSize::of_jpeg(&stray).expect("read size");
            assert_eq!(
                full.coefficients,
                4 * full.stored,
                "stray bytes at {marker}"
            );
        }
        assert!(marker > 500, "no segment walked");
    }

    #[test]
    fn rotated_preview_of_an_oversized_frame_is_an_error() {
        let error = preview_of(
            "IMG_0001.JPG",
            &rotated(&progressive_header(40_000, 40_000)),
        )
        .expect_err("decode an oversized frame");
        assert!(matches!(error, Error::ImageTooLarge { .. }), "{error}");
    }

    #[test]
    fn png_thumbnail_reserves_its_pixels_and_their_rgb_copy() {
        for (img, bytes) in [
            (DynamicImage::new_rgb8(64, 48), 3 * 64 * 48),
            (DynamicImage::new_rgba8(64, 48), (4 + 3) * 64 * 48),
        ] {
            let png = encoded(&img, ImageFormat::Png);
            let (thumbnail, reserved) = reserved_by(&PIXELS, || {
                generate_photo_thumbnail(&png, Orientation::Normal, 32)
            });
            thumbnail.expect("decode test png");
            let metadata = usize::try_from(PNG_METADATA_MEMORY).expect("limit fits usize");
            assert_eq!(reserved, metadata + bytes);
        }
    }

    const RAW_PATH: &str = "IMG_0001.NEF";

    fn temp_file(data: &[u8]) -> File {
        let mut file = tempfile::tempfile().expect("create raw fixture");
        file.write_all(data).expect("write raw fixture");
        file
    }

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

    #[test]
    fn raw_reserves_its_whole_size_only_when_the_preview_is_late() {
        let size = FIRST_READ + 10 * CHUNK_SIZE;
        let raw_with_preview_at = |offset: usize| {
            let mut file = temp_file(&[]);
            file.set_len(size as u64).expect("extend raw fixture");
            file.seek(io::SeekFrom::Start(offset as u64))
                .and_then(|_| file.write_all(&real_jpeg(640, 480)))
                .expect("write preview");
            file
        };
        for (offset, bytes) in [
            (CHUNK_SIZE, FIRST_READ + CHUNK_SIZE),
            (FIRST_READ + 5 * CHUNK_SIZE, size),
        ] {
            let raw = raw_with_preview_at(offset);
            let (thumbnail, reserved) = reserved_by(&FILE_BODIES, || raw_thumbnail(raw, 10));
            thumbnail.expect("decode embedded preview");
            assert_eq!(reserved, bytes);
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
