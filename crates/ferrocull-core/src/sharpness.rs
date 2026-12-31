//! How sharp a photo is: whether it is blurred on its own, and how it compares
//! with the other photos of its burst.
//!
//! Blur takes fine detail away, so a picture that is already blurred loses little
//! when it is blurred once more. That holds for any subject, which lets one photo
//! be judged alone. Photos of the same subject are compared by the contrast of
//! its edges instead, which varies less from one photo to the next.
//!
//! The limits below were chosen on 200 public photos, to which blur was added, and
//! on a party shoot of 282 photos taken in dim light. On 200 other public photos
//! they mark one of the untouched ones, 84% of those blurred by a disc 13 pixels
//! wide and 76% of those smeared over 16 pixels, at `SIDE`. They mark one photo
//! of the shoot.

use std::{
    collections::{BTreeMap, HashSet},
    f32::consts::PI,
};

use ferrocull_media::FileCategory;
use image::RgbImage;
use serde::{Deserialize, Serialize};

use crate::{
    faces::{self, Bounds, Error, Face, Faces, Gap, PhotoSize},
    media::{Item, burst_runs},
    thumbnail::decode_upright,
};

/// Longer side of the pictures measured, in pixels. A larger preview is shrunk to
/// it, so that photos of all sizes compare.
const SIDE: u32 = 2048;

/// Smallest longer side of a preview that is measured. In smaller ones little of
/// the blur is left to see: at 1024 pixels a quarter as many of the strongly
/// blurred photos are found as at 1616.
const MIN_SIDE: u32 = 1600;

/// Most faces measured in one photo, the largest ones.
const MAX_FACES: usize = 5;

/// Tiles along each side of what is measured. The sharpest few stand for the
/// whole, so that a photo of one sharp bird against a soft sky is sharp.
const PHOTO_GRID: usize = 8;
const FACE_GRID: usize = 4;
const SHARPEST_TILES: usize = 4;

/// Smallest side of a tile, in pixels.
const MIN_TILE: usize = 6;

/// Lowest mean squared gradient of a tile with something to measure in it.
const MIN_ENERGY: f32 = 10.0;

/// Brightness added to that of a part, which keeps the noise of a nearly black one
/// from counting as contrast.
const NOISE_FLOOR: f32 = 10.0;

/// Below it, the sharpest tiles of a photo are blurred.
const BLURRED_PHOTO: f32 = 0.50;

/// Below it, a face is blurred. Skin has less fine detail than most of a photo.
const BLURRED_FACE: f32 = 0.35;

/// From it on, a face is in focus.
const FOCUSED_FACE: f32 = 0.40;

/// Smallest width of a face that can be the subject by itself, in units of the
/// longer side of the photo. Smaller ones were seen to be people in the
/// background of a photo of something else.
const SUBJECT_WIDTH: f32 = 0.08;

/// From this part of the contrast of the sharpest photo on, another one is as
/// sharp. A photo cropped, darkened and given other noise kept more than 0.87 of
/// its contrast in 98% of cases.
const AS_SHARP: f32 = 0.90;

/// Below it, in percent, a photo is clearly softer than the sharpest.
const CLEARLY_SOFTER: u8 = 70;

/// Sharpness of a part of a photo.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    /// Part of the fine detail that is lost when the picture is blurred again, in
    /// the direction in which it loses the least: 0 for a blurred picture, and
    /// near 1 for one with detail in every pixel.
    pub detail: f32,
    /// Contrast of the edges, relative to the brightness, in the direction in
    /// which it is the lowest. It depends on the subject.
    pub contrast: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MeasuredFace {
    pub face: Face,
    /// None for a face that is too small or too plain to be judged.
    pub reading: Option<Reading>,
}

/// What is known of the sharpness of one photo. It holds no verdict, so that it
/// stays valid when a limit changes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Measurement {
    /// None when the photo cannot be judged.
    pub photo: Option<Reading>,
    /// Largest first.
    pub faces: Vec<MeasuredFace>,
    pub photo_size: PhotoSize,
}

