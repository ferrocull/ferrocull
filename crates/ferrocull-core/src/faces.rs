//! Faces in a photo: where they are, and which one of another photo is the same
//! person's.
//!
//! The detector is `YuNet`, a small neural network that ships in the binary. It
//! gives a box and both eyes for each face. Faces are compared by position and
//! size only: nobody is identified.

use std::sync::LazyLock;

use image::{DynamicImage, RgbImage};
use rten::{Model, NodeId};
use rten_tensor::{NdTensor, prelude::*};
use serde::{Deserialize, Serialize};

use crate::thumbnail::{self, decode_upright, resize_fast};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot decode the photo to look for faces: {0}")]
    Decode(#[from] thumbnail::Error),
    #[error("face detection model failed on an input of {width}x{height} pixels: {message}")]
    Model {
        width: usize,
        height: usize,
        message: String,
    },
}

/// A point of a photo as it is displayed: from 0 at the left or top edge to 1 at
/// the right or bottom one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// A rectangle in the units of [`Point`]. It can reach past the edges of the
/// photo, for a face that they cut.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Face {
    pub bounds: Bounds,
    /// The point between the two eyes. It can lie past the edges of the photo, as
    /// `bounds` can.
    pub eyes: Point,
}

/// Size of a photo as it is displayed, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhotoSize {
    pub width: u32,
    pub height: u32,
}

impl PhotoSize {
    /// Width and height in units of the longer side. A distance in them is as long
    /// in a portrait and a landscape photo of the same camera.
    #[must_use]
    pub fn sides(self) -> (f32, f32) {
        let longer = pixels(self.width.max(self.height));
        (pixels(self.width) / longer, pixels(self.height) / longer)
    }
}

/// The faces of one photo.
#[derive(Debug, Clone, PartialEq)]
pub struct Faces {
    /// Largest first.
    pub faces: Vec<Face>,
    pub photo_size: PhotoSize,
}

impl Faces {
    /// The face at `index`, to be found in another photo.
    #[must_use]
    pub fn reference(&self, index: usize) -> Reference {
        let mut others = self.faces.clone();
        let face = others.remove(index);
        Reference {
            face,
            others,
            photo_size: self.photo_size,
        }
    }
}

/// A face to find in another photo.
#[derive(Debug, Clone, PartialEq)]
pub struct Reference {
    pub face: Face,
    /// The other faces of its photo, who may be the ones in the other photo.
    pub others: Vec<Face>,
    pub photo_size: PhotoSize,
}

/// How far apart in time two photos were taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gap {
    /// Within the threshold of a burst, so a person has hardly moved.
    QuickSuccession,
    Longer,
}

/// The index of the face of `candidates` that is nearest to `reference` in
/// position and size, compared relative to the center and longer side of each
/// photo.
///
/// In quick succession, a face too far away or of too different a size is not a
/// match, and neither is one that another face of the reference's photo matches
/// better. After a longer gap the nearest one is a match wherever it is.
#[must_use]
pub fn find_match(reference: &Reference, candidates: &Faces, gap: Gap) -> Option<usize> {
    let followed = Placed::of(&reference.face, reference.photo_size);
    let others: Vec<_> = reference
        .others
        .iter()
        .map(|other| Placed::of(other, reference.photo_size))
        .collect();
    candidates
        .faces
        .iter()
        .map(|candidate| Placed::of(candidate, candidates.photo_size))
        .enumerate()
        .map(|(index, candidate)| (index, followed.cost_to(&candidate), candidate))
        .filter(|(_, cost, candidate)| match gap {
            Gap::QuickSuccession => {
                followed.is_near(candidate)
                    && !others
                        .iter()
                        .any(|other| other.is_near(candidate) && other.cost_to(candidate) < *cost)
            }
            Gap::Longer => true,
        })
        .min_by(|(_, a, _), (_, b, _)| a.total_cmp(b))
        .map(|(index, ..)| index)
}

/// Farthest that a face moves between two photos in quick succession, in widths
/// of the face. A starting value, not measured.
const MAX_DISTANCE: f32 = 3.0;

/// Most times that a face grows or shrinks between two photos in quick
/// succession. A starting value, not measured.
const MAX_WIDTH_RATIO: f32 = 2.0;

