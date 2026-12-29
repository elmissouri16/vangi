//! The virtual devices made in Android Studio (AVDs), and starting one with no window of its own.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A virtual device. `id` is what the emulator calls it.
#[derive(Clone, Debug, PartialEq)]
pub struct Virtual {
    pub id: String,
    /// What people call it, or which Android it is: `Pixel 9`, `Android 14 Emulator`.
    pub name: String,
    /// Someone gave it that name. Else it has only its `id`, which says little.
    pub named: bool,
    pub dir: PathBuf,
    /// Made for automated tests (Google's ATD images): it has no home screen, and draws nothing until told to.
    pub bare: bool,
}

/// Where the devices are listed, as the emulator looks for them.
pub fn home() -> Option<PathBuf> { homes(&|k| std::env::var_os(k)) }

fn homes(var: &impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let set = |k: &str| var(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("ANDROID_AVD_HOME").or_else(|| Some(set("ANDROID_USER_HOME").or_else(|| Some(set("HOME")?.join(".android")))?.join("avd")))
}

pub fn list() -> Vec<Virtual> { home().map(|d| read(&d)).unwrap_or_default() }

pub fn value(raw: &str, k: &str) -> Option<String> {
    raw.lines().find_map(|l| l.split_once('=').filter(|(n, _)| n.trim() == k)).map(|(_, v)| v.trim().to_owned()).filter(|v| !v.is_empty())
}

/// `Android 14` for `android-34`. Google counts both up by one a year since 13.
fn android(target: &str) -> Option<String> {
    let api: u32 = target.strip_prefix("android-")?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()?;
    Some(format!("Android {}", match api { 0..21 => return None, 21 => "5".into(), 22 => "5.1".into(), 23 => "6".into(), 24 => "7".into(), 25 => "7.1".into(), 26 => "8".into(), 27 => "8.1".into(), 28 => "9".into(), 29 => "10".into(), 30 => "11".into(), 31 => "12".into(), 32 => "12L".into(), _ => (api - 20).to_string() }))
}

/// What people call a platform of the SDK, and its API level: `Android 15` and `35 ext 14` for `android-35-ext14`,
/// `Android 18 beta 2` for `android-38.0-beta2`.
pub fn version(platform: &str) -> (String, String) {
    let rest = platform.strip_prefix("android-").unwrap_or(platform);
    let Some(name) = android(platform) else {
        if rest.to_ascii_lowercase().starts_with("canary") { return ("Android Canary".into(), rest.to_owned()); }
        return (format!("Android {rest}"), rest.to_owned());
    };
    let (api, more) = rest.split_once('-').unwrap_or((rest, ""));
    let spaced = more.find(|c: char| c.is_ascii_digit()).map_or(more.to_owned(), |i| format!("{} {}", &more[..i], &more[i..]));
    let of = |a: &str, b: &str| if b.is_empty() { a.to_owned() } else { format!("{a} {b}") };
    if more.starts_with("ext") { (name, of(api, &spaced)) } else { (of(&name, &spaced), api.to_owned()) }
}

/// In the `config.ini` of a device that got its name here: it is one even when it is the same as the id.
pub const NAMED: &str = "apksim-ui.named";

/// What to call a device, and whether someone named it. Android Studio asks for a name; `avdmanager` only for an id.
pub fn title(id: &str, config: &str) -> (String, bool) {
    if let Some(n) = value(config, "avd.ini.displayname").filter(|n| n != id || value(config, NAMED).is_some()) { return (n, true); }
    (format!("{} Emulator", value(config, "target").and_then(|t| android(&t)).unwrap_or_else(|| "Android".into())), false)
}

pub fn read(home: &Path) -> Vec<Virtual> {
    let mut all: Vec<Virtual> = std::fs::read_dir(home).into_iter().flatten().flatten().filter_map(|e| {
        let path = e.path();
        let id = path.file_name()?.to_str()?.strip_suffix(".ini")?.to_owned();
        let raw = std::fs::read_to_string(&path).ok()?;
        // The folder may have been moved along with this one.
        let dir = value(&raw, "path").map(PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(|| home.join(format!("{id}.avd")));
        let config = std::fs::read_to_string(dir.join("config.ini")).ok()?;
        let (name, named) = title(&id, &config);
        Some(Virtual { name, named, bare: value(&config, "tag.id").is_some_and(|t| t.ends_with("atd")), id, dir })
    }).collect();
    all.sort_by_key(|v| (v.name.to_lowercase(), v.id.clone()));
    // Two that would be called the same are told apart by their ids.
    let names: Vec<String> = all.iter().map(|v| v.name.clone()).collect();
    for v in &mut all { if names.iter().filter(|n| **n == v.name).count() > 1 { v.name = format!("{} ({})", v.name, v.id); } }
    all
}

/// The SDK that the emulator is started from; without an emulator, the one that is there; without that, where Android
/// Studio would put it, which may not be there yet.
pub fn sdk() -> Option<PathBuf> { sdk_of(&|k| std::env::var_os(k)) }

fn sdk_of(var: &impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    program(var).map(|p| p.1).or_else(|| sdks(var).find(|d| d.is_dir())).or_else(|| sdks(&|k| if k == "HOME" { var(k) } else { None }).next())
}

/// Where the lists of Google's versions are kept.
pub fn cache() -> Option<PathBuf> { Some(PathBuf::from(std::env::var_os("HOME")?).join(if cfg!(target_os = "macos") { "Library/Caches/apksim-ui/android" } else { ".cache/apksim-ui/android" })) }

fn sdks(var: &impl Fn(&str) -> Option<OsString>) -> impl Iterator<Item = PathBuf> {
    let home = var("HOME").map(|h| PathBuf::from(h).join(if cfg!(target_os = "macos") { "Library/Android/sdk" } else { "Android/Sdk" }));
    ["ANDROID_HOME", "ANDROID_SDK_ROOT"].map(var).into_iter().flatten().filter(|v| !v.is_empty()).map(PathBuf::from).chain(home)
}

/// The `emulator` program and the SDK it is in.
fn program(var: impl Fn(&str) -> Option<OsString>) -> Option<(PathBuf, PathBuf)> {
    sdks(&var).map(|sdk| (sdk.join("emulator/emulator"), sdk)).find(|(p, _)| p.is_file())
}

/// The Mac's cameras, as the emulator lists them. It turns none on.
pub fn webcams() -> String {
    let Some((program, _)) = program(|k| std::env::var_os(k)) else { return String::new() };
    Command::new(program).arg("-webcam-list").stdin(Stdio::null()).stderr(Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

/// Starts a device. `failed` hears why, if it ends without having been asked to. It is left running when this app quits, as
/// apksim's simulators are.
pub fn start(id: &str, more: &[String], failed: Box<dyn FnOnce(String) + Send>) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let (program, sdk) = program(|k| std::env::var_os(k)).ok_or("Google’s Android Emulator is not on this Mac yet. Get it under Manage….")?;
    // What it says goes into a file: a pipe would break when this app quits, and end the emulator.
    let said = std::env::temp_dir().join(format!("apksim-ui-emulator-{}-{id}.log", std::process::id()));
    let file = std::fs::File::create(&said).map_err(|e| format!("{}: {e}", said.display()))?;
    // Without a window it would draw on the processor: a third of the frames, for seven times the work.
    let mut child = Command::new(&program).args(["-avd", id, "-no-window", "-no-boot-anim", "-no-metrics", "-grpc-use-token", "-gpu", "host"]).args(more)
        .env("ANDROID_SDK_ROOT", &sdk).env("ANDROID_HOME", &sdk).stdin(Stdio::null())
        .stdout(file.try_clone().map_err(|e| e.to_string())?).stderr(file).process_group(0)
        .spawn().map_err(|e| format!("could not run {}: {e}", program.display()))?;
    std::thread::Builder::new().name("emulator".into()).stack_size(128 << 10).spawn(move || {
        let ended = child.wait();
        let log = std::fs::read(&said).unwrap_or_default();
        std::fs::remove_file(&said).ok();
        if !ended.is_ok_and(|s| s.success()) { failed(why(&String::from_utf8_lossy(&log))); }
    }).map_err(|e| e.to_string())?;
    Ok(())
}

/// The first thing the emulator called an error.
fn why(log: &str) -> String {
    log.lines().find_map(|l| {
        let l = l.trim();
        let rest = ["FATAL", "ERROR", "PANIC"].iter().find_map(|k| l.strip_prefix(k))?;
        Some(rest.trim_start_matches([' ', '|', ':']).to_owned()).filter(|r| !r.is_empty())
    }).unwrap_or_else(|| "The emulator ended by itself and did not say why".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_are_read_from_their_files() {
        let home = std::env::temp_dir().join(format!("apksim-ui-avd-{}", std::process::id()));
        for (id, config) in [("Pixel_9", "avd.ini.displayname = Pixel 9 (work)\n"), ("a_tablet", "avd.ini.displayname=a_tablet\ntarget=android-34\ntag.id = google_atd\n"), ("b", "target = android-36.1\n"), ("c", "target=android-36\n"), ("d", "")] {
            std::fs::create_dir_all(home.join(format!("{id}.avd"))).unwrap();
            std::fs::write(home.join(format!("{id}.avd/config.ini")), config).unwrap();
            // As it says after the whole folder was moved here.
            std::fs::write(home.join(format!("{id}.ini")), format!("avd.ini.encoding=UTF-8\npath=/somewhere/else/{id}.avd\n")).unwrap();
        }
        std::fs::write(home.join("gone.ini"), "path=/nowhere\n").unwrap();
        let all = read(&home);
        assert_eq!(all.iter().map(|v| (v.id.as_str(), v.name.as_str())).collect::<Vec<_>>(), [
            ("a_tablet", "Android 14 Emulator"), ("b", "Android 16 Emulator (b)"), ("c", "Android 16 Emulator (c)"), ("d", "Android Emulator"), ("Pixel_9", "Pixel 9 (work)")]);
        assert_eq!((&all[4].dir, all[0].bare, all[4].bare), (&home.join("Pixel_9.avd"), true, false));
        assert_eq!((all[0].named, all[4].named), (false, true));
        assert_eq!(["android-26", "android-32", "android-33", "android-37", "android-Baklava"].map(android).map(Option::unwrap_or_default), ["Android 8", "Android 12L", "Android 13", "Android 17", ""]);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn platforms_have_names_that_people_know() {
        let of = |p| { let (n, a) = version(p); format!("{n}, {a}") };
        assert_eq!(["android-21", "android-34", "android-35-ext14", "android-36.1", "android-38.0-beta2", "android-canary-20261209", "android-CANARY", "android-Baklava"].map(of),
            ["Android 5, 21", "Android 14, 34", "Android 15, 35 ext 14", "Android 16, 36.1", "Android 18 beta 2, 38.0", "Android Canary, canary-20261209", "Android Canary, CANARY", "Android Baklava, Baklava"]);
    }

    #[test]
    fn a_failed_start_says_why() {
        assert_eq!(why("INFO         | hello\nERROR        | Running multiple emulators with the same AVD\nFATAL        | more"), "Running multiple emulators with the same AVD");
        assert_eq!(why("PANIC: Missing emulator engine program"), "Missing emulator engine program");
        assert!(why("INFO | bye").contains("did not say why"));
    }

    #[test]
    fn the_folder_with_the_devices_can_be_set() {
        let of = |set: &'static [(&str, &str)]| homes(&move |k| set.iter().find(|x| x.0 == k).map(|x| x.1.into())).unwrap();
        assert_eq!(of(&[("HOME", "/me")]), Path::new("/me/.android/avd"));
        assert_eq!(of(&[("HOME", "/me"), ("ANDROID_USER_HOME", "/a")]), Path::new("/a/avd"));
        assert_eq!(of(&[("HOME", "/me"), ("ANDROID_AVD_HOME", "/b")]), Path::new("/b"));
    }
}