/// Measure a photo in its preview, as
/// [`extract_largest_preview`](crate::thumbnail::extract_largest_preview) returns
/// it.
///
/// It must not be called on a rayon thread: loading the face model there waits for
/// rayon work that can be another call of this function, which waits for the model.
pub fn measure(preview: &[u8]) -> Result<Measurement, Error> {
    let (image, (width, height)) = decode_upright(preview, SIDE)?;
    let photo_size = PhotoSize { width, height };
    if width.max(height) < MIN_SIDE {
        return Ok(Measurement {
            photo: None,
            faces: Vec::new(),
            photo_size,
        });
    }
    let gradients = Gradients::of(&image);
    let found = faces::detect_in(image, (width, height))?;
    Ok(Measurement {
        photo: gradients.read(&WHOLE_PHOTO, PHOTO_GRID),
        faces: found
            .faces
            .into_iter()
            .take(MAX_FACES)
            .map(|face| MeasuredFace {
                face,
                reading: gradients.read(&face.bounds, FACE_GRID),
            })
            .collect(),
        photo_size,
    })
}

const WHOLE_PHOTO: Bounds = Bounds {
    x: 0.0,
    y: 0.0,
    width: 1.0,
    height: 1.0,
};

impl Measurement {
    /// Whether the photo is blurred, whatever the photos around it look like.
    ///
    /// One face in focus is enough for it not to be: the largest one is often
    /// somebody who passes in front of the subject. Without a face large enough to
    /// be the subject, the sharpest parts of the photo decide.
    #[must_use]
    pub fn is_blurred(&self) -> bool {
        let sharpest_face = self
            .faces
            .iter()
            .filter_map(|face| face.reading)
            .map(|reading| reading.detail)
            .max_by(f32::total_cmp);
        let is_photo_blurred = self
            .photo
            .is_some_and(|reading| reading.detail < BLURRED_PHOTO);
        match sharpest_face {
            Some(detail) if detail >= FOCUSED_FACE => false,
            Some(detail) if detail < BLURRED_FACE && self.has_subject_face() => true,
            _ => is_photo_blurred,
        }
    }

    fn has_subject_face(&self) -> bool {
        self.faces
            .iter()
            .any(|face| face.reading.is_some() && self.width_of(face) >= SUBJECT_WIDTH)
    }

    /// Width of one of the faces, in units of the longer side of the photo.
    fn width_of(&self, face: &MeasuredFace) -> f32 {
        face.face.bounds.width * self.photo_size.sides().0
    }

    fn faces(&self) -> Faces {
        Faces {
            faces: self.faces.iter().map(|face| face.face).collect(),
            photo_size: self.photo_size,
        }
    }
}

/// Sharpness of a photo in percent of the sharpest one of its burst, in steps of
/// 5. Photos too close to tell apart are all at 100.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Score(u8);

impl Score {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a part of the largest contrast is between 0 and 1"
    )]
    fn of(contrast: f32, sharpest: f32) -> Self {
        if contrast >= AS_SHARP * sharpest {
            Self(100)
        } else {
            Self((contrast / sharpest * 20.0).round() as u8 * 5)
        }
    }

    #[must_use]
    pub const fn percent(self) -> u8 {
        self.0
    }

    /// Whether the photo is blurred next to the sharpest one of its burst.
    #[must_use]
    pub const fn is_clearly_softer(self) -> bool {
        self.0 < CLEARLY_SOFTER
    }
}

/// Compare the photos of a burst, given in the order in which they were taken. A
/// photo without the subject that the others are compared on has no score.
///
/// The subject is a face that at least half of the photos show, and no fewer than
/// two, or else the sharpest parts of the photos.
#[must_use]
pub fn compare(burst: &[&Measurement]) -> Vec<Option<Score>> {
    let of_subject = follow_subject(burst);
    let shown = of_subject.iter().flatten().count();
    let contrasts = if shown >= 2 && shown * 2 >= burst.len() {
        of_subject
    } else {
        burst.iter().map(|photo| photo.photo).collect()
    }
    .into_iter()
    .map(|reading| reading.map(|reading| reading.contrast))
    .collect::<Vec<_>>();
    // One photo has nothing to be compared with.
    if contrasts.iter().flatten().count() < 2 {
        return vec![None; burst.len()];
    }
    let sharpest = contrasts.iter().flatten().copied().fold(0.0, f32::max);
    contrasts
        .into_iter()
        .map(|contrast| contrast.map(|contrast| Score::of(contrast, sharpest)))
        .collect()
}