/// Where a face is, from the center of its photo, and how wide it is, in units of
/// the longer side. They stay the same when the camera is turned.
struct Placed {
    eyes: Point,
    width: f32,
}

impl Placed {
    fn of(face: &Face, photo: PhotoSize) -> Self {
        let (width, height) = photo.sides();
        Self {
            eyes: Point {
                x: (face.eyes.x - 0.5) * width,
                y: (face.eyes.y - 0.5) * height,
            },
            width: face.bounds.width * width,
        }
    }

    /// Distance to `other`, in widths of this face.
    fn distance_to(&self, other: &Self) -> f32 {
        (other.eyes.x - self.eyes.x).hypot(other.eyes.y - self.eyes.y) / self.width
    }

    /// How unlike `other` is in position and size: 0 for the same.
    fn cost_to(&self, other: &Self) -> f32 {
        self.distance_to(other) + (other.width / self.width).log2().abs()
    }

    /// Whether `other` can be this face in quick succession.
    fn is_near(&self, other: &Self) -> bool {
        let ratio = other.width / self.width;
        self.distance_to(other) <= MAX_DISTANCE
            && (MAX_WIDTH_RATIO.recip()..=MAX_WIDTH_RATIO).contains(&ratio)
    }
}

/// Find the faces of a photo in its preview, as
/// [`extract_largest_preview`](thumbnail::extract_largest_preview) returns it.
pub fn detect(preview: &[u8]) -> Result<Faces, Error> {
    let (fine, photo_size) = decode_upright(preview, FINE.side)?;
    // The memory reserved for the decode is given back by now: the model runs on
    // rayon threads.
    detect_in(fine, photo_size)
}

/// Find the faces in a photo decoded upright, whose full size is `photo_size`.
/// It must not be called while the thread holds a memory reservation.
pub(crate) fn detect_in(image: RgbImage, (width, height): (u32, u32)) -> Result<Faces, Error> {
    let shrink = |larger: RgbImage, side: u32| {
        let side = side.min(larger.width().max(larger.height()));
        resize_fast(DynamicImage::ImageRgb8(larger), side)
    };
    let fine = shrink(image, FINE.side)?;
    let mut detections = FINE.run(&fine)?;
    detections.extend(COARSE.run(&shrink(fine, COARSE.side)?)?);
    Ok(Faces {
        faces: merge(detections),
        photo_size: PhotoSize { width, height },
    })
}

/// `YuNet`, exported with an input of any size.
static MODEL_FILE: &[u8] = include_bytes!("../assets/face_detection_yunet_2026may.onnx");

static DETECTOR: LazyLock<Detector> = LazyLock::new(Detector::load);

/// The sides of the cells that the model searches, in pixels of its input.
const STRIDES: [u16; 3] = [8, 16, 32];

/// The sides of the input are multiples of it: the largest of the [`STRIDES`].
const INPUT_BLOCK: u32 = 32;

/// Lowest score of a face. On the camera JPEGs of one labelled party shoot, 271
/// of which hold a labelled face, the largest detection is one of them in 254 at
/// this score, 237 at 0.6 and 256 at 0.8, where more photos are left without any.
/// Hands were seen to score 0.80 to 0.83 elsewhere.
const MIN_SCORE: f32 = 0.75;

/// Most that two faces overlap, as a part of the area they cover together. The
/// default of `OpenCV` for this model.
const MAX_OVERLAP: f32 = 0.3;

/// Most of a face that lies inside one with a higher score. A part of a face can
/// be found as a face of its own, too small to be over [`MAX_OVERLAP`]. The value
/// was tuned in another photo pipeline that runs this model.
const MAX_INSIDE: f32 = 0.6;

/// One run of the model over the whole photo. The model finds faces from about 32
/// to 400 pixels wide in its input, so a single size cannot hold both a face that
/// fills the photo and a small one.
struct Pass {
    /// Longer side of the photo in the input, unless the photo is smaller.
    side: u32,
    /// Widest face to keep, in pixels of the input.
    max_face_width: f32,
}

/// For small faces. The model finds parts of a large one here, which the
/// [`COARSE`] pass finds whole.
const FINE: Pass = Pass {
    side: 1600,
    max_face_width: 300.0,
};

