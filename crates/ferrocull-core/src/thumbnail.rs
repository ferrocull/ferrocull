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
    ffi::OsStr,
    fs::File,
    io::{self, BufRead, BufReader, Read, Seek},
    path::{Path, PathBuf},
};

use fast_image_resize::{PixelType, ResizeAlg, ResizeOptions, Resizer, images::Image};
use ferrocull_media::{FileCategory, categorize_extension};
use image::{DynamicImage, GenericImageView, ImageError, ImageFormat, Rgb, RgbImage};
use jiff::{civil, tz::TimeZone};

use self::{
    decode::{FORMAT_HEAD_SIZE, FullSize, JpegFrame, RgbTiff, check_format},
    raw_preview::extract_raw_largest_preview,
};

use crate::{
    bounded_read,
    media::{CaptureSettings, CaptureTime},
    memory_budget::FILE_BODIES,
};

mod decode;
mod exif_tables;
mod raw_preview;
mod webp;

pub(crate) use self::raw_preview::generate_raw_with_preread;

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
    #[error("WebP of more than {limit} chunks")]
    TooManyWebpChunks { limit: usize },
    #[error("JPEG with more than {limit} color profile segments")]
    TooManyProfileSegments { limit: usize },
    #[error("PNG of more than {limit} chunks besides its image data")]
    TooManyPngChunks { limit: usize },
    #[error(
        "JPEG of {}x{} pixels in a TIFF strip of {}x{} pixels",
        frame.0, frame.1, limits.0, limits.1
    )]
    TiffJpegSize {
        frame: (u32, u32),
        limits: (u32, u32),
    },
    #[error("strips of a TIFF unpack to {bytes} bytes, over the limit of {limit} bytes")]
    TiffUnpacksTooLarge { bytes: u64, limit: u64 },
    #[error("TIFF with a list of {count} values, over the limit of {limit}")]
    TiffListTooLong { count: u32, limit: u32 },
    #[error("image of {width}x{height} pixels has a side over the limit of {limit}")]
    ImageTooLong { width: u32, height: u32, limit: u32 },
    #[error("planar TIFF of {height} rows in tiles of {tile_height} is not supported")]
    PlanarTiffTiles { height: u32, tile_height: u32 },
    #[error("strips of a TIFF add up to {read} bytes in a file of {length} bytes")]
    TiffStripsTooLarge { read: u64, length: u64 },
    #[error("a photo cannot be in the {0:?} format")]
    NotAPhotoFormat(ImageFormat),
    #[error("a photo cannot be a TIFF in Group 4 fax compression")]
    FaxTiff,
    #[error("image takes over {limit} bytes besides its pixels")]
    ImageBuffersTooLarge { limit: u64 },
    #[error("the file changed while it was read")]
    ChangedWhileRead,
    #[error("resize failed: {0}")]
    Resize(String),
    #[error("unsupported file format: {}", path.display())]
    UnsupportedFormat { path: PathBuf },
    #[error("no embedded preview in RAW file: {}", path.display())]
    NoEmbeddedPreview { path: PathBuf },
}

/// Extract the largest embedded JPEG from a file for full-screen preview.
///
/// Returns JPEG bytes. For a photo with orientation == 1, returns the original
/// file bytes directly (zero decode). Otherwise decodes, orients, and re-encodes,
/// as it does with a file too large to return or only safe to decode with the
/// limits here, and with a TIFF too large for the caller to decode. A JPEG or
/// WebP too large to return is an error.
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
            // A file that cannot be decoded is not read whole.
            check_format(&head, &mut BufReader::new(&file))?;
            file.rewind().map_err(io_error)?;
            if !is_read_whole(size, &head) {
                let mut file = BufReader::new(file);
                let orientation = Orientation::read(&mut file);
                return reorient(&mut file, orientation);
            }
            let mut data = Vec::new();
            let reservation =
                bounded_read::read_rest_within(&mut file, &mut data, MAX_PHOTO_SIZE, &FILE_BODIES)
                    .map_err(io_error)?;
            // Only what was read counts from here on.
            drop(file);
            let preview = preview_of_bytes(data);
            drop(reservation);
            preview
        }
        FileCategory::Raw => extract_raw_largest_preview(path),
        FileCategory::Video | FileCategory::Sidecar => Err(Error::UnsupportedFormat {
            path: path.to_path_buf(),
        }),
    }
}

/// The preview of a photo read whole: `data` itself, or encoded again. Takes
/// `data` so that it is freed before the caller gives its reservation back.
fn preview_of_bytes(data: Vec<u8>) -> Result<Vec<u8>, Error> {
    // The caller of the preview decodes the bytes returned here, by their
    // content too, and they may not be the ones checked on disk.
    let checked = check_format(&data, &mut io::Cursor::new(&data))?;
    match Orientation::of(&data) {
        Orientation::Normal if checked.is_safe_as_is => Ok(data),
        orientation => reorient_bytes(&data, orientation),
    }
}

/// Whether a photo of `size` bytes that starts with `head` is to be read whole:
/// any photo within [`MAX_PHOTO_SIZE`], and a JPEG or WebP over it, which is an
/// error, as their decoders hold the whole file. The others are decoded from
/// disk.
pub(crate) fn is_read_whole(size: u64, head: &[u8]) -> bool {
    let is_webp = matches!(
        head,
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..
        ]
    );
    size <= MAX_PHOTO_SIZE || is_jpeg_magic(head) || is_webp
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
    full.check_viewable()?;
    // Next to the stored image there may be its RGB copy. As much is reserved
    // for any other, which bounds how many are decoded at once.
    full.decode(source, full.stored.max(full.rgb()), |img, pixels| {
        let img = img.into_rgb8();
        // Encoding takes most of the time, and only the image. Half as much is
        // kept on top: with a third, so many run at once that 32 JPEGs of 45
        // megapixels peak at a tenth more memory than if nothing is given back.
        pixels.shrink_to(full.rgb() + full.rgb().div_ceil(2));
        encode_jpeg(
            &Oriented {
                stored: &img,
                orientation,
            },
            PREVIEW_JPEG_QUALITY,
        )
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
}

/// A stored image as it is displayed, without a rotated copy of it.
struct Oriented<'a> {
    stored: &'a RgbImage,
    orientation: Orientation,
}