/// The reading of one person's face in each photo of `burst` that shows it.
///
/// The person is the one with the largest face that is not blurred, since a large
/// blurred one is often somebody who passes in front of the subject.
fn follow_subject(burst: &[&Measurement]) -> Vec<Option<Reading>> {
    let mut readings = vec![None; burst.len()];
    let subject = burst
        .iter()
        .enumerate()
        .flat_map(|(at, photo)| {
            photo
                .faces
                .iter()
                .enumerate()
                .filter_map(move |(index, face)| {
                    let is_focused = face.reading?.detail >= BLURRED_FACE;
                    Some((at, index, (is_focused, photo.width_of(face))))
                })
        })
        .max_by(|(.., (a_focused, a)), (.., (b_focused, b))| {
            a_focused.cmp(b_focused).then(a.total_cmp(b))
        });
    let Some((start, index, _)) = subject else {
        return readings;
    };
    readings[start] = burst[start].faces[index].reading;
    let mut follow = |photos: &mut dyn Iterator<Item = usize>| {
        let mut reference = burst[start].faces().reference(index);
        for at in photos {
            let faces = burst[at].faces();
            if let Some(found) = faces::find_match(&reference, &faces, Gap::QuickSuccession) {
                readings[at] = burst[at].faces[found].reading;
                reference = faces.reference(found);
            }
        }
    };
    follow(&mut (0..start).rev());
    follow(&mut (start + 1..burst.len()));
    readings
}

const SMOOTHING_REACH: usize = 3;

/// A normalized Gaussian with a deviation of 0.8 pixels, which takes away noise
/// and the traces of JPEG blocks.
const SMOOTHING: [f32; 2 * SMOOTHING_REACH + 1] = [
    0.000_441, 0.021_911, 0.228_311, 0.498_674, 0.228_311, 0.021_911, 0.000_441,
];

/// Half the length in pixels of the line over which a picture is blurred again.
const LINE_REACH: usize = 4;

/// Directions in which the picture is blurred again. A camera that moved leaves
/// the detail across its movement, so one direction would not show it.
const DIRECTIONS: u8 = 6;

/// Pixels along the edges that hold no gradient, or whose line would leave the
/// photo.
const MARGIN: usize = SMOOTHING_REACH + 1 + LINE_REACH;

struct Gradients {
    width: usize,
    height: usize,
    brightness: Vec<f32>,
    horizontal: Vec<f32>,
    vertical: Vec<f32>,
}

/// Where the tiles of a [`Reading`] are, in pixels.
struct Tiles {
    left: usize,
    top: usize,
    width: usize,
    height: usize,
    /// Tiles along each side.
    grid: usize,
}

impl Gradients {
    /// The photo is at least [`MIN_SIDE`] long, but it can be very narrow.
    fn of(image: &RgbImage) -> Self {
        let [width, height] = [image.width(), image.height()].map(|side| side as usize);
        let raw: Vec<f32> = image
            .pixels()
            .map(|pixel| {
                let [red, green, blue] = pixel.0.map(f32::from);
                0.299 * red + 0.587 * green + 0.114 * blue
            })
            .collect();
        let brightness = smooth(&raw, width);
        let mut horizontal = vec![0.0; raw.len()];
        let mut vertical = vec![0.0; raw.len()];
        for y in 1..height.saturating_sub(1) {
            let [above, here, below] =
                [y - 1, y, y + 1].map(|row| &brightness[row * width..][..width]);
            for x in 1..width.saturating_sub(1) {
                let sides = |row: &[f32]| row[x + 1] - row[x - 1];
                let along = |row: &[f32]| row[x - 1] + 2.0 * row[x] + row[x + 1];
                horizontal[y * width + x] = sides(above) + 2.0 * sides(here) + sides(below);
                vertical[y * width + x] = along(below) - along(above);
            }
        }
        Self {
            width,
            height,
            brightness,
            horizontal,
            vertical,
        }
    }

    /// The sharpness of the part of the photo in `bounds`. None when it is too
    /// small, or when too little of it has any detail.
    fn read(&self, bounds: &Bounds, grid: usize) -> Option<Reading> {
        let tiles = self.tiles(bounds, grid)?;
        let (details, amplitudes): (Vec<_>, Vec<_>) = (0..DIRECTIONS)
            .map(|direction| f32::from(direction) * PI / f32::from(DIRECTIONS))
            .map(|angle| self.read_along(&tiles, angle))
            .unzip();
        let detail = details.into_iter().flatten().min_by(f32::total_cmp)?;
        let amplitude = amplitudes.into_iter().fold(f32::INFINITY, f32::min);
        Some(Reading {
            detail,
            contrast: amplitude / (self.brightness_in(&tiles) + NOISE_FLOOR),
        })
    }