const COARSE: Pass = Pass {
    side: 640,
    max_face_width: f32::INFINITY,
};

impl Pass {
    fn run(&self, image: &RgbImage) -> Result<Vec<Detection>, Error> {
        let mut detections = DETECTOR.run(image)?;
        detections.retain(|detection| self.keeps(detection));
        let (width, height) = (pixels(image.width()), pixels(image.height()));
        for Detection { face, .. } in &mut detections {
            face.bounds.x /= width;
            face.bounds.y /= height;
            face.bounds.width /= width;
            face.bounds.height /= height;
            face.eyes.x /= width;
            face.eyes.y /= height;
        }
        Ok(detections)
    }

    /// Whether to keep a `detection` in pixels of the input.
    fn keeps(&self, detection: &Detection) -> bool {
        detection.face.bounds.width <= self.max_face_width
    }
}

/// A face as the model found it. In pixels of the input until its [`Pass`] is
/// over, and then in the units of [`Face`].
struct Detection {
    face: Face,
    score: f32,
}

struct Detector {
    model: Model,
    input: NodeId,
    /// For each of the [`STRIDES`]: class, objectness, boxes and landmarks.
    outputs: [NodeId; 12],
}

impl Detector {
    fn load() -> Self {
        let model = Model::load_static_slice(MODEL_FILE).expect("load the embedded model");
        let node = |name: &str| model.node_id(name).expect("find a node of the model");
        let input = node("input");
        let outputs = [
            "cls_8", "obj_8", "bbox_8", "kps_8", "cls_16", "obj_16", "bbox_16", "kps_16", "cls_32",
            "obj_32", "bbox_32", "kps_32",
        ]
        .map(node);
        Self {
            model,
            input,
            outputs,
        }
    }

    /// Detections in `image`, in its pixels.
    fn run(&self, image: &RgbImage) -> Result<Vec<Detection>, Error> {
        let input = model_input(image);
        let [_, _, height, width] = input.shape();
        let outputs = self
            .model
            .run(vec![(self.input, input.into())], &self.outputs, None)
            .map_err(|e| Error::Model {
                width,
                height,
                message: e.to_string(),
            })?;
        let outputs: Vec<Vec<f32>> = outputs
            .into_iter()
            .map(|output| {
                let output: NdTensor<f32, 3> = output.try_into().expect("read a model output");
                output.to_vec()
            })
            .collect();
        let (scales, _) = outputs.as_chunks::<4>();
        Ok(STRIDES
            .into_iter()
            .zip(scales)
            .flat_map(|(stride, [class, objectness, boxes, landmarks])| {
                decode_cells(
                    &CellOutputs {
                        stride,
                        class,
                        objectness,
                        boxes,
                        landmarks,
                    },
                    width,
                )
            })
            .collect())
    }
}

/// What the model says of each cell of one stride, row by row.
struct CellOutputs<'a> {
    stride: u16,
    class: &'a [f32],
    objectness: &'a [f32],
    /// Center, then the logarithms of width and height, all in cells.
    boxes: &'a [f32],
    /// Five points, of which the first two are the eyes.
    landmarks: &'a [f32],
}

/// The faces of at least [`MIN_SCORE`] in an input `input_width` pixels wide, in
/// its pixels. Follows `face_detect.cpp` of `OpenCV`.
#[expect(
    clippy::integer_division,
    reason = "whole rows come before the row of a cell"
)]
fn decode_cells(outputs: &CellOutputs, input_width: usize) -> Vec<Detection> {
    let stride = f32::from(outputs.stride);
    let columns = input_width / usize::from(outputs.stride);
    let (boxes, _) = outputs.boxes.as_chunks::<4>();
    let (landmarks, _) = outputs.landmarks.as_chunks::<10>();
    let scores = outputs
        .class
        .iter()
        .zip(outputs.objectness)
        .map(|(class, objectness)| (class.clamp(0.0, 1.0) * objectness.clamp(0.0, 1.0)).sqrt());
    scores
        .enumerate()
        .filter(|(_, score)| *score >= MIN_SCORE)
        .map(|(cell, score)| {
            let [left, top] = [cell % columns, cell / columns]
                .map(|at| f32::from(u16::try_from(at).expect("cell position over u16")));
            let [x, y, width, height] = boxes[cell];
            let [x1, y1, x2, y2, ..] = landmarks[cell];
            let (width, height) = (width.exp() * stride, height.exp() * stride);
            let face = Face {
                bounds: Bounds {
                    x: (left + x) * stride - width / 2.0,
                    y: (top + y) * stride - height / 2.0,
                    width,
                    height,
                },
                eyes: Point {
                    x: (left + f32::midpoint(x1, x2)) * stride,
                    y: (top + f32::midpoint(y1, y2)) * stride,
                },
            };
            Detection { face, score }
        })
        .collect()
}

