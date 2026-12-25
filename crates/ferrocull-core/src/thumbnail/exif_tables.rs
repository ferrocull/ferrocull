//! The EXIF tables in the head of a file, checked before they are parsed.
//!
//! A table can point to others, and the parser reads each table as often as
//! something points into it. A few hundred kilobytes of tables that overlap
//! would take it gigabytes of memory, so their entries are counted first.

use std::{borrow::Cow, io};

/// Most entries in all tables together, each counted as often as it is read. A
/// camera writes about a hundred, but where the last table does not say that it
/// is the last, the data after it is read as one more, of up to 65535.
const MAX_ENTRIES: usize = 2 * 65_536;

/// Most tables in the chain that starts at the header, as in the parser.
const MAX_CHAIN: usize = 8;

/// Find the EXIF, which has the structure of a TIFF, in the head of a TIFF, JPEG,
/// PNG or WebP.
pub(super) fn find(head: &[u8]) -> Option<Cow<'_, [u8]>> {
    match head {
        [b'I', b'I', b'*', 0, ..] | [b'M', b'M', 0, b'*', ..] => Some(head.into()),
        [0xFF, 0xD8, ..] => exif::get_exif_attr_from_jpeg(&mut io::Cursor::new(head))
            .ok()
            .map(Cow::from),
        [0x89, b'P', b'N', b'G', ..] => {
            let mut at = 8;
            loop {
                let size = u32::from_be_bytes(bytes(head, at)?) as usize;
                let contents = at + 8;
                if &bytes(head, at + 4)? == b"eXIf" {
                    return Some(head.get(contents..contents + size)?.into());
                }
                // The checksum follows.
                at = contents + size + 4;
            }
        }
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
            ..,
        ] => {
            let mut at = 12;
            loop {
                let size = u32::from_le_bytes(bytes(head, at + 4)?) as usize;
                let contents = at + 8;
                if &bytes(head, at)? == b"EXIF" {
                    return Some(head.get(contents..contents + size)?.into());
                }
                at = contents + size.next_multiple_of(2);
            }
        }
        _ => None,
    }
}

/// Whether the parser gets through the tables of `tiff` in little time and
/// memory: they have at most [`MAX_ENTRIES`], and no pointer to a table has a
/// value of any length, which the parser copies before it looks at it.
pub(super) fn is_bounded(tiff: &[u8]) -> bool {
    let mut tables = Tables {
        tiff,
        is_little_endian: tiff.starts_with(b"I"),
        entries_left: MAX_ENTRIES,
    };
    let mut next = tables.u32(4).unwrap_or(0);
    for _ in 0..MAX_CHAIN {
        if next == 0 {
            break;
        }
        match tables.visit(next, Kind::Main) {
            Ok(following) => next = following,
            Err(Unbounded) => return false,
        }
    }
    true
}

/// What a table is, which decides the pointers it can have.
#[derive(Clone, Copy)]
enum Kind {
    Main,
    Exif,
    /// Of GPS or interoperability data, with no pointers.
    Leaf,
}

struct Unbounded;

struct Tables<'a> {
    tiff: &'a [u8],
    is_little_endian: bool,
    entries_left: usize,
}

impl Tables<'_> {
    /// Count the entries of the table at `offset` and of the tables it points
    /// to. Returns the offset of the next table, or 0 if there is none or this
    /// one breaks off, where the parser stops too.
    fn visit(&mut self, offset: u32, kind: Kind) -> Result<u32, Unbounded> {
        let start = offset as usize;
        let Some(count) = self.u16(start) else {
            return Ok(0);
        };
        let end = start + 2 + 12 * usize::from(count);
        for entry in (start + 2..end).step_by(12) {
            if entry + 12 > self.tiff.len() {
                return Ok(0);
            }
            self.entries_left = self.entries_left.checked_sub(1).ok_or(Unbounded)?;
            let pointed = match (kind, self.u16(entry)) {
                (Kind::Main, Some(0x8769)) => Kind::Exif,
                (Kind::Main, Some(0x8825)) | (Kind::Exif, Some(0xA005)) => Kind::Leaf,
                _ => continue,
            };
            if let Some(child) = self.pointer(entry)? {
                // The parser does not go on to a table after this one.
                self.visit(child, pointed)?;
            }
        }
        Ok(self.u32(end).unwrap_or(0))
    }

    /// The offset in the pointer at `entry`, or `None` if the parser finds none.
    fn pointer(&self, entry: usize) -> Result<Option<u32>, Unbounded> {
        let (Some(kind), Some(count)) = (self.u16(entry + 2), self.u32(entry + 4)) else {
            return Ok(None);
        };
        let size: u64 = match kind {
            1 | 2 | 6 | 7 => 1,
            3 | 8 => 2,
            4 | 9 | 11 => 4,
            5 | 10 | 12 => 8,
            _ => 0,
        };
        // Such a value is stored elsewhere.
        if size * u64::from(count) > 4 {
            return Err(Unbounded);
        }
        let value = entry + 8;
        Ok(match kind {
            _ if count == 0 => None,
            1 => self.tiff.get(value).copied().map(u32::from),
            3 => self.u16(value).map(u32::from),
            4 => self.u32(value),
            _ => None,
        })
    }

    fn u16(&self, at: usize) -> Option<u16> {
        let value = bytes(self.tiff, at)?;
        Some(if self.is_little_endian {
            u16::from_le_bytes(value)
        } else {
            u16::from_be_bytes(value)
        })
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let value = bytes(self.tiff, at)?;
        Some(if self.is_little_endian {
            u32::from_le_bytes(value)
        } else {
            u32::from_be_bytes(value)
        })
    }
}

