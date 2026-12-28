//! Stands in for apksim where the Debug tab talks to it, with answers taken from 0.109.0.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::{LazyLock, Mutex};

/// What each simulator's recorder does, by port. The mock's other settings are in `crate::mock`.
static RECORDING: LazyLock<Mutex<HashMap<u16, (bool, bool)>>> = LazyLock::new(Mutex::default);

const FOLDER: &str = "/Users/me/Library/Application Support/apksim/screenshots";
const SAVED: &str = "dev.apksim.composeapp-2026-12-28-150255.apkrec";

pub fn command(port: u16, cmd: &str) -> Option<Result<String, String>> {
    let mut all = RECORDING.lock().unwrap();
    let (on, saved) = all.entry(port).or_default();
    Some(Ok(match cmd {
        c if c == "events" || c.starts_with("events ") => {
            let since = c.strip_prefix("events ").and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
            let list = [("activity", "dev.apksim.composeapp.MainActivity"), ("permission", "POST_NOTIFICATIONS"), ("activity", "dev.apksim.composeapp.DialogsActivity"),
                ("toast", "Opening dialogs"), ("dialog", "shown"), ("network", "request failed")];
            let events: Vec<_> = list.iter().zip(1u64..).filter(|(_, n)| *n > since)
                .map(|((kind, detail), n)| serde_json::json!({"seq": n, "timeMs": 1798466552279u64 + n * 2400, "kind": kind, "detail": detail})).collect();
            serde_json::json!({"next": list.len(), "missed": 0, "events": events}).to_string()
        }
        "network failures" => "1 failed: 127.0.0.1:9 connect failed: java.net.ConnectException: Connection refused".into(),
        "rec" => {
            let state = if *on { "input logcat net db screen" } else { "off" };
            let kept = if *on || *saved { "input 4 events, logcat kept, net 0 exchanges, db 0 calls, screen 3 frames (91 KB) | checkpoints: #1 2s ago (first)" }
                else { "input 0 events, screen 0 frames (0 KB) | checkpoints: none" };
            let last = if *saved { format!(" | last save: {FOLDER}/{SAVED}: 36 KB in 241 ms") } else { String::new() };
            format!("rec: {state}; window 120 s; checkpoints every 30 s | {kept}{last}")
        }
        "rec on" => { *on = true; "input: on; logcat: on; net: capturing; db: on; screen: on".into() }
        "rec off" => { *on = false; "input: off; logcat: off; net: paused; db: off; screen: off".into() }
        "rec save" => { *saved = true; format!("saving {FOLDER}/{SAVED} (120 s, from checkpoint #1)") }
        "record start" => format!("recording to {FOLDER}/apksim-2026-12-28-150232.avi"),
        "record stop" => format!("saved {FOLDER}/apksim-2026-12-28-150232.avi (1.014 s)"),
        _ => return None,
    }))
}

/// A log that says what the real one did, then stays open and silent.
pub fn open() -> Result<TcpStream, String> {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
    let at = l.local_addr().map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let Ok((mut s, _)) = l.accept() else { return };
        let mut asked = String::new();
        if BufReader::new(&s).read_line(&mut asked).is_err() || asked != "logwatch\n" { return; }
        s.write_all(b"ok logwatch\n").and_then(|_| s.write_all(LOG.as_bytes())).ok();
        s.read(&mut [0; 1]).ok(); // until the window closes it
    });
    TcpStream::connect(at).map_err(|e| e.to_string())
}

/// The same as an emulator's `logcat` has it, or with the lines of other programs.
pub fn logcat(all: bool) -> Result<TcpStream, String> {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
    let at = l.local_addr().map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let Ok((mut s, _)) = l.accept() else { return };
        s.write_all(if all { [LOGCAT, SYSTEM].concat() } else { LOGCAT.into() }.as_bytes()).ok();
        s.read(&mut [0; 1]).ok();
    });
    TcpStream::connect(at).map_err(|e| e.to_string())
}

const LOGCAT: &str = "\
--------- beginning of main
         1798483838.267416107  1738  1738 I ksim.composeapp: Using CollectorTypeCC GC.
         1798483838.346674440  1738  1738 D CompatibilityChangeReporter: Compat change id reported: 171979766; UID 10112; state: ENABLED
         1798483838.401223718  1738  1752 W OpenGLRenderer: Failed to choose config with EGL_SWAP_BEHAVIOR_PRESERVED, retrying without...
         1798483839.118002551  1738  1738 I Choreographer: Skipped 41 frames!  The application may be doing too much work on its main thread.
";
const SYSTEM: &str = "\
         1798483839.220000000   512   640 I ActivityTaskManager: Displayed dev.apksim.composeapp/.MainActivity: +871ms
         1798483839.480000000   398   410 E SurfaceFlinger: Failed to find a layer with id 42
";

pub fn spawn(args: &[&str]) -> Result<Child, String> {
    if args.first() != Some(&"--headless") { return Err("not mocked".into()); }
    Command::new("/usr/bin/printf").args(["%s", include_str!("../../tests/fixtures/real-instrument.txt")])
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())
}

pub const LOG: &str = "\
D 1798466574839861000 90238 InsetsController\tshow(ime())
I 1798466574841208000 90238 ImeTracker\tdev.apksim.composeapp:a257c3a6: onRequestShow at ORIGIN_CLIENT reason SHOW_SOFT_INPUT_BY_INSETS_API fromUser false userId 0 displayId 0
D 1798466574843798000 90238 InsetsController\tSetting requestedVisibleTypes to 511 (was 503)
D 1798466574864748000 90238 LifecycleMonitor\tLifecycle status change: dev.apksim.composeapp.MainActivity@678f4a60 in: PAUSED
W 1798466575850906000 90238 PackageInfo\tLarge parcel: size=37168 pkg=dev.apksim.composeapp uid=16515 actv=23328(78) recv=2844(8) serv=2996(15) prov=2436(6) perm=280(1) reqPerm=2568(32) prevAllowSquashing=false
E 1798466617937543000 90238 AndroidRuntime\tFATAL EXCEPTION: main
E 1798466617937630000 90238 AndroidRuntime\tProcess: dev.apksim.composeapp, PID: 90238
E 1798466617937705000 90238 AndroidRuntime\tjava.lang.IllegalStateException: thrown from a posted Runnable
E 1798466617937742000 90238 AndroidRuntime\t\\tat dev.apksim.composeapp.CrashActivity.onCreate$lambda$0(CrashActivity.kt)
E 1798466617937793000 90238 AndroidRuntime\t\\tat android.os.Handler.handleCallback(Handler.java:1095)
";