    fn brightness_in(&self, tiles: &Tiles) -> f32 {
        let (columns, rows) = (tiles.width * tiles.grid, tiles.height * tiles.grid);
        let sum: f32 = (tiles.top..tiles.top + rows)
            .map(|y| {
                self.brightness[y * self.width + tiles.left..][..columns]
                    .iter()
                    .sum::<f32>()
            })
            .sum();
        sum / count(columns * rows)
    }

    fn tiles(&self, bounds: &Bounds, grid: usize) -> Option<Tiles> {
        let span = |from: f32, length: f32, side: usize| {
            let last = side.checked_sub(MARGIN)?;
            let start = pixel_at(from, side).max(MARGIN);
            let end = pixel_at(from + length, side).min(last);
            let tile = end.checked_sub(start)?.checked_div(grid)?;
            (tile >= MIN_TILE).then_some((start, tile))
        };
        let (left, width) = span(bounds.x, bounds.width, self.width)?;
        let (top, height) = span(bounds.y, bounds.height, self.height)?;
        Some(Tiles {
            left,
            top,
            width,
            height,
            grid,
        })
    }

    /// Detail lost by a blur along `angle`, and strength of the edges across it, in
    /// the sharpest of `tiles`. There is no detail to lose when too few of them have
    /// any.
    fn read_along(&self, tiles: &Tiles, angle: f32) -> (Option<f32>, f32) {
        let (sin, cos) = angle.sin_cos();
        let slope = |(h, v): (&f32, &f32)| cos * h + sin * v;
        let line = line_offsets(cos, sin);
        let columns = tiles.width * tiles.grid;
        let mut sharp = Vec::with_capacity(tiles.grid * tiles.grid);
        let mut blurred = Vec::with_capacity(tiles.grid * tiles.grid);
        let mut slopes = vec![0.0; columns];
        let mut sums = vec![0.0; columns];
        for tile_row in 0..tiles.grid {
            let mut sharp_row = vec![0.0; tiles.grid];
            let mut blurred_row = vec![0.0; tiles.grid];
            for y in 0..tiles.height {
                let row = tiles.top + tile_row * tiles.height + y;
                // The pixels as many columns and rows from this row of the tiles.
                let around = |(right, down): (usize, usize)| {
                    let start =
                        (row + down - LINE_REACH) * self.width + tiles.left + right - LINE_REACH;
                    let horizontal = &self.horizontal[start..][..columns];
                    horizontal.iter().zip(&self.vertical[start..][..columns])
                };
                for (value, pixel) in slopes.iter_mut().zip(around((LINE_REACH, LINE_REACH))) {
                    *value = slope(pixel);
                }
                sums.fill(0.0);
                for offset in line {
                    for (sum, pixel) in sums.iter_mut().zip(around(offset)) {
                        *sum += slope(pixel);
                    }
                }
                add_squares(&mut sharp_row, &slopes, tiles.width);
                add_squares(&mut blurred_row, &sums, tiles.width);
            }
            sharp.extend(sharp_row);
            blurred.extend(blurred_row);
        }
        let area = count(tiles.width * tiles.height);
        let length = count(line.len());
        for energy in &mut sharp {
            *energy /= area;
        }
        for energy in &mut blurred {
            *energy /= area * length * length;
        }
        let lower_half = sharp.len().div_ceil(2) - 1;
        let median = *sharp
            .clone()
            .select_nth_unstable_by(lower_half, f32::total_cmp)
            .1;
        let lost: Vec<f32> = sharp
            .iter()
            .zip(&blurred)
            .filter(|(sharp, _)| **sharp > median && **sharp > MIN_ENERGY)
            .map(|(sharp, blurred)| 1.0 - blurred / sharp)
            .collect();
        let edges = sharp.iter().map(|energy| energy.sqrt()).collect();
        let detail = (lost.len() >= SHARPEST_TILES).then(|| mean_of_highest(lost));
        (detail, mean_of_highest(edges))
    }
}

