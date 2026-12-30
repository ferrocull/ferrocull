//! What the zoom of a pane does: which face it follows, and where that puts the
//! photo.

use ferrocull_core::faces::{Face, Faces, Gap, PhotoSize, Reference, find_match};
use iced::{Point, Vector};

use crate::widgets::{Event, ViewState};

/// What the search for faces in a photo gave.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Detected {
    Found(Faces),
    Failed,
}

/// The zoom of one pane.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) enum Pane {
    #[default]
    Fitted,
    /// To be zoomed once the faces of the photo are known, and fitted until then.
    Waiting,
    /// Zoomed on a place of the photo.
    Free(ViewState),
    /// Zoomed on a person.
    Following(Following),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Following {
    view: ViewState,
    /// How far the user dragged the view from the eyes, in units of the longer
    /// side of the photo: the same distance in a portrait and a landscape photo.
    drag: Vector,
    /// The face last seen of the person, in whichever photo that was. `None` for
    /// whoever has the largest face.
    person: Option<Reference>,
    placement: Placement,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Placement {
    /// The faces of the photo are not known yet.
    Pending,
    /// On the face of the person, in the photo shown.
    OnEyes,
    Lost(Lost),
}

/// Why a view that follows a person is not on a face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lost {
    NoFace,
    /// The photo has faces, and none is the person's.
    NotFound,
    DetectionFailed,
}

impl Pane {
    /// How to draw the photo, or `None` while its place is not known.
    pub(crate) fn view(&self) -> Option<ViewState> {
        match self {
            Self::Fitted | Self::Waiting => Some(ViewState::new()),
            Self::Free(view) => Some(*view),
            Self::Following(following) => match following.placement {
                Placement::Pending => None,
                Placement::OnEyes | Placement::Lost(_) => Some(following.view),
            },
        }
    }

    /// Why the view is not on the face it follows, if it follows one.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the note that says so comes in a later change")
    )]
    pub(crate) fn lost(&self) -> Option<Lost> {
        match self {
            Self::Following(Following {
                placement: Placement::Lost(lost),
                ..
            }) => Some(*lost),
            _ => None,
        }
    }

    /// Zoom to the eyes, or back to the fitted photo.
    pub(crate) fn toggle(&mut self, detected: Option<&Detected>) {
        *self = match self {
            Self::Fitted => Self::Waiting,
            Self::Waiting | Self::Free(_) | Self::Following(_) => Self::Fitted,
        };
        self.settle(detected);
    }

    /// Apply a wheel step or a drag.
    pub(crate) fn apply(&mut self, event: Event) {
        let view = match self {
            Self::Fitted | Self::Waiting => ViewState::new(),
            Self::Free(view) => *view,
            Self::Following(following) => following.view,
        }
        .after(event);
        match self {
            // A drag does nothing to a fitted photo, and does not end the wait.
            Self::Fitted | Self::Waiting if view.is_fitted() => {}
            _ if view.is_fitted() => *self = Self::Fitted,
            Self::Following(following) => following.move_to(view),
            Self::Fitted | Self::Waiting | Self::Free(_) => *self = Self::Free(view),
        }
    }

    /// Go to the next face, from the largest to the smallest and around.
    pub(crate) fn next_face(&mut self, detected: Option<&Detected>) {
        match self {
            Self::Fitted | Self::Waiting => {}
            Self::Free(view) => {
                if detected.is_some() {
                    *self = Self::Following(Following::at(*view));
                    self.settle(detected);
                }
            }
            Self::Following(following) => {
                let Some(Detected::Found(found)) = detected else {
                    return;
                };
                let next = match (following.placement, &following.person) {
                    (Placement::OnEyes, Some(person)) => found
                        .faces
                        .iter()
                        .position(|face| *face == person.face)
                        .map_or(0, |index| (index + 1) % found.faces.len()),
                    (Placement::Lost(_), _) if !found.faces.is_empty() => 0,
                    _ => return,
                };
                following.drag = Vector::ZERO;
                following.place(found, next);
            }
        }
    }

    /// Show another photo, taken `in_quick_succession` with the one shown or not.
    pub(crate) fn step(&mut self, in_quick_succession: bool, detected: Option<&Detected>) {
        if let Self::Following(following) = self {
            following.placement = Placement::Pending;
            if !in_quick_succession {
                following.person = None;
                following.drag = Vector::ZERO;
            }
        }
        self.settle(detected);
    }

    /// Put a view that waits for the faces of the photo on one of them, once they
    /// are known.
    pub(crate) fn settle(&mut self, detected: Option<&Detected>) {
        let Some(detected) = detected else {
            return;
        };
        if matches!(self, Self::Waiting) {
            *self = Self::Following(Following::at(ViewState::zoomed()));
        }
        if let Self::Following(following) = self
            && following.placement == Placement::Pending
        {
            following.settle(detected);
        }
    }
}

