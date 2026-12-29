//! As much gRPC as Google's emulator asks for: calls without encryption to this Mac, one at a time on a
//! connection, each with one request and either one answer or a stream of them. HTTP/2 from RFC 9113, and of
//! header compression (RFC 7541) only what a peer may use that was told to keep no table.

use std::io::{BufReader, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

const SERVICE: &str = "/android.emulation.control.EmulatorController/";
/// What the emulator may send ahead: a frame of a few pictures' size, so that a screenshot does not wait for us.
const WINDOW: u32 = 64 << 20;
/// The most one message may hold: a picture of the largest display.
const MAX_MESSAGE: usize = 128 << 20;
/// The most a frame may hold, and the room there is for a call until the other side says otherwise.
const MAX_FRAME: usize = 16 << 10;
const ROOM: i64 = 65_535;

const DATA: u8 = 0;
const HEADERS: u8 = 1;
const RST_STREAM: u8 = 3;
const SETTINGS: u8 = 4;
const PING: u8 = 6;
const GOAWAY: u8 = 7;
const WINDOW_UPDATE: u8 = 8;
const CONTINUATION: u8 = 9;
const END_STREAM: u8 = 1;
const ACK: u8 = 1;
const END_HEADERS: u8 = 4;
const PADDED: u8 = 8;
const PRIORITY: u8 = 0x20;

#[derive(Debug, PartialEq)]
pub enum Fail {
    /// Nothing came in time.
    TimedOut,
    /// The connection is refused or has ended.
    Gone(String),
    /// It answered, and not with yes: gRPC's code and what was said.
    Status(u32, String),
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Fail::TimedOut => write!(f, "the emulator did not answer"),
            Fail::Gone(why) => write!(f, "{why}"),
            Fail::Status(code, why) if why.is_empty() => write!(f, "the emulator refused (code {code})"),
            Fail::Status(_, why) => write!(f, "{why}"),
        }
    }
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Fail {
        match e.kind() {
            ErrorKind::WouldBlock | ErrorKind::TimedOut => Fail::TimedOut,
            ErrorKind::UnexpectedEof => Fail::Gone("the emulator closed the connection".into()),
            _ => Fail::Gone(e.to_string()),
        }
    }
}

struct Frame { kind: u8, flags: u8, stream: u32, body: Vec<u8> }

pub struct Conn {
    s: BufReader<TcpStream>,
    token: String,
    /// The call under way, or the last one.
    stream: u32,
    /// What may still be sent before the other side makes room, on the connection and in the call.
    room: (i64, i64),
    /// The room that each new call has.
    first: i64,
    /// Received and not yet given back as room, for the connection and for the call.
    taken: (u32, u32),
    /// Of the call: what has come of its next message, and how it ended.
    got: Vec<u8>,
    ended: Option<Result<(), Fail>>,
}

