//! Talks to a running apksim over its `--control` channel: one line out, one line back, on
//! `127.0.0.1:PORT`. Instances are found the way `scripts/ctl.py` finds them: each one writes
//! `control.port` and `launch.info` under `<state>/tmp/<pid>/`.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use crate::feed::Feed;
use crate::model::{Instance, Shot};
use crate::skin::SkinInfo;

/// What the UI needs from apksim. `Live` is the real thing; `crate::mock::Mock` stands in for
/// headless checks on a machine with no simulator.
pub trait Backend: Send + Sync {
    fn instances(&self) -> Vec<Instance>;
    /// One control command, answered with the reply line (without its newline).
    fn command(&self, port: u16, cmd: &str) -> Result<String, String>;
    /// Several questions at once, for the price of little more than one. Only for reads: if the
    /// connection breaks they are all asked again.
    fn ask(&self, port: u16, cmds: &[&str]) -> Vec<Result<String, String>> { cmds.iter().map(|c| self.command(port, c)).collect() }
    fn screenshot(&self, inst: &Instance) -> Result<Shot, String>;
    fn launch(&self, apk: &str) -> Result<String, String>;
    /// Shows the instance's frames as it draws them, until the feed is stopped (`Ok`) or fails. Blocks:
    /// runs on a thread of its own. While it works, `screenshot` is not used.
    fn watch(&self, _: &Instance, _: &Feed) -> Result<(), String> { Err("no frame stream".into()) }
    /// The skins apksim has.
    fn skins(&self) -> Result<Vec<SkinInfo>, String> { Ok(vec![]) }
    /// A skin's picture, full size and upright.
    fn skin_picture(&self, _: &SkinInfo) -> Result<Shot, String> { Err("no skins".into()) }
}

/// Some refusals come without the `error:` prefix.
fn verdict(reply: String) -> Result<String, String> {
    if ["unknown command: ", "unknown key: ", "usage: ", "no permission request is waiting"].iter().any(|p| reply.starts_with(p)) { return Err(reply); }
    match reply.strip_prefix("error:") { Some(e) => Err(e.trim().to_owned()), None => Ok(reply) }
}

/// Connections kept open per port, for the next command: apksim answers any number on one, and each
/// new one costs it a thread.
type Kept = Mutex<HashMap<u16, Vec<BufReader<TcpStream>>>>;
/// The input worker and a tree read may be talking at once; more than that is not worth keeping.
const KEEP: usize = 2;

pub struct Live { state: PathBuf, kept: Kept }

impl Live {
    pub fn new() -> Self { Self::at(state_dir()) }
    pub fn at(state: PathBuf) -> Self { Live { state, kept: Kept::default() } }

    fn connect(port: u16) -> Result<BufReader<TcpStream>, String> {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let s = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).map_err(|e| format!("port {port}: {e}"))?;
        s.set_read_timeout(Some(Duration::from_secs(20))).ok();
        s.set_nodelay(true).ok();
        Ok(BufReader::new(s))
    }

    /// Sends the lines together and reads one back for each. `Ok(None)`: the other end had closed the connection.
    fn exchange(s: &mut BufReader<TcpStream>, cmds: &[&str]) -> Result<Option<Vec<String>>, String> {
        let closed = |e: &std::io::Error| matches!(e.kind(), ErrorKind::BrokenPipe | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted);
        let failed = |e: std::io::Error| if closed(&e) { Ok(None) } else { Err(e.to_string()) };
        let lines: String = cmds.iter().flat_map(|c| [c, "\n"]).collect();
        if let Err(e) = s.get_mut().write_all(lines.as_bytes()) { return failed(e); }
        let mut replies = Vec::with_capacity(cmds.len());
        for _ in cmds {
            let mut reply = String::new();
            match s.read_line(&mut reply) {
                Ok(0) => return Ok(None),
                Ok(_) => replies.push(reply.trim_end().to_owned()),
                Err(e) => return failed(e),
            }
        }
        Ok(Some(replies))
    }

    /// The same over a kept connection, or a new one when none is kept or it had been closed since.
    fn talk(&self, port: u16, cmds: &[&str]) -> Result<Vec<String>, String> {
        let kept = self.kept.lock().unwrap().get_mut(&port).and_then(Vec::pop);
        let mut answered = None;
        if let Some(mut s) = kept { answered = Self::exchange(&mut s, cmds)?.map(|r| (s, r)); }
        let (s, replies) = match answered {
            Some(a) => a,
            None => {
                let mut s = Self::connect(port)?;
                let r = Self::exchange(&mut s, cmds)?.ok_or("control connection closed")?;
                (s, r)
            }
        };
        let mut kept = self.kept.lock().unwrap();
        let mine = kept.entry(port).or_default();
        if mine.len() < KEEP { mine.push(s); }
        Ok(replies)
    }
}

impl Default for Live { fn default() -> Self { Self::new() } }

