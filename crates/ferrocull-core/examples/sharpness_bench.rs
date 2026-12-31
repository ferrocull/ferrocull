//! How well blur is told from sharp photos.
//!
//! Usage: `cargo run --release --example sharpness_bench -- <blur|marked> <dir>`
//!
//! `blur` adds blur of known size and noise to every photo of `<dir>` and prints
//! how many are called blurred. The photos have to be sharp and at least 2048
//! pixels long. `marked` prints the photos of `<dir>` called blurred as they are,
//! with their readings, those of the largest faces first.

#![expect(clippy::print_stdout, reason = "bench output goes to the terminal")]

use std::{
    collections::BTreeMap,
    f32::consts::PI,
    ffi::OsStr,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use ferrocull_core::{
    FileCategory, categorize_extension,
    sharpness::{Measurement, measure},
    thumbnail::extract_largest_preview,
};
use image::{RgbImage, codecs::jpeg::JpegEncoder, imageops::FilterType};

/// Longer side of the photos that blur is added to.
const SIDE: u32 = 2048;

#[derive(Clone, Copy)]
enum Blur {
    None,
    /// A disc of this radius, as missed focus gives.
    Focus(f32),
    /// A line of this length, as movement gives.
    Motion(f32),
}

const BLURS: [(&str, Blur); 7] = [
    ("untouched", Blur::None),
    ("focus 1.5 px", Blur::Focus(1.5)),
    ("focus 3 px", Blur::Focus(3.0)),
    ("focus 6 px", Blur::Focus(6.0)),
    ("motion 4 px", Blur::Motion(4.0)),
    ("motion 8 px", Blur::Motion(8.0)),
    ("motion 16 px", Blur::Motion(16.0)),
];

/// Pseudo-random numbers, the same in every run.
struct Random(u64);

impl Random {
    /// From 0 to 1.
    fn next(&mut self) -> f32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let [high, low, ..] = self.0.to_be_bytes();
        f32::from(u16::from_be_bytes([high, low])) / f32::from(u16::MAX)
    }

    /// Close to a normal distribution with a deviation of 1.
    fn noise(&mut self) -> f32 {
        ((0..6).map(|_| self.next()).sum::<f32>() - 3.0) * 2_f32.sqrt()
    }
}

/// The pixels that one pixel is made of, as an offset and a weight each.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "a few pixels"
)]
fn kernel(blur: Blur, angle: f32) -> Vec<(i32, i32, f32)> {
    let mut weights = BTreeMap::new();
    match blur {
        Blur::None => {
            weights.insert((0, 0), 1.0);
        }
        Blur::Focus(radius) => {
            let reach = radius.ceil() as i32;
            for (y, x) in (-reach..=reach).flat_map(|y| (-reach..=reach).map(move |x| (y, x))) {
                let covered = (radius + 0.5 - (x as f32).hypot(y as f32)).clamp(0.0, 1.0);
                weights.insert((x, y), covered);
            }
        }
        Blur::Motion(length) => {
            for step in 0..128_u8 {
                let along = length * (f32::from(step) / 127.0 - 0.5);
                let at = [angle.cos(), angle.sin()].map(|part| (along * part).round() as i32);
                *weights.entry(at.into()).or_insert(0.0) += 1.0;
            }
        }
    }
    let total: f32 = weights.values().sum();
    weights
        .into_iter()
        .map(|((x, y), weight)| (x, y, weight / total))
        .collect()
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a clamped color"
)]
fn blurred(photo: &RgbImage, blur: Blur, noise: f32, random: &mut Random) -> Vec<u8> {
    let kernel = kernel(blur, random.next() * PI);
    let (width, height) = photo.dimensions();
    let near = |at: u32, by: i32, side: u32| at.saturating_add_signed(by).min(side - 1);
    let blurred = RgbImage::from_fn(width, height, |x, y| {
        let mut color = [0.0; 3];
        for &(right, down, weight) in &kernel {
            let from = photo.get_pixel(near(x, right, width), near(y, down, height));
            for (sum, channel) in color.iter_mut().zip(from.0) {
                *sum += weight * f32::from(channel);
            }
        }
        image::Rgb(color.map(|channel| {
            let value = channel + noise * random.noise();
            value.round().clamp(0.0, 255.0) as u8
        }))
    });
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(Cursor::new(&mut jpeg), 90)
        .encode_image(&blurred)
        .expect("encode photo");
    jpeg
}

