//! What the zoom of a pane does: which face it follows, and where that puts the
//! photo.

use ferrocull_core::faces::{Face, Faces, Gap, PhotoSize, Reference, find_match};
use iced::{Point, Vector};

use crate::{
    messages::compare,
    widgets::{Event, ViewState},
};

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
    choice: Choice,
    placement: Placement,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Placement {
    /// The faces of the photo are not known yet.
    Pending,
    /// On the face of the person, in the photo shown.
    OnEyes,
    /// On the largest face for want of the select, to go to the person if it loads.
    StandingIn,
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
                Placement::OnEyes | Placement::StandingIn | Placement::Lost(_) => {
                    Some(following.view)
                }
            },
        }
    }

    /// Why the view is not on the face it follows, if it follows one.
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
        self.start_or_end();
        self.settle(detected);
    }

    fn start_or_end(&mut self) {
        *self = match self {
            Self::Fitted => Self::Waiting,
            Self::Waiting | Self::Free(_) | Self::Following(_) => Self::Fitted,
        };
    }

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
            Self::Free(_) => {
                if detected.is_some() {
                    self.follow_from_here();
                    self.settle(detected);
                }
            }
            Self::Following(following) => {
                let Some(Detected::Found(found)) = detected else {
                    return;
                };
                let next = match (following.placement, following.person_shown()) {
                    (_, Some(person)) => found
                        .faces
                        .iter()
                        .position(|face| *face == person.face)
                        .map(|index| (index + 1) % found.faces.len())
                        .expect("the face followed is not one of the photo's"),
                    (Placement::Lost(_), None) if !found.faces.is_empty() => 0,
                    _ => return,
                };
                following.drag = Vector::ZERO;
                following.place(found, next);
            }
        }
    }

    /// Make a free view follow a face, at its scale.
    fn follow_from_here(&mut self) {
        if let Self::Free(view) = self {
            *self = Self::Following(Following::at(*view));
        }
    }

    /// Show another photo, taken `gap` apart from the one shown.
    pub(crate) fn step(&mut self, gap: Gap, detected: Option<&Detected>) {
        self.look_again();
        if let Self::Following(following) = self
            && gap == Gap::Longer
        {
            following.choice = Choice::Largest;
            following.drag = Vector::ZERO;
        }
        self.settle(detected);
    }

    /// The face followed is to be found again, in this photo or another.
    const fn look_again(&mut self) {
        if let Self::Following(following) = self {
            following.placement = Placement::Pending;
        }
    }

    /// Show the eyes themselves on the next face.
    const fn forget_drag(&mut self) {
        if let Self::Following(following) = self {
            following.drag = Vector::ZERO;
        }
    }

    /// The face the view is on was taken for want of the select.
    fn stand_in(&mut self) {
        if let Self::Following(following) = self
            && following.placement == Placement::OnEyes
        {
            following.placement = Placement::StandingIn;
        }
    }

    const fn is_standing_in(&self) -> bool {
        matches!(
            self,
            Self::Following(Following {
                placement: Placement::StandingIn,
                ..
            })
        )
    }

    /// Put a view that waits for the faces of the photo on one of them, once they
    /// are known.
    pub(crate) fn settle(&mut self, detected: Option<&Detected>) {
        let choice = match self {
            Self::Following(following) => following.choice.clone(),
            Self::Fitted | Self::Waiting | Self::Free(_) => Choice::Largest,
        };
        self.settle_on(&choice, detected);
    }

    fn settle_on(&mut self, choice: &Choice, detected: Option<&Detected>) {
        let Some(detected) = detected else {
            return;
        };
        if matches!(self, Self::Waiting) {
            *self = Self::Following(Following::at(ViewState::zoomed()));
        }
        if let Self::Following(following) = self
            && following.placement == Placement::Pending
        {
            following.settle_on(choice, detected);
        }
    }

    /// Take the scale and the drag of `other`, if both follow a face.
    fn align(&mut self, other: &Self) {
        if let (Self::Following(following), Self::Following(other)) = (self, other) {
            following.view.scale = other.view.scale;
            following.drag = other.drag;
            following.center();
        }
    }

    /// Whether the view is to go to a face once those of the photo are known.
    const fn is_undecided(&self) -> bool {
        match self {
            Self::Waiting => true,
            Self::Following(following) => matches!(following.placement, Placement::Pending),
            Self::Fitted | Self::Free(_) => false,
        }
    }

    /// The gesture `event` made over any photo, for the photo of this pane, which
    /// can have another shape. Unchanged without a person: no distance is kept then.
    fn over_photo(&self, event: Event) -> Event {
        self.person()
            .map_or(event, |person| event.over(person.photo_size.sides()))
    }

    /// The person whose eyes the view is on.
    const fn person(&self) -> Option<&Reference> {
        match self {
            Self::Following(following) => following.person_shown(),
            Self::Fitted | Self::Waiting | Self::Free(_) => None,
        }
    }
}

/// Which face of a photo to go to.
#[derive(Debug, Clone, PartialEq)]
enum Choice {
    Largest,
    /// The one nearest to the face last seen of a person, in a photo taken this far
    /// apart.
    Nearest(Reference, Gap),
    /// The same, or the largest face if none is the person's.
    NearestOrLargest(Reference, Gap),
}

