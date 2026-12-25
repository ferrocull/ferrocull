//! XMP sidecar file generation and reading for photo metadata.
//!
//! Generates and parses XMP sidecars compatible with darktable, Lightroom, and other
//! photo management applications.

use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use jiff::{Timestamp, civil, tz::TimeZone};
use quick_xml::{
    XmlVersion,
    events::{BytesEnd, BytesPI, BytesStart, Event},
    reader::Reader,
    writer::Writer,
};

use crate::{copy, media::ColorLabel};

/// Metadata for XMP sidecar generation and reading.
#[derive(Debug, Clone, Default)]
pub struct Metadata {
    /// XMP rating in `[-1, 5]`: `-1` rejected, `0` unrated, `1..=5` star rating.
    pub rating: i8,
    /// XMP color label, or `None` if unclassified.
    pub color_label: Option<ColorLabel>,
    pub original_filename: Option<String>,
    pub capture_date: Option<Timestamp>,
}

/// Generates XMP sidecar content.
///
/// # Panics
/// Panics if the XML writer fails on an in-memory `Vec` (should never happen).
#[must_use]
pub fn generate_xmp(metadata: &Metadata) -> Vec<u8> {
    let mut writer = Writer::new_with_indent(io::Cursor::new(Vec::new()), b' ', 1);

    writer
        .write_event(Event::PI(BytesPI::new(
            "xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"",
        )))
        .expect("write to Vec");

    let mut xmpmeta = BytesStart::new("x:xmpmeta");
    xmpmeta.push_attribute(("xmlns:x", "adobe:ns:meta/"));
    writer
        .write_event(Event::Start(xmpmeta))
        .expect("write to Vec");

    let mut rdf = BytesStart::new("rdf:RDF");
    rdf.push_attribute(("xmlns:rdf", "http://www.w3.org/1999/02/22-rdf-syntax-ns#"));
    writer.write_event(Event::Start(rdf)).expect("write to Vec");

    let mut desc = BytesStart::new("rdf:Description");
    desc.push_attribute(("rdf:about", ""));
    desc.push_attribute(("xmlns:xmp", "http://ns.adobe.com/xap/1.0/"));

    let rating_str = metadata.rating.to_string();
    desc.push_attribute(("xmp:Rating", rating_str.as_str()));

    if let Some(label) = metadata.color_label {
        desc.push_attribute(("xmp:Label", label.xmp_str()));
    }

    if let Some(ref filename) = metadata.original_filename {
        desc.push_attribute(("xmp:Nickname", filename.as_str()));
    }

    if let Some(date) = metadata.capture_date {
        let date_str = date.strftime("%Y-%m-%d").to_string();
        desc.push_attribute(("xmp:CreateDate", date_str.as_str()));
    }

    writer
        .write_event(Event::Empty(desc))
        .expect("write to Vec");

    writer
        .write_event(Event::End(BytesEnd::new("rdf:RDF")))
        .expect("write to Vec");
    writer
        .write_event(Event::End(BytesEnd::new("x:xmpmeta")))
        .expect("write to Vec");

    writer
        .write_event(Event::PI(BytesPI::new("xpacket end=\"w\"")))
        .expect("write to Vec");

    let mut output = writer.into_inner().into_inner();
    output.push(b'\n');
    output
}

/// Parses XMP content and extracts rating and color label metadata.
///
/// Returns `None` if the content is not valid XMP or contains no `rdf:Description`.
#[must_use]
pub fn parse_xmp(content: &[u8]) -> Option<Metadata> {
    let content_str = std::str::from_utf8(content).ok()?;
    let mut reader = Reader::from_str(content_str);
    reader.config_mut().trim_text(true);

    let mut found_description = false;
    let mut rating_value: Option<i32> = None;
    let mut label: Option<ColorLabel> = None;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e) | Event::Empty(ref e))
                if e.name().local_name().as_ref() == "Description" =>
            {
                found_description = true;
                for attr in e.attributes().flatten() {
                    match attr.key.local_name().as_ref() {
                        "Rating" => {
                            rating_value = attr.value.parse().ok();
                        }
                        "Label" => {
                            label = ColorLabel::from_xmp_str(&attr.value);
                        }
                        _ => {}
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return None,
            _ => {}
        }
    }

    if !found_description {
        return None;
    }

    let rating = match rating_value {
        Some(r @ -1..=5) => {
            #[expect(clippy::cast_possible_truncation, reason = "range -1..=5 fits i8")]
            let r = r as i8;
            r
        }
        _ => 0,
    };

    Some(Metadata {
        rating,
        color_label: label,
        ..Default::default()
    })
}

/// Reads and parses an XMP sidecar file.
pub fn read_sidecar(path: &Path) -> io::Result<Metadata> {
    let content = fs::read(path)?;
    parse_xmp(&content).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: no XMP metadata found", path.display()),
        )
    })
}

