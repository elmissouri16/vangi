//! `Live` against a fake instance on a real socket that can hang, stop in the middle of a line, hang up, or
//! want a token.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::*;
use crate::mock::Mock;

pub(crate) const FINE: u8 = 0;
/// Answers nothing until it is fine again, then everything it was asked, as an app whose main thread was stuck.
pub(crate) const HANG: u8 = 1;
/// Half an answer, and then nothing.
pub(crate) const HALF: u8 = 2;
/// Half an answer, and then it hangs up.
pub(crate) const CUT: u8 = 3;
/// Hangs up on every question.
pub(crate) const CLOSE: u8 = 4;
/// Reads and never answers, not even later.
pub(crate) const LOSE: u8 = 5;

/// A fake instance with its folder in `state`. It answers as the mock does and has no frame stream.
pub(crate) struct Fake { pub port: u16, pub mode: AtomicU8, pub connections: AtomicUsize, pub heard: Mutex<Vec<String>>, token: Option<&'static str>, mock: Mock }

impl Fake {
    pub fn start(state: &Path, pid: u32, token: Option<&'static str>) -> Arc<Fake> {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let fake = Arc::new(Fake { port, mode: FINE.into(), connections: 0.into(), heard: Mutex::default(), token, mock: Mock::new() });
        fake.list(state, pid);
        let f = fake.clone();
        std::thread::spawn(move || for conn in server.incoming() {
            let (f, conn) = (f.clone(), conn.unwrap());
            f.connections.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || f.serve(conn));
        });
        fake
    }

    pub fn list(&self, state: &Path, pid: u32) {
        let dir = state.join("tmp").join(pid.to_string());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("control.port"), self.port.to_string()).unwrap();
        std::fs::write(dir.join("launch.info"), format!("apk=/x/fake-{}.apk\ndevice=phone\nowner=\n", self.port)).unwrap();
    }

    pub fn is(&self, mode: u8) { self.mode.store(mode, Ordering::SeqCst); }

    fn serve(&self, mut s: TcpStream) -> Option<()> {
        let mut first = true;
        for line in BufReader::new(s.try_clone().ok()?).lines() {
            let line = line.ok()?;
            if std::mem::take(&mut first) {
                if let Some(t) = self.token {
                    if line != format!("auth {t}") { writeln!(s, "error: this control channel wants `auth TOKEN` first (--control-token-file)").ok(); return None; }
                    writeln!(s, "ok").ok()?;
                    continue;
                }
            }
            self.heard.lock().unwrap().push(line.clone());
            while self.mode.load(Ordering::SeqCst) == HANG { std::thread::sleep(Duration::from_millis(5)); }
            let answer = match line.strip_prefix("shot ") {
                Some(file) => {
                    let p = self.mock.screenshot(&Instance { pid: 0, port: 7400, apk: String::new(), device: String::new(), owner: String::new(), dir: PathBuf::new(), emulated: false }).unwrap();
                    let mut enc = png::Encoder::new(std::fs::File::create(file).unwrap(), p.w, p.h);
                    enc.set_color(png::ColorType::Rgba);
                    enc.write_header().unwrap().write_image_data(&p.rgba).unwrap();
                    "ok".into()
                }
                None => self.mock.command(7400, &line).unwrap_or_else(|e| format!("error: {e}")),
            };
            match self.mode.load(Ordering::SeqCst) {
                CLOSE => return None,
                LOSE => {}
                HALF | CUT => {
                    s.write_all(&answer.as_bytes()[..answer.len() / 2 + 1]).ok()?;
                    if self.mode.load(Ordering::SeqCst) == CUT { return None; }
                }
                _ => writeln!(s, "{answer}").ok()?,
            }
        }
        None
    }
}

fn one(name: &str, token: Option<&'static str>) -> (Live, Arc<Fake>) {
    let state = crate::tests::scratch(name);
    let fake = Fake::start(&state, std::process::id(), token);
    (Live::at(state), fake)
}