impl Following {
    /// On nobody yet, with the photo where `view` has it.
    const fn at(view: ViewState) -> Self {
        Self {
            view,
            drag: Vector::ZERO,
            choice: Choice::Largest,
            placement: Placement::Pending,
        }
    }

    fn settle_on(&mut self, choice: &Choice, detected: &Detected) {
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
        let index = match choice {
            Choice::Largest => Some(0),
            Choice::Nearest(person, gap) => find_match(person, found, *gap),
            Choice::NearestOrLargest(person, gap) => {
                Some(find_match(person, found, *gap).unwrap_or(0))
            }
        };
        match index {
            Some(index) => self.place(found, index),
            None => self.placement = Placement::Lost(Lost::NotFound),
        }
    }

    /// Follow the face at `index`, at the kept drag from its eyes.
    fn place(&mut self, found: &Faces, index: usize) {
        self.choice = Choice::Nearest(found.reference(index), Gap::QuickSuccession);
        self.placement = Placement::OnEyes;
        self.center();
    }

    /// The person, if the view is on their eyes.
    const fn person_shown(&self) -> Option<&Reference> {
        match (self.placement, &self.choice) {
            (Placement::OnEyes | Placement::StandingIn, Choice::Nearest(person, _)) => Some(person),
            _ => None,
        }
    }

    /// Put the eyes at the kept drag from the centre, if the view is on them.
    fn center(&mut self) {
        if let Some(person) = self.person_shown() {
            let drag = from_longer_side(self.drag, person.photo_size);
            self.view = self.view.centered(eyes(&person.face) + drag);
        }
    }

    /// Take the view that a wheel step or a drag gave. Its distance from the eyes
    /// is kept for the next photos. Along a side where the view stayed, held by the
    /// edge of the photo, the distance kept can be longer and is left alone.
    fn move_to(&mut self, view: ViewState) {
        let moved = view.center - self.view.center;
        self.view = view;
        if let Some(person) = self.person_shown() {
            let drag = in_longer_side(view.center - eyes(&person.face), person.photo_size);
            if moved.x != 0.0 {
                self.drag.x = drag.x;
            }
            if moved.y != 0.0 {
                self.drag.y = drag.y;
            }
        }
    }
}

/// The zoom of both panes of Compare.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Panes {
    pub(crate) select: Pane,
    pub(crate) candidate: Pane,
    /// Whether both have the same scale and the same drag.
    pub(crate) is_locked: bool,
}

/// What is known of the two photos in Compare.
#[derive(Clone, Copy)]
pub(crate) struct Pair<'a> {
    pub(crate) select: Select<'a>,
    pub(crate) candidate: Option<&'a Detected>,
    pub(crate) gap: Gap,
}

/// What is known of the select.
#[derive(Clone, Copy)]
pub(crate) enum Select<'a> {
    Pending,
    /// It did not load, so nothing will be known of it.
    Unreadable,
    Known(&'a Detected),
}

impl<'a> Select<'a> {
    const fn known(self) -> Option<&'a Detected> {
        match self {
            Self::Known(detected) => Some(detected),
            Self::Pending | Self::Unreadable => None,
        }
    }
}

impl Default for Panes {
    fn default() -> Self {
        Self {
            select: Pane::Fitted,
            candidate: Pane::Fitted,
            is_locked: true,
        }
    }
}

impl Panes {
    pub(crate) fn are_fitted(&self) -> bool {
        self.select == Pane::Fitted && self.candidate == Pane::Fitted
    }

    /// The pane `side` and the other one.
    const fn sides(&mut self, side: compare::Pane) -> (&mut Pane, &mut Pane) {
        match side {
            compare::Pane::Select => (&mut self.select, &mut self.candidate),
            compare::Pane::Candidate => (&mut self.candidate, &mut self.select),
        }
    }

    /// Zoom to the eyes, or back to the fitted photo.
    pub(crate) fn toggle(&mut self, active: compare::Pane, photos: Pair) {
        let is_locked = self.is_locked;
        let (this, other) = self.sides(active);
        this.start_or_end();
        if is_locked {
            other.clone_from(this);
        }
        self.settle(photos);
    }

    pub(crate) fn apply(&mut self, side: compare::Pane, event: Event) {
        let is_locked = self.is_locked;
        let (this, other) = self.sides(side);
        if !is_locked {
            this.apply(event);
            return;
        }
        match (&mut *this, &mut *other) {
            (Pane::Following(_), Pane::Following(_)) => {
                this.apply(event);
                other.apply(other.over_photo(event));
                // A pane that lost the person only moves its view: the distance
                // from the eyes comes from the other one.
                if this.person().is_none() && other.person().is_some() {
                    this.align(other);
                } else {
                    other.align(this);
                }
            }
            // The pane that waits takes the scale and the drag when it opens.
            (following @ Pane::Following(_), waiting @ Pane::Waiting)
            | (waiting @ Pane::Waiting, following @ Pane::Following(_)) => {
                following.apply(following.over_photo(event));
                if *following == Pane::Fitted {
                    *waiting = Pane::Fitted;
                }
            }
            _ => {
                this.apply(event);
                other.clone_from(this);
            }
        }
    }