/// The faces among `detections`, each once, and the largest first.
fn merge(mut detections: Vec<Detection>) -> Vec<Face> {
    detections.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut faces: Vec<Face> = Vec::new();
    for Detection { face, .. } in detections {
        let is_new = faces.iter().all(|better| {
            let shared = better.bounds.shared_area(&face.bounds);
            let covered = better.bounds.area() + face.bounds.area() - shared;
            shared <= MAX_OVERLAP * covered && shared <= MAX_INSIDE * face.bounds.area()
        });
        if is_new {
            faces.push(face);
        }
    }
    faces.sort_by(|a, b| b.bounds.area().total_cmp(&a.bounds.area()));
    faces
}

impl Bounds {
    const fn area(&self) -> f32 {
        self.width * self.height
    }

    fn shared_area(&self, other: &Self) -> f32 {
        let width = (self.x + self.width).min(other.x + other.width) - self.x.max(other.x);
        let height = (self.y + self.height).min(other.y + other.height) - self.y.max(other.y);
        width.max(0.0) * height.max(0.0)
    }
}

/// `image` as the model takes it: a plane each for blue, green and red, with
/// values from 0 to 255, and zeros on the right and at the bottom.
fn model_input(image: &RgbImage) -> NdTensor<f32, 4> {
    let (width, height) = image.dimensions();
    let [padded_width, padded_height] =
        [width, height].map(|side| side.next_multiple_of(INPUT_BLOCK) as usize);
    let mut input = NdTensor::zeros([1, 3, padded_height, padded_width]);
    for (x, y, pixel) in image.enumerate_pixels() {
        for (plane, value) in pixel.0.into_iter().rev().enumerate() {
            input[[0, plane, y as usize, x as usize]] = f32::from(value);
        }
    }
    input
}

#[expect(
    clippy::cast_precision_loss,
    reason = "the sides of a photo are far below 2^23 pixels"
)]
const fn pixels(side: u32) -> f32 {
    side as f32
}

#[cfg(test)]
mod tests {
    use image::{ImageFormat, Rgb, imageops};
    use sha2::{Digest, Sha256};

    use super::*;
    use crate::thumbnail::tests::{encoded, rotated};

    /// See `tests/fixtures/README.md`.
    const PORTRAIT: &[u8] = include_bytes!("../tests/fixtures/face.jpg");
    /// The point between the eyes of [`PORTRAIT`], read off the photo by eye.
    const PORTRAIT_EYES: Point = Point { x: 0.475, y: 0.220 };

    fn detection(score: f32, x: f32, y: f32, width: f32, height: f32) -> Detection {
        Detection {
            face: face(x, y, width, height),
            score,
        }
    }

    fn face(x: f32, y: f32, width: f32, height: f32) -> Face {
        Face {
            bounds: Bounds {
                x,
                y,
                width,
                height,
            },
            eyes: Point { x, y },
        }
    }

    fn widths(faces: &[Face]) -> Vec<f32> {
        faces.iter().map(|face| face.bounds.width).collect()
    }

    fn assert_close(actual: f32, expected: f32) {
        assert!((actual - expected).abs() < 1e-3, "{actual} for {expected}");
    }

