//! The only unsafe code here: `kill(pid, 0)`, file locks, the camera's permission (native/camera.m), Apple's map (native/map.m), memory shared with Google's emulator, and apksim's C
//! client for `surfacewatch` (native/surfaceclient.h), which hands over an instance's screen as IOSurfaces. Rune
//! imports those as textures, so a frame reaches the window with no pixel copied by this process.

#![allow(unsafe_code)]

unsafe extern "C" { safe fn kill(pid: i32, sig: i32) -> i32; }

/// Whether `pid` is a running process of this user. Signal 0 checks and sends nothing.
pub fn alive(pid: u32) -> bool { i32::try_from(pid).is_ok_and(|p| p > 0 && kill(p, 0) == 0) }

/// `struct flock`, whose fields stand in another order on Linux.
#[repr(C)]
#[cfg(target_os = "macos")]
struct Flock { start: i64, len: i64, pid: i32, kind: i16, whence: i16 }
#[repr(C)]
#[cfg(not(target_os = "macos"))]
struct Flock { kind: i16, whence: i16, start: i64, len: i64, pid: i32 }

unsafe extern "C" { fn fcntl(fd: i32, cmd: i32, ...) -> i32; }

/// `fcntl` with a write lock on the whole file, the kind Java takes. `None` when it fails.
fn write_lock(f: &std::fs::File, cmd: i32) -> Option<Flock> {
    use std::os::fd::AsRawFd;
    let mut l = Flock { start: 0, len: 0, pid: 0, kind: if cfg!(target_os = "macos") { 3 } else { 1 }, whence: 0 };
    // SAFETY: the descriptor is open while `f` is borrowed; both commands used here take a `struct flock *`, valid for the call.
    (unsafe { fcntl(f.as_raw_fd(), cmd, &raw mut l) } == 0).then_some(l)
}

/// The process that has this file locked. Asks only: takes no lock itself.
pub fn lock_holder(f: &std::fs::File) -> Option<u32> {
    let l = write_lock(f, if cfg!(target_os = "macos") { 7 } else { 5 })?; // F_GETLK
    u32::try_from(l.pid).ok().filter(|p| *p > 0 && l.kind != 2) // F_UNLCK: nobody
}

/// Locks a file open for writing, until any handle this process has on it is closed. False: someone else has it.
pub fn lock(f: &std::fs::File) -> bool { write_lock(f, if cfg!(target_os = "macos") { 8 } else { 6 }).is_some() } // F_SETLK

unsafe extern "C" {
    fn shm_open(name: *const std::ffi::c_char, flags: i32, ...) -> i32;
    fn shm_unlink(name: *const std::ffi::c_char) -> i32;
    fn mmap(at: *mut std::ffi::c_void, len: usize, prot: i32, flags: i32, fd: i32, offset: i64) -> *mut std::ffi::c_void;
    fn munmap(at: *mut std::ffi::c_void, len: usize) -> i32;
}

/// Memory that another program writes pictures into. It has a name until `unname`, by which this user's programs
/// can open it; it is no file, so nothing of it reaches the disk.
pub struct Shared { name: std::ffi::CString, at: std::ptr::NonNull<u8>, len: usize, named: std::sync::atomic::AtomicBool }

// SAFETY: `at` is a mapping of its own that lives until Drop, and is only ever read, by copying.
unsafe impl Send for Shared {}