    /// Go to the next face in the active pane. The candidate follows a change of
    /// the select, and not the reverse.
    pub(crate) fn next_face(&mut self, active: compare::Pane, photos: Pair) {
        let both_start = self.is_locked && matches!(self.select, Pane::Free(_));
        if both_start && matches!(photos.select, Select::Unreadable) {
            if photos.candidate.is_none() {
                return;
            }
            self.select.follow_from_here();
            self.candidate.follow_from_here();
        } else if active == compare::Pane::Select || both_start {
            let before = self.select.clone();
            self.select.next_face(photos.select.known());
            if self.select == before {
                return;
            }
            if both_start {
                self.candidate.follow_from_here();
            }
            self.candidate.forget_drag();
            if self.is_locked {
                self.candidate.align(&self.select);
            }
            self.candidate.look_again();
        } else if matches!(self.candidate, Pane::Free(_)) {
            if photos.candidate.is_some() && self.choice(photos).is_some() {
                self.candidate.follow_from_here();
            }
        } else {
            self.candidate.next_face(photos.candidate);
            if self.is_locked {
                self.candidate.align(&self.select);
            }
        }
        self.settle(photos);
    }

    pub(crate) fn change_candidate(&mut self, photos: Pair) {
        self.candidate.look_again();
        self.settle(photos);
    }

    /// The candidate became the select, and `photos` has the new candidate. The
    /// promoted photo and the former select were taken `gap` apart.
    pub(crate) fn promote(&mut self, gap: Gap, photos: Pair) {
        // The former select never loaded, and the candidate opened without it.
        if self.select == Pane::Waiting && self.candidate.person().is_some() {
            self.select = Pane::Following(Following::at(ViewState::zoomed()));
            if self.is_locked {
                self.select.align(&self.candidate);
            }
        }
        if let Pane::Following(select) = &mut self.select {
            if let Some(person) = self.candidate.person() {
                select.choice = Choice::Nearest(person.clone(), Gap::QuickSuccession);
            } else if self.candidate.lost().is_some() {
                select.choice = Choice::Largest;
            } else if let Choice::Nearest(person, kept) | Choice::NearestOrLargest(person, kept) =
                &select.choice
            {
                // Nobody looked for the person in this photo yet. Once somebody does,
                // it ends as if the candidate had been searched before.
                let gap = if gap == Gap::Longer { gap } else { *kept };
                select.choice = Choice::NearestOrLargest(person.clone(), gap);
            }
        }
        self.select.look_again();
        self.change_candidate(photos);
    }

    /// Turn the lock on or off. The other pane takes the zoom of the active one.
    pub(crate) fn toggle_lock(&mut self, active: compare::Pane, photos: Pair) {
        self.is_locked = !self.is_locked;
        if !self.is_locked {
            return;
        }
        let (this, other) = self.sides(active);
        match (&*this, &mut *other) {
            (Pane::Following(_), Pane::Following(_)) => other.align(this),
            (Pane::Following(this), _) => {
                *other = Pane::Following(Following {
                    drag: this.drag,
                    ..Following::at(this.view)
                });
            }
            _ => other.clone_from(this),
        }
        self.settle(photos);
    }

    /// Put each pane that waits for the faces of its photo on one of them, once it
    /// is known which.
    pub(crate) fn settle(&mut self, photos: Pair) {
        let [select_waited, candidate_waited] =
            [&self.select, &self.candidate].map(|pane| *pane == Pane::Waiting);
        self.select.settle(photos.select.known());
        if self.candidate.is_standing_in() && photos.select.known().is_some() {
            self.candidate.look_again();
        }
        let was_undecided = self.candidate.is_undecided();
        if let Some(choice) = self.choice(photos) {
            self.candidate.settle_on(&choice, photos.candidate);
        }
        if was_undecided && matches!(photos.select, Select::Unreadable) {
            self.candidate.stand_in();
        }
        // A pane that opens late takes what was done in the other one meanwhile.
        if self.is_locked && candidate_waited {
            self.candidate.align(&self.select);
        }
        if self.is_locked && select_waited {
            self.select.align(&self.candidate);
        }
    }

    /// The face the candidate goes to: that of the person in the select, or its
    /// largest if the select has none to give. `None` while that is not known.
    fn choice(&self, photos: Pair) -> Option<Choice> {
        let found = match photos.select {
            Select::Known(Detected::Found(found)) if !found.faces.is_empty() => found,
            Select::Known(_) | Select::Unreadable => return Some(Choice::Largest),
            Select::Pending => return None,
        };
        let person = self
            .select
            .person()
            .cloned()
            .unwrap_or_else(|| found.reference(0));
        Some(Choice::Nearest(person, photos.gap))
    }
}

const fn eyes(face: &Face) -> Point {
    Point::new(face.eyes.x, face.eyes.y)
}

/// A distance in units of the longer side, from one in fractions of the photo.
fn in_longer_side(distance: Vector, photo: PhotoSize) -> Vector {
    let (width, height) = photo.sides();
    Vector::new(distance.x * width, distance.y * height)
}

/// The inverse of [`in_longer_side`].
fn from_longer_side(distance: Vector, photo: PhotoSize) -> Vector {
    let (width, height) = photo.sides();
    Vector::new(distance.x / width, distance.y / height)
}

#[cfg(test)]
pub(crate) mod tests {
    use ferrocull_core::faces::{self, Bounds};

    use super::*;
    use crate::widgets::viewer::{Direction, Distance};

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

    /// A distance as a fraction of a fitted 6000x4000 photo.
    const fn over_landscape(x: f32, y: f32) -> Distance {
        Distance {
            pixels: Vector::new(x * 900.0, y * 600.0),
            fitted: iced::Size::new(900.0, 600.0),
        }
    }

