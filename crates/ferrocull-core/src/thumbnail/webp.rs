//! The size of the first frame of a WebP, checked before the file is decoded.

use std::io::{self, BufRead, Seek};

use image::ImageError;

use super::Error;

/// Where the chunks start, after `RIFF`, the size of the file and `WEBP`.
const FIRST_CHUNK: u64 = 12;

/// Most chunks in one WebP. The decoder reads the header of every one before the
/// first frame. A photo has a few; an animation has one for each frame, which
/// makes this 18 minutes at 60 frames per second.
const MAX_CHUNKS: usize = 1 << 16;

/// In the flags of a `VP8X` chunk: the pixels are in `ANMF` chunks.
const ANIMATION: u8 = 0b10;

/// Fail if the lossy frame that `image` decodes from the WebP in `source` does
/// not have the size that the chunk around it gives.
///
/// The memory reserved for a decode counts the size of the image, while the
/// decoder allocates for the size in the frame itself. The two are the same in
/// any valid file, so another size is an error, smaller ones included.
///
/// A file that breaks off before its frame is left to the decoder, which
/// refuses it before it decodes a lossy frame.
pub(super) fn check_frame_size(source: &mut (impl BufRead + Seek)) -> Result<(), Error> {
    match Frame::find_first(source) {
        Ok(Some(Frame::Lossy { size, expected })) if size != expected => {
            Err(Error::WebpFrameSize {
                frame: size,
                expected,
            })
        }
        Ok(_) => Ok(()),
        Err(Error::Image(ImageError::IoError(e))) if e.kind() == io::ErrorKind::UnexpectedEof => {
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// The frame that the decoder decodes.
enum Frame {
    Lossy {
        /// Width and height in the frame.
        size: (u32, u32),
        /// Width and height in the chunk around it.
        expected: (u32, u32),
    },
    /// Lossless, for which the decoder checks the size first, or broken off,
    /// which it refuses.
    Other,
}

impl Frame {
    /// Find the frame, by the rules of `image-webp`. `None` if there is none, or
    /// if the size is given only once. Fails if there are more than
    /// [`MAX_CHUNKS`].
    fn find_first(source: &mut (impl BufRead + Seek)) -> Result<Option<Self>, Error> {
        source.rewind().map_err(ImageError::from)?;
        let riff = Chunk::read(source).map_err(ImageError::from)?;
        source
            .seek(io::SeekFrom::Start(FIRST_CHUNK))
            .map_err(ImageError::from)?;
        let extended = Chunk::read(source).map_err(ImageError::from)?;
        if &extended.name != b"VP8X" {
            return Ok(None);
        }
        let [flags, _, _, _] = read_bytes(source).map_err(ImageError::from)?;
        let canvas = read_size(source).map_err(ImageError::from)?;
        let is_animated = flags & ANIMATION != 0;

        let mut position = FIRST_CHUNK + extended.total_size();
        // Where the decoder stops looking, a little after the declared end.
        let end = position + u64::from(riff.size).saturating_sub(FIRST_CHUNK);
        let mut first_frame = None;
        for _ in 0..MAX_CHUNKS {
            if position >= end {
                return Ok(first_frame);
            }
            source
                .seek(io::SeekFrom::Start(position))
                .map_err(ImageError::from)?;
            let chunk = match Chunk::read(source) {
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                    return Ok(first_frame);
                }
                chunk => chunk.map_err(ImageError::from)?,
            };
            if first_frame.is_none() {
                let frame = match &chunk.name {
                    b"ANMF" if is_animated => Self::find_in_animation(source).map(Some),
                    b"VP8 " if !is_animated => read_frame_size(source).map(|size| {
                        Some(Self::Lossy {
                            size,
                            expected: canvas,
                        })
                    }),
                    _ => Ok(None),
                };
                first_frame = match frame {
                    // The decoder reads on to count the chunks before it finds
                    // that the frame breaks off, so this does as well.
                    Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Some(Self::Other),
                    frame => frame.map_err(ImageError::from)?,
                };
            }
            position += chunk.total_size();
        }
        Err(Error::TooManyWebpChunks { limit: MAX_CHUNKS })
    }

    /// Find the frame in the `ANMF` chunk that `source` is in.
    fn find_in_animation(source: &mut (impl BufRead + Seek)) -> io::Result<Self> {
        let _position: [u8; 6] = read_bytes(source)?;
        let expected = read_size(source)?;
        let _duration_and_flags: [u8; 4] = read_bytes(source)?;
        let chunk = Chunk::read(source)?;
        match &chunk.name {
            b"VP8 " => {}
            b"ALPH" => {
                source.seek_relative(chunk.padded_size().into())?;
                // The decoder takes this one for a lossy frame, whatever its name.
                Chunk::read(source)?;
            }
            _ => return Ok(Self::Other),
        }
        Ok(Self::Lossy {
            size: read_frame_size(source)?,
            expected,
        })
    }
}

/// The header of a chunk.
struct Chunk {
    name: [u8; 4],
    size: u32,
}

impl Chunk {
    fn read(source: &mut impl BufRead) -> io::Result<Self> {
        Ok(Self {
            name: read_bytes(source)?,
            size: u32::from_le_bytes(read_bytes(source)?),
        })
    }

    /// Bytes from the start of the contents to the next chunk. Contents of an odd
    /// size are followed by a byte of padding.
    const fn padded_size(&self) -> u32 {
        self.size.saturating_add(self.size & 1)
    }

    /// Bytes from this header to the next one.
    fn total_size(&self) -> u64 {
        8 + u64::from(self.padded_size())
    }
}

fn read_bytes<const N: usize>(source: &mut impl BufRead) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    source.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// Read a width and a height of three bytes each, stored less one.
fn read_size(source: &mut impl BufRead) -> io::Result<(u32, u32)> {
    let [w0, w1, w2, h0, h1, h2] = read_bytes(source)?;
    Ok((
        u32::from_le_bytes([w0, w1, w2, 0]) + 1,
        u32::from_le_bytes([h0, h1, h2, 0]) + 1,
    ))
}

/// Read the size from the header of a lossy frame. Each number is 14 bits,
/// below 2 bits for scaling.
fn read_frame_size(source: &mut impl BufRead) -> io::Result<(u32, u32)> {
    let _tag_and_start_code: [u8; 6] = read_bytes(source)?;
    let [w0, w1, h0, h1] = read_bytes(source)?;
    let size = |low, high| u32::from(u16::from_le_bytes([low, high]) & 0x3FFF);
    Ok((size(w0, w1), size(h0, h1)))
}