impl Following {
    /// On nobody yet, with the photo where `view` has it.
    const fn at(view: ViewState) -> Self {
        Self {
            view,
            drag: Vector::ZERO,
            person: None,
            placement: Placement::Pending,
        }
    }

    fn settle(&mut self, detected: &Detected) {
        let found = match detected {
            Detected::Found(found) if found.faces.is_empty() => {
                self.placement = Placement::Lost(Lost::NoFace);
                return;
            }
            Detected::Found(found) => found,
            Detected::Failed => {
                self.placement = Placement::Lost(Lost::DetectionFailed);
                return;
            }
        };
        let index = self.person.as_ref().map_or(Some(0), |person| {
            find_match(person, found, Gap::QuickSuccession)
        });
        match index {
            Some(index) => self.place(found, index),
            None => self.placement = Placement::Lost(Lost::NotFound),
        }
    }

    /// Follow the face at `index`, at the kept drag from its eyes.
    fn place(&mut self, found: &Faces, index: usize) {
        let person = found.reference(index);
        self.view = self
            .view
            .centered(eyes(&person.face) + from_longer_side(self.drag, person.photo_size));
        self.person = Some(person);
        self.placement = Placement::OnEyes;
    }

    /// Take the view that a wheel step or a drag gave. Its distance from the eyes
    /// is kept for the next photos.
    fn move_to(&mut self, view: ViewState) {
        self.view = view;
        if let (Placement::OnEyes, Some(person)) = (self.placement, &self.person) {
            self.drag = in_longer_side(view.center - eyes(&person.face), person.photo_size);
        }
    }
}

const fn eyes(face: &Face) -> Point {
    Point::new(face.eyes.x, face.eyes.y)
}

/// The sides of a photo in units of its longer side.
#[expect(
    clippy::cast_precision_loss,
    reason = "the sides of a photo are far below 2^23 pixels"
)]
fn sides(photo: PhotoSize) -> Vector {
    let longer = photo.width.max(photo.height) as f32;
    Vector::new(photo.width as f32 / longer, photo.height as f32 / longer)
}

/// A distance in units of the longer side, from one in fractions of the photo.
fn in_longer_side(distance: Vector, photo: PhotoSize) -> Vector {
    let sides = sides(photo);
    Vector::new(distance.x * sides.x, distance.y * sides.y)
}

/// The inverse of [`in_longer_side`].
fn from_longer_side(distance: Vector, photo: PhotoSize) -> Vector {
    let sides = sides(photo);
    Vector::new(distance.x / sides.x, distance.y / sides.y)
}

#[cfg(test)]
pub(crate) mod tests {
    use ferrocull_core::faces::{self, Bounds};

    use super::*;
    use crate::widgets::viewer::Direction;

    /// The faces of a 6000x4000 photo, each given by its eyes and its width.
    pub(crate) fn found(faces: &[(f32, f32, f32)]) -> Detected {
        found_in((6000, 4000), faces)
    }