    /// A drag by a fraction of a 6000x4000 photo at the scale that `Z` gives.
    pub(crate) fn drag(x: f32, y: f32) -> Event {
        let scale = ViewState::zoomed().scale;
        Event::Panned {
            movement: over_landscape(x * scale, y * scale),
        }
    }

    pub(crate) const fn wheel(direction: Direction) -> Event {
        Event::Zoomed {
            direction,
            cursor: over_landscape(0.0, 0.0),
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
        pane.step(
            Gap::QuickSuccession,
            Some(&found(&[(0.3, 0.4, 0.1), (0.7, 0.4, 0.05)])),
        );
        assert_view(&pane, 4.0, 0.3, 0.4);
    }

    #[test]
    fn a_step_in_quick_succession_stays_on_the_person() {
        let mut pane = zoomed_on(&found(&[(0.3, 0.4, 0.05)]));
        pane.step(
            Gap::QuickSuccession,
            Some(&found(&[(0.7, 0.5, 0.09), (0.32, 0.41, 0.05)])),
        );
        assert_view(&pane, 4.0, 0.32, 0.41);
    }

    #[test]
    fn a_later_photo_starts_again_on_the_largest_face() {
        let faces = found(&[(0.3, 0.4, 0.1), (0.7, 0.4, 0.05)]);
        let mut pane = zoomed_on(&faces);
        pane.next_face(Some(&faces));
        assert_view(&pane, 4.0, 0.7, 0.4);
        pane.apply(drag(0.05, 0.05));
        pane.step(Gap::Longer, Some(&faces));
        assert_view(&pane, 4.0, 0.3, 0.4);
    }

    #[test]
    fn a_larger_face_keeps_the_zoom_level() {
        let mut pane = zoomed_on(&found(&[(0.3, 0.4, 0.1)]));
        pane.step(Gap::QuickSuccession, Some(&found(&[(0.32, 0.4, 0.13)])));
        assert_view(&pane, 4.0, 0.32, 0.4);
    }

    #[test]
    fn a_photo_without_a_face_keeps_the_place_until_the_person_is_back() {
        let mut pane = zoomed_on(&found(&[(0.3, 0.4, 0.1)]));
        pane.step(Gap::QuickSuccession, Some(&found(&[])));
        assert_view(&pane, 4.0, 0.3, 0.4);
        assert_eq!(pane.lost(), Some(Lost::NoFace));
        pane.step(Gap::QuickSuccession, Some(&found(&[(0.35, 0.4, 0.1)])));
        assert_view(&pane, 4.0, 0.35, 0.4);
        assert_eq!(pane.lost(), None);
    }

    #[test]
    fn a_drag_holds_on_the_next_photos() {
        let none = found(&[]);
        let mut pane = zoomed_on(&found(&[(0.3, 0.4, 0.1)]));
        pane.apply(drag(0.0, 0.1));
        for _ in 0..3 {
            pane.step(Gap::QuickSuccession, Some(&none));
        }
        pane.step(Gap::QuickSuccession, Some(&found(&[(0.35, 0.45, 0.1)])));
        assert_view(&pane, 4.0, 0.35, 0.55);
    }

    #[test]
    fn a_drag_is_as_long_in_a_portrait_photo() {
        let mut pane = zoomed_on(&found(&[(0.5, 0.5, 0.1)]));
        // 600 pixels to the right and 400 down.
        pane.apply(drag(0.1, 0.1));
        pane.step(
            Gap::QuickSuccession,
            Some(&found_in((4000, 6000), &[(0.5, 0.5, 0.15)])),
        );
        assert_view(&pane, 4.0, 0.65, 0.5 + 400.0 / 6000.0);
    }

    #[test]
    fn a_person_is_not_passed_on_through_a_photo_that_was_not_searched_yet() {
        let mut pane = zoomed_on(&found(&[(0.3, 0.4, 0.05)]));
        pane.step(Gap::Longer, None);
        pane.step(
            Gap::QuickSuccession,
            Some(&found(&[(0.7, 0.5, 0.09), (0.3, 0.4, 0.05)])),
        );
        assert_view(&pane, 4.0, 0.7, 0.5);
    }

    #[test]
    fn a_drag_without_the_person_does_not_change_the_kept_one() {
        let mut pane = zoomed_on(&found(&[(0.3, 0.4, 0.1)]));
        pane.apply(drag(0.1, 0.0));
        pane.step(Gap::QuickSuccession, Some(&found(&[])));
        pane.apply(drag(0.2, 0.2));
        assert_view(&pane, 4.0, 0.6, 0.6);
        pane.step(Gap::QuickSuccession, Some(&found(&[(0.3, 0.4, 0.1)])));
        assert_view(&pane, 4.0, 0.4, 0.4);
    }

    #[test]
    fn a_photo_is_not_drawn_before_its_place_is_known() {
        let mut pane = zoomed_on(&found(&[(0.3, 0.4, 0.1)]));
        pane.step(Gap::QuickSuccession, None);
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
            pane.step(
                Gap::QuickSuccession,
                Some(&found(&[(0.3, 0.4, 0.1), (0.7, 0.4, 0.05)])),
            );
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
        pane.step(Gap::QuickSuccession, Some(&faces));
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
            cursor: over_landscape(0.4, 0.0),
        });
        // The cursor is over 0.3 + 0.4 / 4, and stays there at 5.
        assert_view(&pane, 5.0, 0.32, 0.4);
        pane.step(Gap::QuickSuccession, Some(&found(&[(0.35, 0.4, 0.1)])));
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
    fn a_drag_cut_short_by_the_edge_is_kept_until_the_view_moves_that_way() {
        let eyes_at = |x| found(&[(x, 0.5, 0.1)]);
        for (gesture, y) in [(wheel(Direction::In), 0.5), (drag(0.0, 0.2), 0.6)] {
            let mut pane = zoomed_on(&eyes_at(0.5));
            for _ in 0..4 {
                pane.apply(wheel(Direction::In));
            }
            pane.apply(drag(0.6, 0.0));
            assert_view(&pane, 8.0, 0.8, 0.5);
            pane.step(Gap::QuickSuccession, Some(&eyes_at(0.75)));
            pane.apply(gesture);
            assert_view(&pane, 8.0, 1.0, y);
            pane.step(Gap::QuickSuccession, Some(&eyes_at(0.5)));
            assert_view(&pane, 8.0, 0.8, y);
        }
    }