/// For each of [`BLURS`], whether the photo at `path` is called blurred. None when
/// it is too small.
fn verdicts(path: &Path, seed: usize) -> Option<[bool; BLURS.len()]> {
    let preview = extract_largest_preview(path).expect("read preview");
    let photo = image::load_from_memory(&preview).expect("decode preview");
    if photo.width().max(photo.height()) < SIDE {
        return None;
    }
    let photo = photo.resize(SIDE, SIDE, FilterType::Triangle).into_rgb8();
    let mut random = Random(u64::try_from(seed).expect("seed fits u64") * 7919 + 1);
    let noise = random.next() * 8.0;
    Some(BLURS.map(|(_, blur)| {
        let jpeg = blurred(&photo, blur, noise, &mut random);
        measure(&jpeg).expect("measure photo").is_blurred()
    }))
}

/// `work` on each of `photos`, in their order. Not on rayon threads: see
/// [`measure`].
fn on_each<T: Send>(photos: &[PathBuf], work: impl Fn(&Path, usize) -> T + Sync) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let done = Mutex::new(BTreeMap::new());
    let threads = std::thread::available_parallelism().expect("count processors");
    std::thread::scope(|scope| {
        for _ in 0..threads.get() {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = photos.get(index) else {
                        return;
                    };
                    let result = work(path, index);
                    done.lock().expect("lock results").insert(index, result);
                }
            });
        }
    });
    let done = done.into_inner().expect("take results");
    done.into_values().collect()
}

fn describe(measured: &Measurement) -> String {
    let faces: Vec<_> = measured
        .faces
        .iter()
        .filter_map(|face| Some(format!("{:.2}", face.reading?.detail)))
        .collect();
    let photo = measured
        .photo
        .map_or_else(|| "none".to_owned(), |photo| format!("{:.2}", photo.detail));
    format!("photo {photo}, faces [{}]", faces.join(", "))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [mode, dir] = args.as_slice() else {
        panic!("usage: sharpness_bench <blur|marked> <dir>");
    };
    let mut photos: Vec<_> = std::fs::read_dir(dir)
        .expect("read bench directory")
        .map(|entry| entry.expect("read bench directory entry").path())
        .filter(|path| {
            let extension = path.extension().and_then(OsStr::to_str);
            matches!(
                extension.and_then(categorize_extension),
                Some(FileCategory::Photo | FileCategory::Raw)
            )
        })
        .collect();
    photos.sort();
    match mode.as_str() {
        "blur" => {
            let verdicts: Vec<_> = on_each(&photos, verdicts).into_iter().flatten().collect();
            println!("{} photos", verdicts.len());
            for (index, (name, _)) in BLURS.iter().enumerate() {
                let marked = verdicts.iter().filter(|photo| photo[index]).count();
                println!("{name:14} {marked:4} called blurred");
            }
        }
        "marked" => {
            let results = on_each(&photos, |path, _| {
                extract_largest_preview(path)
                    .map(|preview| measure(&preview).expect("measure photo"))
            });
            println!("{} photos", results.iter().flatten().count());
            for (path, result) in photos.iter().zip(&results) {
                match result {
                    Ok(measured) if measured.is_blurred() => {
                        println!("{}: {}", path.display(), describe(measured));
                    }
                    Ok(_) => {}
                    Err(error) => println!("{}: not read: {error}", path.display()),
                }
            }
        }
        other => panic!("unknown mode {other}"),
    }
}
