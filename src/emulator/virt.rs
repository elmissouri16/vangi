//! The virtual devices made in Android Studio (AVDs), and starting one with no window of its own.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A virtual device. `id` is what the emulator calls it.
#[derive(Clone, Debug, PartialEq)]
pub struct Virtual {
    pub id: String,
    pub name: String,
    pub dir: PathBuf,
    /// Made for automated tests (Google's ATD images): it has no home screen, and draws nothing until told to.
    pub bare: bool,
}

/// Where the devices are listed, as the emulator looks for them.
fn homes(var: &impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let set = |k: &str| var(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("ANDROID_AVD_HOME").or_else(|| Some(set("ANDROID_USER_HOME").or_else(|| Some(set("HOME")?.join(".android")))?.join("avd")))
}

pub fn list() -> Vec<Virtual> { homes(&|k| std::env::var_os(k)).map(|d| read(&d)).unwrap_or_default() }

pub fn read(home: &Path) -> Vec<Virtual> {
    let value = |raw: &str, k: &str| raw.lines().find_map(|l| l.split_once('=').filter(|(n, _)| n.trim() == k)).map(|(_, v)| v.trim().to_owned()).filter(|v| !v.is_empty());
    let mut all: Vec<Virtual> = std::fs::read_dir(home).into_iter().flatten().flatten().filter_map(|e| {
        let path = e.path();
        let id = path.file_name()?.to_str()?.strip_suffix(".ini")?.to_owned();
        let raw = std::fs::read_to_string(&path).ok()?;
        // The folder may have been moved along with this one.
        let dir = value(&raw, "path").map(PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(|| home.join(format!("{id}.avd")));
        let config = std::fs::read_to_string(dir.join("config.ini")).ok()?;
        Some(Virtual { name: value(&config, "avd.ini.displayname").unwrap_or_else(|| id.replace('_', " ")), bare: value(&config, "tag.id").is_some_and(|t| t.ends_with("atd")), id, dir })
    }).collect();
    all.sort_by_key(|v| v.name.to_lowercase());
    all
}

/// The `emulator` program and the SDK it is in.
fn program(var: impl Fn(&str) -> Option<OsString>) -> Option<(PathBuf, PathBuf)> {
    let home = var("HOME").map(|h| PathBuf::from(h).join(if cfg!(target_os = "macos") { "Library/Android/sdk" } else { "Android/Sdk" }));
    ["ANDROID_HOME", "ANDROID_SDK_ROOT"].iter().filter_map(|k| var(k)).map(PathBuf::from).chain(home)
        .map(|sdk| (sdk.join("emulator/emulator"), sdk)).find(|(p, _)| p.is_file())
}

/// Starts a device. `failed` hears why, if it ends without having been asked to. It is left running when this app quits, as
/// apksim's simulators are.
pub fn start(id: &str, failed: Box<dyn FnOnce(String) + Send>) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let (program, sdk) = program(|k| std::env::var_os(k)).ok_or("Google’s Android Emulator is not installed. Android Studio’s SDK Manager has it.")?;
    // What it says goes into a file: a pipe would break when this app quits, and end the emulator.
    let said = std::env::temp_dir().join(format!("apksim-ui-emulator-{}-{id}.log", std::process::id()));
    let file = std::fs::File::create(&said).map_err(|e| format!("{}: {e}", said.display()))?;
    // Without a window it would draw on the processor: a third of the frames, for seven times the work.
    let mut child = Command::new(&program).args(["-avd", id, "-no-window", "-no-boot-anim", "-no-metrics", "-grpc-use-token", "-gpu", "host"])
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
        for (id, config) in [("Pixel_9", "avd.ini.displayname = Pixel 9 (work)\n"), ("a_tablet", "hw.ramSize=2048\ntag.id = google_atd\n")] {
            std::fs::create_dir_all(home.join(format!("{id}.avd"))).unwrap();
            std::fs::write(home.join(format!("{id}.avd/config.ini")), config).unwrap();
            // As it says after the whole folder was moved here.
            std::fs::write(home.join(format!("{id}.ini")), format!("avd.ini.encoding=UTF-8\npath=/somewhere/else/{id}.avd\n")).unwrap();
        }
        std::fs::write(home.join("gone.ini"), "path=/nowhere\n").unwrap();
        let all = read(&home);
        assert_eq!(all.iter().map(|v| (v.id.as_str(), v.name.as_str())).collect::<Vec<_>>(), [("a_tablet", "a tablet"), ("Pixel_9", "Pixel 9 (work)")]);
        assert_eq!((&all[1].dir, all[0].bare, all[1].bare), (&home.join("Pixel_9.avd"), true, false));
        std::fs::remove_dir_all(&home).unwrap();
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