    #[test]
    fn a_drag_back_from_the_edge_moves_at_once() {
        let mut pane = zoomed_on(&found(&[(0.5, 0.5, 0.1)]));
        pane.apply(drag(0.0, 0.2));
        pane.step(Gap::QuickSuccession, Some(&found(&[(0.5, 0.95, 0.1)])));
        assert_view(&pane, 4.0, 0.5, 1.0);
        pane.apply(drag(0.0, -0.02));
        assert_view(&pane, 4.0, 0.5, 0.98);
    }

    use compare::Pane::{Candidate, Select};

    const PERSON: (f32, f32, f32) = (0.3, 0.4, 0.1);
    const FRIEND: (f32, f32, f32) = (0.6, 0.4, 0.08);
    const STRANGER: (f32, f32, f32) = (0.9, 0.8, 0.15);

    fn pair<'a>(select: Option<&'a Detected>, candidate: Option<&'a Detected>) -> Pair<'a> {
        Pair {
            select: select.map_or(super::Select::Pending, super::Select::Known),
            candidate,
            gap: Gap::QuickSuccession,
        }
    }

    fn both_zoomed(photos: Pair) -> Panes {
        let mut panes = Panes::default();
        panes.toggle(Select, photos);
        panes
    }

    /// The person and the friend, moved to the right.
    fn two_faces(moved: f32) -> Detected {
        let [person, friend] = [PERSON, FRIEND].map(|(x, y, width)| (x + moved, y, width));
        found(&[person, friend])
    }

    #[test]
    fn both_panes_open_on_the_same_person() {
        let (select, candidate) = (two_faces(0.0), found(&[STRANGER, (0.32, 0.4, 0.1)]));
        for gap in [Gap::QuickSuccession, Gap::Longer] {
            let panes = both_zoomed(Pair {
                gap,
                ..pair(Some(&select), Some(&candidate))
            });
            assert_view(&panes.select, 4.0, 0.3, 0.4);
            assert_view(&panes.candidate, 4.0, 0.32, 0.4);
        }
    }

    #[test]
    fn after_a_longer_gap_the_candidate_shows_its_nearest_face() {
        let (select, candidate) = (two_faces(0.0), found(&[STRANGER]));
        let photos = pair(Some(&select), Some(&candidate));
        let quick = both_zoomed(photos);
        assert_eq!(quick.candidate.lost(), Some(Lost::NotFound));
        let longer = both_zoomed(Pair {
            gap: Gap::Longer,
            ..photos
        });
        assert_view(&longer.candidate, 4.0, 0.9, 0.8);
    }

    #[test]
    fn a_candidate_that_opens_late_takes_the_zoom_made_meanwhile() {
        let (select, candidate) = (two_faces(0.0), two_faces(0.02));
        let mut panes = both_zoomed(pair(Some(&select), None));
        assert_view(&panes.select, 4.0, 0.3, 0.4);
        assert_view(&panes.candidate, 1.0, 0.5, 0.5);
        panes.apply(Select, drag(0.1, 0.0));
        panes.apply(Candidate, wheel(Direction::In));
        panes.settle(pair(Some(&select), Some(&candidate)));
        assert_view(&panes.select, 5.0, 0.4, 0.4);
        assert_view(&panes.candidate, 5.0, 0.42, 0.4);
    }

    #[test]
    fn a_fitted_select_ends_the_wait_of_the_candidate() {
        let (select, candidate) = (two_faces(0.0), two_faces(0.0));
        let mut panes = both_zoomed(pair(Some(&select), None));
        for _ in 0..7 {
            panes.apply(Select, wheel(Direction::Out));
        }
        panes.settle(pair(Some(&select), Some(&candidate)));
        assert_eq!(panes, Panes::default());
    }

    #[test]
    fn the_candidate_waits_for_the_faces_of_the_select() {
        let (select, candidate) = (two_faces(0.0), found(&[STRANGER, (0.32, 0.4, 0.1)]));
        let mut panes = both_zoomed(pair(None, Some(&candidate)));
        assert_view(&panes.candidate, 1.0, 0.5, 0.5);
        panes.settle(pair(Some(&select), Some(&candidate)));
        assert_view(&panes.select, 4.0, 0.3, 0.4);
        assert_view(&panes.candidate, 4.0, 0.32, 0.4);
    }

