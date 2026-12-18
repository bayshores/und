//! Settled-frame cache key and zero-allocation structural equality for the 3D
//! parts canvas. Holds cloned `Rc` handles so `Rc::ptr_eq` cannot suffer ABA
//! pointer reuse, and destructures `ModeNow` exhaustively so newly added state
//! fields cannot silently bypass cache invalidation.

use std::rc::Rc;

use crate::anim::motion::LIGHT_TRIP;
use crate::canvas::draw::shape::Pt;
use crate::canvas::parts::{ModeNow, PartsPicture};
use crate::canvas::parts_frame::PartsColors;
use crate::canvas::stack::StackCamera;

fn opt_rc_ptr_eq<T>(a: &Option<Rc<T>>, b: &Option<Rc<T>>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => Rc::ptr_eq(x, y),
        (None, None) => true,
        _ => false,
    }
}

fn opt_rc_vec_ptr_eq<T>(a: &Option<Vec<Rc<T>>>, b: &Option<Vec<Rc<T>>>) -> bool {
    match (a, b) {
        (Some(xs), Some(ys)) => {
            xs.len() == ys.len() && xs.iter().zip(ys.iter()).all(|(x, y)| Rc::ptr_eq(x, y))
        }
        (None, None) => true,
        _ => false,
    }
}

#[inline]
fn pt_bits_eq(a: Pt, b: Pt) -> bool {
    a.x.to_bits() == b.x.to_bits() && a.y.to_bits() == b.y.to_bits()
}

impl ModeNow {
    /// `true` when no time-dependent animation inside `ModeNow` is in flight,
    /// so the built `DrawOp` list can be safely reused across non-canvas repaints
    /// (toolbar hover, Settings/Search/Lightbox overlays, agent shine, etc.).
    pub fn is_settled_for_cache(&self, reduce_motion: bool) -> bool {
        let lights_settled = self.lights_since.is_none_or(|since| {
            reduce_motion
                || since
                    >= crate::canvas::lights::LIGHT_STEP
                        * self.lights.as_ref().map_or(0, |c| c.view.lit.len()) as f32
                        + crate::canvas::lights::LIGHT_LEN
                        + 0.8
        });
        self.reframe.is_none()
            && self.hiding.is_none()
            && self.closing.is_none()
            && self.transition.is_none()
            && self.hover_morph.is_none()
            && (reduce_motion || self.walk_explain.is_none())
            && self
                .edit
                .as_ref()
                .is_none_or(|e| reduce_motion || e.typing.is_none())
            && self.lift_times.0.is_none()
            && self.lift_times.1.is_none()
            && self.follow.is_none_or(|(_, _, since, came)| {
                reduce_motion || (since >= 1.0 && (came.is_none() || since >= LIGHT_TRIP + 0.1))
            })
            && self
                .tray
                .0
                .is_none_or(|since| reduce_motion || since >= 1.0)
            && self.tray.1.is_none()
            && self
                .block_code
                .as_ref()
                .is_none_or(|(_, _, since, closing)| !closing && (reduce_motion || *since >= 1.0))
            && self
                .walk_view
                .is_none_or(|(_, _, share)| share >= 1.0 || share <= 0.0)
            && lights_settled
    }

