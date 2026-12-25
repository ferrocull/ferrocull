//! Decoding of one image with its memory and time bounded.
//!
//! Every size is read from the header and checked before the pixels are decoded,
//! and the memory for the decode is taken from the budgets that all threads
//! share.

use std::io::{self, BufRead, Read, Seek};

use image::{DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader, RgbImage};

use super::Error;
use crate::{
    memory_budget::{COEFFICIENTS, PIXELS},
    webp,
};

/// Most bytes the `image` crate may allocate for the pixels and buffers of one
/// image. Its own default, which the size of all images has to fit.
const MAX_IMAGE_MEMORY: u64 = 512 * 1024 * 1024;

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

/// Check, before anything is decoded, that `source` is a photo that can be. Its
/// first bytes are in `head`.
pub(super) fn check_format(
    head: &[u8],
    source: &mut (impl BufRead + Seek),
) -> Result<ImageFormat, Error> {
    let format = photo_format(head)?;
    if format == ImageFormat::WebP {
        webp::check_frame_size(source)?;
    }
    Ok(format)
}

/// Open `source` with the `image` crate. For a JPEG this copies all of it. For
/// a PNG, `png_metadata` is the most bytes to take.
pub(super) fn open_image(
    source: &mut (impl BufRead + Seek),
    png_metadata: u64,
) -> Result<(impl ImageDecoder, ImageFormat), Error> {
    source.rewind().map_err(ImageError::from)?;
    let mut head = Vec::new();
    source
        .take(FORMAT_HEAD_SIZE)
        .read_to_end(&mut head)
        .map_err(ImageError::from)?;
    let format = check_format(&head, source)?;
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
pub(super) struct FullSize {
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
    pub(super) fn of_jpeg(jpeg: &[u8]) -> Result<Self, Error> {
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
    pub(super) fn jpeg_coefficients(&self, jpeg: &[u8]) -> usize {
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
    pub(super) const fn rgb(&self) -> usize {
        3 * self.dimensions.0 as usize * self.dimensions.1 as usize
    }

    /// Decode `source`, of which this is the size, and run `work` on the image,
    /// with the memory for both taken from the shared budgets. `work` may take
    /// `extra` bytes.
    pub(super) fn decode<T>(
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
pub(super) const MAX_JPEG_PIXELS: usize = 1 << 29;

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
pub(super) fn coefficient_bytes(header: &turbojpeg::DecompressHeader) -> usize {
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

    /// Pixels to decode. Not [`super::Span::pixels`], which is what the scanner made
    /// of the same header.
    pub(super) const fn pixels(&self) -> u64 {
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