    #[test]
    fn a_select_that_did_not_load_does_not_hold_the_candidate_back() {
        let candidate = two_faces(0.0);
        let photos = pair(None, Some(&candidate));
        let unreadable = Pair {
            select: super::Select::Unreadable,
            ..photos
        };
        let mut waiting = both_zoomed(photos);
        waiting.settle(unreadable);
        assert_view(&waiting.candidate, 4.0, 0.3, 0.4);
        assert_eq!(waiting.select, Pane::Waiting);

        waiting.change_candidate(photos);
        assert_eq!(waiting.candidate.view(), None);
        waiting.settle(unreadable);
        assert_view(&waiting.candidate, 4.0, 0.3, 0.4);
    }

    #[test]
    fn a_select_that_loads_at_last_gives_its_person_to_the_candidate() {
        let (select, candidate) = (found(&[FRIEND]), found(&[PERSON, FRIEND, (0.9, 0.8, 0.05)]));
        let unreadable = Pair {
            select: super::Select::Unreadable,
            ..pair(None, Some(&candidate))
        };
        let readable = pair(Some(&select), Some(&candidate));

        let mut panes = both_zoomed(unreadable);
        assert_view(&panes.candidate, 4.0, 0.3, 0.4);
        let mut chosen = panes.clone();
        panes.settle(readable);
        assert_view(&panes.candidate, 4.0, 0.6, 0.4);

        for _ in 0..2 {
            chosen.next_face(Candidate, unreadable);
        }
        chosen.settle(readable);
        assert_view(&chosen.candidate, 4.0, 0.9, 0.8);
    }

    #[test]
    fn a_free_view_becomes_the_same_person_in_both_panes() {
        let (select, candidate) = (two_faces(0.0), two_faces(0.02));
        let photos = pair(Some(&select), Some(&candidate));
        for active in [Select, Candidate] {
            let mut panes = Panes::default();
            panes.apply(active, wheel(Direction::In));
            panes.next_face(active, photos);
            assert_view(&panes.select, 1.25, 0.3, 0.4);
            assert_view(&panes.candidate, 1.25, 0.32, 0.4);
        }
    }

    #[test]
    fn a_free_view_finds_a_face_beside_a_select_that_did_not_load() {
        let (select, candidate) = (found(&[FRIEND]), two_faces(0.0));
        let beside_unreadable = |detected| Pair {
            select: super::Select::Unreadable,
            ..pair(None, detected)
        };
        for active in [Select, Candidate] {
            let mut panes = Panes::default();
            panes.apply(Candidate, wheel(Direction::In));
            let free = panes.clone();
            panes.next_face(active, beside_unreadable(None));
            assert_eq!(panes, free, "the faces are not known yet");

            panes.next_face(active, beside_unreadable(Some(&candidate)));
            assert_view(&panes.candidate, 1.25, 0.3, 0.4);
            assert_eq!(panes.select.view(), None);

            panes.settle(pair(Some(&select), Some(&candidate)));
            assert_view(&panes.select, 1.25, 0.6, 0.4);
            assert_view(&panes.candidate, 1.25, 0.6, 0.4);
        }
    }

    #[test]
    fn a_free_candidate_follows_alone_without_the_lock() {
        let (select, candidate) = (two_faces(0.0), found(&[STRANGER, (0.32, 0.4, 0.1)]));
        let mut panes = Panes {
            is_locked: false,
            ..Panes::default()
        };
        panes.apply(Candidate, wheel(Direction::In));
        panes.next_face(Candidate, pair(Some(&select), Some(&candidate)));
        assert_eq!(panes.select, Pane::Fitted);
        assert_view(&panes.candidate, 1.25, 0.32, 0.4);
    }

    #[test]
    fn a_failed_search_of_the_candidate_leaves_it_on_its_center() {
        let select = two_faces(0.0);
        let panes = both_zoomed(pair(Some(&select), Some(&Detected::Failed)));
        assert_view(&panes.select, 4.0, 0.3, 0.4);
        assert_view(&panes.candidate, 4.0, 0.5, 0.5);
        assert_eq!(panes.candidate.lost(), Some(Lost::DetectionFailed));
    }

    #[test]
    fn locked_panes_move_together_each_from_its_own_eyes() {
        let (select, candidate) = (two_faces(0.0), two_faces(0.02));
        let mut panes = both_zoomed(pair(Some(&select), Some(&candidate)));
        panes.apply(Candidate, drag(0.1, 0.0));
        assert_view(&panes.select, 4.0, 0.4, 0.4);
        assert_view(&panes.candidate, 4.0, 0.42, 0.4);
        panes.apply(Select, wheel(Direction::In));
        assert_view(&panes.select, 5.0, 0.4, 0.4);
        assert_view(&panes.candidate, 5.0, 0.42, 0.4);
    }

    /// The drag of the pane that lost the person is not a distance from any eyes.
    #[test]
    fn a_drag_is_kept_while_the_candidate_is_lost() {
        let (select, none, next) = (two_faces(0.0), found(&[]), two_faces(0.02));
        for dragged in [Select, Candidate] {
            let mut panes = both_zoomed(pair(Some(&select), Some(&none)));
            panes.apply(dragged, drag(0.1, 0.0));
            assert_view(&panes.select, 4.0, 0.4, 0.4);
            assert_view(&panes.candidate, 4.0, 0.6, 0.5);
            panes.change_candidate(pair(Some(&select), Some(&next)));
            assert_view(&panes.candidate, 4.0, 0.42, 0.4);
        }
    }