impl Conn {
    pub fn open(port: u16, token: &str, limit: Duration) -> Result<Conn, Fail> {
        let s = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), limit)?;
        s.set_nodelay(true).ok();
        s.set_write_timeout(Some(limit)).ok();
        s.set_read_timeout(Some(limit)).ok();
        let mut c = Conn { s: BufReader::with_capacity(64 << 10, s), token: token.to_owned(), stream: 0, room: (ROOM, ROOM), first: ROOM, taken: (0, 0), got: vec![], ended: Some(Ok(())) };
        // No header table, no pushes, much room for each call.
        let settings: Vec<u8> = [(1u16, 0u32), (2, 0), (4, WINDOW)].iter().flat_map(|(k, v)| k.to_be_bytes().into_iter().chain(v.to_be_bytes())).collect();
        let mut hello = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n".to_vec();
        frame(&mut hello, SETTINGS, 0, 0, &settings);
        frame(&mut hello, WINDOW_UPDATE, 0, 0, &(WINDOW - 65_535).to_be_bytes());
        c.send(&hello)?;
        Ok(c)
    }

    /// A handle on the socket, to shut it down from another thread.
    pub fn socket(&self) -> std::io::Result<TcpStream> { self.s.get_ref().try_clone() }

    pub fn limit(&self, limit: Option<Duration>) { self.s.get_ref().set_read_timeout(limit).ok(); }

    fn send(&mut self, bytes: &[u8]) -> Result<(), Fail> { Ok(self.s.get_mut().write_all(bytes)?) }

    /// Whether another call can be made on it: the last one has ended.
    pub fn idle(&self) -> bool { self.ended.is_some() }

    /// Starts a call. Its answers come from `next`.
    pub fn start(&mut self, method: &str, request: &[u8]) -> Result<(), Fail> {
        debug_assert!(self.idle());
        self.stream = if self.stream == 0 { 1 } else { self.stream + 2 };
        (self.got, self.ended, self.taken.1, self.room.1) = (vec![], None, 0, self.first);
        let mut head = vec![];
        for (k, v) in [(":method", "POST"), (":scheme", "http"), (":path", &format!("{SERVICE}{method}")), (":authority", "localhost"),
            ("te", "trailers"), ("content-type", "application/grpc"), ("user-agent", "vangi"), ("authorization", &format!("Bearer {}", self.token))] {
            if k == "authorization" && self.token.is_empty() { continue; }
            // A literal that nobody on the way may keep.
            head.push(0x10);
            for s in [k, v] { integer(&mut head, 0, 7, s.len()); head.extend_from_slice(s.as_bytes()); }
        }
        let mut body = vec![0];
        body.extend_from_slice(&(request.len() as u32).to_be_bytes());
        body.extend_from_slice(request);
        let mut out = vec![];
        frame(&mut out, HEADERS, END_HEADERS, self.stream, &head);
        // Most fit into one frame. A long text that is pasted does not, and waits until the other side has made room for it.
        let mut rest = &body[..];
        while !rest.is_empty() {
            let n = rest.len().min(MAX_FRAME).min(self.room.0.min(self.room.1).max(0) as usize);
            if n == 0 {
                self.send(&std::mem::take(&mut out))?;
                let f = self.read()?;
                self.take(f)?;
                if self.ended.is_some() { return Ok(()); } // refused before it was all there: `next` says why
                continue;
            }
            let (now, later) = rest.split_at(n);
            frame(&mut out, DATA, if later.is_empty() { END_STREAM } else { 0 }, self.stream, now);
            self.room = (self.room.0 - n as i64, self.room.1 - n as i64);
            rest = later;
        }
        self.send(&out)
    }

    /// The call's next message, or `None` once it has ended well.
    pub fn next(&mut self) -> Result<Option<Vec<u8>>, Fail> {
        loop {
            if let Some(len) = self.got.get(1..5).map(|l| u32::from_be_bytes([l[0], l[1], l[2], l[3]]) as usize) {
                if self.got[0] != 0 || len > MAX_MESSAGE { return Err(Fail::Gone("the emulator sent something odd".into())); }
                if self.got.len() >= len + 5 {
                    let rest = self.got.split_off(len + 5);
                    let mut whole = std::mem::replace(&mut self.got, rest);
                    whole.drain(..5);
                    return Ok(Some(whole));
                }
            }
            match self.ended.take() {
                Some(Ok(())) => { self.ended = Some(Ok(())); return Ok(None); }
                Some(Err(e)) => { self.ended = Some(Ok(())); return Err(e); }
                None => {}
            }
            let f = self.read()?;
            self.take(f)?;
        }
    }

    /// Whether a whole message has come already, so that the one before it is out of date. Reads only what is
    /// there.
    pub fn ready(&mut self) -> Result<bool, Fail> {
        loop {
            if self.got.get(1..5).is_some_and(|l| self.got.len() >= 5 + u32::from_be_bytes([l[0], l[1], l[2], l[3]]) as usize) { return Ok(true); }
            // Only a frame that is here in full: its head says how long it is.
            let b = self.s.buffer();
            if b.len() < 9 || b.len() < 9 + length(b) { return Ok(false); }
            let f = self.read()?;
            self.take(f)?;
        }
    }

    /// A call with one answer.
    pub fn call(&mut self, method: &str, request: &[u8]) -> Result<Vec<u8>, Fail> {
        self.start(method, request)?;
        let answer = self.next()?.unwrap_or_default();
        while self.next()?.is_some() {}
        Ok(answer)
    }

    fn read(&mut self) -> Result<Frame, Fail> {
        let mut head = [0; 9];
        self.s.read_exact(&mut head)?;
        let len = length(&head);
        let mut body = vec![0; len];
        self.s.read_exact(&mut body)?;
        Ok(Frame { kind: head[3], flags: head[4], stream: u32::from_be_bytes([head[5] & 0x7f, head[6], head[7], head[8]]), body })
    }

    fn take(&mut self, f: Frame) -> Result<(), Fail> {
        let word = |b: &[u8]| b.first_chunk().map_or(0, |b| u32::from_be_bytes(*b));
        let mine = f.stream == self.stream && self.ended.is_none();
        match f.kind {
            DATA => {
                self.give_back(f.body.len() as u32, mine)?;
                if mine {
                    self.got.extend_from_slice(unpadded(&f, false));
                    // The end of a call is in its last headers; without those it was cut short.
                    if f.flags & END_STREAM != 0 { self.ended = Some(Err(Fail::Gone("the emulator broke off its answer".into()))); }
                }
            }
            HEADERS => {
                let mut block = unpadded(&f, true).to_vec();
                let mut last = f.flags & END_HEADERS != 0;
                while !last {
                    let more = self.read()?;
                    if more.kind != CONTINUATION { return Err(Fail::Gone("the emulator sent something odd".into())); }
                    block.extend_from_slice(&more.body);
                    last = more.flags & END_HEADERS != 0;
                }
                if mine && f.flags & END_STREAM != 0 { self.ended = Some(outcome(&headers(&block))); }
            }
            RST_STREAM if mine => self.ended = Some(Err(Fail::Gone(format!("the emulator broke off its answer (code {})", word(&f.body))))),
            SETTINGS if f.flags & ACK == 0 => {
                // The room of a call is the only one of them that matters here. It holds for the one under way too.
                for s in f.body.chunks_exact(6).filter(|s| s[..2] == [0, 4]) {
                    let first = i64::from(word(&s[2..]));
                    self.room.1 += first - self.first;
                    self.first = first;
                }
                let mut out = vec![]; frame(&mut out, SETTINGS, ACK, 0, &[]);
                self.send(&out)?;
            }
            PING if f.flags & ACK == 0 => { let mut out = vec![]; frame(&mut out, PING, ACK, 0, &f.body); self.send(&out)?; }
            WINDOW_UPDATE if f.stream == 0 => self.room.0 += i64::from(word(&f.body) & 0x7fff_ffff),
            WINDOW_UPDATE if mine => self.room.1 += i64::from(word(&f.body) & 0x7fff_ffff),
            GOAWAY => return Err(Fail::Gone("the emulator is closing".into())),
            _ => {}
        }
        Ok(())
    }

    /// Makes room again for what was read, a good part of the window at a time.
    fn give_back(&mut self, n: u32, mine: bool) -> Result<(), Fail> {
        self.taken.0 += n;
        if mine { self.taken.1 += n; }
        let mut out = vec![];
        if self.taken.0 > WINDOW / 4 { frame(&mut out, WINDOW_UPDATE, 0, 0, &std::mem::take(&mut self.taken.0).to_be_bytes()); }
        if self.taken.1 > WINDOW / 4 { frame(&mut out, WINDOW_UPDATE, 0, self.stream, &std::mem::take(&mut self.taken.1).to_be_bytes()); }
        if out.is_empty() { Ok(()) } else { self.send(&out) }
    }
}