    /// The detections in a 640x640 input where only the cell of stride 8 at row
    /// 10, column 20 has a score.
    fn decode_one_cell(class: f32, objectness: f32) -> Vec<Detection> {
        let cell = 10 * 80 + 20;
        let mut outputs = [1, 1, 4, 10].map(|values| vec![0.0; 80 * 80 * values]);
        outputs[0][cell] = class;
        outputs[1][cell] = objectness;
        outputs[2][cell * 4..][..4].copy_from_slice(&[0.5, 0.5, 4_f32.ln(), 2_f32.ln()]);
        outputs[3][cell * 10..][..4].copy_from_slice(&[0.25, 0.25, 0.75, 0.25]);
        decode_cells(
            &CellOutputs {
                stride: 8,
                class: &outputs[0],
                objectness: &outputs[1],
                boxes: &outputs[2],
                landmarks: &outputs[3],
            },
            640,
        )
    }

    #[test]
    fn embedded_model_is_the_published_one_and_loads() {
        assert_eq!(
            hex::encode(Sha256::digest(MODEL_FILE)),
            "ebafce4e3c118d6554634be5c27ab333b4c047a9a8c3faf1d7cf93101c22f0f0"
        );
        LazyLock::force(&DETECTOR);
    }

    #[test]
    fn a_cell_is_decoded_to_its_box_and_eyes() {
        let detections = decode_one_cell(0.81, 1.0);
        let [Detection { face, score }] = detections.as_slice() else {
            panic!("{} detections", detections.len());
        };
        assert_close(*score, 0.9);
        assert_close(face.bounds.x, 148.0);
        assert_close(face.bounds.y, 76.0);
        assert_close(face.bounds.width, 32.0);
        assert_close(face.bounds.height, 16.0);
        assert_close(face.eyes.x, 164.0);
        assert_close(face.eyes.y, 82.0);
    }

    #[test]
    fn a_cell_below_the_score_is_dropped() {
        assert_eq!(decode_one_cell(0.64, 0.81).len(), 0, "score of 0.72");
        assert_eq!(decode_one_cell(0.75, 0.75).len(), 1, "score of 0.75");
    }

    #[test]
    fn overlapping_boxes_leave_the_one_with_the_higher_score() {
        // 200 of 400 are shared, and only half of the worse one is inside the
        // better one. Then 100 of 500.
        let half = vec![
            detection(0.8, 0.0, 0.0, 40.0, 10.0),
            detection(0.9, 0.0, 0.0, 20.0, 10.0),
        ];
        assert_eq!(merge(half), [face(0.0, 0.0, 20.0, 10.0)]);
        let fifth = vec![
            detection(0.9, 0.0, 0.0, 30.0, 10.0),
            detection(0.8, 20.0, 0.0, 30.0, 10.0),
        ];
        assert_eq!(merge(fifth).len(), 2);
    }

    #[test]
    fn a_box_mostly_inside_a_better_one_is_dropped() {
        // 70 of the small one's 100 are inside, and 70 / 700 is the overlap.
        let large = || detection(0.9, 0.0, 0.0, 67.0, 10.0);
        let mostly = merge(vec![detection(0.8, 60.0, 0.0, 10.0, 10.0), large()]);
        assert_eq!(widths(&mostly), [67.0]);
        let half = merge(vec![detection(0.8, 62.0, 0.0, 10.0, 10.0), large()]);
        assert_eq!(widths(&half), [67.0, 10.0]);
    }

    #[test]
    fn a_wide_face_is_kept_from_the_coarse_pass_only() {
        // The same face in a photo of 1600 pixels.
        let fine = detection(0.9, 400.0, 400.0, 320.0, 400.0);
        let coarse = detection(0.8, 160.0, 160.0, 128.0, 160.0);
        assert!(!FINE.keeps(&fine));
        assert!(COARSE.keeps(&coarse));
    }

    #[test]
    fn faces_are_ordered_by_area() {
        let faces = merge(vec![
            detection(0.9, 0.0, 0.0, 20.0, 20.0),
            detection(0.8, 100.0, 0.0, 30.0, 30.0),
            detection(0.95, 200.0, 0.0, 10.0, 10.0),
        ]);
        assert_eq!(widths(&faces), [30.0, 20.0, 10.0]);
    }

    #[test]
    fn model_input_is_padded_planes_of_blue_green_and_red() {
        let mut image = RgbImage::from_pixel(100, 70, Rgb([1, 2, 3]));
        image.put_pixel(40, 30, Rgb([255, 0, 0]));
        let input = model_input(&image);
        assert_eq!(input.shape(), [1, 3, 96, 128]);
        let pixel = |x: usize, y: usize| [0, 1, 2].map(|plane| input[[0, plane, y, x]]);
        assert_eq!(pixel(40, 30), [0.0, 0.0, 255.0]);
        assert_eq!(pixel(99, 69), [3.0, 2.0, 1.0]);
        assert_eq!(pixel(100, 69), [0.0; 3]);
        assert_eq!(pixel(99, 70), [0.0; 3]);
    }