    #[test]
    fn a_drag_over_a_lost_portrait_is_as_long_in_the_other_photo() {
        let (select, none) = (two_faces(0.0), found_in((4000, 6000), &[]));
        let mut panes = both_zoomed(pair(Some(&select), Some(&none)));
        panes.apply(
            Candidate,
            Event::Panned {
                movement: Distance {
                    pixels: Vector::new(240.0, 0.0),
                    fitted: iced::Size::new(400.0, 600.0),
                },
            },
        );
        assert_view(&panes.candidate, 4.0, 0.65, 0.5);
        assert_view(&panes.select, 4.0, 0.4, 0.4);
    }

    #[test]
    fn a_drag_over_a_waiting_portrait_is_as_long_in_the_other_photo() {
        let select = two_faces(0.0);
        let candidate = found_in((4000, 6000), &[(0.45, 0.43, 0.15)]);
        let mut panes = both_zoomed(pair(Some(&select), None));
        panes.apply(
            Candidate,
            Event::Panned {
                movement: Distance {
                    pixels: Vector::new(240.0, 0.0),
                    fitted: iced::Size::new(400.0, 600.0),
                },
            },
        );
        panes.settle(pair(Some(&select), Some(&candidate)));
        assert_view(&panes.select, 4.0, 0.4, 0.4);
        assert_view(&panes.candidate, 4.0, 0.6, 0.43);
    }

    #[test]
    fn the_next_face_of_the_candidate_changes_that_pane_only() {
        let (select, candidate) = (two_faces(0.0), two_faces(0.02));
        let photos = pair(Some(&select), Some(&candidate));
        for (is_locked, kept) in [(true, 0.1), (false, 0.0)] {
            let mut panes = both_zoomed(photos);
            panes.apply(Select, drag(0.1, 0.0));
            panes.is_locked = is_locked;
            panes.next_face(Candidate, photos);
            assert_view(&panes.select, 4.0, 0.4, 0.4);
            assert_view(&panes.candidate, 4.0, 0.62 + kept, 0.4);

            panes.change_candidate(photos);
            assert_view(&panes.candidate, 4.0, 0.32 + kept, 0.4);
        }
    }

    #[test]
    fn the_next_face_of_the_select_changes_both_panes() {
        let (select, candidate) = (two_faces(0.0), two_faces(0.02));
        let photos = pair(Some(&select), Some(&candidate));
        let mut panes = both_zoomed(photos);
        panes.apply(Select, drag(0.1, 0.0));
        panes.next_face(Select, photos);
        assert_view(&panes.select, 4.0, 0.6, 0.4);
        assert_view(&panes.candidate, 4.0, 0.62, 0.4);
    }

    #[test]
    fn the_next_face_of_the_select_forgets_the_drag_of_an_unlocked_candidate() {
        let (select, candidate) = (two_faces(0.0), two_faces(0.02));
        let photos = pair(Some(&select), Some(&candidate));
        let mut panes = both_zoomed(photos);
        panes.toggle_lock(Select, photos);
        panes.apply(Candidate, wheel(Direction::In));
        panes.apply(Candidate, drag(0.1, 0.0));
        panes.next_face(Select, photos);
        assert_view(&panes.select, 4.0, 0.6, 0.4);
        assert_view(&panes.candidate, 5.0, 0.62, 0.4);
    }

    #[test]
    fn a_promoted_candidate_keeps_its_person() {
        let (select, candidate, next) = (two_faces(0.0), two_faces(0.02), two_faces(0.04));
        let photos = pair(Some(&select), Some(&candidate));
        let mut panes = both_zoomed(photos);
        panes.next_face(Candidate, photos);
        panes.promote(photos.gap, pair(Some(&candidate), Some(&next)));
        assert_view(&panes.select, 4.0, 0.62, 0.4);
        assert_view(&panes.candidate, 4.0, 0.64, 0.4);
    }

    #[test]
    fn a_candidate_promoted_before_its_faces_are_known_keeps_the_person() {
        let (select, candidate, next) = (two_faces(0.0), two_faces(0.02), two_faces(0.04));
        let photos = pair(Some(&select), Some(&select));
        let mut panes = both_zoomed(photos);
        panes.next_face(Select, photos);
        panes.change_candidate(pair(Some(&select), None));
        panes.promote(photos.gap, pair(None, None));
        panes.settle(pair(Some(&candidate), Some(&next)));
        assert_view(&panes.select, 4.0, 0.62, 0.4);
        assert_view(&panes.candidate, 4.0, 0.64, 0.4);
    }

    #[test]
    fn a_candidate_promoted_early_shows_its_nearest_face_after_a_longer_gap() {
        let (select, candidate) = (two_faces(0.0), found(&[STRANGER]));
        let longer = Pair {
            gap: Gap::Longer,
            ..pair(Some(&select), None)
        };
        let mut panes = both_zoomed(pair(Some(&select), Some(&select)));
        panes.change_candidate(longer);
        panes.promote(longer.gap, pair(None, None));
        panes.settle(pair(Some(&candidate), None));
        assert_view(&panes.select, 4.0, 0.9, 0.8);
    }

