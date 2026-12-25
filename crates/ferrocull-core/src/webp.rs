//! The size of the first frame of a WebP, checked before the file is decoded.

use std::io::{self, BufRead, Seek};

use image::ImageError;

use crate::thumbnail::Error;

/// Where the chunks start, after `RIFF`, the size of the file and `WEBP`.
const FIRST_CHUNK: u64 = 12;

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
pub(crate) fn check_frame_size(source: &mut (impl BufRead + Seek)) -> Result<(), Error> {
    match LossyFrame::find(source) {
        Ok(Some(found)) if found.frame != found.expected => Err(Error::WebpFrameSize {
            frame: found.frame,
            expected: found.expected,
        }),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(()),
        Err(e) => Err(ImageError::from(e).into()),
    }
}

/// Width and height of a lossy frame.
struct LossyFrame {
    /// What the frame says.
    frame: (u32, u32),
    /// What the chunk around it says.
    expected: (u32, u32),
}

impl LossyFrame {
    /// Find the frame, by the rules of `image-webp`. `None` if the pixels are
    /// lossless, for which the decoder checks the size first, or if the size is
    /// given only once.
    fn find(source: &mut (impl BufRead + Seek)) -> io::Result<Option<Self>> {
        source.seek(io::SeekFrom::Start(FIRST_CHUNK))?;
        let extended = Chunk::read(source)?;
        if &extended.name != b"VP8X" {
            return Ok(None);
        }
        let [flags, _, _, _] = read_bytes(source)?;
        let canvas = read_size(source)?;
        source.seek(io::SeekFrom::Start(FIRST_CHUNK + 8))?;
        extended.skip(source)?;

        let is_animated = flags & ANIMATION != 0;
        loop {
            let chunk = Chunk::read(source)?;
            match &chunk.name {
                b"ANMF" if is_animated => return Self::find_in_animation(source),
                b"VP8 " if !is_animated => {
                    return Ok(Some(Self {
                        frame: read_frame_size(source)?,
                        expected: canvas,
                    }));
                }
                b"VP8L" if !is_animated => return Ok(None),
                _ => chunk.skip(source)?,
            }
        }
    }

    /// Find the frame in the `ANMF` chunk that `source` is in.
    fn find_in_animation(source: &mut (impl BufRead + Seek)) -> io::Result<Option<Self>> {
        let _position: [u8; 6] = read_bytes(source)?;
        let expected = read_size(source)?;
        let _duration_and_flags: [u8; 4] = read_bytes(source)?;
        let chunk = Chunk::read(source)?;
        match &chunk.name {
            b"VP8 " => {}
            b"ALPH" => {
                chunk.skip(source)?;
                // The decoder takes this one for a lossy frame, whatever its name.
                Chunk::read(source)?;
            }
            _ => return Ok(None),
        }
        Ok(Some(Self {
            frame: read_frame_size(source)?,
            expected,
        }))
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

    /// Move from the start of the contents to the next chunk. Contents of an odd
    /// size are followed by a byte of padding.
    fn skip(&self, source: &mut impl Seek) -> io::Result<()> {
        source.seek_relative(i64::from(self.size.saturating_add(self.size & 1)))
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