    /// Zero-allocation exact structural equality across every visual field of
    /// two settled `ModeNow` values. Compares `Rc`-backed fields via
    /// `Rc::ptr_eq` (caller keeps `Rc`s alive in [`CachedFrameKey`] to prevent
    /// ABA reuse) and destructures exhaustively so new fields cannot silently
    /// bypass cache invalidation.
    pub fn settled_eq(&self, other: &Self) -> bool {
        let Self {
            selected,
            follow,
            follow_scroll,
            hide_walk_tray,
            lesson_way,
            change_way,
            file_key,
            walk_changed,
            by_feature,
            reframe,
            next_request,
            prev_request,
            in_sequence,
            found,
            walk_view,
            run,
            edit,
            hiding,
            hid,
            closing,
            lift_times,
            held,
            carrying,
            buttons,
            items,
            transition,
            walkless_grounds,
            hover_feature,
            hover_morph,
            pointed_inert,
            tray,
            block_code,
            glass,
            offer_back,
            fresh_asked,
            lights_on,
            lights_since,
            lights,
            walk_explain,
            pending_screen,
            candidate_picker,
            screen_warning,
            stopped_missing,
            can_continue,
            just_saved,
            tab_focus,
            walk_warning_expanded,
            note_sides,
            orbiting,
            screen_anchors,
        } = self;

        selected == &other.selected
            && follow.map(|(w, s, _, c)| (w, s, c)) == other.follow.map(|(w, s, _, c)| (w, s, c))
            && follow_scroll == &other.follow_scroll
            && hide_walk_tray == &other.hide_walk_tray
            && opt_rc_ptr_eq(lesson_way, &other.lesson_way)
            && opt_rc_ptr_eq(change_way, &other.change_way)
            && file_key == &other.file_key
            && walk_changed == &other.walk_changed
            && by_feature == &other.by_feature
            && reframe.is_some() == other.reframe.is_some()
            && next_request == &other.next_request
            && prev_request == &other.prev_request
            && in_sequence == &other.in_sequence
            && opt_rc_ptr_eq(found, &other.found)
            && walk_view.map(|(w, s, sh)| (w, s, sh.to_bits()))
                == other.walk_view.map(|(w, s, sh)| (w, s, sh.to_bits()))
            && run == &other.run
            && edit == &other.edit
            && hiding.is_some() == other.hiding.is_some()
            && hid == &other.hid
            && closing.is_some() == other.closing.is_some()
            && (lift_times.0.is_some(), lift_times.1.is_some())
                == (other.lift_times.0.is_some(), other.lift_times.1.is_some())
            && opt_rc_vec_ptr_eq(held, &other.held)
            && carrying == &other.carrying
            && buttons == &other.buttons
            && items == &other.items
            && transition.is_some() == other.transition.is_some()
            && walkless_grounds == &other.walkless_grounds
            && hover_feature == &other.hover_feature
            && hover_morph.is_some() == other.hover_morph.is_some()
            && pointed_inert == &other.pointed_inert
            && (tray.0.is_some(), tray.1.is_some())
                == (other.tray.0.is_some(), other.tray.1.is_some())
            && match (block_code, &other.block_code) {
                (Some((c1, sc1, _, cl1)), Some((c2, sc2, _, cl2))) => {
                    Rc::ptr_eq(c1, c2) && sc1 == sc2 && cl1 == cl2
                }
                (None, None) => true,
                _ => false,
            }
            && pt_bits_eq(glass.at, other.glass.at)
            && glass.presence.to_bits() == other.glass.presence.to_bits()
            && pt_bits_eq(glass.parallax, other.glass.parallax)
            && offer_back == &other.offer_back
            && fresh_asked == &other.fresh_asked
            && lights_on == &other.lights_on
            && lights_since.is_some() == other.lights_since.is_some()
            && opt_rc_ptr_eq(lights, &other.lights)
            && walk_explain == &other.walk_explain
            && pending_screen == &other.pending_screen
            && candidate_picker == &other.candidate_picker
            && screen_warning == &other.screen_warning
            && stopped_missing == &other.stopped_missing
            && can_continue == &other.can_continue
            && just_saved == &other.just_saved
            && opt_rc_ptr_eq(tab_focus, &other.tab_focus)
            && walk_warning_expanded == &other.walk_warning_expanded
            && note_sides == &other.note_sides
            && orbiting == &other.orbiting
            && screen_anchors.len() == other.screen_anchors.len()
            && screen_anchors
                .iter()
                .zip(other.screen_anchors.iter())
                .all(|((id1, p1), (id2, p2))| id1 == id2 && pt_bits_eq(*p1, *p2))
    }
}

/// Exact structural cache key for reusing a settled 3D `Frame`'s `DrawOp`s
/// across non-canvas window repaints (toolbar hover, Settings/Search/Lightbox
/// overlays, agent shine, etc.).
#[derive(Clone)]
pub(crate) struct CachedFrameKey {
    pub picture: Rc<PartsPicture>,
    pub camera_bits: [u32; 5],
    pub room_bits: [u32; 2],
    pub scale_bits: u32,
    pub reduce_motion: bool,
    pub colors: PartsColors,
    pub pointer_bits: Option<[u32; 2]>,
    pub follow_bits: [Option<[u32; 2]>; 3],
    pub mode: ModeNow,
}

impl CachedFrameKey {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        picture: Rc<PartsPicture>,
        camera: StackCamera,
        room: (f32, f32),
        scale: f32,
        reduce_motion: bool,
        colors: PartsColors,
        pointer: Option<Pt>,
        follow: [Option<Pt>; 3],
        mode: ModeNow,
    ) -> Self {
        Self {
            picture,
            camera_bits: [
                camera.turn.to_bits(),
                camera.tilt.to_bits(),
                camera.pan_x.to_bits(),
                camera.pan_y.to_bits(),
                camera.zoom.to_bits(),
            ],
            room_bits: [room.0.to_bits(), room.1.to_bits()],
            scale_bits: scale.to_bits(),
            reduce_motion,
            colors,
            pointer_bits: pointer.map(|p| [p.x.to_bits(), p.y.to_bits()]),
            follow_bits: follow.map(|opt| opt.map(|p| [p.x.to_bits(), p.y.to_bits()])),
            mode,
        }
    }

    /// Zero-allocation structural match against the current frame's inputs.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn matches(
        &self,
        picture: &Rc<PartsPicture>,
        camera: StackCamera,
        room: (f32, f32),
        scale: f32,
        reduce_motion: bool,
        colors: &PartsColors,
        pointer: Option<Pt>,
        follow: [Option<Pt>; 3],
        mode: &ModeNow,
    ) -> bool {
        Rc::ptr_eq(&self.picture, picture)
            && self.camera_bits
                == [
                    camera.turn.to_bits(),
                    camera.tilt.to_bits(),
                    camera.pan_x.to_bits(),
                    camera.pan_y.to_bits(),
                    camera.zoom.to_bits(),
                ]
            && self.room_bits == [room.0.to_bits(), room.1.to_bits()]
            && self.scale_bits == scale.to_bits()
            && self.reduce_motion == reduce_motion
            && self.colors == *colors
            && self.pointer_bits == pointer.map(|p| [p.x.to_bits(), p.y.to_bits()])
            && self.follow_bits == follow.map(|opt| opt.map(|p| [p.x.to_bits(), p.y.to_bits()]))
            && self.mode.settled_eq(mode)
    }
}
