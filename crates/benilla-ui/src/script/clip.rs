//! The ScrollFrame clip, shared by `extract` and the pointer hit-test so drawing and hitting agree.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use crate::layout::Rect;
use crate::widget::{FrameKind, KindState};

use super::model::Model;
use super::FrameHandle;

/// A multiply-mix hasher for the per-call handle maps here, which are only looked up, never
/// iterated, so no order depends on it; SipHash cost more than the walk it memoises.
#[derive(Default)]
pub(super) struct HandleHasher(u64);

impl Hasher for HandleHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(u64::from(b));
        }
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

/// A map keyed by frame handle, with [`HandleHasher`].
pub(super) type HandleMap<V> = HashMap<FrameHandle, V, BuildHasherDefault<HandleHasher>>;

/// Scroll child → its ScrollFrame's resolved rect, for every live ScrollFrame with a rect and a
/// live child. Rebuilt per call and never cached, so no scroll change needs invalidating.
pub(super) fn scroll_clip_sources(model: &Model) -> HandleMap<Rect> {
    let mut sources = HandleMap::default();
    // The arena's ScrollFrame list, in slot order, so a child two frames claim keeps the same
    // (later) winner the whole-arena walk gave it.
    for &h in model.arena.scroll_kinds() {
        let Some(frame) = model.arena.frame(h) else {
            continue;
        };
        if frame.kind != FrameKind::ScrollFrame {
            continue;
        }
        let KindState::Scroll(state) = &frame.kind_state else {
            continue;
        };
        let Some(child) = state.child else { continue };
        if model.arena.frame(child).is_none() {
            continue; // stale child handle
        }
        if let Some(&rect) = model.resolved.get(&h) {
            sources.insert(child, rect);
        }
    }
    sources
}

/// The clip `h` draws and hits within: the intersection of
///
///  * every ScrollFrame rect whose scroll child is `h` or an ancestor of it, and
///  * every **ancestor** of `h` that sets `SetClipsChildren`,
///
/// so the two nest and intersect freely; `None` is unclipped.
///
/// The second rule is why a frame parented *beside* a ScrollFrame's scroll child can be cropped
/// at all. Era's map canvas is a plain Frame with `SetClipsChildren(true)` and everything under it
/// is cropped, wherever it hangs; ours is a ScrollFrame, which crops the scroll child's subtree
/// and nothing else — so OpenMapClassic's pin layer, a sibling of that child, drew across the
/// whole screen. It asks for the verb itself and was refused in silence.
///
/// An ancestor, not `h` itself: the verb clips a frame's *children*, so a frame's own regions are
/// still free to overhang its rect, which plenty of stock art does.
pub(super) fn effective_clip(
    model: &Model,
    sources: &HandleMap<Rect>,
    mut h: FrameHandle,
) -> Option<Rect> {
    let mut clip: Option<Rect> = None;
    let add = |clip: &mut Option<Rect>, r: Rect| {
        *clip = Some(match *clip {
            Some(c) => intersect_rect(c, r),
            None => r,
        });
    };
    loop {
        if let Some(&r) = sources.get(&h) {
            add(&mut clip, r);
        }
        match model.arena.frame(h).and_then(|f| f.parent) {
            Some(p) => {
                if model.arena.does_clip_children(p) {
                    if let Some(&r) = model.resolved.get(&p) {
                        add(&mut clip, r);
                    }
                }
                h = p;
            }
            None => break,
        }
    }
    clip
}

/// [`effective_clip`] through a per-call memo: a frame's clip is its own scroll source, then its
/// parent's clip-children rect, then the parent's own clip, so each frame costs one lookup of its
/// parent's answer instead of a walk to the root. The intersection is per-edge `max`/`min`, so
/// regrouping the same rects gives the same edges.
pub(super) fn effective_clip_memo(
    model: &Model,
    sources: &HandleMap<Rect>,
    h: FrameHandle,
    memo: &mut HandleMap<Option<Rect>>,
) -> Option<Rect> {
    if let Some(&c) = memo.get(&h) {
        return c;
    }
    let combine = |a: Option<Rect>, b: Option<Rect>| match (a, b) {
        (Some(a), Some(b)) => Some(intersect_rect(a, b)),
        (a, None) => a,
        (None, b) => b,
    };
    let mut clip = sources.get(&h).copied();
    if let Some(p) = model.arena.frame(h).and_then(|f| f.parent) {
        if model.arena.does_clip_children(p) {
            clip = combine(clip, model.resolved.get(&p).copied());
        }
        clip = combine(clip, effective_clip_memo(model, sources, p, memo));
    }
    memo.insert(h, clip);
    clip
}

/// Rect intersection, y-up. Disjoint rects give an inverted rect, which the pointer never hits
/// and the app's `clip_quad` draws nothing in.
pub(super) fn intersect_rect(a: Rect, b: Rect) -> Rect {
    Rect::new(
        a.bottom.max(b.bottom),
        a.left.max(b.left),
        a.top.min(b.top),
        a.right.min(b.right),
    )
}
