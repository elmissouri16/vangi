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

/// Two simulators may wear one skin, each turned another way: both want its picture at once.
#[test]
fn one_skins_picture_can_be_had_twice_at_once() {
    use std::os::unix::fs::PermissionsExt;
    let home = crate::tests::scratch("skins");
    let mut png = vec![];
    let mut enc = png::Encoder::new(&mut png, 1, 1);
    enc.set_color(png::ColorType::Rgba);
    enc.write_header().unwrap().write_image_data(&[1, 2, 3, 4]).unwrap();
    std::fs::write(home.join("frame.png"), png).unwrap();
    assert!(Command::new("/usr/bin/zip").current_dir(&home).args(["-q", "a.zip", "frame.png"]).status().unwrap().success());
    // `apksim skin export NAME --out FILE`: the first is done at once, the second is slower.
    let program = home.join("apksim");
    std::fs::write(&program, "#!/bin/sh\ncd \"${0%/*}\"\nmkdir first 2>/dev/null || sleep 0.4\n: > \"$5\"\nsleep 0.2\ncat a.zip > \"$5\"\nsleep 0.4\n").unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let live = Arc::new(Live::at(home));
    *live.program.lock().unwrap() = Some(program);
    let skin = SkinInfo { name: "pixel".into(), title: String::new(), kind: String::new(), file: "frame.png".into() };
    let both = [0, 1].map(|_| { let (live, skin) = (live.clone(), skin.clone()); std::thread::spawn(move || live.skin_picture(&skin).map(|p| p.rgba)) });
    for t in both { assert_eq!(t.join().unwrap(), Ok(vec![1, 2, 3, 4])); }
}

/// A release as it lies on the disk.
fn release(root: PathBuf, says: Option<&str>) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(root.join("work")).unwrap();
    std::fs::write(root.join("apksim"), "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(root.join("apksim"), std::fs::Permissions::from_mode(0o755)).unwrap();
    if let Some(r) = says { std::fs::write(root.join("work/release"), format!("{r}\n")).unwrap(); }
    root.join("apksim")
}

#[test]
fn only_the_release_this_app_was_made_for_is_used() {
    let home = crate::tests::scratch("ours");
    let (dir, app) = (home.join("own"), home.join("app"));
    let ours = |bundled: Option<&PathBuf>| super::ours(Some(dir.clone()), bundled.cloned(), "0.109.0");
    assert_eq!(ours(None), None);
    for v in ["0.108.0", "0.110.0"] { release(dir.join(v), Some(v)); }
    assert_eq!(ours(None), None, "neither an older nor a newer one");
    for says in [Some("0.110.0"), None] { assert_eq!(ours(Some(&release(home.join("other"), says))), None, "{says:?}"); std::fs::remove_dir_all(home.join("other")).unwrap(); }
    let inside = release(app, Some("0.109.0"));
    assert_eq!(ours(Some(&inside)), Some(inside.clone()));
    let got = release(dir.join("0.109.0"), Some("0.109.0"));
    assert_eq!(ours(Some(&inside)), Some(got), "its folder stays the same when the app moves");
}

#[test]
fn it_is_kept_apart_from_an_installed_one() {
    let told = |sdk: Option<&str>| {
        let mut c = Command::new("x");
        super::apart_in(&mut c, Path::new("/my state"), sdk.map(Into::into));
        c.get_envs().map(|(k, v)| format!("{}={}", k.to_string_lossy(), v.unwrap().to_string_lossy())).collect::<Vec<_>>()
    };
    let all = ["ANDROID_HOME=/my/sdk", "APKSIM_DEVICE_PROFILE=", "APKSIM_HOME=/my state", "APKSIM_NO_DEFAULTS=1", "APKSIM_NO_PIN=1", "APKSIM_SKINS_DIR=/my state/skins"];
    assert_eq!(told(Some("/my/sdk")), all);
    assert_eq!(told(None), all[1..]);
}