impl GenericImageView for Oriented<'_> {
    type Pixel = Rgb<u8>;

    fn dimensions(&self) -> (u32, u32) {
        let (width, height) = self.stored.dimensions();
        match self.orientation {
            Orientation::Normal
            | Orientation::FlipHorizontal
            | Orientation::Rotate180
            | Orientation::FlipVertical => (width, height),
            Orientation::Transpose
            | Orientation::Rotate90
            | Orientation::Transverse
            | Orientation::Rotate270 => (height, width),
        }
    }

    fn get_pixel(&self, x: u32, y: u32) -> Self::Pixel {
        let (width, height) = self.stored.dimensions();
        let (x, y) = match self.orientation {
            Orientation::Normal => (x, y),
            Orientation::FlipHorizontal => (width - 1 - x, y),
            Orientation::Rotate180 => (width - 1 - x, height - 1 - y),
            Orientation::FlipVertical => (x, height - 1 - y),
            Orientation::Transpose => (y, x),
            Orientation::Rotate90 => (y, height - 1 - x),
            Orientation::Transverse => (width - 1 - y, height - 1 - x),
            Orientation::Rotate270 => (width - 1 - y, x),
        };
        *self.stored.get_pixel(x, y)
    }
}

/// Parse the EXIF of the head of a file. Skips a value that is damaged or lies
/// past the head, and keeps the others. `None` as well for tables that would
/// take the parser too long.
fn read_exif(head: &[u8]) -> Option<exif::Exif> {
    let tables = exif_tables::find(head).filter(|tables| exif_tables::is_bounded(tables))?;
    exif::Reader::new()
        .continue_on_error(true)
        .read_raw(tables.into_owned())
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
fn encode_jpeg(
    img: &impl GenericImageView<Pixel = Rgb<u8>>,
    quality: u8,
) -> Result<Vec<u8>, Error> {
    let mut buf = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, quality).encode_image(img)?;
    Ok(buf)
}

