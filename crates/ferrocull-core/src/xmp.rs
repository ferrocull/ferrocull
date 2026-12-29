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
    name::{LocalName, Namespace, NamespaceResolver, ResolveResult},
    reader::Reader,
    writer::Writer,
};

use crate::{bounded_read, copy, media::ColorLabel};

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
    let mut writer = Writer::new_with_indent(io::Cursor::new(Vec::new()), ' ', 1);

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

/// The XMP element and attribute names [`parse_xmp`] tells apart.
#[derive(Debug, Clone, Copy)]
enum XmpName {
    Rdf,
    Description,
    ArrayItem,
    Rating,
    Label,
    DarktableLabels,
    Other,
}

impl XmpName {
    fn new(namespace: &ResolveResult, local_name: LocalName) -> Self {
        let ResolveResult::Bound(Namespace(uri)) = namespace else {
            return Self::Other;
        };
        match (*uri, local_name.as_ref()) {
            ("http://www.w3.org/1999/02/22-rdf-syntax-ns#", "RDF") => Self::Rdf,
            ("http://www.w3.org/1999/02/22-rdf-syntax-ns#", "Description") => Self::Description,
            ("http://www.w3.org/1999/02/22-rdf-syntax-ns#", "li") => Self::ArrayItem,
            ("http://ns.adobe.com/xap/1.0/", "Rating") => Self::Rating,
            ("http://ns.adobe.com/xap/1.0/", "Label") => Self::Label,
            ("http://darktable.sf.net/", "colorlabels") => Self::DarktableLabels,
            _ => Self::Other,
        }
    }
}

/// Parses an `xmp:Rating`: a real number, of which Ferrocull keeps whole stars.
/// Anything out of range counts as unrated.
fn parse_rating(value: &str) -> i8 {
    match value.parse::<f32>() {
        Ok(rating) if (-1.0..=5.0).contains(&rating) => {
            #[expect(clippy::cast_possible_truncation, reason = "range -1..=5 fits i8")]
            let stars = rating as i8;
            stars
        }
        _ => 0,
    }
}

/// Parses an entry of `darktable:colorlabels`, numbered as in darktable's
/// `dt_colorlabels_enum`.
fn parse_darktable_label(value: &str) -> Option<ColorLabel> {
    match value {
        "0" => Some(ColorLabel::Red),
        "1" => Some(ColorLabel::Yellow),
        "2" => Some(ColorLabel::Green),
        "3" => Some(ColorLabel::Blue),
        "4" => Some(ColorLabel::Purple),
        _ => None,
    }
}