    #[test]
    fn a_candidate_promoted_early_without_the_person_shows_its_largest_face() {
        let (select, candidate) = (two_faces(0.0), found(&[STRANGER]));
        let mut panes = both_zoomed(pair(Some(&select), None));
        panes.promote(Gap::QuickSuccession, pair(None, None));
        panes.settle(pair(Some(&candidate), None));
        assert_view(&panes.select, 4.0, 0.9, 0.8);
        assert_eq!(panes.select.lost(), None);

        let mut unlocked = Panes {
            is_locked: false,
            ..Panes::default()
        };
        unlocked.toggle(Select, pair(Some(&select), Some(&candidate)));
        unlocked.promote(Gap::QuickSuccession, pair(Some(&candidate), None));
        assert_view(&unlocked.select, 4.0, 0.9, 0.8);
    }

    #[test]
    fn a_candidate_promoted_over_a_select_that_did_not_load_keeps_its_face_and_scale() {
        let candidate = two_faces(0.0);
        let unreadable = Pair {
            select: super::Select::Unreadable,
            ..pair(None, Some(&candidate))
        };
        for (is_locked, scale) in [(true, 5.0), (false, 4.0)] {
            let mut panes = both_zoomed(unreadable);
            panes.is_locked = is_locked;
            panes.next_face(Candidate, unreadable);
            panes.apply(Candidate, wheel(Direction::In));
            panes.promote(unreadable.gap, pair(Some(&candidate), None));
            assert_view(&panes.select, scale, 0.6, 0.4);
        }
    }

    #[test]
    fn a_promoted_candidate_without_the_person_shows_its_largest_face() {
        let (select, candidate, next) = (two_faces(0.0), found(&[STRANGER]), found(&[STRANGER]));
        let mut panes = both_zoomed(pair(Some(&select), Some(&candidate)));
        assert_eq!(panes.candidate.lost(), Some(Lost::NotFound));
        panes.promote(Gap::QuickSuccession, pair(Some(&candidate), Some(&next)));
        assert_view(&panes.select, 4.0, 0.9, 0.8);
        assert_view(&panes.candidate, 4.0, 0.9, 0.8);
    }

    #[test]
    fn a_promoted_candidate_that_followed_nobody_shows_the_person_of_the_select() {
        let (select, candidate, next) = (two_faces(0.0), two_faces(0.02), two_faces(0.04));
        let photos = pair(Some(&select), Some(&candidate));
        for gesture in [None, Some(wheel(Direction::In))] {
            let mut panes = Panes {
                is_locked: false,
                ..Panes::default()
            };
            panes.toggle(Select, photos);
            panes.next_face(Select, photos);
            if let Some(gesture) = gesture {
                panes.apply(Candidate, gesture);
            }
            let before = panes.candidate.clone();
            panes.promote(photos.gap, pair(Some(&candidate), Some(&next)));
            assert_view(&panes.select, 4.0, 0.62, 0.4);
            assert_eq!(panes.candidate, before);
        }
    }

    #[test]
    fn without_the_lock_only_the_active_pane_zooms() {
        let (select, candidate) = (two_faces(0.0), found(&[STRANGER, (0.32, 0.4, 0.1)]));
        let mut panes = Panes {
            is_locked: false,
            ..Panes::default()
        };
        panes.toggle(Candidate, pair(Some(&select), Some(&candidate)));
        assert_eq!(panes.select, Pane::Fitted);
        assert_view(&panes.candidate, 4.0, 0.32, 0.4);
    }

    #[test]
    fn the_lock_gives_the_zoom_of_the_active_pane_to_the_other() {
        let (select, candidate) = (two_faces(0.0), two_faces(0.02));
        let photos = pair(Some(&select), Some(&candidate));
        let mut unlocked = Panes {
            is_locked: false,
            ..Panes::default()
        };
        unlocked.toggle(Candidate, photos);
        unlocked.apply(Candidate, drag(0.1, 0.0));

        let mut following = unlocked.clone();
        following.toggle_lock(Candidate, photos);
        assert_view(&following.select, 4.0, 0.4, 0.4);
        assert_view(&following.candidate, 4.0, 0.42, 0.4);

        unlocked.toggle_lock(Select, photos);
        assert_eq!(unlocked, Panes::default());
    }

    #[test]
    fn the_lock_aligns_panes_that_both_follow() {
        let (select, candidate) = (two_faces(0.0), two_faces(0.02));
        let photos = pair(Some(&select), Some(&candidate));
        let mut panes = both_zoomed(photos);
        panes.toggle_lock(Candidate, photos);
        panes.apply(Candidate, wheel(Direction::In));
        panes.apply(Candidate, drag(0.1, 0.0));
        assert_view(&panes.select, 4.0, 0.3, 0.4);
        panes.toggle_lock(Candidate, photos);
        assert_view(&panes.select, 5.0, 0.38, 0.4);
        assert_view(&panes.candidate, 5.0, 0.4, 0.4);
    }

    #[test]
    fn the_same_photo_in_both_panes_shows_the_same_face() {
        let photo = two_faces(0.0);
        let photos = pair(Some(&photo), Some(&photo));
        let mut panes = both_zoomed(photos);
        panes.next_face(Select, photos);
        assert_view(&panes.select, 4.0, 0.6, 0.4);
        assert_eq!(panes.select.view(), panes.candidate.view());
    }
}
