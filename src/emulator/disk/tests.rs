use std::os::unix::fs::symlink;

use super::*;
use crate::tests::scratch;

/// An SDK and a folder of devices made up for one test. Nothing here knows the real ones.
struct Mac { sdk: PathBuf, home: PathBuf }

impl Mac {
    fn new(name: &str) -> Mac {
        let root = scratch(name);
        let m = Mac { sdk: root.join("sdk"), home: root.join("avd") };
        fs::create_dir_all(m.images()).unwrap();
        fs::create_dir_all(&m.home).unwrap();
        m
    }
    fn images(&self) -> PathBuf { self.sdk.join("system-images") }
    fn version(&self, path: &str) -> PathBuf {
        let dir = self.images().join(path);
        fs::create_dir_all(dir.join("data")).unwrap();
        fs::write(dir.join("system.img"), vec![1; 50_000]).unwrap();
        dir
    }
    fn device(&self, id: &str, needs: &str) -> PathBuf {
        let dir = self.home.join(format!("{id}.avd"));
        fs::create_dir_all(dir.join("snapshots")).unwrap();
        fs::write(dir.join("config.ini"), format!("avd.ini.displayname = My {id}\nimage.sysdir.1 = {needs}\ntarget = android-34\n")).unwrap();
        fs::write(dir.join("userdata-qemu.img"), vec![1; 9_000]).unwrap();
        fs::write(self.home.join(format!("{id}.ini")), format!("path={}\n", dir.display())).unwrap();
        dir
    }
    fn held(&self) -> Held { read(Some(&self.sdk), Some(&self.home)) }
    fn delete(&self, what: &What, open: &[PathBuf]) -> Result<u64, String> { delete(Some(&self.sdk), Some(&self.home), what, open) }
    fn ids(&self) -> Vec<String> { self.held().devices.into_iter().map(|d| d.id).collect() }
    fn paths(&self) -> Vec<String> { self.held().versions.into_iter().map(|v| v.path).collect() }
}

fn version(path: &str, with: &[&str]) -> What { What::Version { path: path.into(), with: with.iter().map(|w| w.to_string()).collect() } }

const A14: &str = "android-34/aosp_atd/arm64-v8a";
const A16: &str = "android-36.1/google_apis_playstore_ps16k/arm64-v8a";

#[test]
fn versions_and_devices_are_read_with_what_they_take() {
    let m = Mac::new("disk-read");
    m.version(A14);
    m.version(A16);
    m.version("android-9/default/x86_64");
    fs::remove_file(m.images().join("android-9/default/x86_64/system.img")).unwrap();
    fs::create_dir_all(m.images().join(format!("{GOING}1-old/a/b"))).unwrap();
    fs::write(m.images().join(".DS_Store"), "x").unwrap();
    // As the tools write it, with a slash at the end, and as some write it, whole.
    m.device("one", "system-images/android-34/aosp_atd/arm64-v8a/");
    m.device("two", &format!("{}/{A16}/", m.images().display()));
    let h = m.held();
    assert_eq!(h.versions.iter().map(|v| (v.path.as_str(), v.name.as_str(), v.api.as_str(), v.kind.as_str(), v.whole)).collect::<Vec<_>>(), [
        (A16, "Android 16", "36.1", "Google Play, 16 KB pages", true), (A14, "Android 14", "34", "For tests", true), ("android-9/default/x86_64", "Android 9", "9", "Plain", false)]);
    assert_eq!(h.versions[0].foreign.is_some(), cfg!(not(target_arch = "aarch64")));
    assert_eq!(h.versions[2].foreign.is_some(), cfg!(target_arch = "aarch64"));
    assert!((50_000..80_000).contains(&h.versions[0].bytes), "{}", h.versions[0].bytes);
    assert_eq!(h.devices.iter().map(|d| (d.id.as_str(), d.needs.clone(), d.android.as_str(), d.running)).collect::<Vec<_>>(), [("one", vec![A14.to_owned()], "Android 14", false), ("two", vec![A16.to_owned()], "Android 16", false)]);
    assert_eq!(read(None, None), Held::default());
}

#[test]
fn holes_in_an_image_are_not_counted() {
    let m = Mac::new("disk-holes");
    let dir = m.version(A14);
    fs::File::create(dir.join("system.img")).unwrap().set_len(3_000_000_000).unwrap();
    assert!(m.held().versions[0].bytes < 1_000_000, "{}", m.held().versions[0].bytes);
}