fn bytes<const N: usize>(data: &[u8], at: usize) -> Option<[u8; N]> {
    data.get(at..)?.first_chunk().copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    type Entry = (u16, u16, u32, u32);

    /// A little-endian table with no table after it.
    fn table(entries: &[Entry]) -> Vec<u8> {
        let mut table = u16::try_from(entries.len())
            .expect("too many entries")
            .to_le_bytes()
            .to_vec();
        for (tag, kind, count, value) in entries {
            table.extend(tag.to_le_bytes());
            table.extend(kind.to_le_bytes());
            table.extend(count.to_le_bytes());
            table.extend(value.to_le_bytes());
        }
        table.extend([0; 4]);
        table
    }

    fn tiff(tables: &[Vec<u8>]) -> Vec<u8> {
        [b"II*\0\x08\0\0\0".to_vec(), tables.concat()].concat()
    }

    fn parsed_entries(tiff: &[u8]) -> usize {
        exif::Reader::new()
            .continue_on_error(true)
            .read_raw(tiff.to_vec())
            .or_else(|e| e.distill_partial_result(|_| ()))
            .expect("parse tables")
            .fields()
            .len()
    }

    #[test]
    fn tables_of_a_camera_are_bounded() {
        let exif_at = 8 + 2 + 2 * 12 + 4;
        let interop_at = exif_at + 2 + 2 * 12 + 4;
        let tiff = tiff(&[
            table(&[(0x0112, 3, 1, 6), (0x8769, 4, 1, exif_at)]),
            table(&[(0x9000, 7, 4, 0), (0xA005, 4, 1, interop_at)]),
            table(&[(1, 2, 4, 0)]),
        ]);
        assert!(is_bounded(&tiff));
        assert_eq!(parsed_entries(&tiff), 3);
    }

    #[test]
    fn overlapping_tables_are_not_bounded() {
        // Each entry of the second part can be the start of a table: its tag is
        // the number of entries.
        let overlapping = |pointers: u32, entries: u16| {
            let first = 8 + 2 + 12 * pointers + 4;
            let main: Vec<Entry> = (0..pointers)
                .map(|i| (0x8769, 4, 1, first + 12 * i))
                .collect();
            let filler = [
                entries.to_le_bytes().as_slice(),
                &[1, 0, 1, 0, 0, 0, 0, 0, 0, 0],
            ]
            .concat()
            .repeat(pointers as usize + usize::from(entries));
            tiff(&[table(&main), filler, vec![0; 16]])
        };
        let few = overlapping(10, 100);
        assert!(is_bounded(&few));
        assert_eq!(parsed_entries(&few), 10 * 100);

        let many = overlapping(200, 1000);
        assert_eq!(parsed_entries(&many), 200 * 1000);
        assert!(!is_bounded(&many));
    }

    #[test]
    fn a_pointer_with_a_long_value_is_not_bounded() {
        assert!(is_bounded(&tiff(&[table(&[(0x8769, 2, 4, 0)])])));
        assert!(!is_bounded(&tiff(&[table(&[(0x8769, 2, 5, 8)])])));
        // Any other value can be long.
        assert!(is_bounded(&tiff(&[table(&[(0x010E, 2, 500_000, 8)])])));
    }

    #[test]
    fn a_table_that_comes_after_itself_is_bounded() {
        let mut looped = tiff(&[table(&[(0x0112, 3, 1, 6)])]);
        let next = looped.len() - 4;
        looped[next] = 8;
        assert!(is_bounded(&looped));
        assert_eq!(parsed_entries(&looped), 1);
    }

    #[test]
    fn exif_is_found_in_each_container() {
        let exif = tiff(&[table(&[(0x0112, 3, 1, 6)])]);
        let size = u8::try_from(exif.len()).expect("size over a byte");
        let jpeg = [
            [0xFF, 0xD8, 0xFF, 0xE1, 0, size + 8].as_slice(),
            b"Exif\0\0",
            &exif,
        ]
        .concat();
        let png = [
            b"\x89PNG\r\n\x1a\n\0\0\0\x01tEXtaCRC.\0\0\0".as_slice(),
            &[size],
            b"eXIf",
            &exif,
        ]
        .concat();
        let webp = [
            b"RIFF\0\0\0\0WEBPVP8 \x01\0\0\0a\0EXIF".as_slice(),
            &[size, 0, 0, 0],
            &exif,
        ]
        .concat();
        for file in [exif.clone(), jpeg, png, webp] {
            assert_eq!(find(&file).expect("find EXIF"), exif);
        }
        assert_eq!(find(b"\x89PNG\r\n\x1a\n"), None);
        assert_eq!(find(b"GIF89a"), None);
    }
}