    fn assert_is_portrait(preview: &[u8]) {
        let found = detect(preview).expect("detect faces");
        assert_eq!(
            found.photo_size,
            PhotoSize {
                width: 640,
                height: 800
            }
        );
        let [Face { bounds, eyes }] = found.faces.as_slice() else {
            panic!("{found:?}");
        };
        let distance = f32::hypot(
            (eyes.x - PORTRAIT_EYES.x) * 640.0,
            (eyes.y - PORTRAIT_EYES.y) * 800.0,
        );
        assert!(distance < 0.02 * 800.0, "{eyes:?}");
        assert!((bounds.x..bounds.x + bounds.width).contains(&eyes.x));
        assert!((bounds.y..bounds.y + bounds.height).contains(&eyes.y));
    }

    #[test]
    fn the_face_of_a_portrait_is_found() {
        assert_is_portrait(PORTRAIT);
    }

    #[test]
    fn a_photo_stored_sideways_is_searched_as_it_is_displayed() {
        let portrait = image::load_from_memory(PORTRAIT)
            .expect("decode fixture")
            .into_rgb8();
        let stored = imageops::rotate270(&portrait);
        assert_eq!(stored.dimensions(), (800, 640));
        assert_is_portrait(&rotated(&encoded(&stored.into(), ImageFormat::Jpeg)));
    }

    #[test]
    fn a_face_that_fills_the_photo_is_found() {
        let portrait = image::load_from_memory(PORTRAIT).expect("decode fixture");
        let head = portrait.crop_imm(184, 50, 240, 300).resize_exact(
            1280,
            1600,
            imageops::FilterType::Triangle,
        );
        let found = detect(&encoded(&head, ImageFormat::Jpeg)).expect("detect faces");
        let [Face { bounds, eyes }] = found.faces.as_slice() else {
            panic!("{found:?}");
        };
        assert!(bounds.width * 1280.0 > FINE.max_face_width, "{bounds:?}");
        assert!((eyes.x - (304.0 - 184.0) / 240.0).abs() < 0.05, "{eyes:?}");
        assert!((eyes.y - (176.0 - 50.0) / 300.0).abs() < 0.05, "{eyes:?}");
    }

    /// Too small for the pass for large faces.
    #[test]
    fn a_small_face_is_found() {
        let portrait = image::load_from_memory(PORTRAIT).expect("decode fixture");
        let small = portrait.resize_exact(96, 120, imageops::FilterType::Triangle);
        let mut photo = RgbImage::from_pixel(1600, 1600, Rgb([128; 3]));
        imageops::replace(&mut photo, &small.into_rgb8(), 1000, 600);
        let found = detect(&encoded(&photo.into(), ImageFormat::Jpeg)).expect("detect faces");
        let [Face { eyes, .. }] = found.faces.as_slice() else {
            panic!("{found:?}");
        };
        assert!((eyes.x * 1600.0 - 1045.6).abs() < 8.0, "{eyes:?}");
        assert!((eyes.y * 1600.0 - 626.4).abs() < 8.0, "{eyes:?}");
    }

    #[test]
    fn the_face_is_found_in_a_png() {
        let portrait = image::load_from_memory(PORTRAIT).expect("decode fixture");
        assert_is_portrait(&encoded(&portrait, ImageFormat::Png));
    }

    #[test]
    fn a_photo_without_a_face_has_none() {
        for side in [200, 16] {
            let grey = RgbImage::from_pixel(side, side, Rgb([128; 3]));
            let found = detect(&encoded(&grey.into(), ImageFormat::Jpeg)).expect("detect faces");
            assert_eq!(found.faces, []);
        }
    }

    #[test]
    fn a_truncated_photo_is_a_decode_error() {
        let error = detect(&PORTRAIT[..40_000]).expect_err("decode part of a photo");
        assert!(matches!(error, Error::Decode(_)));
        assert!(error.to_string().contains("cannot decode"), "{error}");
    }