/// Recovers the metadata behind a sidecar [`generate_xmp`] wrote, as far as it
/// can be read back. The result alone proves nothing about who wrote it.
fn parse_generated(content: &[u8]) -> Option<Metadata> {
    let mut reader = Reader::from_str(std::str::from_utf8(content).ok()?);
    loop {
        let event = reader.read_event().ok()?;
        let description = match &event {
            Event::Empty(e) if e.name().as_ref() == "rdf:Description" => e,
            Event::Eof => return None,
            _ => continue,
        };

        let mut metadata = Metadata::default();
        for attr in description.attributes() {
            let attr = attr.ok()?;
            let value = attr.normalized_value(XmlVersion::Implicit1_0).ok()?;
            match attr.key.as_ref() {
                "xmp:Rating" => metadata.rating = value.parse().ok()?,
                "xmp:Label" => metadata.color_label = ColorLabel::from_xmp_str(&value),
                "xmp:Nickname" => metadata.original_filename = Some(value.into_owned()),
                "xmp:CreateDate" => {
                    let date: civil::Date = value.parse().ok()?;
                    metadata.capture_date =
                        Some(date.to_zoned_datetime(TimeZone::UTC).ok()?.timestamp());
                }
                _ => {}
            }
        }
        return Some(metadata);
    }
}

/// Whether the sidecar at `path` is byte for byte what [`generate_xmp`] writes.
///
/// Anything else belongs to another tool, or was edited by one, and may hold
/// work that exists nowhere else.
pub fn is_generated_sidecar(path: &Path) -> io::Result<bool> {
    let content = fs::read(path)?;
    Ok(parse_generated(&content).is_some_and(|metadata| generate_xmp(&metadata) == content))
}

/// What [`write_sidecar`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidecarWrite {
    Written,
    /// A sidecar Ferrocull did not write is already there, and was left alone.
    KeptForeign,
}

/// Writes an XMP sidecar file alongside the given image path.
///
/// Creates `image.ext.xmp` (darktable style) next to the original file. An
/// existing sidecar is replaced only when Ferrocull wrote it.
pub fn write_sidecar(image_path: &Path, metadata: &Metadata) -> io::Result<SidecarWrite> {
    let sidecar_path = sidecar_path_for(image_path);
    match is_generated_sidecar(&sidecar_path) {
        Ok(true) => {}
        Ok(false) => return Ok(SidecarWrite::KeptForeign),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    write_atomically(&sidecar_path, &generate_xmp(metadata))?;
    Ok(SidecarWrite::Written)
}

/// Write `content` to a temporary file and move it to `path`. A partly written
/// sidecar would be taken for another tool's from then on, and never repaired.
fn write_atomically(path: &Path, content: &[u8]) -> io::Result<()> {
    /// Keeps two workers writing the same sidecar off each other's file.
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let mut temp = path.as_os_str().to_owned();
    temp.push(format!(
        ".{}-{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let temp = PathBuf::from(temp);

    let mut file = File::create_new(&temp)?;
    let written = file.write_all(content).and_then(|()| file.sync_all());
    // Windows cannot rename a file that is still open.
    drop(file);
    written
        .and_then(|()| fs::rename(&temp, path))
        .inspect_err(|_| copy::remove_partial(&temp))
}

/// Returns the XMP sidecar path for a given image path.
///
/// Uses darktable convention: `image.cr2.xmp` (appends `.xmp`).
#[must_use]
pub fn sidecar_path_for(image_path: &Path) -> PathBuf {
    let mut sidecar = image_path.as_os_str().to_owned();
    sidecar.push(".xmp");
    PathBuf::from(sidecar)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_generated(content: &[u8]) -> bool {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("IMG_0001.CR2.xmp");
        fs::write(&path, content).expect("write sidecar");
        is_generated_sidecar(&path).expect("read sidecar")
    }

    #[test]
    fn a_generated_sidecar_is_recognized() {
        let date = "2024-05-01T23:14:22Z".parse().expect("valid timestamp");
        for metadata in [
            Metadata::default(),
            Metadata {
                rating: -1,
                color_label: Some(ColorLabel::Yellow),
                original_filename: Some("A&B <1> \"é\" 'x'\t\n海辺.CR2".to_owned()),
                capture_date: Some(date),
            },
        ] {
            let content = generate_xmp(&metadata);
            assert!(is_generated(&content), "{}", content.escape_ascii());
        }
    }

    #[test]
    fn a_sidecar_with_any_other_content_is_foreign() {
        let own = String::from_utf8(generate_xmp(&Metadata {
            rating: 3,
            ..Metadata::default()
        }))
        .expect("generated XMP is UTF-8");

        for foreign in [
            String::new(),
            own.replace("xmp:Rating", "xmp:Urgency=\"1\" xmp:Rating"),
            own.replace("xmp:Rating=\"3\"", "xmp:Rating=\"03\""),
            own.replace('\n', "\r\n"),
            own.replace("</rdf:RDF>", "<rdf:Description/></rdf:RDF>"),
            format!("{own}<!-- edited -->"),
        ] {
            assert_ne!(foreign, own);
            assert!(!is_generated(foreign.as_bytes()), "{foreign}");
        }
    }
}
