//! An emulator's screen. It writes each frame into memory it shares with this process and says so over the
//! connection; from there it is copied once, into a buffer that goes round between here and Rune.

use std::sync::{Arc, Mutex};

use rune::NativeSurface;
use rune::native_surface::{ByteFrame, ColorInfo, Format, Matrix, PlaneRecycler, Transfer};

use std::sync::atomic::{AtomicU8, Ordering};

use super::Facts;
use super::grpc::{Conn, Fail};
use super::wire::{In, Out};
use crate::feed::Feed;
use crate::ffi::Shared;
use crate::model::Shot;

const RGBA: i64 = 1;

/// Buffers Rune is done with. As many as are ever in use at once: about three.
#[derive(Default)]
struct Pool(Mutex<Vec<Vec<u8>>>);
impl PlaneRecycler for Pool {
    fn recycle(&self, [plane, _]: [Vec<u8>; 2]) { self.0.lock().unwrap_or_else(|e| e.into_inner()).push(plane); }
}
impl Pool {
    fn take(&self, len: usize) -> Vec<u8> {
        let mut b = self.0.lock().unwrap_or_else(|e| e.into_inner()).pop().unwrap_or_default();
        // Another size only after a turn, so there is nothing to clear between frames.
        if b.len() != len { b.clear(); b.resize(len, 0); }
        b
    }
}

/// The size of a picture, from its `ImageFormat`. Zero while the display is off.
fn size(image: &[u8]) -> (u32, u32) {
    let f = In::bytes(image, 1);
    let (w, h) = (In::int(f, 3), In::int(f, 4));
    // No display is that large, and its bytes could not be counted.
    if w.max(h) > 1 << 16 { (0, 0) } else { (w as u32, h as u32) }
}

/// How far it is turned, in quarters: 1 with the phone's top to the left, 3 to the right.
fn turn(image: &[u8]) -> u8 { In::int(In::bytes(In::bytes(image, 1), 2), 1) as u8 & 3 }

/// Shows the emulator's frames until the UI stops the feed (`Ok`) or the emulator ends it. Between frames it waits
/// on the connection, so a still screen costs nothing.
pub fn watch(conn: Conn, facts: &Facts, turned: &AtomicU8, feed: &Feed) -> Result<(), String> {
    let mut conn = conn;
    let socket = conn.socket().map_err(|e| e.to_string())?;
    if !feed.on_stop(move || { socket.shutdown(std::net::Shutdown::Both).ok(); }) { return Ok(()); }
    let r = frames(&mut conn, facts, turned, feed);
    if feed.link.stopped() { Ok(()) } else { r.and(Err("the emulator ended the stream".into())) }
}

fn frames(conn: &mut Conn, facts: &Facts, turned: &AtomicU8, feed: &Feed) -> Result<(), String> {
    let say = |e: Fail| e.to_string();
    let shared = Shared::new(facts.px.0 as usize * facts.px.1 as usize * 4).map_err(|e| format!("no memory to share with the emulator: {e}"))?;
    let to = Out::default().int(1, 1).text(2, shared.name());
    conn.start("streamScreenshot", &Out::default().int(1, RGBA).message(6, to).0).map_err(say)?;
    let pool = Arc::new(Pool::default());
    let color = ColorInfo { matrix: Matrix::Bt709, transfer: Transfer::Srgb, ..ColorInfo::default() };
    let mut shown: Option<(NativeSurface, u32, u32)> = None;
    let mut stats = Stats::from_env();
    let mut n = 0;
    while let Some(mut image) = conn.next().map_err(say)? {
        // From the first answer on the emulator has the memory open, and a still screen may take long over the next.
        shared.unname();
        conn.limit(None);
        // Behind? The memory has the newest.
        while conn.ready().map_err(say)? { if let Some(newer) = conn.next().map_err(say)? { image = newer; } }
        let (w, h) = size(&image);
        if w == 0 || h == 0 { continue; }
        turned.store(turn(&image), Ordering::Relaxed);
        let began = std::time::Instant::now();
        let mut pixels = pool.take(w as usize * h as usize * 4);
        if !shared.copy(&mut pixels) { return Err(format!("the emulator sent a larger picture than its display: {w}×{h}")); }
        n += 1;
        let frame = ByteFrame::new(w, h, Format::Rgbx, color, [pixels, vec![]]);
        feed.mark();
        match &shown {
            Some((s, sw, sh)) if (*sw, *sh) == (w, h) => s.push_bytes_with_recycler(frame, n, pool.clone())?,
            _ => {
                let s = feed.surface();
                s.push_bytes_with_recycler(frame, n, pool.clone())?;
                feed.screen(s.clone(), w, h);
                shown = Some((s, w, h));
            }
        }
        if let Some(st) = &mut stats { st.frame(&image, began); }
    }
    Ok(())
}

/// One picture, by itself.
pub fn shot(conn: &mut Conn, turned: &AtomicU8) -> Result<Shot, Fail> {
    let image = conn.call("getScreenshot", &Out::default().int(1, RGBA).0)?;
    let ((w, h), rgba) = (size(&image), In::bytes(&image, 4));
    if w == 0 || rgba.len() != w as usize * h as usize * 4 { return Err(Fail::Status(9, "the emulator’s display is off".into())); }
    turned.store(turn(&image), Ordering::Relaxed);
    Ok(Shot::new(w, h, rgba.to_vec()))
}

/// How far it is turned now. While the display is off that stays as it was.
pub fn turned(conn: &mut Conn, turned: &AtomicU8) -> Result<(), Fail> {
    let image = conn.call("getScreenshot", &Out::default().int(1, RGBA).0)?;
    if size(&image).0 > 0 { turned.store(turn(&image), Ordering::Relaxed); }
    Ok(())
}

/// `VANGI_STATS=1`: a line a second on stderr while frames come.
struct Stats { since: std::time::Instant, frames: u32, lag_us: i64, copy: std::time::Duration, seq: u64, dropped: u64 }

impl Stats {
    fn from_env() -> Option<Stats> { std::env::var_os("VANGI_STATS").map(|_| Self::new(0)) }
    fn new(seq: u64) -> Stats { Stats { since: std::time::Instant::now(), frames: 0, lag_us: 0, copy: std::time::Duration::ZERO, seq, dropped: 0 } }
    fn frame(&mut self, image: &[u8], began: std::time::Instant) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as i64);
        let seq = In::int(image, 5);
        self.frames += 1;
        self.copy += began.elapsed();
        self.lag_us += now - In::int(image, 6) as i64;
        self.dropped += seq.saturating_sub(self.seq + 1);
        self.seq = seq;
        let secs = self.since.elapsed().as_secs_f64();
        if secs < 1.0 { return; }
        eprintln!("[emulator] {:.0} frames/s, {:.1} ms from drawn to here, {:.2} ms to copy and hand on, {} skipped", f64::from(self.frames) / secs,
            self.lag_us as f64 / f64::from(self.frames) / 1000.0, self.copy.as_secs_f64() * 1000.0 / f64::from(self.frames), self.dropped);
        *self = Self::new(seq);
    }
}
