//! What the background check knows of the sharpness of each photo, and the marks
//! that follow from it.
//!
//! Every index is one into the items of [`MediaView`](crate::media_view::MediaView).

use std::{
    collections::{BTreeSet, HashMap},
    io, iter,
    path::{Path, PathBuf},
};

use ferrocull_core::{
    FileCategory, faces,
    media::Item,
    sharpness::{self, Measurement, Score},
    thumbnail,
};
use tokio::task::JoinError;

/// Why a photo could not be measured.
#[derive(Debug, thiserror::Error)]
pub(crate) enum MeasureError {
    #[error("cannot look up {}: {source}", path.display())]
    Lookup { path: PathBuf, source: io::Error },
    #[error("cannot read a preview: {0}")]
    Preview(#[from] thumbnail::Error),
    #[error("cannot measure the preview: {0}")]
    Measure(#[from] faces::Error),
    #[error("the measurement stopped: {0}")]
    Stopped(#[from] JoinError),
}

/// How far the check of a photo is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Check {
    /// It is not known yet whether a measurement was kept from an earlier check.
    Unknown,
    /// No measurement was kept, so the photo has to be read.
    Missing,
    Measured(Measurement),
    Unreadable,
    /// A video, which has no sharpness to check.
    NotAPhoto,
}

impl Check {
    const fn is_done(&self) -> bool {
        matches!(self, Self::Measured(_) | Self::Unreadable | Self::NotAPhoto)
    }
}

/// What the photographer is told about the sharpness of a photo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Verdict {
    pub(crate) is_blurred: bool,
    /// None outside a burst, while photos of the burst are not checked, and for a
    /// photo that cannot be compared with the others.
    pub(crate) score: Option<Score>,
}

#[derive(Default)]
pub(crate) struct SharpnessIndex {
    checks: Vec<Check>,
    verdicts: Vec<Verdict>,
    bursts: Vec<Vec<usize>>,
    /// The burst of each photo that is in one, as an index into `bursts`.
    burst_of: HashMap<usize, usize>,
    /// The RAW that a JPEG was taken with. Only the RAW is checked, and what is
    /// found holds for both.
    raw_of: HashMap<usize, usize>,
}

impl SharpnessIndex {
    /// Add the item that comes after those already here.
    pub(crate) fn push(&mut self, item: &Item) {
        self.checks.push(match item.media_type {
            FileCategory::Photo | FileCategory::Raw => Check::Unknown,
            FileCategory::Video | FileCategory::Sidecar => Check::NotAPhoto,
        });
        self.verdicts.push(Verdict::default());
    }

    pub(crate) fn verdict(&self, idx: usize) -> Verdict {
        self.verdicts[self.judged(idx)]
    }

    pub(crate) fn check(&self, idx: usize) -> &Check {
        &self.checks[idx]
    }

    /// Whether the check still has something to find out about `idx` itself. A JPEG
    /// next to its RAW has nothing of its own.
    pub(crate) fn is_unfinished(&self, idx: usize) -> bool {
        self.judged(idx) == idx && !self.checks[idx].is_done()
    }

    /// The photos on which the marks of `idx` depend, the one that decides on its
    /// own first, then those of its burst. The first one comes twice in a burst.
    pub(crate) fn deciding_on(&self, idx: usize) -> impl Iterator<Item = usize> {
        let judged = self.judged(idx);
        let burst = self
            .burst_of
            .get(&judged)
            .map_or(&[][..], |&burst| &self.bursts[burst]);
        iter::once(judged).chain(burst.iter().copied())
    }

    /// The burst that decides on the marks of `idx`, as a number that stays the same
    /// until the next [`Self::regroup`].
    pub(crate) fn burst(&self, idx: usize) -> Option<usize> {
        self.burst_of.get(&self.judged(idx)).copied()
    }

    fn judged(&self, idx: usize) -> usize {
        self.raw_of.get(&idx).copied().unwrap_or(idx)
    }

    /// Record how far the check of `idx` is. Returns the photos whose verdict
    /// changed, which leaves out the JPEGs next to them.
    pub(crate) fn record(&mut self, idx: usize, check: Check) -> Vec<usize> {
        self.checks[idx] = check;
        let burst = self.burst_of.get(&idx).map(|&burst| &self.bursts[burst]);
        let photos = burst.cloned().unwrap_or_else(|| vec![idx]);
        self.settle(&photos)
    }