/// apksim's state folder: `$APKSIM_HOME`, else the installed release's own.
fn state_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("APKSIM_HOME") { return home.into(); }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    if cfg!(target_os = "macos") { return home.join("Library/Application Support/apksim"); }
    match std::env::var_os("XDG_STATE_HOME") {
        Some(x) => PathBuf::from(x).join("apksim"),
        None => home.join(".local/state/apksim"),
    }
}

impl Backend for Live {
    fn instances(&self) -> Vec<Instance> {
        let Ok(dir) = std::fs::read_dir(self.state.join("tmp")) else { return vec![] };
        let mut found: Vec<Instance> = dir.flatten().filter_map(|e| {
            let pid: u32 = e.file_name().to_str()?.parse().ok()?;
            let port: u16 = std::fs::read_to_string(e.path().join("control.port")).ok()?.trim().parse().ok()?;
            if !crate::ffi::alive(pid) { return None; }
            let info = std::fs::read_to_string(e.path().join("launch.info")).unwrap_or_default();
            let get = |k: &str| info.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).unwrap_or("").to_owned();
            let apk = get("apk");
            let apk = apk.rsplit('/').next().filter(|a| !a.is_empty()).unwrap_or("?").to_owned();
            let device = Some(get("device")).filter(|d| !d.is_empty()).unwrap_or_else(|| "phone".into());
            Some(Instance { pid, port, apk, device, owner: get("owner"), dir: e.path() })
        }).collect();
        found.sort_by_key(|i| i.pid);
        self.kept.lock().unwrap().retain(|port, _| found.iter().any(|i| i.port == *port));
        found
    }

    fn command(&self, port: u16, cmd: &str) -> Result<String, String> {
        verdict(self.talk(port, &[cmd])?.pop().unwrap_or_default())
    }

    fn ask(&self, port: u16, cmds: &[&str]) -> Vec<Result<String, String>> {
        match self.talk(port, cmds) {
            Ok(replies) => replies.into_iter().map(verdict).collect(),
            Err(e) => vec![Err(e); cmds.len()],
        }
    }

    fn screenshot(&self, inst: &Instance) -> Result<Shot, String> {
        // `shot FILE` takes one whitespace-free token, and apksim's state folder on macOS is
        // `~/Library/Application Support/...`, so the temp folder is used instead (apksim writes anywhere).
        let path = std::env::temp_dir().join(format!("apksim-ui-{}.png", inst.port));
        if path.to_string_lossy().contains(char::is_whitespace) { return Err(format!("temp folder has a space: {}", path.display())); }
        self.command(inst.port, &format!("shot {}", path.display()))?;
        let png = std::fs::read(&path).map_err(|e| e.to_string())?;
        decode_png(&png)
    }

    fn watch(&self, inst: &Instance, feed: &Feed) -> Result<(), String> { crate::ffi::watch(inst.port, feed) }

    fn skins(&self) -> Result<Vec<SkinInfo>, String> {
        crate::skin::parse_list(&String::from_utf8_lossy(&output("apksim", &["skin", "list", "--json"])?))
    }

    /// The built-in skins are inside apksim's own archive, so the way to a picture is `skin export`.
    fn skin_picture(&self, skin: &SkinInfo) -> Result<Shot, String> {
        if !skin.name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') { return Err(format!("odd skin name: {}", skin.name)); }
        let zip = std::env::temp_dir().join(format!("apksim-ui-{}-{}.zip", std::process::id(), skin.name));
        let path = zip.to_string_lossy();
        let png = output("apksim", &["skin", "export", &skin.name, "--out", &path])
            .and_then(|_| output("/usr/bin/unzip", &["-p", &path, &format!("*{}", skin.file)]));
        std::fs::remove_file(&zip).ok();
        decode_png(&png?)
    }

    fn launch(&self, apk: &str) -> Result<String, String> {
        if !std::path::Path::new(apk).is_file() { return Err(format!("no such file: {apk}")); }
        // Flags go before the APK: `apksim APK --control auto` starts the app with no control port.
        Command::new("apksim").args(["--control", "auto"]).arg(apk)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .spawn().map_err(|e| format!("could not run `apksim`: {e}"))?;
        Ok(format!("launching {apk}"))
    }
}

/// What a program printed, or why it failed.
fn output(program: &str, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = Command::new(program).args(args).stdin(Stdio::null()).output().map_err(|e| format!("could not run `{program}`: {e}"))?;
    if out.status.success() { return Ok(out.stdout); }
    Err(format!("{program} {}: {}", args[0], String::from_utf8_lossy(&out.stderr).trim()))
}

pub fn decode_png(bytes: &[u8]) -> Result<Shot, String> {
    let mut dec = png::Decoder::new(bytes);
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let px = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => px.to_vec(),
        png::ColorType::Rgb => px.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::Grayscale => px.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => px.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Indexed => return Err("indexed png".into()),
    };
    Ok(Shot::new(info.width, info.height, rgba))
}