#[test]
fn a_hung_instance_fails_a_read_in_seconds_and_is_fine_again_when_it_answers() {
    // Each waits out the limit: side by side.
    let all = [HANG, HALF, LOSE].map(|mode| std::thread::spawn(move || {
        let (live, fake) = one(&format!("hang{mode}"), None);
        assert!(live.ask(fake.port, &["info", "network"]).iter().all(Result::is_ok));
        assert_eq!(live.trouble(fake.port), None);
        fake.is(mode);
        let from = Instant::now();
        assert_eq!(live.ask(fake.port, &["info", "network"]), vec![Err("the simulator did not answer".to_owned()); 2]);
        assert!(from.elapsed() < READ_LIMIT + Duration::from_secs(1), "{mode}: {:?}", from.elapsed());
        assert_eq!(live.trouble(fake.port), Some(Trouble::Silent));
        fake.is(FINE);
        assert!(live.command(fake.port, "info").unwrap().starts_with("width="), "its late answer is not taken for this one's");
        assert_eq!(live.trouble(fake.port), None);
    }));
    for t in all { t.join().unwrap(); }
}

#[test]
fn half_an_answer_is_none_and_a_command_that_was_begun_is_not_sent_again() {
    let (live, fake) = one("cut", None);
    live.command(fake.port, "info").unwrap(); // leaves a connection to reuse
    fake.is(CUT);
    fake.heard.lock().unwrap().clear();
    assert_eq!(live.command(fake.port, "process-death"), Err("the simulator closed the connection before it answered".into()));
    assert_eq!(*fake.heard.lock().unwrap(), ["process-death"]);
    assert_eq!(live.trouble(fake.port), Some(Trouble::Gone));
    fake.is(CLOSE);
    assert!(live.command(fake.port, "info").is_err());
    fake.is(FINE);
    assert!(live.command(fake.port, "info").is_ok());
    assert_eq!(live.trouble(fake.port), None);
}

#[test]
fn one_slow_command_is_no_trouble_while_others_are_answered() {
    let (live, fake) = one("slow", None);
    let live = Arc::new(live);
    fake.is(HANG);
    let (l, port) = (live.clone(), fake.port);
    let slow = std::thread::spawn(move || l.ask(port, &["ui tree"]));
    std::thread::sleep(READ_LIMIT - Duration::from_millis(300));
    fake.is(FINE);
    live.command(port, "info").unwrap();
    slow.join().unwrap();
    assert_eq!(live.trouble(port), None);
}

/// A process with these arguments, to stand for an instance or its launcher.
struct Process(std::process::Child);
impl Process {
    fn with(args: &[&str]) -> Process { Process(Command::new("/bin/sh").args(["-c", "sleep 60; :", "sh"]).args(args).spawn().unwrap()) }
}
impl Drop for Process { fn drop(&mut self) { self.0.kill().ok(); self.0.wait().ok(); } }

const SECRET: &str = "correct-horse-battery-staple";

#[test]
fn a_token_is_found_from_the_instances_own_arguments_and_given_on_every_connection() {
    let state = crate::tests::scratch("token here"); // with a space, as apksim's own folder has
    let file = state.join("control token");
    std::fs::write(&file, format!("{SECRET}\n")).unwrap();
    let p = Process::with(&[&format!("-Dapksim.controlTokenFile={}", file.display()), "-Dapksim.device=phone"]);
    let fake = Fake::start(&state, p.0.id(), Some(SECRET));
    let live = Live::at(state);
    assert_eq!(live.instances().len(), 1);
    assert!(live.ask(fake.port, &["info", "network", "permission"]).iter().all(Result::is_ok));
    assert_eq!(fake.connections.load(Ordering::SeqCst), 3, "asked, proved the token, and then a new one: that was learned once");
    live.command(fake.port, "info").unwrap();
    assert_eq!(fake.connections.load(Ordering::SeqCst), 3);
    // A stream of one's own has given it too, and nothing is left over to be read.
    let mut s = live.open(fake.port).unwrap();
    s.write_all(b"timezone\n").unwrap();
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).unwrap();
    assert_eq!(line, "UTC\n");
}

