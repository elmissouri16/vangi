//! The hand-off between a thread reading an instance's frames and the UI. Frames themselves never
//! pass through here: they go from the reader into a `NativeSurface` the view already shows. Only
//! a new screen (the first frame, or a new size) is a message.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rune::{NativeSurface, Waker};

use crate::model::Msg;

type Cancel = Box<dyn FnOnce() + Send>;

/// Shared by the reader and the UI: ends the reader, and says whether frames have come.
#[derive(Default)]
pub struct Link { stopped: AtomicBool, dirty: AtomicBool, cancel: Mutex<Option<Cancel>> }

impl Link {
    pub fn stop(&self) {
        let cancel = { let mut c = self.cancel.lock().unwrap(); self.stopped.store(true, Ordering::SeqCst); c.take() };
        if let Some(c) = cancel { c() }
    }
    pub fn stopped(&self) -> bool { self.stopped.load(Ordering::SeqCst) }
    /// A frame has come since `clear_dirty`, so the UI tree may have changed.
    pub fn dirty(&self) -> bool { self.dirty.load(Ordering::SeqCst) }
    pub fn clear_dirty(&self) { self.dirty.store(false, Ordering::SeqCst); }
}

/// The reader's end.
pub struct Feed { pub link: Arc<Link>, pub inbox: Arc<Mutex<Vec<Msg>>>, pub waker: Option<Waker> }

impl Feed {
    /// `cancel` runs once when the UI stops the feed, to wake a reader blocked on its socket.
    /// False (and `cancel` is not kept) when it has already been stopped.
    pub fn on_stop(&self, cancel: impl FnOnce() + Send + 'static) -> bool {
        let mut c = self.link.cancel.lock().unwrap();
        if self.link.stopped() { return false; }
        *c = Some(Box::new(cancel));
        true
    }

    /// An empty surface that wakes the window at each frame pushed into it.
    pub fn surface(&self) -> NativeSurface {
        let s = NativeSurface::new();
        if let Some(w) = &self.waker { s.set_waker(w.clone()); }
        s
    }

    /// Call before pushing a frame, so the wake that follows finds it set.
    pub fn mark(&self) { self.link.dirty.store(true, Ordering::SeqCst); }

    /// Shows `surface`, which already holds a frame of this size, from now on.
    pub fn screen(&self, surface: NativeSurface, w: u32, h: u32) { self.send(Msg::Screen(self.link.clone(), surface, w, h)); }

    pub fn send(&self, msg: Msg) {
        self.inbox.lock().unwrap().push(msg);
        if let Some(w) = &self.waker { w() }
    }
}