#[test]
fn a_device_goes_whole_and_alone() {
    let m = Mac::new("disk-device");
    m.version(A14);
    m.device("one", A14);
    m.device("one_more", A14);
    let freed = m.delete(&What::Device("one".into()), &[]).unwrap();
    assert!((9_000..40_000).contains(&freed), "{freed}");
    let mut left: Vec<_> = fs::read_dir(&m.home).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    left.sort();
    assert_eq!((left, m.paths()), (vec!["one_more.avd".to_owned(), "one_more.ini".into()], vec![A14.to_owned()]));
    for id in ["one", "", "..", "../avd/one_more", "one_more.avd"] { assert!(m.delete(&What::Device(id.into()), &[]).is_err(), "{id}"); }
    assert_eq!(m.ids(), ["one_more"]);
}

#[test]
fn a_version_goes_only_with_the_devices_that_were_named() {
    let m = Mac::new("disk-version");
    for v in [A14, A16, "android-34/default/arm64-v8a"] { m.version(v); }
    let needs = format!("system-images/{A14}/");
    m.device("one", &needs);
    m.device("two", &needs);
    m.device("other", &format!("system-images/{A16}"));
    // One was made after the question.
    assert!(m.delete(&version(A14, &["one"]), &[]).unwrap_err().contains("My two needs it too"));
    assert_eq!((m.ids().len(), m.paths().len()), (3, 3), "nothing was deleted");
    m.delete(&version(A14, &["one", "two"]), &[]).unwrap();
    assert_eq!((m.ids(), m.paths()), (vec!["other".to_owned()], vec![A16.to_owned(), "android-34/default/arm64-v8a".into()]));
    // Its own empty folders go with the last one in them, and no others.
    assert!(!m.images().join("android-34/aosp_atd").exists() && m.images().join("android-34").exists());
    m.delete(&version("android-34/default/arm64-v8a", &[]), &[]).unwrap();
    assert!(!m.images().join("android-34").exists() && m.images().exists());
}

#[test]
fn nothing_goes_while_a_device_runs() {
    let m = Mac::new("disk-running");
    m.version(A14);
    let needs = format!("system-images/{A14}/");
    m.device("idle", &needs);
    let dir = m.device("runs", &needs);
    let all = version(A14, &["idle", "runs"]);
    let stays = |open: &[PathBuf]| {
        assert_eq!(m.delete(&What::Device("runs".into()), open).unwrap_err(), "My runs is running. Quit it first.");
        assert_eq!(m.delete(&all, open).unwrap_err(), "My runs is running. Quit it first.");
        assert_eq!((m.ids().len(), m.paths().len()), (2, 1), "the idle one stays too");
    };
    stays(std::slice::from_ref(&dir));
    // One that does not announce itself has its process in a file. After a crash the file stays.
    let lock = dir.join("hardware-qemu.ini.lock");
    let mut child = {
        let program = m.sdk.join("qemu-system-aarch64-headless");
        symlink("/bin/sleep", &program).unwrap();
        std::process::Command::new(program).arg("30").spawn().unwrap()
    };
    fs::write(&lock, format!("{} \0", child.id())).unwrap();
    stays(&[]);
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(!m.held().devices[1].running);
    fs::write(&lock, std::process::id().to_string()).unwrap();
    assert!(!m.held().devices[1].running, "the number belongs to another program now");
    m.delete(&all, &[]).unwrap();
    assert!(m.ids().is_empty() && m.paths().is_empty());
}

#[test]
fn nothing_goes_through_a_link_or_outside_its_folder() {
    let m = Mac::new("disk-links");
    m.version(A14);
    let out = scratch("disk-links-outside");
    fs::create_dir_all(out.join("google_apis/arm64-v8a")).unwrap();
    fs::write(out.join("google_apis/arm64-v8a/keep"), "x").unwrap();
    symlink(&out, m.images().join("android-35")).unwrap();
    symlink(out.join("google_apis"), m.images().join("android-34/google_apis")).unwrap();
    for path in ["android-35/google_apis/arm64-v8a", "android-34/google_apis/arm64-v8a", "android-34/aosp_atd/..", "android-34/../android-34", "../system-images/android-34", "android-34/aosp_atd", "/a/b", ""] {
        assert!(m.delete(&version(path, &[]), &[]).is_err(), "{path}");
    }
    // A link inside a version goes, and what it leads to stays.
    symlink(&out, m.images().join(A14).join("data/link")).unwrap();
    m.delete(&version(A14, &[]), &[]).unwrap();
    assert!(out.join("google_apis/arm64-v8a/keep").exists());

    // Devices kept elsewhere, in a folder that is a link, and two in one folder.
    let far = out.join("far.avd");
    fs::create_dir_all(&far).unwrap();
    fs::write(far.join("config.ini"), "target=android-34\n").unwrap();
    fs::write(m.home.join("far.ini"), format!("path={}\n", far.display())).unwrap();
    symlink(&far, m.home.join("linked.avd")).unwrap();
    fs::write(m.home.join("linked.ini"), format!("path={}\n", m.home.join("linked.avd").display())).unwrap();
    let own = m.device("own", A14);
    fs::write(m.home.join("twin.ini"), format!("path={}\n", own.display())).unwrap();
    for id in ["far", "linked", "own", "twin"] { assert!(m.delete(&What::Device(id.into()), &[]).unwrap_err().contains("left alone"), "{id}"); }
    assert!(far.join("config.ini").exists() && own.join("config.ini").exists());

    // The whole folder of versions is a link.
    let n = Mac::new("disk-links-2");
    fs::remove_dir(n.images()).unwrap();
    symlink(m.images(), n.images()).unwrap();
    m.version(A16);
    assert!(n.delete(&version(A16, &[]), &[]).unwrap_err().contains("link"));
    assert_eq!(m.paths(), [A16]);
}