#[test]
fn an_instance_whose_token_is_not_known_says_so_and_is_left_alone_for_a_while() {
    let (live, fake) = one("locked", Some(SECRET));
    live.instances();
    let e = live.command(fake.port, "info").unwrap_err();
    assert!(e.contains(token::VAR), "{e}");
    assert_eq!(live.trouble(fake.port), Some(Trouble::Locked(e.clone())));
    let n = fake.connections.load(Ordering::SeqCst);
    for _ in 0..5 { assert_eq!(live.command(fake.port, "info"), Err(e.clone())); }
    assert!(live.open(fake.port).is_err());
    assert_eq!(fake.connections.load(Ordering::SeqCst), n);
    assert!(fake.heard.lock().unwrap().is_empty());
}

#[test]
fn a_wrong_token_is_named_by_its_file_and_never_shown() {
    let state = crate::tests::scratch("wrong");
    let file = state.join("t");
    std::fs::write(&file, "not-the-right-one-at-all").unwrap();
    let p = Process::with(&[&format!("-Dapksim.controlTokenFile={}", file.display())]);
    let fake = Fake::start(&state, p.0.id(), Some(SECRET));
    let live = Live::at(state);
    live.instances();
    let e = live.command(fake.port, "info").unwrap_err();
    assert!(e.contains(&*file.to_string_lossy()) && !e.contains("right-one"), "{e}");
    std::fs::write(&file, "short").unwrap();
    assert_eq!(Token::read(&file).err().as_deref(), Some("not a token: one word of 16 to 500 characters"));
}

#[test]
fn the_program_is_found_with_the_bare_path_an_app_from_finder_gets() {
    let home = crate::tests::scratch("bin");
    let put = |dir: &Path, mode| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("apksim"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(dir.join("apksim"), std::fs::Permissions::from_mode(mode)).unwrap();
        dir.join("apksim")
    };
    let find = |path: &str, over: Option<&Path>| {
        let (path, over, home) = (path.to_owned(), over.map(PathBuf::from), home.clone());
        find_program(move |k| match k { "PATH" => Some(path.clone().into()), "HOME" => Some(home.clone().into()), "APKSIM_BIN_PATH" => over.clone().map(Into::into), _ => None })
    };
    let on_path = put(&home.join("a"), 0o755);
    let plain = put(&home.join("b"), 0o644);
    let dirs = format!("{}:{}:relative", home.join("b").display(), home.join("a").display());
    assert_eq!(find(&dirs, None), Some(on_path.clone()), "one that cannot be run is passed over");
    assert_eq!(find("", Some(&on_path)), Some(on_path));
    assert_eq!(find("/usr/bin:/bin", Some(&plain)), None, "a wrong override is not worked around");
    let local = put(&home.join(".local/bin"), 0o755);
    let homebrew = ["/opt/homebrew/bin/apksim", "/usr/local/bin/apksim"].map(PathBuf::from).into_iter().find(|p| p.exists());
    assert_eq!(find("/usr/bin:/bin:/usr/sbin:/sbin", None), homebrew.or(Some(local)));
}

#[test]
fn an_app_installed_over_adb_keeps_its_name() {
    let state = crate::tests::scratch("names");
    let dir = state.join("tmp").join(std::process::id().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("control.port"), "7499").unwrap();
    let runs = |apk: &str| std::fs::write(dir.join("launch.info"), format!("apk={apk}\ndevice=phone\nowner=\n")).unwrap();
    let live = Live::at(state.clone());
    let name = |live: &Live| live.instances()[0].apk.clone();
    runs("/x/shop.apk");
    assert_eq!(name(&live), "shop.apk");
    runs("/s/cache/updates/1a2b/base.apk");
    assert_eq!(name(&live), "shop.apk");
    assert_eq!(name(&Live::at(state)), "installed over adb", "seen only after the install");
}