    fn found_in(photo_size: (u32, u32), faces: &[(f32, f32, f32)]) -> Detected {
        let faces = faces
            .iter()
            .map(|&(x, y, width)| Face {
                bounds: Bounds {
                    x: x - width / 2.0,
                    y: y - width / 2.0,
                    width,
                    height: width * 1.5,
                },
                eyes: faces::Point { x, y },
            })
            .collect();
        Detected::Found(Faces {
            faces,
            photo_size: PhotoSize {
                width: photo_size.0,
                height: photo_size.1,
            },
        })
    }

    pub(crate) fn drag(x: f32, y: f32) -> Event {
        Event::Panned {
            movement: Vector::new(x, y),
        }
    }

    pub(crate) const fn wheel(direction: Direction) -> Event {
        Event::Zoomed {
            direction,
            cursor: Vector::ZERO,
        }
    }

    /// Scale and centre of what `pane` draws.
    #[track_caller]
    pub(crate) fn assert_view(pane: &Pane, scale: f32, x: f32, y: f32) {
        let view = pane.view().expect("a placed photo");
        let off = [view.scale - scale, view.center.x - x, view.center.y - y];
        assert!(
            off.iter().all(|off| off.abs() < 1e-4),
            "{view:?} for {scale} at ({x}, {y})"
        );
    }

    /// A pane zoomed with `Z` on a photo with `detected`.
    fn zoomed_on(detected: &Detected) -> Pane {
        let mut pane = Pane::default();
        pane.toggle(Some(detected));
        pane
    }

    #[test]
    fn the_zoom_waits_for_the_faces() {
        let mut pane = Pane::default();
        pane.toggle(None);
        assert_view(&pane, 1.0, 0.5, 0.5);
        pane.settle(Some(&found(&[(0.3, 0.4, 0.1)])));
        assert_view(&pane, 4.0, 0.3, 0.4);
    }

    #[test]
    fn the_zoom_opens_on_the_largest_face_each_time() {
        let faces = found(&[(0.3, 0.4, 0.1), (0.7, 0.4, 0.05)]);
        let mut pane = zoomed_on(&faces);
        assert_view(&pane, 4.0, 0.3, 0.4);
        pane.apply(drag(0.1, 0.1));
        pane.toggle(Some(&faces));
        assert_view(&pane, 1.0, 0.5, 0.5);
        pane.toggle(Some(&faces));
        assert_view(&pane, 4.0, 0.3, 0.4);
    }

    #[test]
    fn a_wait_can_be_ended() {
        let faces = found(&[(0.3, 0.4, 0.1)]);
        let mut toggled = Pane::Waiting;
        toggled.toggle(None);
        toggled.settle(Some(&faces));
        assert_eq!(toggled, Pane::Fitted);

        let mut wheeled = Pane::Waiting;
        wheeled.apply(drag(0.1, 0.1));
        assert_eq!(wheeled, Pane::Waiting, "a drag does not end it");
        wheeled.apply(wheel(Direction::In));
        wheeled.settle(Some(&faces));
        assert_view(&wheeled, 1.25, 0.5, 0.5);
    }

    #[test]
    fn a_wait_ends_on_the_next_photo_when_its_faces_are_known() {
        let mut pane = Pane::Waiting;
        pane.step(true, Some(&found(&[(0.3, 0.4, 0.1), (0.7, 0.4, 0.05)])));
        assert_view(&pane, 4.0, 0.3, 0.4);
    }

    #[test]
    fn a_step_in_quick_succession_stays_on_the_person() {
        let mut pane = zoomed_on(&found(&[(0.3, 0.4, 0.05)]));
        pane.step(true, Some(&found(&[(0.7, 0.5, 0.09), (0.32, 0.41, 0.05)])));
        assert_view(&pane, 4.0, 0.32, 0.41);
    }