#[test]
fn what_a_crash_left_half_deleted_goes_the_next_time() {
    let m = Mac::new("disk-sweep");
    m.version(A14);
    let mut child = std::process::Command::new("/usr/bin/true").spawn().unwrap();
    child.wait().unwrap();
    let (old, own, not_ours) = (m.images().join(format!("{GOING}{}-x", child.id())), m.images().join(format!("{GOING}{}-y", std::process::id())), m.images().join(".vangi-deleting-notes"));
    for d in [&old, &own, &not_ours] { fs::create_dir_all(d.join("part")).unwrap(); }
    assert_eq!(m.paths(), [A14], "they never look like versions");
    m.delete(&version(A14, &[]), &[]).unwrap();
    assert!(!old.exists() && own.exists() && not_ours.exists());
}

/// With a slash at the end the system looks at what a link leads to, and would move that away.
#[test]
fn a_slash_at_the_end_hides_no_link() {
    let m = Mac::new("disk-slash");
    let far = scratch("disk-slash-outside").join("far.avd");
    fs::create_dir_all(&far).unwrap();
    fs::write(far.join("config.ini"), "target=android-34\n").unwrap();
    symlink(&far, m.home.join("linked.avd")).unwrap();
    fs::write(m.home.join("linked.ini"), format!("path={}/\n", m.home.join("linked.avd").display())).unwrap();
    for what in [What::Device("linked".into()), What::Data("linked".into())] { assert!(m.delete(&what, &[]).unwrap_err().contains("left alone"), "{what:?}"); }
    assert!(far.join("config.ini").exists());
    // A folder of its own goes with one too.
    let own = m.device("own", A14);
    fs::write(m.home.join("own.ini"), format!("path={}/\n", own.display())).unwrap();
    m.delete(&What::Device("own".into()), &[]).unwrap();
    assert!(!own.exists() && m.ids() == ["linked"]);
}

#[test]
fn a_folder_is_the_same_by_another_way_there() {
    let m = Mac::new("disk-ways");
    let way = scratch("disk-ways-link");
    symlink(&m.home, way.join("avd")).unwrap();
    symlink(&m.sdk, way.join("sdk")).unwrap();
    // Two devices in one folder.
    let own = m.device("own", A14);
    fs::write(m.home.join("twin.ini"), format!("path={}\n", way.join("avd/own.avd").display())).unwrap();
    for id in ["own", "twin"] { assert!(m.delete(&What::Device(id.into()), &[]).unwrap_err().contains("shares its folder"), "{id}"); }
    assert!(own.join("userdata-qemu.img").exists());
    // A device that names its version by the other way to the SDK.
    fs::remove_file(m.home.join("twin.ini")).unwrap();
    m.version(A14);
    m.device("own", &format!("{}/system-images/{A14}/", way.join("sdk").display()));
    assert!(m.delete(&version(A14, &[]), &[]).unwrap_err().contains("My own needs it too"));
    m.device("own", &format!("{}/system-images/{A14}/", m.sdk.display()));
    assert!(delete(Some(&way.join("sdk")), Some(&m.home), &version(A14, &[]), &[]).unwrap_err().contains("My own needs it too"));
    assert_eq!(m.paths(), [A14]);
}

/// Only reads: what this Mac really has.
#[test]
#[ignore = "looks at this Mac's own SDK and devices, and changes nothing"]
fn real_disk_is_read() {
    let from = std::time::Instant::now();
    let h = read(virt::sdk().as_deref(), virt::home().as_deref());
    println!("in {:?}: {h:#?}", from.elapsed());
    assert!(h.versions.iter().all(|v| v.whole && v.bytes > 0) && h.devices.iter().all(|d| !d.needs.is_empty()));
}