    /// Form the bursts of `items` again after some were added. Returns the photos
    /// whose verdict changed, as [`Self::record`] does.
    pub(crate) fn regroup(
        &mut self,
        items: &[Item],
        index_of: impl Fn(&Path) -> Option<usize>,
    ) -> Vec<usize> {
        let raw_of: HashMap<usize, usize> = items
            .iter()
            .enumerate()
            .filter_map(|(raw, item)| Some((index_of(item.jpeg_pair.as_ref()?)?, raw)))
            .collect();
        let bursts = sharpness::bursts(items);
        let burst_of: HashMap<usize, usize> = bursts
            .iter()
            .enumerate()
            .flat_map(|(burst, photos)| photos.iter().map(move |&photo| (photo, burst)))
            .collect();

        let is_kept = |photos: &Vec<usize>| {
            let before = self.burst_of.get(&photos[0]);
            before.is_some_and(|&burst| self.bursts[burst] == *photos)
        };
        let formed: Vec<Vec<usize>> = bursts.iter().filter(|b| !is_kept(b)).cloned().collect();
        let left: Vec<usize> = self
            .burst_of
            .keys()
            .copied()
            .filter(|photo| !burst_of.contains_key(photo))
            .collect();
        // A JPEG that found its RAW shows the marks of that one from now on.
        let mut changed: BTreeSet<usize> = raw_of
            .iter()
            .filter(|(jpeg, raw)| self.verdict(**jpeg) != self.verdicts[**raw])
            .map(|(&jpeg, _)| jpeg)
            .collect();

        self.bursts = bursts;
        self.burst_of = burst_of;
        self.raw_of = raw_of;
        for photos in formed {
            changed.extend(self.settle(&photos));
        }
        for photo in left {
            changed.extend(self.settle(&[photo]));
        }
        changed.into_iter().collect()
    }

    /// Judge the photos of a whole burst, or one outside any, and return those whose
    /// verdict changed.
    fn settle(&mut self, photos: &[usize]) -> Vec<usize> {
        let verdicts = self.judge(photos);
        photos
            .iter()
            .zip(verdicts)
            .filter_map(|(&photo, verdict)| {
                let before = std::mem::replace(&mut self.verdicts[photo], verdict);
                (before != verdict).then_some(photo)
            })
            .collect()
    }