/// Parses XMP content and extracts rating and color label metadata.
///
/// A property counts only on a top-level `rdf:Description`, as an attribute or
/// as a child element. The label is `xmp:Label` when it names a color Ferrocull
/// knows, otherwise the first of darktable's own labels in palette order.
///
/// Returns `None` if the content is not valid XMP or contains no top-level
/// `rdf:Description`.
#[must_use]
pub fn parse_xmp(content: &[u8]) -> Option<Metadata> {
    let mut reader = Reader::from_str(std::str::from_utf8(content).ok()?);
    reader.config_mut().expand_empty_elements = true;
    let mut resolver = NamespaceResolver::default();

    let mut found_description = false;
    let mut rating = 0;
    let mut label = None;
    let mut darktable_label = None;

    let mut path = Vec::new();
    let mut text = String::new();
    loop {
        match reader.read_event().ok()? {
            Event::Start(e) => {
                // `push` looks for repeats among all the attributes it is given. Adding
                // the declarations one by one keeps the work in step with the size, and
                // the last of a repeated declaration counts.
                resolver.push(&BytesStart::new("")).ok()?;
                for attr in e.attributes().with_checks(false).flatten() {
                    if let Some(prefix) = attr.key.as_namespace_binding() {
                        resolver.add(prefix, Namespace(&attr.value)).ok()?;
                    }
                }
                let (namespace, local_name) = resolver.resolve_element(e.name());
                path.push(XmpName::new(&namespace, local_name));
                text.clear();
                if !matches!(path[..], [.., XmpName::Rdf, XmpName::Description]) {
                    continue;
                }
                found_description = true;
                // The first of a repeated property counts. Keeping it here, instead of
                // checking every name for repeats, reads the attributes in one pass.
                let mut first_rating = None;
                let mut first_label = None;
                for attr in e.attributes().with_checks(false).flatten() {
                    let (attr_namespace, name) = resolver.resolve_attribute(attr.key);
                    match XmpName::new(&attr_namespace, name) {
                        XmpName::Rating => {
                            first_rating.get_or_insert_with(|| parse_rating(&attr.value));
                        }
                        XmpName::Label => {
                            first_label
                                .get_or_insert_with(|| ColorLabel::from_xmp_str(&attr.value));
                        }
                        _ => {}
                    }
                }
                rating = first_rating.unwrap_or(rating);
                label = first_label.unwrap_or(label);
            }
            Event::Text(e) => text.push_str(&e),
            Event::CData(e) => text.push_str(&e),
            // Kept as written, as in an attribute, so the text around it never joins up.
            Event::GeneralRef(e) => {
                text.push('&');
                text.push_str(&e);
                text.push(';');
            }
            Event::End(_) => {
                let value = text.trim();
                match path[..] {
                    [.., XmpName::Rdf, XmpName::Description, XmpName::Rating] => {
                        rating = parse_rating(value);
                    }
                    [.., XmpName::Rdf, XmpName::Description, XmpName::Label] => {
                        label = ColorLabel::from_xmp_str(value);
                    }
                    [
                        ..,
                        XmpName::Rdf,
                        XmpName::Description,
                        XmpName::DarktableLabels,
                        _,
                        XmpName::ArrayItem,
                    ] => {
                        darktable_label = darktable_label
                            .into_iter()
                            .chain(parse_darktable_label(value))
                            .min();
                    }
                    _ => {}
                }
                path.pop();
                resolver.pop();
                text.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }

    found_description.then(|| Metadata {
        rating,
        color_label: label.or(darktable_label),
        ..Metadata::default()
    })
}

/// Largest sidecar read, in bytes. Sidecars hold kilobytes; one that records
/// many brush strokes and masks reaches some megabytes.
const MAX_SIDECAR_SIZE: u64 = 64 * 1024 * 1024;

/// Largest sidecar compared with what [`generate_xmp`] writes, in bytes. That
/// is under a kilobyte of markup plus one file name, so a larger file has
/// another author.
const MAX_GENERATED_SIZE: u64 = 64 * 1024;

/// Reads and parses an XMP sidecar file. Fails on one over 64 MiB.
pub fn read_sidecar(path: &Path) -> io::Result<Metadata> {
    let content = bounded_read::read(path, MAX_SIDECAR_SIZE)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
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
    let content = match bounded_read::read(path, MAX_GENERATED_SIZE) {
        Ok(content) => content,
        Err(e) if e.kind() == io::ErrorKind::FileTooLarge => return Ok(false),
        Err(e) => return Err(e),
    };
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

    /// Ingest replaces only sidecars it can write again byte for byte, so one
    /// from an earlier version stays Ferrocull's only while the output holds.
    #[test]
    fn a_sidecar_from_an_earlier_version_is_recognized() {
        let earlier = "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>
<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">
 <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">
  <rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" \
             xmp:Rating=\"-1\" xmp:Label=\"Yellow\" \
             xmp:Nickname=\"A&amp;B &lt;1&gt; &quot;é&quot; &apos;x&apos;&#9;&#10;海辺.CR2\" \
             xmp:CreateDate=\"2024-05-01\"/>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end=\"w\"?>
";
        assert!(is_generated(earlier.as_bytes()));
    }

    #[test]
    fn an_oversized_sidecar_is_foreign_and_never_overwritten() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let image = dir.path().join("IMG_0001.CR2");
        let sidecar = sidecar_path_for(&image);
        // Exactly what `generate_xmp` writes, but for a name no filesystem holds.
        let content = generate_xmp(&Metadata {
            original_filename: Some("n".repeat(64 * 1024)),
            ..Metadata::default()
        });
        fs::write(&sidecar, &content).expect("write sidecar");

        assert!(!is_generated_sidecar(&sidecar).expect("check sidecar"));
        assert_eq!(
            write_sidecar(&image, &Metadata::default()).expect("write over sidecar"),
            SidecarWrite::KeptForeign
        );
        assert_eq!(fs::read(&sidecar).expect("read sidecar"), content);
    }

    /// A link to a directory opens as a file does, and then cannot be read, not
    /// even by root. Moving a file onto the link would replace it.
    #[cfg(unix)]
    #[test]
    fn an_unreadable_sidecar_is_an_error_and_is_kept() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let image = dir.path().join("IMG_0001.CR2");
        let sidecar = sidecar_path_for(&image);
        std::os::unix::fs::symlink(dir.path(), &sidecar).expect("link sidecar");

        for error in [
            is_generated_sidecar(&sidecar).expect_err("check sidecar"),
            write_sidecar(&image, &Metadata::default()).expect_err("write sidecar"),
        ] {
            assert_eq!(error.kind(), io::ErrorKind::IsADirectory);
        }
        assert!(sidecar.is_symlink(), "sidecar replaced");
    }

    fn file_names(dir: &Path) -> Vec<std::ffi::OsString> {
        fs::read_dir(dir)
            .expect("read dir")
            .map(|entry| entry.expect("read dir entry").file_name())
            .collect()
    }

    #[test]
    fn a_sidecar_that_cannot_be_moved_into_place_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let sidecar = dir.path().join("IMG_0001.CR2.xmp");
        // No system moves a file over a directory that holds something.
        fs::create_dir_all(sidecar.join("folder")).expect("create blocker");

        write_atomically(&sidecar, b"content").expect_err("write over a directory");
        assert_eq!(file_names(dir.path()), ["IMG_0001.CR2.xmp"]);
    }

    /// A limit on the size of a file stands in for a full disk. It holds for a
    /// whole process, so the test runs itself again in one of its own.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_sidecar_that_does_not_fit_leaves_the_earlier_one_alone() {
        const LIMITED: &str = "FERROCULL_TEST_FILE_SIZE_LIMITED";
        if std::env::var_os(LIMITED).is_none() {
            // Without the trap, going over the limit kills the process.
            let output = std::process::Command::new("sh")
                .args(["-c", "trap '' XFSZ; ulimit -f 1 && exec \"$0\" \"$@\""])
                .arg(std::env::current_exe().expect("find test binary"))
                .args([
                    "--exact",
                    "xmp::tests::a_sidecar_that_does_not_fit_leaves_the_earlier_one_alone",
                ])
                .env(LIMITED, "1")
                .output()
                .expect("run sh");
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && stdout.contains("1 passed"),
                "{stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }

        let dir = tempfile::tempdir().expect("create tempdir");
        let image = dir.path().join("IMG_0001.CR2");
        let sidecar = sidecar_path_for(&image);
        let earlier = generate_xmp(&Metadata {
            rating: 2,
            ..Metadata::default()
        });
        fs::write(&sidecar, &earlier).expect("write earlier sidecar");

        // Each `&` is escaped to five bytes, which goes over the limit.
        let larger = Metadata {
            rating: 5,
            original_filename: Some("&".repeat(250)),
            ..Metadata::default()
        };
        let error = write_sidecar(&image, &larger).expect_err("write over the limit");
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
        assert_eq!(fs::read(&sidecar).expect("read sidecar"), earlier);
        assert_eq!(file_names(dir.path()), ["IMG_0001.CR2.xmp"]);
    }

    #[test]
    fn reading_an_oversized_sidecar_names_the_file_and_its_size() {
        let dir = tempfile::tempdir().expect("create tempdir");
        let path = dir.path().join("IMG_0001.CR2.xmp");
        let file = File::create_new(&path).expect("create sidecar");
        file.set_len(MAX_SIDECAR_SIZE + 1).expect("extend sidecar");

        let error = read_sidecar(&path).expect_err("read oversized sidecar");
        assert_eq!(error.kind(), io::ErrorKind::FileTooLarge);
        let message = error.to_string();
        assert!(message.contains("IMG_0001.CR2.xmp"), "{message}");
        assert!(message.contains("67108865 bytes"), "{message}");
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

    fn parse(descriptions: &str) -> (i8, Option<ColorLabel>) {
        let metadata = parse_xmp(
            format!(
                r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
{descriptions}
 </rdf:RDF>
</x:xmpmeta>"#
            )
            .as_bytes(),
        )
        .expect("parse XMP");
        (metadata.rating, metadata.color_label)
    }

    /// The layout Exiv2 writes for darktable: plain values as attributes, the
    /// labels as an `rdf:Seq` (`_exif_xmp_read_data` in darktable's `exif.cc`).
    fn darktable(attributes: &str, labels: &[u8]) -> (i8, Option<ColorLabel>) {
        let items = labels
            .iter()
            .map(|label| format!("     <rdf:li>{label}</rdf:li>\n"))
            .collect::<Vec<_>>()
            .concat();
        parse(&format!(
            r#"  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:darktable="http://darktable.sf.net/"
   {attributes}
   darktable:xmp_version="5">
   <darktable:colorlabels>
    <rdf:Seq>
{items}    </rdf:Seq>
   </darktable:colorlabels>
   <darktable:history>
    <rdf:Seq>
     <rdf:li>0</rdf:li>
    </rdf:Seq>
   </darktable:history>
  </rdf:Description>"#
        ))
    }

    #[test]
    fn darktable_labels_and_rejection_are_read() {
        for (number, label) in [
            (0, ColorLabel::Red),
            (1, ColorLabel::Yellow),
            (2, ColorLabel::Green),
            (3, ColorLabel::Blue),
            (4, ColorLabel::Purple),
        ] {
            assert_eq!(
                darktable(r#"xmp:Rating="-1""#, &[number]),
                (-1, Some(label)),
                "darktable label {number}"
            );
        }
        assert_eq!(darktable(r#"xmp:Rating="2""#, &[]), (2, None));
        assert_eq!(darktable(r#"xmp:Rating="2""#, &[5]), (2, None));
    }

    #[test]
    fn the_first_darktable_label_in_palette_order_wins() {
        assert_eq!(
            darktable(r#"xmp:Rating="0""#, &[3, 1, 4]),
            (0, Some(ColorLabel::Yellow))
        );
    }

    #[test]
    fn a_known_xmp_label_beats_darktable_labels() {
        for (label, expected) in [
            ("Green", ColorLabel::Green),
            ("Winner alt", ColorLabel::Red),
            ("Rot", ColorLabel::Red),
            ("", ColorLabel::Red),
        ] {
            assert_eq!(
                darktable(&format!(r#"xmp:Rating="1" xmp:Label="{label}""#), &[0]),
                (1, Some(expected)),
                "xmp:Label {label:?}"
            );
        }
    }

    /// `ExifTool` 13.65 output for `-XMP-xmp:Rating=4 -XMP-xmp:Label=Green
    /// -XMP-dc:Format=image/jpeg -XMP-xmpMM:DocumentID=1`: one description per
    /// namespace.
    #[test]
    fn properties_written_as_elements_are_read() {
        assert_eq!(
            parse(
                " <rdf:Description rdf:about=''
  xmlns:dc='http://purl.org/dc/elements/1.1/'>
  <dc:format>image/jpeg</dc:format>
 </rdf:Description>

 <rdf:Description rdf:about=''
  xmlns:xmp='http://ns.adobe.com/xap/1.0/'>
  <xmp:Label>Green</xmp:Label>
  <xmp:Rating>4</xmp:Rating>
 </rdf:Description>

 <rdf:Description rdf:about=''
  xmlns:xmpMM='http://ns.adobe.com/xap/1.0/mm/'>
  <xmpMM:DocumentID>1</xmpMM:DocumentID>
 </rdf:Description>"
            ),
            (4, Some(ColorLabel::Green))
        );
    }

    #[test]
    fn an_escaped_character_stays_part_of_the_label() {
        assert_eq!(
            parse(
                r#"<rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/">
   <xmp:Label>Red&amp;</xmp:Label>
  </rdf:Description>"#
            ),
            (0, None)
        );
    }

    /// Four stars as Windows writes them: `ExifTool`'s Microsoft tag table maps
    /// them to 75. The attributes are Exiv2's layout.
    #[test]
    fn another_namespace_does_not_replace_the_rating() {
        assert_eq!(
            parse(
                r#"  <rdf:Description rdf:about=""
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:MicrosoftPhoto="http://ns.microsoft.com/photo/1.0/"
   xmp:Rating="4"
   MicrosoftPhoto:Rating="75"/>"#
            ),
            (4, None)
        );
    }

    #[test]
    fn a_property_is_known_by_its_namespace_not_its_prefix() {
        assert_eq!(
            parse(
                r#"<rdf:Description xmlns:xap="http://ns.adobe.com/xap/1.0/"
    xmlns:xmp="http://example.com/" xap:Rating="3" xmp:Rating="1"/>"#
            ),
            (3, None)
        );
    }

    /// `xmpMM:Pantry` (XMP specification part 2) holds the metadata of the
    /// files a composite was made from.
    #[test]
    fn a_nested_resource_does_not_speak_for_the_photo() {
        assert_eq!(
            parse(
                r#"<rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:xmpMM="http://ns.adobe.com/xap/1.0/mm/"
    xmlns:darktable="http://darktable.sf.net/" xmp:Rating="3">
   <xmpMM:Pantry>
    <rdf:Bag>
     <rdf:li>
      <rdf:Description xmp:Rating="5"/>
     </rdf:li>
     <rdf:li>
      <rdf:Description>
       <xmp:Rating>4</xmp:Rating>
       <xmp:Label>Red</xmp:Label>
       <darktable:colorlabels><rdf:Seq><rdf:li>3</rdf:li></rdf:Seq></darktable:colorlabels>
      </rdf:Description>
     </rdf:li>
    </rdf:Bag>
   </xmpMM:Pantry>
  </rdf:Description>"#
            ),
            (3, None)
        );
    }

    /// The specification makes the rating a real number.
    #[test]
    fn a_rating_is_a_real_number_in_range() {
        for (rating, expected) in [
            ("5.0", 5),
            ("3.5", 3),
            ("-1", -1),
            ("-2", 0),
            ("6", 0),
            ("NaN", 0),
        ] {
            assert_eq!(
                parse(&format!(
                    r#"<rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="{rating}"/>"#
                )),
                (expected, None),
                "xmp:Rating {rating:?}"
            );
        }
    }

    #[test]
    fn a_repeated_attribute_is_skipped_with_its_whole_value() {
        assert_eq!(
            parse(
                r#"<rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    dc:source="IMG_0001" dc:source="copy with xmp:Rating='5' inside"/>"#
            ),
            (0, None)
        );
    }

    #[test]
    fn a_nested_declaration_ends_with_its_element() {
        assert_eq!(
            parse(
                r#"<rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/">
   <q xmlns:xmp="http://example.com/"/>
   <xmp:Rating>4</xmp:Rating>
  </rdf:Description>"#
            ),
            (4, None)
        );
    }

    #[test]
    fn the_last_of_repeated_declarations_counts() {
        assert_eq!(
            parse(
                r#"<rdf:Description xmlns:xmp="http://example.com/"
    xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="4"/>"#
            ),
            (4, None)
        );
    }

    #[test]
    fn a_declaration_after_an_unreadable_attribute_counts() {
        assert_eq!(
            parse(
                r#"<rdf:Description xmlns:xmp=unquoted
    xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="4"/>"#
            ),
            (4, None)
        );
    }

    #[test]
    fn a_forbidden_namespace_declaration_refuses_the_whole_sidecar() {
        for declaration in [
            r#"xmlns:="http://example.com/""#,
            r#"xmlns="http://www.w3.org/XML/1998/namespace""#,
            r#"xmlns="http://www.w3.org/2000/xmlns/""#,
            r#"dc:source=unquoted xmlns:dc="http://www.w3.org/2000/xmlns/""#,
        ] {
            let content = format!(
                r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="4"/>
  <rdf:Description {declaration}/>
</rdf:RDF>"#
            );
            assert!(parse_xmp(content.as_bytes()).is_none(), "{declaration}");
        }
    }

    #[test]
    fn the_first_of_repeated_attributes_counts() {
        for (attributes, expected) in [
            (
                r#"xmp:Rating="4" xmp:Label="Green" xmp:Rating="1" xmp:Label="Red""#,
                (4, Some(ColorLabel::Green)),
            ),
            (
                r#"xmp:Rating="9" xmp:Label="Rot" xmp:Rating="1" xmp:Label="Red""#,
                (0, None),
            ),
        ] {
            assert_eq!(
                parse(&format!(
                    r#"<rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" {attributes}/>"#
                )),
                expected,
                "{attributes}"
            );
        }
    }

    #[test]
    fn a_later_description_replaces_an_earlier_one() {
        assert_eq!(
            parse(
                r#"<rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="4" xmp:Label="Green"/>
  <rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="2"/>"#
            ),
            (2, Some(ColorLabel::Green))
        );
    }

    #[test]
    fn content_without_readable_metadata_is_not_xmp() {
        let rdf = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">"#;
        for (content, problem) in [
            (
                format!("{rdf}<rdf:Description/></rdf:Wrong>"),
                "mismatched end tag",
            ),
            (format!("{rdf}</rdf:RDF>"), "no description"),
            (
                format!("{rdf}<rdf:li><rdf:Description/></rdf:li></rdf:RDF>"),
                "nested description only",
            ),
        ] {
            assert!(parse_xmp(content.as_bytes()).is_none(), "{problem}");
        }
    }
}