    const LANDSCAPE: PhotoSize = PhotoSize {
        width: 6000,
        height: 4000,
    };

    /// Faces of a landscape photo, each given by the position of its eyes from the
    /// center and its width, in units of the longer side.
    fn landscape(faces: &[(f32, f32, f32)]) -> Faces {
        let faces = faces
            .iter()
            .map(|&(x, y, width)| Face {
                bounds: Bounds {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height: width * 1.5,
                },
                eyes: Point {
                    x: 0.5 + x,
                    y: 0.5 + y * 1.5,
                },
            })
            .collect();
        Faces {
            faces,
            photo_size: LANDSCAPE,
        }
    }

    fn matched(
        reference: &[(f32, f32, f32)],
        candidates: &[(f32, f32, f32)],
        gap: Gap,
    ) -> Option<usize> {
        find_match(
            &landscape(reference).reference(0),
            &landscape(candidates),
            gap,
        )
    }

    #[test]
    fn the_same_person_is_matched_next_to_a_larger_face() {
        let candidates = [(0.10, -0.10, 0.08), (-0.18, -0.09, 0.05)];
        assert_eq!(
            matched(&[(-0.20, -0.10, 0.05)], &candidates, Gap::QuickSuccession),
            Some(1)
        );
    }

    #[test]
    fn a_face_is_matched_within_the_limits_in_quick_succession() {
        for (candidate, expected) in [
            ((0.0, 0.0, 0.065), Some(0)),
            ((0.14, 0.0, 0.05), Some(0)),
            ((0.16, 0.0, 0.05), None),
            ((0.0, 0.0, 0.09), Some(0)),
            ((0.0, 0.0, 0.11), None),
            ((0.0, 0.0, 0.026), Some(0)),
            ((0.0, 0.0, 0.024), None),
        ] {
            assert_eq!(
                matched(&[(0.0, 0.0, 0.05)], &[candidate], Gap::QuickSuccession),
                expected,
                "{candidate:?}"
            );
        }
    }

    #[test]
    fn the_nearest_face_in_position_and_size_is_matched() {
        for candidates in [
            [(0.10, 0.0, 0.05), (0.05, 0.0, 0.05)],
            [(0.05, 0.0, 0.07), (0.05, 0.0, 0.05)],
        ] {
            assert_eq!(
                matched(&[(0.0, 0.0, 0.05)], &candidates, Gap::QuickSuccession),
                Some(1),
                "{candidates:?}"
            );
        }
    }

    #[test]
    fn after_a_longer_gap_any_face_is_matched() {
        assert_eq!(
            matched(&[(-0.25, 0.0, 0.05)], &[(0.25, 0.0, 0.15)], Gap::Longer),
            Some(0)
        );
    }

    #[test]
    fn a_neighbor_is_not_matched_when_the_person_is_missed() {
        let photo = [(0.0, 0.0, 0.05), (0.10, 0.0, 0.05)];
        assert_eq!(matched(&photo, &photo[1..], Gap::QuickSuccession), None);
    }

    #[test]
    fn positions_compare_between_a_landscape_and_a_portrait_photo() {
        // Eyes at (3000, 1000) of 6000x4000, then at (2000, 2000) of 4000x6000,
        // where a face as wide takes a larger part of the width.
        let mut reference = landscape(&[(0.0, 0.0, 0.02)]);
        reference.faces[0].eyes = Point { x: 0.5, y: 0.25 };
        let mut candidate = landscape(&[(0.0, 0.0, 0.03)]);
        candidate.faces[0].eyes = Point {
            x: 0.5,
            y: 1.0 / 3.0,
        };
        candidate.photo_size = PhotoSize {
            width: 4000,
            height: 6000,
        };
        let cost = Placed::of(&reference.faces[0], reference.photo_size)
            .cost_to(&Placed::of(&candidate.faces[0], candidate.photo_size));
        assert_close(cost, 0.0);
    }

    #[test]
    fn no_face_is_matched_among_none() {
        for gap in [Gap::QuickSuccession, Gap::Longer] {
            assert_eq!(matched(&[(0.0, 0.0, 0.05)], &[], gap), None);
        }
    }
}