    #[test]
    fn a_later_photo_starts_again_on_the_largest_face() {
        let faces = found(&[(0.3, 0.4, 0.1), (0.7, 0.4, 0.05)]);
        let mut pane = zoomed_on(&faces);
        pane.next_face(Some(&faces));
        assert_view(&pane, 4.0, 0.7, 0.4);
        pane.apply(drag(0.05, 0.05));
        pane.step(false, Some(&faces));
        assert_view(&pane, 4.0, 0.3, 0.4);
    }

    #[test]
    fn a_larger_face_keeps_the_zoom_level() {
        let mut pane = zoomed_on(&found(&[(0.3, 0.4, 0.1)]));
        pane.step(true, Some(&found(&[(0.3, 0.4, 0.13)])));
        assert_view(&pane, 4.0, 0.3, 0.4);
    }

    #[test]
    fn a_photo_without_a_face_keeps_the_place_until_the_person_is_back() {
        let mut pane = zoomed_on(&found(&[(0.3, 0.4, 0.1)]));
        pane.step(true, Some(&found(&[])));
        assert_view(&pane, 4.0, 0.3, 0.4);
        assert_eq!(pane.lost(), Some(Lost::NoFace));
        pane.step(true, Some(&found(&[(0.35, 0.4, 0.1)])));
        assert_view(&pane, 4.0, 0.35, 0.4);
        assert_eq!(pane.lost(), None);
    }

    #[test]
    fn a_drag_holds_on_the_next_photos() {
        let none = found(&[]);
        let mut pane = zoomed_on(&found(&[(0.3, 0.4, 0.1)]));
        pane.apply(drag(0.0, 0.1));
        for _ in 0..3 {
            pane.step(true, Some(&none));
        }
        pane.step(true, Some(&found(&[(0.35, 0.45, 0.1)])));
        assert_view(&pane, 4.0, 0.35, 0.55);
    }

    #[test]
    fn a_drag_is_as_long_in_a_portrait_photo() {
        let mut pane = zoomed_on(&found(&[(0.5, 0.5, 0.1)]));
        // 600 pixels to the right and 400 down.
        pane.apply(drag(0.1, 0.1));
        pane.step(true, Some(&found_in((4000, 6000), &[(0.5, 0.5, 0.15)])));
        assert_view(&pane, 4.0, 0.65, 0.5 + 400.0 / 6000.0);
    }

    #[test]
    fn a_person_is_not_passed_on_through_a_photo_that_was_not_searched_yet() {
        let mut pane = zoomed_on(&found(&[(0.3, 0.4, 0.05)]));
        pane.step(false, None);
        pane.step(true, Some(&found(&[(0.7, 0.5, 0.09), (0.3, 0.4, 0.05)])));
        assert_view(&pane, 4.0, 0.7, 0.5);
    }

    #[test]
    fn a_drag_without_the_person_does_not_change_the_kept_one() {
        let mut pane = zoomed_on(&found(&[(0.3, 0.4, 0.1)]));
        pane.apply(drag(0.1, 0.0));
        pane.step(true, Some(&found(&[])));
        pane.apply(drag(0.2, 0.2));
        assert_view(&pane, 4.0, 0.6, 0.6);
        pane.step(true, Some(&found(&[(0.3, 0.4, 0.1)])));
        assert_view(&pane, 4.0, 0.4, 0.4);
    }

    #[test]
    fn a_photo_is_not_drawn_before_its_place_is_known() {
        let mut pane = zoomed_on(&found(&[(0.3, 0.4, 0.1)]));
        pane.step(true, None);
        assert_eq!(pane.view(), None);
        assert_eq!(pane.lost(), None);
        pane.settle(Some(&found(&[(0.32, 0.4, 0.1)])));
        assert_view(&pane, 4.0, 0.32, 0.4);
    }