fn mean_of_highest(mut values: Vec<f32>) -> f32 {
    values.sort_unstable_by(|a, b| b.total_cmp(a));
    values[..SHARPEST_TILES].iter().sum::<f32>() / count(SHARPEST_TILES)
}

/// Add the squares of a row of `values` to the tiles that hold them, each `width`
/// wide.
fn add_squares(tiles: &mut [f32], values: &[f32], width: usize) {
    for (tile, part) in tiles.iter_mut().zip(values.chunks_exact(width)) {
        *tile += part.iter().map(|value| value * value).sum::<f32>();
    }
}

/// The columns and rows from one pixel to those on a line through it, with
/// [`LINE_REACH`] added so that they are positive.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "from 0 to twice the reach"
)]
fn line_offsets(cos: f32, sin: f32) -> [(usize, usize); 2 * LINE_REACH + 1] {
    std::array::from_fn(|step| {
        let along = count(step) - count(LINE_REACH);
        [cos, sin]
            .map(|part| ((along * part).round() + count(LINE_REACH)) as usize)
            .into()
    })
}

/// `raw` under the [`SMOOTHING`] kernel, but for zeros near the edges.
fn smooth(raw: &[f32], width: usize) -> Vec<f32> {
    let mut across = vec![0.0; raw.len()];
    for (smooth_row, row) in across.chunks_exact_mut(width).zip(raw.chunks_exact(width)) {
        let inner = smooth_row.iter_mut().skip(SMOOTHING_REACH);
        for (value, near) in inner.zip(row.windows(SMOOTHING.len())) {
            *value = near.iter().zip(SMOOTHING).map(|(a, b)| a * b).sum();
        }
    }
    let mut smoothed = vec![0.0; raw.len()];
    let inner = smoothed.chunks_exact_mut(width).skip(SMOOTHING_REACH);
    let near_rows = across.windows(SMOOTHING.len() * width).step_by(width);
    for (smooth_row, near) in inner.zip(near_rows) {
        for (row, weight) in near.chunks_exact(width).zip(SMOOTHING) {
            for (sum, value) in smooth_row.iter_mut().zip(row) {
                *sum += weight * value;
            }
        }
    }
    smoothed
}

/// The pixel at `position` along a side, from 0 to 1. A position past the end
/// gives a pixel past the end.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a negative position becomes 0, and a side is at most SIDE"
)]
fn pixel_at(position: f32, side: usize) -> usize {
    (position * count(side)) as usize
}

#[expect(
    clippy::cast_precision_loss,
    reason = "pixels of a picture no larger than SIDE, below 2^23"
)]
const fn count(number: usize) -> f32 {
    number as f32
}