    fn judge(&self, photos: &[usize]) -> Vec<Verdict> {
        let measurements: Vec<Option<&Measurement>> = photos
            .iter()
            .map(|&photo| match &self.checks[photo] {
                Check::Measured(measurement) => Some(measurement),
                Check::Unknown | Check::Missing | Check::Unreadable | Check::NotAPhoto => None,
            })
            .collect();
        // A photo that is not checked yet can be the sharpest one.
        let mut scores = if photos.iter().all(|&photo| self.checks[photo].is_done()) {
            let measured: Vec<&Measurement> = measurements.iter().copied().flatten().collect();
            sharpness::compare(&measured).into_iter()
        } else {
            Vec::new().into_iter()
        };
        measurements
            .into_iter()
            .map(|measurement| {
                let Some(measurement) = measurement else {
                    return Verdict::default();
                };
                let score = scores.next().flatten();
                Verdict {
                    is_blurred: measurement.is_blurred()
                        || score.is_some_and(Score::is_clearly_softer),
                    score,
                }
            })
            .collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::{Path, PathBuf};

    use ferrocull_core::{
        FileCategory,
        faces::PhotoSize,
        media::{CaptureSettings, CaptureTime, Item},
        sharpness::{Measurement, Reading, Score},
    };
    use jiff::Timestamp;

    use super::{Check, SharpnessIndex, Verdict};

    fn photo(name: &str, second: i64) -> Item {
        Item {
            path: PathBuf::from(format!("/src/{name}")),
            size: 0,
            media_type: FileCategory::Raw,
            capture_time: CaptureTime::new(Timestamp::from_second(second).unwrap(), 0),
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

    fn regroup(index: &mut SharpnessIndex, items: &[Item]) -> Vec<usize> {
        index.regroup(items, |path: &Path| {
            items.iter().position(|item| item.path == path)
        })
    }

    fn index_of(items: &[Item]) -> SharpnessIndex {
        let mut index = SharpnessIndex::default();
        for item in items {
            index.push(item);
        }
        regroup(&mut index, items);
        index
    }

    /// A photo that is not blurred by itself, with edges of this contrast.
    pub(crate) fn sharp(contrast: f32) -> Check {
        Check::Measured(Measurement {
            photo: Some(Reading {
                detail: 0.9,
                contrast,
            }),
            faces: Vec::new(),
            photo_size: PhotoSize {
                width: 6000,
                height: 4000,
            },
        })
    }

    /// The verdicts on photos taken at the same time.
    pub(crate) fn verdicts<const N: usize>(checks: [Check; N]) -> [Verdict; N] {
        let photos: [Item; N] = std::array::from_fn(|idx| photo(&idx.to_string(), 0));
        let mut index = index_of(&photos);
        for (idx, check) in checks.into_iter().enumerate() {
            index.record(idx, check);
        }
        std::array::from_fn(|idx| index.verdict(idx))
    }

    fn percents(index: &SharpnessIndex, photos: usize) -> Vec<Option<u8>> {
        (0..photos)
            .map(|idx| index.verdict(idx).score.map(Score::percent))
            .collect()
    }

    #[test]
    fn a_burst_is_compared_once_all_of_it_is_checked() {
        let burst = [photo("a", 0), photo("b", 0), photo("c", 1)];
        let mut index = index_of(&burst);
        index.record(0, sharp(0.2));
        index.record(1, sharp(0.4));
        assert_eq!(percents(&index, 3), [None; 3]);

        assert_eq!(index.record(2, Check::Unreadable), [0, 1]);
        assert_eq!(percents(&index, 3), [Some(50), Some(100), None]);
        assert!(index.verdict(0).is_blurred);
        assert!(!index.verdict(1).is_blurred);
    }

    #[test]
    fn a_later_scan_that_makes_a_burst_longer_opens_it_again() {
        let mut items = vec![photo("a", 0), photo("b", 0), photo("c", 1)];
        let mut index = index_of(&items);
        for (idx, contrast) in [(0, 0.2), (1, 0.4), (2, 0.4)] {
            index.record(idx, sharp(contrast));
        }
        items.push(photo("d", 1));
        index.push(&items[3]);
        assert_eq!(regroup(&mut index, &items), [0, 1, 2]);
        assert_eq!(percents(&index, 4), [None; 4]);
        assert!(!index.verdict(0).is_blurred);

        index.record(3, sharp(0.8));
        assert_eq!(
            percents(&index, 4),
            [Some(25), Some(50), Some(50), Some(100)]
        );
    }

    #[test]
    fn a_jpeg_shows_what_was_found_of_its_raw() {
        let mut jpeg = photo("a.jpg", 0);
        jpeg.media_type = FileCategory::Photo;
        let mut raw = photo("a.nef", 0);
        raw.jpeg_pair = Some(jpeg.path.clone());
        // The JPEG came first and was checked by itself.
        let mut index = index_of(std::slice::from_ref(&jpeg));
        index.record(0, sharp(0.5));
        index.push(&raw);
        let items = [jpeg, raw];
        regroup(&mut index, &items);
        assert!(!index.is_unfinished(0));
        assert!(index.is_unfinished(1));
        assert_eq!(index.verdict(0), Verdict::default());

        assert_eq!(index.record(1, blurred()), [1]);
        assert!(index.verdict(0).is_blurred);
        assert_eq!(index.deciding_on(0).collect::<Vec<_>>(), [1]);
    }

    /// A photo that is blurred whatever the others are.
    pub(crate) fn blurred() -> Check {
        let Check::Measured(mut measurement) = sharp(0.5) else {
            unreachable!()
        };
        measurement.photo = Some(Reading {
            detail: 0.1,
            contrast: 0.5,
        });
        Check::Measured(measurement)
    }

    #[test]
    fn a_video_is_never_waited_for() {
        let mut video = photo("a.mp4", 0);
        video.media_type = FileCategory::Video;
        assert!(!index_of(&[video]).is_unfinished(0));
    }
}