    #[test]
    fn a_zoom_without_a_face_opens_on_the_center() {
        for (detected, lost) in [
            (found(&[]), Lost::NoFace),
            (Detected::Failed, Lost::DetectionFailed),
        ] {
            let mut pane = zoomed_on(&detected);
            assert_view(&pane, 4.0, 0.5, 0.5);
            assert_eq!(pane.lost(), Some(lost));
            pane.step(true, Some(&found(&[(0.3, 0.4, 0.1), (0.7, 0.4, 0.05)])));
            assert_view(&pane, 4.0, 0.3, 0.4);
        }
    }

    #[test]
    fn the_next_face_goes_around_without_the_drag() {
        let faces = found(&[(0.2, 0.4, 0.1), (0.5, 0.4, 0.08), (0.8, 0.4, 0.05)]);
        let mut pane = zoomed_on(&faces);
        for x in [0.5, 0.8, 0.2] {
            pane.apply(drag(0.05, 0.05));
            pane.next_face(Some(&faces));
            assert_view(&pane, 4.0, x, 0.4);
        }
    }

    #[test]
    fn the_next_face_needs_a_zoomed_photo() {
        let faces = found(&[(0.3, 0.4, 0.1)]);
        for before in [Pane::Fitted, Pane::Waiting] {
            let mut after = before.clone();
            after.next_face(Some(&faces));
            assert_eq!(after, before);
        }
    }

    #[test]
    fn the_next_face_follows_from_a_free_view_at_its_scale() {
        let mut pane = Pane::Fitted;
        for _ in 0..4 {
            pane.apply(wheel(Direction::In));
        }
        let free = pane.clone();
        pane.next_face(None);
        assert_eq!(pane, free, "the faces are not known yet");
        pane.next_face(Some(&found(&[(0.3, 0.4, 0.1)])));
        assert_view(&pane, 1.25_f32.powi(4), 0.3, 0.4);
    }

    #[test]
    fn the_next_face_is_the_largest_when_the_person_is_not_found() {
        let faces = found(&[(0.9, 0.9, 0.1), (0.8, 0.1, 0.05)]);
        let mut pane = zoomed_on(&found(&[(0.1, 0.1, 0.05)]));
        pane.step(true, Some(&faces));
        assert_view(&pane, 4.0, 0.1, 0.1);
        assert_eq!(pane.lost(), Some(Lost::NotFound));
        pane.next_face(Some(&faces));
        assert_view(&pane, 4.0, 0.9, 0.9);
    }

    #[test]
    fn a_wheel_step_keeps_following() {
        let mut pane = zoomed_on(&found(&[(0.3, 0.4, 0.1)]));
        pane.apply(Event::Zoomed {
            direction: Direction::In,
            cursor: Vector::new(0.4, 0.0),
        });
        // The cursor is over 0.3 + 0.4 / 4, and stays there at 5.
        assert_view(&pane, 5.0, 0.32, 0.4);
        pane.step(true, Some(&found(&[(0.35, 0.4, 0.1)])));
        assert_view(&pane, 5.0, 0.37, 0.4);
    }

    #[test]
    fn a_wheel_step_to_the_fitted_photo_stops_following() {
        let mut pane = zoomed_on(&found(&[(0.3, 0.4, 0.1)]));
        for _ in 0..7 {
            pane.apply(wheel(Direction::Out));
        }
        assert_eq!(pane, Pane::Fitted);
        pane.apply(wheel(Direction::In));
        assert!(matches!(pane, Pane::Free(_)));
    }

    #[test]
    fn a_drag_back_from_the_edge_moves_at_once() {
        let mut pane = zoomed_on(&found(&[(0.5, 0.5, 0.1)]));
        pane.apply(drag(0.0, 0.2));
        pane.step(true, Some(&found(&[(0.5, 0.95, 0.1)])));
        assert_view(&pane, 4.0, 0.5, 1.0);
        pane.apply(drag(0.0, -0.02));
        assert_view(&pane, 4.0, 0.5, 0.98);
    }
}