/// `adb install` and `flutter run` end the app's process and start another on the same port.
#[test]
fn one_between_two_processes_keeps_its_place() {
    let state = crate::tests::scratch("returns");
    let mut runs: Vec<_> = (0..4).map(|_| Command::new("sleep").arg("60").spawn().unwrap()).collect();
    runs.sort_by_key(|c| c.id());
    let dir = |pid: u32| state.join("tmp").join(pid.to_string());
    let put = |pid: u32, port: u16, apk: &str| {
        std::fs::create_dir_all(dir(pid)).unwrap();
        std::fs::write(dir(pid).join("launch.info"), format!("apk={apk}\ndevice=phone\n")).unwrap();
        std::fs::write(dir(pid).join("control.port"), port.to_string()).unwrap();
    };
    let live = Live::at(state.clone());
    let list = || live.instances().iter().map(|i| (i.pid, i.port, i.apk.clone())).collect::<Vec<_>>();
    let pids: Vec<u32> = runs.iter().map(|c| c.id()).collect();
    let end = |n: usize, runs: &mut Vec<std::process::Child>| { runs[n].kill().unwrap(); runs[n].wait().unwrap(); };
    put(pids[0], 7500, "/x/a.apk");
    put(pids[1], 7501, "/x/b.apk");
    let both = [(pids[0], 7500, "a.apk".to_owned()), (pids[1], 7501, "b.apk".to_owned())];
    assert_eq!(list(), both);
    end(0, &mut runs);
    assert_eq!(list(), both, "its folder is still there");
    assert!(live.trouble(7500).is_none());
    // The next one, first without its name.
    put(pids[2], 7500, "");
    assert_eq!(list()[0], (pids[2], 7500, "a.apk".to_owned()), "in the same place, not after the others");
    put(pids[2], 7500, "/s/cache/updates/1a/base.apk");
    assert_eq!(list().iter().map(|x| x.2.as_str()).collect::<Vec<_>>(), ["a.apk", "b.apk"]);
    // One that quits takes its folder away, and one that does not come back is dropped after a while.
    std::fs::remove_dir_all(dir(pids[1])).unwrap();
    assert_eq!(list().len(), 1);
    end(2, &mut runs);
    assert_eq!(list().len(), 1);
    live.seen.lock().unwrap().get_mut(&7500).unwrap().gone = Instant::now().checked_sub(RETURNS);
    assert!(list().is_empty());
    for c in &mut runs { c.kill().ok(); c.wait().ok(); }
}

#[test]
fn the_newer_apksim_is_used() {
    let home = crate::tests::scratch("newer");
    let put = |name: &str, release: Option<&str>| {
        let dir = home.join(name);
        std::fs::create_dir_all(dir.join("work")).unwrap();
        std::fs::write(dir.join("apksim"), "").unwrap();
        if let Some(r) = release { std::fs::write(dir.join("work/release"), format!("{r}\n")).unwrap(); }
        dir.join("apksim")
    };
    let (own, old, same, new, built) = (put("own", Some("0.109.0")), put("old", Some("0.99.4")), put("same", Some("0.109.0")), put("new", Some("0.110.0")), put("built", None));
    // Homebrew has a link to it.
    let link = home.join("link");
    std::os::unix::fs::symlink(&old, &link).unwrap();
    for (installed, used) in [(None, &own), (Some(&old), &own), (Some(&link), &own), (Some(&same), &same), (Some(&new), &new), (Some(&built), &built)] {
        assert_eq!(newer(Some(own.clone()), installed.cloned()).as_ref(), Some(used), "{installed:?}");
    }
    assert_eq!((newer(None, Some(old.clone())), newer(None, None)), (Some(old.clone()), None));
    // Only a release that is older than the one this app was made for is to be replaced.
    let live = |p: &std::path::Path| { let l = Live::at(home.clone()); *l.program.lock().unwrap() = Some(p.to_owned()); l };
    let run = |p: &std::path::Path| std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    for (p, wants) in [(&old, true), (&same, own::offer().revision != "0.109.0"), (&built, false)] { run(p); assert_eq!(live(p).wants(), wants, "{p:?}"); }
}

#[test]
fn apksim_is_told_where_the_sdk_is() {
    let told = |told, sdk: Option<&str>| super::sdk_for(&mut std::process::Command::new("x"), told, sdk.map(Into::into)).get_envs().map(|(k, v)| (k.to_owned(), v.unwrap().to_owned())).collect::<Vec<_>>();
    assert_eq!(told(false, Some("/my/sdk")), [("ANDROID_HOME".into(), "/my/sdk".into())]);
    assert!(told(true, Some("/my/sdk")).is_empty() && told(false, None).is_empty());
}