/// The bursts among `items`, as indices in the order in which the photos were
/// taken. Filters and grouping have no part in it.
///
/// Photos of one burst come from one folder and one camera, each within a second
/// of the one before. A JPEG next to its RAW is left out: the RAW stands for it. So
/// is a photo that names no camera: it often has no capture time either, and files
/// written together would pass for a burst.
#[must_use]
pub fn bursts(items: &[Item]) -> Vec<Vec<usize>> {
    let with_raw: HashSet<_> = items
        .iter()
        .filter_map(|item| item.jpeg_pair.as_ref())
        .collect();
    let mut cameras: BTreeMap<_, Vec<usize>> = BTreeMap::new();
    for (index, item) in items.iter().enumerate() {
        let settings = &item.capture_settings;
        let names_camera = settings.make.is_some() || settings.model.is_some();
        if item.media_type != FileCategory::Video && names_camera && !with_raw.contains(&item.path)
        {
            cameras
                .entry((item.path.parent(), &settings.make, &settings.model))
                .or_default()
                .push(index);
        }
    }
    let taken = |index: usize| items[index].capture_time;
    cameras
        .into_values()
        .flat_map(|mut photos| {
            photos.sort_by_key(|&index| taken(index));
            burst_runs(&photos, taken)
                .map(<[usize]>::to_vec)
                .collect::<Vec<_>>()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::{path::PathBuf, time::Duration};

    use image::{DynamicImage, ImageFormat, Rgb, imageops};
    use jiff::Timestamp;

    use super::*;
    use crate::{
        faces::Point,
        media::{CaptureSettings, CaptureTime},
        thumbnail::tests::encoded,
    };

    /// See `tests/fixtures/README.md`.
    const PORTRAIT: &[u8] = include_bytes!("../tests/fixtures/face.jpg");

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a grey from 0 to 255"
    )]
    const fn grey_level(value: f32) -> u8 {
        value as u8
    }

    fn texture(width: u32, height: u32, contrast: f32) -> RgbImage {
        RgbImage::from_fn(width, height, |x, y| {
            let hash =
                x.div_euclid(3).wrapping_mul(73_856_093) ^ y.div_euclid(3).wrapping_mul(19_349_663);
            let grey = f32::from(hash.wrapping_mul(2_654_435_761).to_be_bytes()[0]) - 128.0;
            Rgb([grey_level(128.0 + contrast * grey); 3])
        })
    }

    fn smeared(image: &RgbImage, width: u32, height: u32) -> RgbImage {
        let area = width * height;
        RgbImage::from_fn(image.width(), image.height(), |x, y| {
            let sum: u32 = (0..area)
                .map(|at| {
                    let x = (x + at % width).min(image.width() - 1);
                    let y = (y + at.div_euclid(width)).min(image.height() - 1);
                    u32::from(image.get_pixel(x, y)[0])
                })
                .sum();
            Rgb([u8::try_from(sum.div_euclid(area)).expect("mean of bytes"); 3])
        })
    }

    fn alone(image: &RgbImage) -> Measurement {
        Measurement {
            photo: Gradients::of(image).read(&WHOLE_PHOTO, PHOTO_GRID),
            faces: Vec::new(),
            photo_size: SIZE,
        }
    }

    const SIZE: PhotoSize = PhotoSize {
        width: 6000,
        height: 4000,
    };

    #[test]
    fn a_detailed_photo_is_sharp_at_any_contrast() {
        for contrast in [1.0, 0.5, 0.2] {
            let photo = alone(&texture(320, 240, contrast));
            assert!(!photo.is_blurred(), "{contrast}: {photo:?}");
        }
    }

    #[test]
    fn missed_focus_and_movement_in_any_direction_are_blur() {
        let sharp = texture(320, 240, 1.0);
        for (name, image) in [
            ("missed focus", imageops::blur(&sharp, 4.0)),
            ("sideways", smeared(&smeared(&sharp, 16, 1), 16, 1)),
            ("upwards", smeared(&smeared(&sharp, 1, 16), 1, 16)),
        ] {
            let photo = alone(&image);
            assert!(photo.is_blurred(), "{name}: {photo:?}");
        }
    }

    #[test]
    fn a_sharp_subject_before_a_soft_background_is_sharp() {
        let sharp = texture(320, 240, 1.0);
        let mut photo = imageops::blur(&sharp, 4.0);
        let subject = imageops::crop_imm(&sharp, 100, 70, 130, 100).to_image();
        imageops::replace(&mut photo, &subject, 100, 70);
        assert!(!alone(&photo).is_blurred());
    }

    #[test]
    fn a_plain_or_tiny_picture_cannot_be_judged() {
        let plain = RgbImage::from_pixel(320, 240, Rgb([90; 3]));
        for image in [plain, texture(320, 40, 1.0), texture(2, 320, 1.0)] {
            let photo = alone(&image);
            assert_eq!(photo.photo, None);
            assert!(!photo.is_blurred());
        }
    }

    #[test]
    fn a_small_preview_is_not_judged() {
        let measured = |side| {
            let preview = encoded(&texture(side, 200, 1.0).into(), ImageFormat::Jpeg);
            measure(&preview).expect("measure photo").photo
        };
        assert_eq!(measured(MIN_SIDE - 1), None);
        assert!(measured(MIN_SIDE).is_some());
    }

    #[test]
    fn a_portrait_with_a_soft_face_is_blurred_on_a_sharp_background() {
        // Large enough in the photo to be its subject.
        let portrait = image::load_from_memory(PORTRAIT)
            .expect("decode fixture")
            .resize_exact(800, 1000, imageops::FilterType::Triangle);
        let soft = |amount: f32| {
            let mut photo = texture(MIN_SIDE, 1060, 0.5);
            let mut person = portrait.to_rgb8();
            if amount > 0.0 {
                let head = imageops::crop_imm(&person, 190, 25, 400, 500).to_image();
                imageops::replace(&mut person, &imageops::blur(&head, amount), 190, 25);
            }
            imageops::replace(&mut photo, &person, 400, 30);
            measure(&encoded(&DynamicImage::from(photo), ImageFormat::Jpeg)).expect("measure photo")
        };
        let blurred = soft(6.0);
        assert_eq!(blurred.faces.len(), 1);
        assert!(blurred.is_blurred(), "{blurred:?}");
        let focused = soft(0.0);
        assert!(!focused.is_blurred(), "{focused:?}");
    }

    #[test]
    fn bytes_that_are_no_photo_are_an_error() {
        let error = measure(b"not a photo").expect_err("measure text");
        assert!(matches!(error, Error::Decode(_)), "{error}");
    }

    const fn reading(detail: f32, contrast: f32) -> Reading {
        Reading { detail, contrast }
    }

    /// A face with its eyes at `x`, and its width in units of the longer side.
    const fn face(x: f32, width: f32, detail: f32, contrast: f32) -> MeasuredFace {
        MeasuredFace {
            face: Face {
                bounds: Bounds {
                    x,
                    y: 0.4,
                    width,
                    height: width * 1.5,
                },
                eyes: Point { x, y: 0.5 },
            },
            reading: Some(reading(detail, contrast)),
        }
    }

    fn photo(faces: Vec<MeasuredFace>, detail: f32, contrast: f32) -> Measurement {
        Measurement {
            photo: Some(reading(detail, contrast)),
            faces,
            photo_size: SIZE,
        }
    }

    #[test]
    fn somebody_soft_in_front_does_not_make_a_photo_blurred() {
        let passer_by = face(0.8, 0.2, 0.15, 0.3);
        let subject = face(0.4, 0.05, 0.55, 1.0);
        assert!(photo(vec![passer_by], 0.7, 1.0).is_blurred());
        assert!(!photo(vec![passer_by, subject], 0.7, 1.0).is_blurred());
    }

    #[test]
    fn a_small_soft_face_leaves_the_photo_to_decide() {
        let distant = face(0.8, 0.05, 0.15, 0.3);
        assert!(!photo(vec![distant], 0.7, 1.0).is_blurred());
        assert!(photo(vec![distant], 0.4, 1.0).is_blurred());
    }

    #[test]
    fn a_face_is_as_small_in_a_portrait_as_in_a_landscape_photo() {
        // Its width is a part of the shorter side in one, of the longer in the other.
        let mut soft = photo(vec![face(0.4, 0.1, 0.15, 0.3)], 0.7, 1.0);
        assert!(soft.is_blurred());
        soft.photo_size = PhotoSize {
            width: SIZE.height,
            height: SIZE.width,
        };
        assert!(!soft.is_blurred());
    }

    fn percents(burst: &[Measurement]) -> Vec<Option<u8>> {
        compare(&burst.iter().collect::<Vec<_>>())
            .into_iter()
            .map(|score| score.map(Score::percent))
            .collect()
    }

    #[test]
    fn photos_of_a_burst_are_compared_with_the_sharpest() {
        let burst = [0.61, 1.0, 0.91, 0.72, 0.68].map(|contrast| photo(vec![], 0.7, contrast));
        let scores = compare(&burst.iter().collect::<Vec<_>>());
        let scores: Vec<_> = scores
            .into_iter()
            .map(|score| score.expect("score each photo"))
            .map(|score| (score.percent(), score.is_clearly_softer()))
            .collect();
        assert_eq!(
            scores,
            [
                (60, true),
                (100, false),
                (100, false),
                (70, false),
                (70, false)
            ]
        );
    }

    #[test]
    fn a_face_that_only_one_photo_shows_is_nothing_to_compare() {
        let with_face = photo(vec![face(0.3, 0.2, 0.7, 0.2)], 0.7, 1.0);
        assert_eq!(
            percents(&[with_face, photo(vec![], 0.7, 0.6)]),
            [Some(100), Some(60)]
        );
    }

    #[test]
    fn the_best_of_a_blurred_burst_is_both_the_best_and_blurred() {
        let burst = [0.5, 1.0, 0.6].map(|contrast| photo(vec![], 0.3, contrast));
        assert!(burst.iter().all(Measurement::is_blurred));
        assert_eq!(percents(&burst), [Some(50), Some(100), Some(60)]);
    }

    #[test]
    fn a_face_that_few_photos_show_does_not_decide_for_a_burst() {
        let mut burst = vec![photo(vec![], 0.7, 1.0); 8];
        for at in [3, 4] {
            burst[at] = photo(vec![face(0.2, 0.1, 0.6, 0.2)], 0.7, 0.5);
        }
        let scores = percents(&burst);
        assert_eq!(scores[3], Some(50));
        assert_eq!(scores[0], Some(100));
    }

    #[test]
    fn a_burst_is_compared_on_the_person_followed_through_it() {
        let subject = |x, contrast| face(x, 0.1, 0.5, contrast);
        let passer_by = face(0.9, 0.3, 0.1, 5.0);
        let burst = [
            photo(vec![subject(0.30, 1.0)], 0.7, 0.1),
            photo(vec![passer_by, subject(0.35, 0.5)], 0.7, 9.0),
            photo(vec![passer_by], 0.7, 1.0),
            photo(vec![subject(0.45, 0.8)], 0.7, 1.0),
        ];
        assert_eq!(percents(&burst), [Some(100), Some(50), None, Some(80)]);

        // The largest face decides where the search starts.
        let largest_first = [
            photo(vec![face(0.30, 0.11, 0.5, 1.0)], 0.7, 0.1),
            photo(vec![subject(0.35, 0.5)], 0.7, 9.0),
            photo(vec![subject(0.40, 0.8)], 0.7, 1.0),
        ];
        assert_eq!(percents(&largest_first), [Some(100), Some(50), Some(80)]);
    }

    #[test]
    fn a_photo_with_nothing_to_compare_with_has_no_score() {
        let mut burst = vec![photo(vec![], 0.7, 1.0); 3];
        burst[1].photo = None;
        assert_eq!(percents(&burst), [Some(100), None, Some(100)]);
        burst[2].photo = None;
        assert_eq!(percents(&burst), [None; 3]);
    }

    fn item(name: &str, millis: u64) -> Item {
        let millis = Duration::from_millis(millis);
        Item {
            path: PathBuf::from(name),
            size: 1,
            media_type: FileCategory::Photo,
            capture_time: CaptureTime::new(
                Timestamp::UNIX_EPOCH + Duration::from_secs(millis.as_secs()),
                millis.subsec_nanos(),
            ),
            capture_settings: CaptureSettings {
                model: Some("Z 9".to_owned()),
                ..CaptureSettings::default()
            },
            is_ingested: false,
            jpeg_pair: None,
            paired: Vec::new(),
            sidecars: Vec::new(),
            xmp_sidecar: None,
            rating: 0,
            color_label: None,
        }
    }

    #[test]
    fn a_burst_is_three_photos_within_a_second_of_the_one_before() {
        let items = [
            item("/a/3", 1_800),
            item("/a/1", 0),
            item("/a/2", 900),
            item("/a/4", 5_000),
            item("/a/5", 5_100),
        ];
        assert_eq!(bursts(&items), [[1, 2, 0]]);
    }

    #[test]
    fn a_burst_holds_one_folder_one_camera_and_no_video() {
        let mut items: Vec<_> = (0..3)
            .map(|at| item(&format!("/a/{at}"), at * 100))
            .collect();
        items.push(item("/b/3", 150));
        items.push(item("/a/4", 160));
        items[4].capture_settings.model = Some("Z 8".to_owned());
        items.push(item("/a/5", 170));
        items[5].media_type = FileCategory::Video;
        assert_eq!(bursts(&items), [[0, 1, 2]]);
    }

    #[test]
    fn files_that_name_no_camera_are_no_burst() {
        let items = [0, 1, 2].map(|at| Item {
            capture_settings: CaptureSettings::default(),
            ..item(&format!("/a/{at}"), 0)
        });
        assert_eq!(bursts(&items), Vec::<Vec<usize>>::new());
    }

    #[test]
    fn a_jpeg_next_to_its_raw_is_not_a_photo_of_the_burst() {
        let mut items: Vec<_> = (0..3)
            .map(|at| item(&format!("/a/{at}"), at * 100))
            .collect();
        items[0].jpeg_pair = Some(PathBuf::from("/a/0.jpg"));
        items.push(item("/a/0.jpg", 0));
        assert_eq!(bursts(&items), [[0, 1, 2]]);
        items.remove(1);
        assert_eq!(bursts(&items), Vec::<Vec<usize>>::new());
    }
}
