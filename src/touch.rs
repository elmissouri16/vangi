//! Two fingers on the device's screen: a trackpad pinch, or a drag with Option held, whose second finger
//! mirrors the first through the middle of the screen as in Android Studio's emulator.
//!
//! apksim's words for it: `touch second-down X Y` while the first finger is down, `touch move X Y 1 X2 Y2` for
//! both in one event, `touch second-up X Y`, then `touch up X Y`. A move says where both fingers are, so of
//! several waiting behind a slow app only the last is sent, as with one finger.

use rune::{GesturePhase, MagnifyEvent};

use crate::model::State;
use crate::queue::Kind;

type Point = (i32, i32);

/// A trackpad pinch: the point it is about, whether the fingers lie side by side, how far apart they went down,
/// and the zoom since.
pub struct Pinch { at: Point, across: bool, from: f32, zoom: f32 }

/// Android sees no pinch in fingers closer than 27 mm, 170 dp. Zooming in starts a little wider.
const START_DP: f32 = 190.0;

/// Where the fingers of a pinch about `at` are, `span` px apart, kept on the screen.
fn fingers(at: Point, span: f32, across: bool, (w, h): (u32, u32)) -> (Point, Point) {
    let half = (span / 2.0).round() as i32;
    let on = |v: i32, len: u32| v.clamp(0, len as i32 - 1);
    if across { ((on(at.0 - half, w), at.1), (on(at.0 + half, w), at.1)) }
    else { ((at.0, on(at.1 - half, h)), (at.0, on(at.1 + half, h))) }
}

/// The smallest of these boxes that `at` is in and two fingers `near` px apart fit in, along its longer side;
/// else the whole screen. So a pinch over a picture or a map in a page has both fingers on that.
fn area(boxes: impl Iterator<Item = [i32; 4]>, at: Point, near: f32, (w, h): (u32, u32)) -> [i32; 4] {
    let (w, h) = (w as i32, h as i32);
    boxes.map(|[l, t, r, b]| [l.max(0), t.max(0), r.min(w), b.min(h)])
        .filter(|[l, t, r, b]| (*l..*r).contains(&at.0) && (*t..*b).contains(&at.1) && (r - l).max(b - t) as f32 > near + 2.0)
        .min_by_key(|[l, t, r, b]| (r - l) as i64 * (b - t) as i64).unwrap_or([0, 0, w, h])
}

/// How a pinch about `at` begins in `area`: near for zooming in; for zooming out as far apart as fits there with
/// both the same way from `at`. Close to an edge it is about a point further in, so that both fingers fit.
fn begin(at: Point, area: [i32; 4], near: f32, zoom_in: bool) -> Pinch {
    let [l, t, r, b] = area;
    let across = r - l > b - t;
    let (v, lo, hi) = if across { (at.0, l, r - 1) } else { (at.1, t, b - 1) };
    let half = (near / 2.0).round() as i32;
    let v = if hi - lo >= 2 * half { v.clamp(lo + half, hi - half) } else { (lo + hi) / 2 };
    let from = if zoom_in { near } else { (2.0 * (v - lo).min(hi - v) as f32 * 0.95).max(near) };
    Pinch { at: if across { (v, at.1) } else { (at.0, v) }, across, from, zoom: 1.0 }
}

impl State {
    fn screen_px(&self) -> Option<(u32, u32)> { self.shot.as_ref().map(|s| (s.1, s.2)) }

    fn mirrored(&self, p: Point) -> Option<Point> {
        let (w, h) = self.screen_px()?;
        Some((w as i32 - 1 - p.0, h as i32 - 1 - p.1))
    }

    /// Both fingers go down, unless the screen is being picked from or another program is in control.
    fn two_down(&mut self, a: Point, b: Point) {
        let Some(port) = self.selected.filter(|_| !self.pick_mode && !crate::manage::busy(self)) else { return };
        self.cancel_touch();
        (self.touch, self.second) = (Some((port, a)), Some(b));
        self.enqueue(port, format!("touch down {} {}", a.0, a.1), Kind::Down);
        self.enqueue(port, format!("touch second-down {} {}", b.0, b.1), Kind::Down);
    }

    fn two_move(&mut self, a: Point, b: Point) {
        let Some((port, last)) = self.touch else { return };
        if (last, self.second) == (a, Some(b)) { return; }
        (self.touch, self.second) = (Some((port, a)), Some(b));
        if self.stream.is_none() { self.burst_until = self.now + crate::model::FOLLOW_SECS; }
        self.enqueue(port, format!("touch move {} {} 1 {} {}", a.0, a.1, b.0, b.1), Kind::Move);
    }

    /// Lifts the second finger, if there is one. The first is still down.
    pub(crate) fn second_up(&mut self) {
        if let (Some((port, _)), Some(b)) = (self.touch, self.second.take()) {
            self.enqueue(port, format!("touch second-up {} {}", b.0, b.1), Kind::Down);
        }
    }

    /// A press with Option held.
    pub fn press_two(&mut self, at: (f32, f32), size: (f32, f32)) {
        let Some(a) = self.device_point(at, size) else { return };
        if let Some(b) = self.mirrored(a) { self.two_down(a, b); }
    }

    /// The first finger moved, by hand: the second mirrors it.
    pub(crate) fn drag_two(&mut self, a: Point) { if let Some(b) = self.mirrored(a) { self.two_move(a, b); } }

    /// A trackpad pinch over the screen. False when it is not one, or the screen is being picked from.
    pub fn magnify(&mut self, e: &MagnifyEvent, size: (f32, f32)) -> bool {
        // Ctrl with the wheel comes here too, but never says that it ended.
        if e.wheel || self.pick_mode { return false; }
        if e.phase == GesturePhase::Ended {
            if self.pinch.take().is_none() { return true; }
            if e.cancelled { self.cancel_touch(); return true; }
            self.second_up();
            if let Some((port, p)) = self.touch.take() { self.enqueue(port, format!("touch up {} {}", p.0, p.1), Kind::Input); }
            return true;
        }
        let Some(px) = self.screen_px() else { return true };
        if e.delta == 0.0 { return true; }
        if self.pinch.is_none() {
            // A finger is down by the mouse: not both.
            let (Some(at), None) = (self.device_point((e.x, e.y), size), self.touch) else { return true };
            let density = self.dev.size.map_or(px.0.min(px.1) as f32 / 411.0, |(dp, _)| px.0 as f32 / dp.max(1) as f32);
            let near = START_DP * density;
            let boxes = self.tree.iter().flat_map(|t| &t.nodes).map(|n| n.bounds);
            let p = begin(at, area(boxes, at, near, px), near, e.delta > 0.0);
            let (a, b) = fingers(p.at, p.from, p.across, px);
            self.two_down(a, b);
            if self.touch.is_none() { return true; }
            self.pinch = Some(p);
        }
        let Some(p) = &mut self.pinch else { return true };
        p.zoom = (p.zoom * (1.0 + e.delta).max(0.1)).clamp(0.05, 20.0);
        let (a, b) = fingers(p.at, p.from * p.zoom, p.across, px);
        self.two_move(a, b);
        true
    }
}

#[cfg(test)]
mod tests;