/// True if `data` starts with the JPEG SOI + marker prefix (`FF D8 FF`).
fn is_jpeg_magic(data: &[u8]) -> bool {
    matches!(data, [0xFF, 0xD8, 0xFF, ..])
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
    if let Some(tiff) = RgbTiff::of(source)? {
        return tiff.decode(source, |img| {
            resize_orient_encode(img.into(), orientation, size)
        });
    }
    let full = FullSize::of(source)?;
    // The resize takes RGB, so any other image is copied.
    let rgb_copy = if full.stored == full.rgb() {
        0
    } else {
        full.rgb()
    };
    full.decode(source, rgb_copy, |img, _| {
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
    encode_jpeg(
        &Oriented {
            stored: &resized,
            orientation,
        },
        THUMBNAIL_JPEG_QUALITY,
    )
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        io::{Seek, Write},
    };

    use super::{decode::PNG_METADATA_MEMORY, raw_preview::tests::displayable_dimensions, *};
    use crate::memory_budget::{
        COEFFICIENTS, PIXELS,
        tests::{held_by_this_thread, on_next_reserve, reservations_of, reserved_by},
    };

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

    /// A SOF0 marker + header with caller-chosen field values, for driving the
    /// displayability gate against malformed frames. A conformant frame has
    /// `length == 8 + 3 * components`, `precision == 8`, and `components` in
    /// {1, 3, 4}. The gate inspects only these header bytes, so no per-component
    /// descriptors are appended.
    pub(super) fn sof_header(
        length: u16,
        precision: u8,
        width: u16,
        height: u16,
        components: u8,
    ) -> Vec<u8> {
        let mut seg = vec![0xFF, 0xC0];
        seg.extend_from_slice(&length.to_be_bytes());
        seg.push(precision);
        seg.extend_from_slice(&height.to_be_bytes());
        seg.extend_from_slice(&width.to_be_bytes());
        seg.push(components);
        seg
    }

    #[test]
    fn orientation_applied_after_resize_swaps_dimensions() {
        // 400x200 landscape -> resized to a 100px box -> 100x50 -> 50x100.
        let img = DynamicImage::ImageRgb8(RgbImage::new(400, 200));
        let thumbnail =
            resize_orient_encode(img, Orientation::Rotate90, 100).expect("make a thumbnail");
        assert_eq!(dimensions(&thumbnail), (50, 100));
    }

    /// A genuinely decodable JPEG of `width` x `height`, encoded by the `image`
    /// crate, for exercising the full decode path rather than only the scanner.
    pub(super) fn real_jpeg(width: u32, height: u32) -> Vec<u8> {
        let img = RgbImage::from_pixel(width, height, Rgb([90, 140, 200]));
        encoded(&DynamicImage::ImageRgb8(img), ImageFormat::Jpeg)
    }

    /// The headers of a progressive YCbCr 4:4:4 JPEG, with no image data.
    pub(super) fn progressive_header(width: u16, height: u16) -> Vec<u8> {
        let mut data = vec![0xFF, 0xD8];
        let mut sof = sof_header(17, 8, width, height, 3);
        sof[1] = 0xC2;
        data.extend(sof);
        data.extend_from_slice(&[1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0]);
        data.extend_from_slice(&[0xFF, 0xDA, 0, 12, 3, 1, 0, 2, 0, 3, 0, 0, 0, 0]);
        data.extend_from_slice(&[0xFF, 0xD9]);
        data
    }

    /// A complete flat gray sequential JPEG, with each of its `components` in
    /// a scan of its own.
    pub(super) fn flat_sequential(width: u16, height: u16, components: u8) -> Vec<u8> {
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

    /// A gray 8x8 progressive JPEG whose coefficients are all zero, coded in
    /// one DC scan and then `ac_scans` AC scans: a first pass over each of the
    /// 63 coefficients, then their refinements.
    pub(super) fn gray_with_ac_scans(ac_scans: u8) -> Vec<u8> {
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
    fn orientation_is_read_despite_a_pointer_to_no_table() {
        let mut data = tiff_with_orientation(3, 1, 6);
        // Where the next table would be, which reads as one of 65535 entries.
        data[22..26].copy_from_slice(&200_u32.to_le_bytes());
        data.resize(200, 0);
        data.resize(EXIF_HEAD_SIZE, 0xFF);
        assert_eq!(orientation_of(&data), Orientation::Rotate90);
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

    #[test]
    fn a_chunk_past_the_head_is_searched_only_up_to_the_limits() {
        let signature = b"\x89PNG\r\n\x1a\n".to_vec();
        let pixels = png_chunk(*b"IDAT", &vec![0; EXIF_HEAD_SIZE]);
        let exif = tiff_with_orientation(3, 1, 6);
        for (names, expected) in [(7, Orientation::Rotate90), (8, Orientation::Normal)] {
            let data = [
                signature.clone(),
                pixels.clone(),
                png_chunk(*b"eXIf", &exif),
                b"eXIf".repeat(names),
            ];
            assert_eq!(orientation_of(&data.concat()), expected, "{names} names");
        }

        // The table is in the chunk, further on than the parser gets.
        let offset = u32::try_from(EXIF_HEAD_SIZE + 1000).expect("offset fits u32");
        let mut late = [b"II*\0".as_slice(), &offset.to_le_bytes()].concat();
        late.resize(EXIF_HEAD_SIZE + 1000, 0);
        late.extend_from_slice(&exif[8..]);
        let data = [signature, pixels, png_chunk(*b"eXIf", &late)];
        assert_eq!(orientation_of(&data.concat()), Orientation::Normal);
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

    fn preview_of(name: &str, data: &[u8]) -> Result<Vec<u8>, Error> {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join(name);
        fs::write(&path, data).expect("write fixture");
        extract_largest_preview(&path)
    }

    fn dimensions(jpeg: &[u8]) -> (u32, u32) {
        displayable_dimensions(jpeg).expect("read frame size")
    }

    pub(super) fn encoded(img: &DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut data = Vec::new();
        img.write_to(&mut io::Cursor::new(&mut data), format)
            .expect("encode test image");
        data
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
            let (preview, reserved) =
                reservations_of(&FILE_BODIES, || preview_of("IMG_0001.JPG", &data));
            assert!(reserved.is_empty(), "{format} is read whole");
            for result in [
                generate_photo_thumbnail(&data, Orientation::Normal, 32),
                preview,
            ] {
                let error = result.expect_err("accept another format");
                assert_eq!(error.to_string(), expected);
            }
        }
    }

    /// A white TIFF of 8x3 pixels in Group 4 fax compression, which is given by
    /// `compression`: entries of the table, as for [`tiff_header`].
    fn fax_tiff(compression: &[(u16, u16, u32, u32)]) -> Vec<u8> {
        let entries = 8 + u32::try_from(compression.len()).expect("too many entries");
        let mut tiff = tiff_header(
            &[
                &[(256, 4, 1, 8), (257, 4, 1, 3), (258, 3, 1, 1)],
                compression,
                &[
                    (262, 3, 1, 0),
                    (273, 4, 1, tiff_data_offset(entries)),
                    (277, 3, 1, 1),
                    (278, 4, 1, 3),
                    (279, 4, 1, 4),
                ],
            ]
            .concat(),
        );
        // A bit for each row, the same as the one above, and the end of the data.
        tiff.extend([0xE0, 0x02, 0x00, 0x20]);
        tiff
    }

    #[test]
    fn a_fax_tiff_is_refused_by_name() {
        // The type of the tag can be any whole number, and the last of several
        // tags counts.
        let valid = [
            fax_tiff(&[(259, 3, 1, 4)]),
            fax_tiff(&[(259, 1, 1, 4)]),
            fax_tiff(&[(259, 4, 1, 4)]),
            fax_tiff(&[(259, 3, 1, 1), (259, 3, 1, 4)]),
        ];
        for tiff in &valid {
            image::load_from_memory(tiff).expect("decode fax with image");
        }
        // The fourth tag is the compression, and the last the size of the strip,
        // here far past the end of the file.
        let mut rgb = tiff_with_depth_without_pixels(8, 3, 3, 1);
        rgb[10 + 3 * 12 + 8] = 4;
        rgb[10 + 8 * 12 + 8..][..4].fill(0xFF);

        for tiff in valid.into_iter().chain([rgb]) {
            for result in [
                generate_photo_thumbnail(&tiff, Orientation::Normal, 32),
                preview_of("IMG_0001.TIF", &tiff),
                preview_of_bytes(tiff.clone()),
                FullSize::of(&mut io::Cursor::new(&tiff)).map(|_| Vec::new()),
            ] {
                let error = result.expect_err("accept a fax");
                assert_eq!(
                    error.to_string(),
                    "a photo cannot be a TIFF in Group 4 fax compression"
                );
            }
        }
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
        // Without the header of the file, a chunk of lossless pixels.
        let lossless = &encoded(&DynamicImage::new_rgb8(6, 6), ImageFormat::WebP)[12..];
        let place = [0, 0, 0, 0, 0, 0, 5, 0, 0, 5, 0, 0, 0, 0, 0, 0];
        let lossless = webp_chunk(*b"ANMF", &[&place, lossless].concat());
        let lossless = extended_webp(0b10, &[webp_chunk(*b"ANIM", &[0; 6]), lossless]);
        for (webp, case) in [
            (still_webp(&lossy_frame(8, 8)), "still"),
            (lossless, "animated lossless"),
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
        // The transparency of this frame goes past the end of the file.
        let broken = [vec![0; 16], b"ALPH\xF0\xFF\xFF\xFF".to_vec()].concat();
        let broken = webp_chunk(*b"ANMF", &broken);
        for many in [
            extended_webp(0, &[still.clone(), empty.clone()]),
            extended_webp(0b10, &[broken, empty.clone()]),
        ] {
            for result in [
                generate_photo_thumbnail(&many, Orientation::Normal, 32),
                preview_of("IMG_0001.JPG", &many),
            ] {
                let error = result.expect_err("accept too many chunks").to_string();
                assert_eq!(error, "WebP of more than 65536 chunks");
            }
        }

        // Past the end that the file declares, nothing is read.
        let trailing = [extended_webp(0, &[still]), empty].concat();
        generate_photo_thumbnail(&trailing, Orientation::Normal, 32)
            .expect("decode a WebP with trailing data");
    }

    #[test]
    fn a_webp_too_large_to_hold_is_refused() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("IMG_0001.JPG");
        fs::write(&path, still_webp(&lossy_frame(8, 8))).expect("write fixture");
        File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_len(MAX_PHOTO_SIZE + 1))
            .expect("extend fixture");
        let error = extract_largest_preview(&path).expect_err("accept a large webp");
        assert!(error.to_string().contains("536870913 bytes"), "{error}");
    }

    /// A gray TIFF of 1 pixel by `strips`, each strip said to be all of the
    /// `size` bytes of data.
    fn tiff_with_shared_strips(strips: u32, size: usize) -> Vec<u8> {
        let after = tiff_data_offset(9);
        let data = after + 8 * strips;
        let counts = after + 4 * strips;
        let length = u32::try_from(size).expect("strip over 4 GiB");
        let mut tiff = tiff_header(&[
            (256, 4, 1, 1),
            (257, 4, 1, strips),
            (258, 3, 1, 8),
            (259, 3, 1, 1),
            (262, 3, 1, 1),
            (273, 4, strips, after),
            (277, 3, 1, 1),
            (278, 4, 1, 1),
            (279, 4, strips, counts),
        ]);
        tiff.extend(data.to_le_bytes().repeat(strips as usize));
        tiff.extend(length.to_le_bytes().repeat(strips as usize));
        tiff.resize(tiff.len() + size, 0);
        tiff
    }

    /// Offset of what follows the [`tiff_header`] with this many `entries`.
    pub(super) fn tiff_data_offset(entries: u32) -> u32 {
        8 + 2 + 12 * entries + 4
    }

    /// The start of a little-endian TIFF, up to the end of its one table. An entry
    /// is a tag, a type, a count and a value.
    pub(super) fn tiff_header(entries: &[(u16, u16, u32, u32)]) -> Vec<u8> {
        let count = u16::try_from(entries.len()).expect("too many entries");
        let mut tiff = b"II*\0\x08\0\0\0".to_vec();
        tiff.extend(count.to_le_bytes());
        for (tag, kind, values, value) in entries {
            tiff.extend(tag.to_le_bytes());
            tiff.extend(kind.to_le_bytes());
            tiff.extend(values.to_le_bytes());
            tiff.extend(value.to_le_bytes());
        }
        tiff.extend([0; 4]);
        tiff
    }

    #[test]
    fn a_tiff_that_repeats_its_data_is_refused_before_decoding() {
        let shared = tiff_with_shared_strips(4, 1000);
        generate_photo_thumbnail(&shared, Orientation::Normal, 32).expect("decode shared strips");

        let tiff = tiff_with_shared_strips(100, 100_000);
        for result in [
            generate_photo_thumbnail(&tiff, Orientation::Normal, 32),
            preview_of("IMG_0001.TIF", &tiff),
        ] {
            let error = result.expect_err("accept strips that repeat the file");
            assert_eq!(
                error.to_string(),
                format!(
                    "strips of a TIFF add up to 10000000 bytes in a file of {} bytes",
                    tiff.len()
                )
            );
        }
    }

    /// A TIFF of two gray strips of 1x1 pixels, which share a JPEG of `side`
    /// pixels squared.
    pub(super) fn tiff_with_jpeg(side: u32) -> Vec<u8> {
        let jpeg = encoded(&DynamicImage::new_luma8(side, side), ImageFormat::Jpeg);
        let mut tiff = tiff_with_shared_strips(2, jpeg.len());
        let data = tiff.len() - jpeg.len();
        tiff[data..].copy_from_slice(&jpeg);
        // The value of the fourth tag, the compression.
        tiff[10 + 3 * 12 + 8] = 7;
        tiff
    }

    #[test]
    fn a_tiff_with_a_jpeg_larger_than_its_strip_is_refused_before_decoding() {
        let fits = tiff_with_jpeg(1);
        generate_photo_thumbnail(&fits, Orientation::Normal, 32).expect("decode jpeg in tiff");

        let larger = tiff_with_jpeg(64);
        for result in [
            generate_photo_thumbnail(&larger, Orientation::Normal, 32),
            preview_of("IMG_0001.TIF", &larger),
        ] {
            assert_eq!(
                result.expect_err("decode a larger jpeg").to_string(),
                "JPEG of 64x64 pixels in a TIFF strip of 32x32 pixels"
            );
        }
    }

    /// A gray TIFF of `size` in tiles of `tile`, which all hold the same `jpeg`.
    pub(super) fn tiff_with_jpeg_tiles(size: (u32, u32), tile: (u32, u32), jpeg: &[u8]) -> Vec<u8> {
        let tiles = size.0.div_ceil(tile.0) * size.1.div_ceil(tile.1);
        assert!(tiles > 1, "one tile has its offset in the table");
        let after = tiff_data_offset(10);
        let length = u32::try_from(jpeg.len()).expect("jpeg over 4 GiB");
        let mut tiff = tiff_header(&[
            (256, 4, 1, size.0),
            (257, 4, 1, size.1),
            (258, 3, 1, 8),
            (259, 3, 1, 7),
            (262, 3, 1, 1),
            (277, 3, 1, 1),
            (322, 4, 1, tile.0),
            (323, 4, 1, tile.1),
            (324, 4, tiles, after),
            (325, 4, tiles, after + 4 * tiles),
        ]);
        tiff.extend((after + 8 * tiles).to_le_bytes().repeat(tiles as usize));
        tiff.extend(length.to_le_bytes().repeat(tiles as usize));
        tiff.extend(jpeg);
        tiff
    }

    #[test]
    fn a_small_tiff_can_have_jpeg_tiles_much_larger_than_it() {
        let size_of = |width, height| {
            let tiff = tiff_with_jpeg_tiles(
                (width, height),
                (16_384, 9216),
                &progressive_header(16_384, 9216),
            );
            FullSize::of(&mut io::Cursor::new(tiff))
        };
        // The most that a tile can take is over the budget, so it runs alone.
        let full = size_of(9000, 9300).expect("read size of a small image");
        assert!(full.stored + full.buffers > PIXELS.total());
        // With a larger image, the same tiles are refused.
        let error = size_of(32_768, 9216).expect_err("accept a large image");
        assert!(matches!(error, Error::ImageTooLarge { .. }), "{error}");
    }

    #[test]
    fn a_small_tiff_with_a_long_jpeg_tile_is_refused_before_decoding() {
        let mut tiff = tiff_with_jpeg_tiles(
            (9000, 9300),
            (16_384, 9216),
            &progressive_header(16_384, 9216),
        );
        // Each of the two tiles is said to have 600 MB, after their offsets.
        let lengths = tiff_data_offset(10) as usize + 8;
        tiff[lengths..lengths + 8].copy_from_slice(&600_000_000_u32.to_le_bytes().repeat(2));
        let mut file = temp_file(&tiff);
        file.set_len(700_000_000).expect("extend fixture");
        let error = FullSize::of(&mut BufReader::new(&mut file)).expect_err("accept a long tile");
        assert!(matches!(error, Error::ImageTooLarge { .. }), "{error}");
    }

    #[test]
    fn a_tiff_lower_than_its_jpeg_tiles_gets_a_thumbnail() {
        let jpeg = encoded(&DynamicImage::new_luma8(256, 256), ImageFormat::Jpeg);
        let tiff = tiff_with_jpeg_tiles((300, 20), (256, 256), &jpeg);
        generate_photo_thumbnail(&tiff, Orientation::Normal, 32).expect("decode low tiles");
    }

    #[test]
    fn a_jpeg_in_a_tiff_can_start_with_long_metadata() {
        let mut jpeg = encoded(&DynamicImage::new_luma8(16, 16), ImageFormat::Jpeg);
        let segment = [vec![0xFF, 0xE5, 0xFF, 0xFF], vec![0; 65_533]].concat();
        jpeg.splice(2..2, segment.repeat(3));
        let tiff = tiff_with_jpeg_tiles((32, 16), (16, 16), &jpeg);
        generate_photo_thumbnail(&tiff, Orientation::Normal, 32).expect("decode late header");
    }

    #[test]
    fn the_jpegs_in_a_tiff_are_counted_together() {
        // Each counts as 16384x32 samples, for 16384 pixels of the image.
        let jpeg = encoded(&DynamicImage::new_luma8(16_384, 1), ImageFormat::Jpeg);
        let mut tiff = tiff_with_jpeg_tiles((16_384, 5000), (16_384, 1), &jpeg);
        // Large enough for all tiles to be read.
        tiff.resize(2 << 20, 0);
        let error = generate_photo_thumbnail(&tiff, Orientation::Normal, 32)
            .expect_err("decode jpegs with much padding");
        assert_eq!(
            error.to_string(),
            "strips of a TIFF unpack to 2148007936 bytes, over the limit of 2147483648 bytes"
        );
    }

    #[test]
    fn a_tiff_with_a_long_list_is_refused_before_decoding() {
        // The compression, which the decoder reads before it needs one value.
        let with_list = |count: u32| {
            let mut tiff = tiff_with_shared_strips(2, 10);
            tiff[10 + 3 * 12 + 4..][..4].copy_from_slice(&count.to_le_bytes());
            tiff
        };
        generate_photo_thumbnail(&with_list(1), Orientation::Normal, 32).expect("decode tiff");
        let error = generate_photo_thumbnail(&with_list(131_073), Orientation::Normal, 32)
            .expect_err("decode a long list");
        assert_eq!(
            error.to_string(),
            "TIFF with a list of 131073 values, over the limit of 131072"
        );
    }

    #[test]
    fn an_image_with_a_long_side_is_refused_before_decoding() {
        let png = |width| encoded(&DynamicImage::new_luma8(width, 1), ImageFormat::Png);
        generate_photo_thumbnail(&png(1_000_000), Orientation::Normal, 32).expect("decode png");
        let error = generate_photo_thumbnail(&png(1_000_001), Orientation::Normal, 32)
            .expect_err("decode a long image");
        assert_eq!(
            error.to_string(),
            "image of 1000001x1 pixels has a side over the limit of 1000000"
        );
    }

    /// An uncompressed TIFF of `side` pixels squared, RGB with `extra` more
    /// samples, in one tile of `tile_width` pixels. The file ends with a row.
    pub(super) fn tiff_with_tile(side: u32, extra: u32, tile_width: u32) -> Vec<u8> {
        let row = (3 + extra) * side;
        let entries = 11;
        let mut tiff = tiff_header(&[
            (256, 4, 1, side),
            (257, 4, 1, side),
            (258, 3, 1, 8),
            (259, 3, 1, 1),
            (262, 3, 1, 2),
            (277, 3, 1, 3 + extra),
            (322, 4, 1, tile_width),
            (323, 4, 1, side),
            (324, 4, 1, tiff_data_offset(entries)),
            (325, 4, 1, row),
            // All zeros, which the first bytes of the file are not.
            (
                338,
                3,
                extra,
                if extra > 2 {
                    tiff_data_offset(entries)
                } else {
                    0
                },
            ),
        ]);
        tiff.resize(tiff.len() + row.max(2 * extra) as usize, 0);
        tiff
    }

    #[test]
    fn a_tiff_is_counted_with_the_padding_of_its_tiles() {
        let narrow = tiff_with_tile(1, 2, 1);
        generate_photo_thumbnail(&narrow, Orientation::Normal, 32).expect("decode a tile");

        let wide = tiff_with_tile(1, 2, 1 << 28);
        for result in [
            generate_photo_thumbnail(&wide, Orientation::Normal, 32),
            preview_of("IMG_0001.TIF", &wide),
        ] {
            assert_eq!(
                result.expect_err("decode a wide tile").to_string(),
                "strips of a TIFF unpack to 1342177280 bytes, over the limit of 536870912 bytes"
            );
        }
    }

    /// An uncompressed TIFF of `size`, with one plane for each of its `samples` if
    /// it `is_planar`, in tiles of `tile` or, without, in strips of 16 rows.
    fn tiff_with_planes(
        size: (u32, u32),
        samples: u32,
        is_planar: bool,
        tile: Option<(u32, u32)>,
    ) -> Vec<u8> {
        let (across, rows) = tile.unwrap_or((size.0, 16));
        // What each chunk has of the samples of a pixel.
        let (planes, depth) = if is_planar {
            (samples, 1)
        } else {
            (1, samples)
        };
        let chunks = size.0.div_ceil(across) * size.1.div_ceil(rows) * planes;
        assert!(chunks > 1, "one chunk has its offset in the table");
        let length = across * rows * depth;
        let after = tiff_data_offset(if tile.is_some() { 11 } else { 10 });
        let mut entries = vec![
            (256, 4, 1, size.0),
            (257, 4, 1, size.1),
            (258, 3, 1, 8),
            (259, 3, 1, 1),
            (262, 3, 1, if samples == 1 { 1 } else { 2 }),
            (277, 3, 1, samples),
            (284, 3, 1, if is_planar { 2 } else { 1 }),
        ];
        let lengths = after + 4 * chunks;
        if tile.is_some() {
            entries.extend([
                (322, 4, 1, across),
                (323, 4, 1, rows),
                (324, 4, chunks, after),
                (325, 4, chunks, lengths),
            ]);
        } else {
            entries.extend([
                (273, 4, chunks, after),
                (278, 4, 1, rows),
                (279, 4, chunks, lengths),
            ]);
        }
        let mut tiff = tiff_header(&entries);
        let data = after + 8 * chunks;
        tiff.extend((0..chunks).flat_map(|chunk| (data + chunk * length).to_le_bytes()));
        tiff.extend(length.to_le_bytes().repeat(chunks as usize));
        tiff.resize(tiff.len() + (chunks * length) as usize, 0);
        tiff
    }

    #[test]
    fn the_tiles_of_a_planar_tiff_have_to_end_with_the_image() {
        let tile = Some((16, 16));
        for tiff in [
            tiff_with_planes((20, 32), 3, true, tile),
            tiff_with_planes((20, 20), 3, true, None),
            tiff_with_planes((20, 20), 3, false, tile),
            tiff_with_planes((20, 20), 1, true, tile),
        ] {
            generate_photo_thumbnail(&tiff, Orientation::Normal, 32).expect("decode planes");
            let preview = preview_of("IMG_0001.TIF", &tiff).expect("extract preview");
            assert_eq!(preview, tiff);
            image::load_from_memory(&preview).expect("decode preview");
        }

        for size in [(20, 20), (32, 20), (20, 10)] {
            let tiff = tiff_with_planes(size, 3, true, tile);
            for result in [
                generate_photo_thumbnail(&tiff, Orientation::Normal, 32),
                preview_of("IMG_0001.TIF", &tiff),
            ] {
                let error = result.expect_err("accept tiles past the image");
                assert_eq!(
                    error.to_string(),
                    format!(
                        "planar TIFF of {} rows in tiles of 16 is not supported",
                        size.1
                    )
                );
            }
        }
    }

    #[test]
    fn a_tiff_can_have_many_extra_samples() {
        // 700 MB with all samples, of which the image has 300 MB.
        let layered = tiff_with_tile(10_000, 4, 10_000);
        let full = FullSize::of(&mut io::Cursor::new(&layered)).expect("read size");
        assert_eq!(full.stored, 300_000_000);

        let error = FullSize::of(&mut io::Cursor::new(tiff_with_tile(10_000, 19, 10_000)))
            .expect_err("accept 2.2 GB of samples");
        assert_eq!(
            error.to_string(),
            "strips of a TIFF unpack to 2200000000 bytes, over the limit of 2147483648 bytes"
        );
    }

    /// A TIFF like [`tiff_with_shared_strips`], its strips said to be empty and
    /// compressed: one zlib stream of empty blocks, and then zeros.
    pub(super) fn tiff_with_shared_streams(strips: u32, blocks: usize) -> Vec<u8> {
        let mut stream = vec![0x78, 0x01];
        stream.extend([0, 0, 0, 0xFF, 0xFF].repeat(blocks));
        // A last block of one byte, and the checksum.
        stream.extend([1, 1, 0, 0xFE, 0xFF, 0, 0, 1, 0, 1]);
        let mut tiff = tiff_with_shared_strips(strips, stream.len());
        let data = tiff.len() - stream.len();
        tiff[data..].copy_from_slice(&stream);
        tiff[data - 4 * strips as usize..data].fill(0);
        // The value of the fourth tag, the compression.
        tiff[10 + 3 * 12 + 8] = 8;
        tiff
    }

    #[test]
    fn a_compressed_tiff_is_read_only_up_to_a_limit() {
        let small = tiff_with_shared_streams(4, 10);
        generate_photo_thumbnail(&small, Orientation::Normal, 32).expect("decode shared streams");
        let preview = preview_of("IMG_0001.TIF", &small).expect("decode shared streams");
        assert!(is_jpeg_magic(&preview), "given to a decoder without limits");

        let large = tiff_with_shared_streams(100, 200_000);
        // The decoder fills its buffer for each strip, however short.
        let mut many = tiff_with_shared_streams(40_000, 10);
        many.resize(many.len() + 32 * 1024, 0);
        for result in [
            generate_photo_thumbnail(&large, Orientation::Normal, 32),
            generate_photo_thumbnail(&many, Orientation::Normal, 32),
            preview_of("IMG_0001.TIF", &large),
        ] {
            let error = result.expect_err("read the same data for each strip");
            assert!(error.to_string().contains("over and over"), "{error}");
        }
    }

    #[test]
    fn a_jpeg_of_many_profile_segments_is_refused_before_decoding() {
        let jpeg = real_jpeg(64, 48);
        let with_segments = |count| {
            let segments = [0xFF, 0xE2, 0, 2].repeat(count);
            [&jpeg[..2], &segments, &jpeg[2..]].concat()
        };
        generate_photo_thumbnail(&with_segments(255), Orientation::Normal, 32)
            .expect("decode 255 segments");

        let many = with_segments(256);
        // One more after the image data of the first scan, where libjpeg-turbo
        // still reads.
        let mut late = with_segments(255);
        late.splice(late.len() - 2..late.len() - 2, [0xFF, 0xE2, 0, 2]);
        // What is not a marker in the image data has no length to skip.
        let mut stray = late.clone();
        stray.splice(late.len() - 6..late.len() - 6, [0xFF, 0x02, 0xFF, 0xFF]);
        for result in [
            generate_photo_thumbnail(&many, Orientation::Normal, 32),
            generate_photo_thumbnail(&late, Orientation::Normal, 32),
            generate_photo_thumbnail(&stray, Orientation::Normal, 32),
            preview_of("IMG_0001.JPG", &rotated(&many)),
        ] {
            let error = result.expect_err("accept too many segments");
            assert_eq!(
                error.to_string(),
                "JPEG with more than 255 color profile segments"
            );
        }
    }

    #[test]
    fn a_large_tiff_gets_a_thumbnail() {
        // Over 64 MiB.
        let tiff = encoded(&DynamicImage::new_rgb8(4800, 4800), ImageFormat::Tiff);
        generate_photo_thumbnail(&tiff, Orientation::Normal, 32).expect("decode large tiff");
    }

    /// An uncompressed 16-bit TIFF in one strip, without its pixels: gray, RGB or
    /// CMYK, by its number of `samples`.
    fn tiff_without_pixels(width: u32, height: u32, samples: u32) -> Vec<u8> {
        tiff_with_depth_without_pixels(width, height, samples, 2)
    }

    /// As [`tiff_without_pixels`], with `depth` bytes per sample.
    pub(super) fn tiff_with_depth_without_pixels(
        width: u32,
        height: u32,
        samples: u32,
        depth: u32,
    ) -> Vec<u8> {
        tiff_header(&[
            (256, 4, 1, width),
            (257, 4, 1, height),
            (258, 3, 1, 8 * depth),
            (259, 3, 1, 1),
            (262, 3, 1, [1, 1, 2, 5][samples as usize - 1]),
            (273, 4, 1, tiff_data_offset(9)),
            (277, 3, 1, samples),
            (278, 4, 1, height),
            (279, 4, 1, depth * samples * width * height),
        ])
    }

    #[test]
    fn a_16_bit_tiff_of_a_large_camera_is_within_the_limits() {
        // Of 30, 45, 102 and 151 megapixels. To fail at the missing pixels takes
        // the decoder past its limits, and never touches the memory for the image.
        for (width, height) in [(6720, 4480), (8256, 5504), (11_664, 8750), (14_204, 10_652)] {
            let tiff = tiff_without_pixels(width, height, 3);
            for result in [
                generate_photo_thumbnail(&tiff, Orientation::Normal, 32),
                // Its size is over what the viewer decodes.
                preview_of("IMG_0001.TIF", &tiff),
            ] {
                let error = result.expect_err("decode missing pixels");
                assert!(
                    matches!(&error, Error::Image(ImageError::IoError(e))
                        if e.kind() == io::ErrorKind::UnexpectedEof),
                    "{width}x{height}: {error}"
                );
            }
        }
    }

    #[test]
    fn a_tiff_that_the_viewer_can_decode_is_its_own_preview() {
        // Just within its limit, which counts CMYK as 3 samples and then 4, with
        // a strip of 4. The second is too wide for a JPEG.
        for (width, height, samples, depth) in [(6600, 4500, 3, 2), (70_000, 690, 4, 1)] {
            let tiff = tiff_with_depth_without_pixels(width, height, samples, depth);
            let preview = preview_of("IMG_0001.TIF", &tiff).expect("extract preview");
            assert_eq!(preview, tiff, "{width}x{height}");
            // Fails at the missing pixels, so past the limits.
            let error = image::load_from_memory(&preview).expect_err("decode missing pixels");
            assert!(
                matches!(&error, ImageError::IoError(_)),
                "{width}x{height}: {error}"
            );
        }
    }

    #[test]
    fn a_preview_too_large_for_the_viewer_is_an_error_with_its_size() {
        let tiff = tiff_with_depth_without_pixels(20_000, 15_000, 3, 1);
        let error = preview_of("IMG_0001.TIF", &tiff).expect_err("encode a preview of 300 MP");
        assert_eq!(
            error.to_string(),
            "image of 20000x15000 pixels takes 900000000 bytes, over the limit of 536870912 bytes"
        );
    }

    #[test]
    fn a_16_bit_tiff_reserves_its_pixels_twice() {
        let tiff = encoded(&DynamicImage::new_rgb16(64, 48), ImageFormat::Tiff);
        let pixels = 6 * 64 * 48;
        let (thumbnail, reserved) = reserved_by(&PIXELS, || {
            generate_photo_thumbnail(&tiff, Orientation::Normal, 32)
        });
        thumbnail.expect("decode test tiff");
        // With one row of a strip.
        assert_eq!(reserved, 2 * pixels + 6 * 64);
    }

    #[test]
    fn a_tiff_over_the_limits_is_an_error_with_its_size() {
        for (width, height, samples, expected) in [
            (
                20_000,
                10_000,
                3,
                "image of 20000x10000 pixels takes 1200000000 bytes, over the limit of 1073741824 bytes",
            ),
            // Within that limit as RGB, but not with the CMYK it is made from,
            // and one row more.
            (
                16_000,
                10_600,
                4,
                "image of 16000x10600 pixels takes 2374528000 bytes, over the limit of 2147483648 bytes",
            ),
            // Within both as gray, but not with its copy as RGB.
            (
                22_000,
                20_000,
                1,
                "image of 22000x20000 pixels takes 2200000000 bytes, over the limit of 2147483648 bytes",
            ),
        ] {
            let tiff = tiff_without_pixels(width, height, samples);
            let error = generate_photo_thumbnail(&tiff, Orientation::Normal, 32)
                .expect_err("accept a tiff over the limits");
            assert_eq!(error.to_string(), expected);
        }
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
    pub(super) fn png_chunk(name: [u8; 4], data: &[u8]) -> Vec<u8> {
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

    #[test]
    fn png_with_many_texts_is_refused_before_decoding() {
        let with_texts = |count| {
            let mut png = encoded(&DynamicImage::new_rgb8(64, 48), ImageFormat::Png);
            png.splice(33..33, png_chunk(*b"tEXt", b"a\0").repeat(count));
            png
        };
        // One less, for the header chunk.
        generate_photo_thumbnail(&with_texts(65_535), Orientation::Normal, 32)
            .expect("decode png with short texts");

        let many = with_texts(65_536);
        for result in [
            generate_photo_thumbnail(&many, Orientation::Normal, 32),
            preview_of("IMG_0001.PNG", &many),
        ] {
            assert_eq!(
                result.expect_err("decode png with many texts").to_string(),
                "PNG of more than 65536 chunks besides its image data"
            );
        }
    }

    fn crc32(data: &[u8]) -> u32 {
        !data.iter().fold(u32::MAX, |crc, byte| {
            (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
                (crc >> 1) ^ (0xEDB8_8320 * (crc & 1))
            })
        })
    }

    #[test]
    fn orientation_puts_each_pixel_in_its_place() {
        // 1 2 3
        // 4 5 6
        let stored = image::GrayImage::from_raw(3, 2, vec![1, 2, 3, 4, 5, 6]).expect("build image");
        let stored = DynamicImage::ImageLuma8(stored).into_rgb8();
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
            let view = Oriented {
                stored: &stored,
                orientation,
            };
            let viewed: Vec<u8> = view.pixels().map(|(_, _, pixel)| pixel.0[0]).collect();
            assert_eq!(view.width(), width, "{orientation:?}");
            assert_eq!(viewed, pixels, "{orientation:?}");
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
                // Twice the image, as the copy of the JPEG is smaller.
                (&PIXELS, pixels + jpeg_size.max(pixels)),
                (&COEFFICIENTS, 4 * pixels),
            ] {
                let (preview, reserved) = reserved_by(budget, || preview_of(name, &data));
                assert_eq!(dimensions(&preview.expect("rotate preview")), (48, 64));
                assert_eq!(reserved, bytes, "{name}");
            }
        }
        let (preview, reserved) = reserved_by(&FILE_BODIES, || preview_of("IMG_0001.JPG", &jpeg));
        let preview = preview.expect("read preview");
        assert_eq!(reserved, jpeg.len());
        assert!(preview.capacity() <= reserved, "the buffer grew");
    }

    #[test]
    fn a_photo_stays_reserved_while_it_is_encoded_again() {
        let jpeg = rotated(&real_jpeg(64, 48));
        let size = jpeg.len().cast_signed();
        on_next_reserve(&PIXELS, move || {
            assert_eq!(held_by_this_thread(&FILE_BODIES), size);
        });
        preview_of("IMG_0001.JPG", &jpeg).expect("rotate preview");
    }

    /// The preview of a file that holds `before` when it is first checked. At
    /// each reservation for it, it is emptied and the next of `rewrites` written.
    fn preview_of_rewritten(before: &[u8], rewrites: Vec<Vec<u8>>) -> Result<Vec<u8>, Error> {
        fn rewrite_on_reserve(path: PathBuf, mut rewrites: std::vec::IntoIter<Vec<u8>>) {
            let Some(content) = rewrites.next() else {
                return;
            };
            on_next_reserve(&FILE_BODIES, move || {
                fs::write(&path, content).expect("rewrite fixture");
                rewrite_on_reserve(path, rewrites);
            });
        }

        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("IMG_0001.JPG");
        fs::write(&path, before).expect("write fixture");
        rewrite_on_reserve(path.clone(), rewrites.into_iter());
        extract_largest_preview(&path)
    }

    #[test]
    fn a_rewritten_photo_is_previewed_by_what_was_read() {
        let mut before = real_jpeg(64, 48);
        before.resize(4096, 0);

        let other = real_jpeg(48, 64);
        let preview = preview_of_rewritten(&before, vec![other.clone()]).expect("preview a jpeg");
        assert_eq!(preview, other);

        let error =
            preview_of_rewritten(&before, vec![b"GIF89a".to_vec()]).expect_err("preview a gif");
        assert!(
            matches!(error, Error::NotAPhotoFormat(ImageFormat::Gif)),
            "{error}"
        );

        // Its strips are compressed in a way that has it encoded again.
        let tiff = tiff_with_shared_streams(2, 1);
        assert!(tiff.len() <= before.len(), "{} bytes", tiff.len());
        let encoded = preview_of_rewritten(&before, vec![tiff]).expect("preview a tiff");
        assert!(is_jpeg_magic(&encoded), "returned as it is");
    }

    #[test]
    fn a_photo_that_changes_size_is_previewed_within_its_reservation() {
        let before = real_jpeg(64, 48);
        let grown = [before.as_slice(), &[0; 100]].concat();
        let larger = [before.as_slice(), &[0; 10_000]].concat();
        for (rewrites, expected) in [
            (vec![grown.clone()], &grown),
            (vec![grown.clone(), before.clone()], &before),
            // Grows, shrinks as it is emptied, and grows again.
            (vec![grown.clone(), larger.clone()], &larger),
        ] {
            let (preview, reserved) =
                reservations_of(&FILE_BODIES, || preview_of_rewritten(&before, rewrites));
            let preview = preview.expect("preview a photo that changes size");
            assert_eq!(&preview, expected);
            // What it reported, the limit to read it again, and what is held.
            assert_eq!(reserved, [before.len(), MAX_JPEG_SIZE, preview.capacity()]);
        }
    }

    /// Files under `/proc` report a size of zero whatever they hold.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_photo_longer_than_its_reported_size_is_previewed_whole() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("IMG_0001.JPG");
        // Holds the name of this thread, and a line feed.
        let comm = "/proc/thread-self/comm";
        fs::write(comm, b"\xFF\xD8\xFF\xE0rest").expect("name thread");
        std::os::unix::fs::symlink(comm, &path).expect("link fixture");

        let preview = extract_largest_preview(&path).expect("preview a jpeg");
        assert_eq!(preview, b"\xFF\xD8\xFF\xE0rest\n");
    }

    #[test]
    fn rotated_preview_gives_back_part_of_its_memory() {
        let jpeg = rotated(&real_jpeg(64, 48));
        let pixels = 3 * 64 * 48;
        let (preview, reserved) = reservations_of(&PIXELS, || preview_of("IMG_0001.JPG", &jpeg));
        preview.expect("rotate preview");
        assert_eq!(
            reserved,
            [jpeg.len(), 2 * pixels, pixels + pixels.div_ceil(2)]
        );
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
    fn png_thumbnail_reserves_its_pixels_and_the_larger_of_metadata_and_copy() {
        let metadata = usize::try_from(PNG_METADATA_MEMORY).expect("limit fits usize");
        for (img, bytes) in [
            (DynamicImage::new_rgb8(64, 48), 3 * 64 * 48 + metadata),
            (DynamicImage::new_rgba8(64, 48), 4 * 64 * 48 + metadata),
            (DynamicImage::new_rgba8(2400, 2400), (4 + 3) * 2400 * 2400),
        ] {
            let png = encoded(&img, ImageFormat::Png);
            let (thumbnail, reserved) = reserved_by(&PIXELS, || {
                generate_photo_thumbnail(&png, Orientation::Normal, 32)
            });
            thumbnail.expect("decode test png");
            assert_eq!(reserved, bytes);
        }
    }

    pub(super) fn temp_file(data: &[u8]) -> File {
        let mut file = tempfile::tempfile().expect("create raw fixture");
        file.write_all(data).expect("write raw fixture");
        file
    }
}