fn length(head: &[u8]) -> usize { u32::from_be_bytes([0, head[0], head[1], head[2]]) as usize }

fn frame(out: &mut Vec<u8>, kind: u8, flags: u8, stream: u32, body: &[u8]) {
    out.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..]);
    out.extend_from_slice(&[kind, flags]);
    out.extend_from_slice(&stream.to_be_bytes());
    out.extend_from_slice(body);
}

/// The body without what surrounds it.
fn unpadded(f: &Frame, head: bool) -> &[u8] {
    let mut b = &f.body[..];
    if f.flags & PADDED != 0 { if let Some((n, rest)) = b.split_first() { b = &rest[..rest.len().saturating_sub(*n as usize)]; } }
    if head && f.flags & PRIORITY != 0 { b = b.get(5..).unwrap_or_default(); }
    b
}

/// How the call went, from its last headers.
fn outcome(h: &[(String, String)]) -> Result<(), Fail> {
    let get = |k: &str| h.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    match get("grpc-status").map(str::parse) {
        Some(Ok(0)) => Ok(()),
        Some(Ok(code)) => Err(Fail::Status(code, percent(get("grpc-message").unwrap_or("")))),
        _ => Err(Fail::Gone("the emulator did not say how the call went".into())),
    }
}

/// `grpc-message` has everything but plain ASCII as `%XX`.
fn percent(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() {
        let hex = b.get(i + 1..i + 3).filter(|_| b[i] == b'%').and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A number in the low `bits` of a byte whose other bits are `first`, going on in the next bytes if need be.
fn integer(out: &mut Vec<u8>, first: u8, bits: u32, mut n: usize) {
    let most = (1usize << bits) - 1;
    if n < most { out.push(first | n as u8); return; }
    out.push(first | most as u8);
    n -= most;
    while n >= 128 { out.push(n as u8 | 128); n >>= 7; }
    out.push(n as u8);
}

fn read_integer(b: &mut &[u8], bits: u32) -> Option<usize> {
    let (first, mut rest) = b.split_first()?;
    let most = (1usize << bits) - 1;
    let mut n = *first as usize & most;
    if n == most {
        for shift in (0..28).step_by(7) {
            let (byte, r) = rest.split_first()?;
            rest = r;
            n += (*byte as usize & 127) << shift;
            if byte & 128 == 0 { *b = rest; return Some(n); }
        }
        return None;
    }
    *b = rest;
    Some(n)
}

fn read_text(b: &mut &[u8]) -> Option<String> {
    let packed = b.first()? & 128 != 0;
    let n = read_integer(b, 7)?;
    let (s, rest) = b.split_at_checked(n)?;
    *b = rest;
    // The emulator packs none of what is looked at here; of those that might, only a lone `0` matters.
    Some(if !packed { String::from_utf8_lossy(s).into_owned() } else if s == [0x07] { "0".into() } else { String::new() })
}

/// The headers in a block that are written out in full. Those from the standard's own table are not looked at:
/// none of gRPC's is in it.
fn headers(mut b: &[u8]) -> Vec<(String, String)> {
    let mut out = vec![];
    let b = &mut b;
    while let Some(&first) = b.first() {
        let one = if first & 0x80 != 0 { read_integer(b, 7).map(|_| None) }
            else if first & 0xe0 == 0x20 { read_integer(b, 5).map(|_| None) } // the size of the table
            else {
                let known = read_integer(b, if first & 0x40 != 0 { 6 } else { 4 });
                let name = if known == Some(0) { read_text(b) } else { known.map(|_| String::new()) };
                name.zip(read_text(b)).map(Some)
            };
        match one { Some(h) => out.extend(h), None => break }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_go_out_and_come_back() {
        for n in [0, 5, 126, 127, 128, 254, 255, 1337, 70_000] {
            let mut out = vec![];
            integer(&mut out, 0, 7, n);
            assert_eq!(read_integer(&mut &out[..], 7), Some(n));
        }
        // RFC 7541, C.1.2
        let mut out = vec![];
        integer(&mut out, 0, 5, 1337);
        assert_eq!(out, [31, 154, 10]);
        assert_eq!(read_integer(&mut &[31, 154][..], 5), None);
        assert_eq!(read_integer(&mut &[127, 255, 255, 255, 255, 255, 255][..], 7), None);
    }

    #[test]
    fn the_status_is_found_among_headers() {
        let block = |name: &str, value: &str| { let mut b = vec![0x40]; for s in [name, value] { integer(&mut b, 0, 7, s.len()); b.extend_from_slice(s.as_bytes()); } b };
        // The table's size, `:status 200` from the standard's table, a known name with its own value, and one to know.
        let mut b = vec![0x20, 0x88, 0x5f, 2, b'h', b'i'];
        b.extend(block("grpc-status", "0"));
        assert_eq!(outcome(&headers(&b)), Ok(()));
        let mut b = block("grpc-status", "3");
        b.extend(block("grpc-message", "no%20display 7%"));
        assert_eq!(outcome(&headers(&b)), Err(Fail::Status(3, "no display 7%".into())));
        assert!(matches!(outcome(&headers(&[0x88])), Err(Fail::Gone(_))));
        assert_eq!(headers(&[0x40, 50, b'a']), []);
    }
}