impl Shared {
    pub fn new(len: usize) -> std::io::Result<Shared> {
        use std::io::Error;
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        // At most 31 characters on a Mac.
        let name = std::ffi::CString::new(format!("/vangi-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))?;
        let (create, excl) = if cfg!(target_os = "macos") { (0x200, 0x800) } else { (0o100, 0o200) };
        // SAFETY: a NUL-terminated name; with O_CREAT the mode is read, as an int.
        let fd = unsafe { shm_open(name.as_ptr(), 2 | create | excl, 0o600i32) }; // O_RDWR
        if fd < 0 { return Err(Error::last_os_error()); }
        // SAFETY: a descriptor just opened, that nothing else owns.
        let file = unsafe { std::fs::File::from_raw_fd(fd) };
        // SAFETY: a new shared, readable mapping of an open descriptor, wherever the system likes.
        let made = file.set_len(len as u64).and_then(|()| match unsafe { mmap(std::ptr::null_mut(), len, 1, 1, file.as_raw_fd(), 0) } {
            at if at as isize == -1 => Err(Error::last_os_error()),
            at => std::ptr::NonNull::new(at.cast::<u8>()).ok_or_else(|| Error::other("no memory to share")),
        });
        match made {
            Ok(at) => Ok(Shared { name, at, len, named: true.into() }),
            // SAFETY: a NUL-terminated name.
            Err(e) => { unsafe { shm_unlink(name.as_ptr()) }; Err(e) }
        }
    }

    pub fn name(&self) -> &str { self.name.to_str().unwrap_or("") }

    /// Takes the name away once the other side has it open: the memory then goes with the two programs, however they end.
    pub fn unname(&self) {
        // SAFETY: a NUL-terminated name, given away once.
        if self.named.swap(false, std::sync::atomic::Ordering::Relaxed) { unsafe { shm_unlink(self.name.as_ptr()) }; }
    }

    /// Fills `out` from the start of the memory. False when it is not that long. The other program may be writing: then
    /// part of what is copied is from its next picture.
    pub fn copy(&self, out: &mut [u8]) -> bool {
        if out.len() > self.len { return false; }
        // SAFETY: both are valid for this length and apart; any bytes are valid ones.
        unsafe { std::ptr::copy_nonoverlapping(self.at.as_ptr().cast_const(), out.as_mut_ptr(), out.len()) };
        true
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.unname();
        // SAFETY: mapped in `new` with this length, and never used after this.
        unsafe { munmap(self.at.as_ptr().cast(), self.len) };
    }
}

#[cfg(target_os = "macos")]
mod camera {
    unsafe extern "C" {
        pub safe fn vangi_camera_status() -> i32;
        pub safe fn vangi_camera_can_ask() -> i32;
        pub safe fn vangi_camera_ask();
        pub fn vangi_camera_own(out: *mut std::ffi::c_char, len: usize) -> i32;
    }
}

/// What macOS says to this app using the camera. 0: not asked yet, 3: allowed, others: refused.
#[cfg(target_os = "macos")]
pub fn camera_status() -> i32 { camera::vangi_camera_status() }
/// Whether this process may ask at all.
#[cfg(target_os = "macos")]
pub fn camera_can_ask() -> bool { camera::vangi_camera_can_ask() != 0 }
/// Asks the user, and waits for the answer.
#[cfg(target_os = "macos")]
pub fn camera_ask() { camera::vangi_camera_ask() }
/// The unique ID of the camera built into this Mac.
#[cfg(target_os = "macos")]
pub fn camera_own() -> Option<String> {
    let mut id = [0u8; 256];
    // SAFETY: the buffer is valid for its length, and is filled with a NUL-terminated string when this answers yes.
    (unsafe { camera::vangi_camera_own(id.as_mut_ptr().cast(), id.len()) } != 0).then_some(())?;
    Some(std::ffi::CStr::from_bytes_until_nul(&id).ok()?.to_str().ok()?.to_owned())
}

#[cfg(not(target_os = "macos"))]
pub fn camera_status() -> i32 { 3 }
#[cfg(not(target_os = "macos"))]
pub fn camera_can_ask() -> bool { false }
#[cfg(not(target_os = "macos"))]
pub fn camera_ask() {}
#[cfg(not(target_os = "macos"))]
pub fn camera_own() -> Option<String> { None }

#[cfg(target_os = "macos")]
mod map {
    use std::ffi::{CStr, CString, c_char, c_void};

    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use rune::NativeView;

    type Click = Box<dyn Fn(f64, f64)>;

    unsafe extern "C" {
        fn vangi_map_new(into: *mut c_void, lat: f64, lon: f64, picked: extern "C" fn(*mut c_void, f64, f64), to: *mut c_void) -> *mut c_void;
        fn vangi_map_show(map: *mut c_void, lat: f64, lon: f64, span: f64);
        fn vangi_map_free(map: *mut c_void);
        fn vangi_map_guess(words: *const c_char) -> *mut c_char;
        fn vangi_map_find(words: *const c_char) -> *mut c_char;
        fn free(p: *mut c_void);
    }

    /// Apple's map in a view of the window. As that view it stays on the main thread, for a pointer cannot be sent.
    pub struct Map { map: *mut c_void, click: *mut Click }

    extern "C" fn picked(to: *mut c_void, lat: f64, lon: f64) {
        // SAFETY: `to` is the `Click` of a `Map` that has not been dropped, which is what stops these calls, on this same thread.
        unsafe { (*to.cast::<Click>())(lat, lon) }
    }

    impl Map {
        /// `None` when there is no window to have it in, or no MapKit.
        pub fn new(into: &NativeView, at: (f64, f64), click: Click) -> Option<Map> {
            let RawWindowHandle::AppKit(view) = into.window_handle().ok()?.as_raw() else { return None };
            let click = Box::into_raw(Box::new(click));
            // SAFETY: the handle is a live NSView and is only given on the main thread. `click` lives until Drop.
            let map = unsafe { vangi_map_new(view.ns_view.as_ptr(), at.0, at.1, picked, click.cast()) };
            let made = Map { map, click };
            (!map.is_null()).then_some(made)
        }

        pub fn show(&self, at: (f64, f64), span: f64) {
            // SAFETY: made by `vangi_map_new` on this thread, and not freed yet.
            unsafe { vangi_map_show(self.map, at.0, at.1, span) }
        }
    }

    impl Drop for Map {
        fn drop(&mut self) {
            // SAFETY: each was made in `new` and is given back once; after the first line nobody calls `click`.
            unsafe {
                if !self.map.is_null() { vangi_map_free(self.map); }
                drop(Box::from_raw(self.click));
            }
        }
    }

    fn ask(words: &str, of: unsafe extern "C" fn(*const c_char) -> *mut c_char) -> String {
        let Ok(words) = CString::new(words) else { return String::new() };
        // SAFETY: a NUL-terminated text goes in, and one that is ours to free comes out.
        unsafe {
            let said = of(words.as_ptr());
            if said.is_null() { return "!".into(); }
            let text = CStr::from_ptr(said).to_string_lossy().into_owned();
            free(said.cast());
            text
        }
    }
    /// Both wait for the main thread, so they are not for it.
    pub fn map_guess(words: &str) -> String { ask(words, vangi_map_guess) }
    pub fn map_find(words: &str) -> String { ask(words, vangi_map_find) }
}
#[cfg(target_os = "macos")]
pub use map::{Map, map_find, map_guess};

#[cfg(not(target_os = "macos"))]
pub struct Map;
#[cfg(not(target_os = "macos"))]
impl Map {
    pub fn new(_: &rune::NativeView, _: (f64, f64), _: Box<dyn Fn(f64, f64)>) -> Option<Map> { None }
    pub fn show(&self, _: (f64, f64), _: f64) {}
}
#[cfg(not(target_os = "macos"))]
pub fn map_guess(_: &str) -> String { "!".into() }
#[cfg(not(target_os = "macos"))]
pub fn map_find(_: &str) -> String { "!".into() }

#[cfg(target_os = "macos")]
pub use mac::watch;

#[cfg(not(target_os = "macos"))]
pub fn watch(_: u16, _: Option<&std::ffi::CStr>, _: &crate::feed::Feed) -> Result<(), String> { Err("shared surfaces are Mac only".into()) }

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{CStr, c_char, c_int, c_void};
    use std::ptr::{NonNull, null};
    use std::sync::{Arc, Mutex, Weak};
    use std::time::{Duration, Instant};

    use rune::NativeSurface;
    use rune::native_surface::{ColorInfo, Matrix, Transfer, macos::PixelBuffer};

    use crate::feed::Feed;

    #[repr(C)]
    struct RawClient { _opaque: [u8; 0] }

    /// `ApksimSurfaceFrame`.
    #[repr(C)]
    struct Frame {
        surface: *mut c_void,
        seq: i64,
        index: c_int,
        generation: c_int,
        width: c_int,
        height: c_int,
        present_us: i64,
        copy_us: c_int,
        dropped: i64,
    }

    unsafe extern "C" {
        fn apksim_surface_attach(port: c_int, token: *const c_char, err: *mut c_char, err_len: usize) -> *mut RawClient;
        fn apksim_surface_next(c: *mut RawClient, f: *mut Frame, timeout_ms: c_int) -> c_int;
        fn apksim_surface_release(c: *mut RawClient, seq: i64);
        fn apksim_surface_interrupt(c: *mut RawClient);
        fn apksim_surface_close(c: *mut RawClient);
    }

    /// What any thread may do with the connection: write releases, and shut it down.
    struct Client { raw: NonNull<RawClient>, writing: Mutex<()> }

    // SAFETY: `release` and `interrupt` only read the client's `fd`, which is fixed from attach to
    // close; close runs once, in Drop, when no other reference is left. All that changes the
    // client (`next`) goes through `Reader`, which is neither Clone nor shared.
    unsafe impl Send for Client {}
    // SAFETY: as above; `writing` keeps two releases from interleaving on the socket.
    unsafe impl Sync for Client {}

    impl Client {
        fn release(&self, seq: i64) {
            let _one = self.writing.lock().unwrap_or_else(|e| e.into_inner());
            // SAFETY: `raw` is live until Drop.
            unsafe { apksim_surface_release(self.raw.as_ptr(), seq) }
        }
        // SAFETY: `raw` is live until Drop, so the call returns before any close.
        fn interrupt(&self) { unsafe { apksim_surface_interrupt(self.raw.as_ptr()) } }
    }

    impl Drop for Client {
        // SAFETY: the last reference, so nothing else uses `raw`.
        fn drop(&mut self) { unsafe { apksim_surface_close(self.raw.as_ptr()) } }
    }

    struct Reader(Arc<Client>);

    impl Reader {
        fn attach(port: u16, token: Option<&CStr>) -> Result<Reader, String> {
            let mut err = [0 as c_char; 256];
            // SAFETY: a null token means none, and another is NUL-terminated and only read during the call; `err` is writable for its length and ends up NUL-terminated.
            let raw = unsafe { apksim_surface_attach(port.into(), token.map_or(null(), CStr::as_ptr), err.as_mut_ptr(), err.len()) };
            match NonNull::new(raw) {
                Some(raw) => Ok(Reader(Arc::new(Client { raw, writing: Mutex::new(()) }))),
                // SAFETY: zeroed above, and vsnprintf terminates what it writes.
                None => Err(unsafe { CStr::from_ptr(err.as_ptr()) }.to_string_lossy().trim().to_owned()),
            }
        }

        /// The next frame, `None` when none came in `timeout_ms` (-1: wait for ever), `Err` at the end.
        /// The frame's surface belongs to the client's ring: use it before calling this again.
        fn next(&mut self, timeout_ms: c_int) -> Result<Option<Frame>, ()> {
            let mut f = std::mem::MaybeUninit::<Frame>::uninit();
            // SAFETY: `&mut self` on the only Reader: no other `next` runs. 1 means `f` was filled in.
            match unsafe { apksim_surface_next(self.0.raw.as_ptr(), f.as_mut_ptr(), timeout_ms) } {
                1 => Ok(Some(unsafe { f.assume_init() })),
                0 => Ok(None),
                _ => Err(()),
            }
        }
    }

    /// An instance draws its current screen at once when a watch starts; this is how long to believe that.
    const FIRST_FRAME_MS: c_int = 3000;

    /// Shows the instance's frames until the UI stops the feed (`Ok`) or the instance ends it (`Err`).
    /// Blocks on the socket between frames, so a still screen costs nothing.
    pub fn watch(port: u16, token: Option<&CStr>, feed: &Feed) -> Result<(), String> {
        let mut reader = Reader::attach(port, token)?;
        // Weak, so a last frame still on screen does not keep the connection and its ring of four alive.
        let client = Arc::downgrade(&reader.0);
        let c = client.clone();
        if !feed.on_stop(move || { if let Some(c) = c.upgrade() { c.interrupt() } }) { return Ok(()); }

        let ended = |why: &str| if feed.link.stopped() { Ok(()) } else { Err(why.to_owned()) };
        let mut shown: Option<(NativeSurface, c_int, c_int)> = None;
        let mut stats = Stats::from_env(port);
        loop {
            let mut frame = match reader.next(if shown.is_none() { FIRST_FRAME_MS } else { -1 }) {
                Ok(Some(f)) => f,
                Ok(None) => return ended("no frame came"),
                Err(()) => return ended("the instance ended the stream"),
            };
            let mut buffer = import(&frame, client.clone())?;
            // Behind? Show only the newest frame that has already arrived. The one in hand is retained before each look: a
            // new size may have come with no frame yet, and then its surface is gone from the ring. Replaced, it goes back.
            loop {
                match reader.next(0) {
                    Ok(Some(newer)) => { buffer = import(&newer, client.clone())?; frame = newer; }
                    Ok(None) => break,
                    Err(()) => return ended("the instance ended the stream"),
                }
            }
            feed.mark();
            match &shown {
                Some((s, w, h)) if (*w, *h) == (frame.width, frame.height) => s.push(buffer, frame.seq as u64)?,
                _ => {
                    let s = feed.surface();
                    s.push(buffer, frame.seq as u64)?;
                    feed.screen(s.clone(), frame.width as u32, frame.height as u32);
                    shown = Some((s, frame.width, frame.height));
                }
            }
            if let (Some(st), Some((s, ..))) = (&mut stats, &shown) { st.frame(&frame, s); }
        }
    }

    /// Wraps the frame's surface for Rune, which gives it back to the instance once the last GPU
    /// command reading it is done (or at once, if a newer frame replaced it undrawn).
    fn import(f: &Frame, client: Weak<Client>) -> Result<PixelBuffer, String> {
        let color = ColorInfo { matrix: Matrix::Bt709, transfer: Transfer::Srgb, ..ColorInfo::default() };
        let seq = f.seq;
        // SAFETY: a live IOSurfaceRef from the client's current ring, which `from_iosurface` retains. The
        // instance does not draw into it again until `r SEQ`, sent only by the release callback.
        let buffer = unsafe { PixelBuffer::from_iosurface(f.surface, color) }?;
        Ok(buffer.on_release(move || { if let Some(c) = client.upgrade() { c.release(seq) } }))
    }

    /// `VANGI_STATS=1`: a line a second on stderr while frames come.
    struct Stats { port: u16, since: Instant, frames: u32, lag_us: i64, draws: u64, dropped: i64 }

    impl Stats {
        fn from_env(port: u16) -> Option<Stats> {
            std::env::var_os("VANGI_STATS")?;
            Some(Stats { port, since: Instant::now(), frames: 0, lag_us: 0, draws: 0, dropped: 0 })
        }
        fn frame(&mut self, f: &Frame, s: &NativeSurface) {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as i64);
            self.frames += 1;
            self.lag_us += now - f.present_us;
            let secs = self.since.elapsed();
            if secs < Duration::from_secs(1) { return; }
            let draws = s.counts().0;
            eprintln!("[frames :{}] {:.0}/s in, {:.0}/s drawn, {:.2} ms from present to here, {} dropped", self.port,
                f64::from(self.frames) / secs.as_secs_f64(), draws.saturating_sub(self.draws) as f64 / secs.as_secs_f64(),
                self.lag_us as f64 / f64::from(self.frames) / 1000.0, f.dropped - self.dropped);
            *self = Stats { port: self.port, since: Instant::now(), frames: 0, lag_us: 0, draws, dropped: f.dropped };
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use std::ffi::{CString, c_char, c_void};
    use std::io::{BufRead, BufReader, Write};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::feed::{Feed, Link};
    use crate::model::Msg;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;
        static kIOSurfaceWidth: *const c_void;
        static kIOSurfaceHeight: *const c_void;
        static kIOSurfaceBytesPerElement: *const c_void;
        static kIOSurfacePixelFormat: *const c_void;
        fn CFDictionaryCreate(a: *const c_void, keys: *const *const c_void, values: *const *const c_void, n: isize, k: *const c_void, v: *const c_void) -> *const c_void;
        fn CFNumberCreate(a: *const c_void, kind: isize, value: *const i32) -> *const c_void;
        fn CFRelease(o: *const c_void);
        fn IOSurfaceCreate(d: *const c_void) -> *mut c_void;
        fn IOSurfaceCreateMachPort(s: *mut c_void) -> u32;
        static bootstrap_port: u32;
        fn bootstrap_look_up(b: u32, name: *const c_char, to: *mut u32) -> i32;
        fn mach_msg(m: *mut Ring, option: i32, send: u32, receive: u32, name: u32, timeout: u32, notify: u32) -> i32;
    }

    /// `RingRcv` of the client without its trailer: how an instance hands over its four surfaces.
    #[repr(C)]
    struct Ring { bits: u32, size: u32, remote: u32, local: u32, voucher: u32, id: i32, count: u32, ports: [[u32; 3]; 4], says: [i32; 4] }

    /// Sends a ring of new surfaces, which nobody holds but who gets them.
    fn ring(to: u32, generation: i32, w: i32, h: i32) {
        // SAFETY: CoreFoundation objects made and released here; the message is laid out as the client reads it.
        unsafe {
            let ports = std::array::from_fn(|_| {
                let values = [w, h, 4, 0x4247_5241].map(|n| CFNumberCreate(std::ptr::null(), 3, &n)); // 'BGRA'
                let keys = [kIOSurfaceWidth, kIOSurfaceHeight, kIOSurfaceBytesPerElement, kIOSurfacePixelFormat];
                let d = CFDictionaryCreate(std::ptr::null(), keys.as_ptr(), values.as_ptr(), 4, &raw const kCFTypeDictionaryKeyCallBacks, &raw const kCFTypeDictionaryValueCallBacks);
                let s = IOSurfaceCreate(d);
                assert!(!s.is_null());
                let port = IOSurfaceCreateMachPort(s);
                for o in values { CFRelease(o); }
                CFRelease(d);
                CFRelease(s);
                [port, 0, 17 << 16] // MACH_MSG_TYPE_MOVE_SEND, a port descriptor
            });
            let size = size_of::<Ring>() as u32;
            let mut m = Ring { bits: 0x8000_0000 | 19, size, remote: to, local: 0, voucher: 0, id: 0x51, count: 4, ports, says: [generation, w, h, 4] };
            assert_eq!(mach_msg(&mut m, 1, size, 0, 0, 0, 0), 0);
        }
    }

    /// The screen turns while a frame is still being taken in: the new ring is announced, its first frame not yet.
    #[test]
    fn a_frame_outlives_its_ring() {
        // A surface used after it was freed mostly looks fine; with this set it ends the process.
        if std::env::var_os("NSZombieEnabled").is_none() {
            let out = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "ffi::tests::a_frame_outlives_its_ring"]).env("NSZombieEnabled", "YES").output().unwrap();
            assert!(out.status.success(), "{}: {}", out.status, String::from_utf8_lossy(&out.stdout));
            return;
        }
        // With the first surface macOS looks through the program's folder: seconds, in one that many builds have filled.
        // SAFETY: a descriptor without a size makes none, which is all that is wanted.
        unsafe {
            let d = CFDictionaryCreate(std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, std::ptr::null(), std::ptr::null());
            let s = IOSurfaceCreate(d);
            if !s.is_null() { CFRelease(s); }
            CFRelease(d);
        }
        let feed = Feed { link: Arc::new(Link::default()), inbox: Default::default(), waker: None, frames: Default::default() };
        let (link, inbox, shown) = (feed.link.clone(), feed.inbox.clone(), feed.inbox.clone());
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let instance = std::thread::spawn(move || {
            let mut s = server.accept().unwrap().0;
            let mut lines = BufReader::new(s.try_clone().unwrap()).lines();
            assert_eq!(lines.next().unwrap().unwrap(), "stats");
            writeln!(s, "ok pid={}", std::process::id()).unwrap();
            let name = lines.next().unwrap().unwrap();
            let name = CString::new(name.strip_prefix("surfacewatch ").unwrap()).unwrap();
            let mut to = 0;
            // SAFETY: a NUL-terminated name, and a place for the port.
            assert_eq!(unsafe { bootstrap_look_up(bootstrap_port, name.as_ptr(), &mut to) }, 0);
            writeln!(s, "ok surfacewatch").unwrap();
            for n in 0..20 {
                let (w, h) = if n % 2 == 0 { (64, 128) } else { (128, 64) };
                ring(to, 2 * n, w, h);
                ring(to, 2 * n + 1, h, w);
                // In one piece, so that both are there when the frame is read.
                s.write_all(format!("s {} {w} {h} 4\nf {n} 0 0 0 0\ns {} {h} {w} 4\n", 2 * n, 2 * n + 1).as_bytes()).unwrap();
                // On a busy Mac the next would otherwise overtake it, and it would be left out.
                let end = Instant::now() + Duration::from_secs(2);
                while shown.lock().unwrap().len() <= n as usize && Instant::now() < end { std::thread::sleep(Duration::from_millis(1)); }
            }
            // Every frame but the one on screen comes back.
            lines.map_while(Result::ok).take(19).collect::<Vec<_>>()
        });
        let reader = std::thread::spawn(move || watch(port, None, &feed));
        let end = Instant::now() + Duration::from_secs(10);
        while inbox.lock().unwrap().len() < 20 && Instant::now() < end && !reader.is_finished() { std::thread::sleep(Duration::from_millis(2)); }
        let sizes: Vec<_> = inbox.lock().unwrap().drain(..).map(|m| match m { Msg::Screen(_, _, w, h) => (w, h), _ => panic!("not a screen") }).collect();
        link.stop();
        assert_eq!(reader.join().unwrap(), Ok(()));
        assert_eq!(sizes, [(64, 128), (128, 64)].repeat(10));
        instance.join().unwrap();
    }
}
