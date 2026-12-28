//! The Mac's camera as a virtual device's front and back camera. The emulator reads it by itself; what is decided here
//! is whether it may, and which one. macOS holds the app that started the emulator responsible for it, so the question
//! is asked, and answered, in this app's name.

use std::fs;
use std::io;
use std::path::Path;

use super::make::{Eye, Setup};
use super::virt::value;
use crate::manage::recent::write;
use crate::ffi;

/// What macOS says to this app using the camera.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access { Yes, NotAsked, No, /** Started from a terminal, or without its bundle. */ CannotAsk }

/// What it says now. With `ask` the user is asked first, if that has not been done, and this waits for the answer.
pub fn access(ask: bool) -> Access {
    let now = || match ffi::camera_status() { 3 => Access::Yes, 0 if !ffi::camera_can_ask() => Access::CannotAsk, 0 => Access::NotAsked, _ => Access::No };
    let first = now();
    if first != Access::NotAsked || !ask { return first; }
    ffi::camera_ask();
    now()
}

/// What `hw.camera.back` says for a scene, and the file in the device's folder that describes it.
pub const SCENE: &str = "environment";
pub const FILE: &str = "environment.ini";

/// Whether the device's scene is a camera of the Mac. The emulator takes its first one for that; there is no telling it another.
pub fn scene(dir: &Path) -> bool { fs::read_to_string(dir.join(FILE)).is_ok_and(|raw| value(&raw, "scene.mode").as_deref() == Some("webcam")) }

/// Makes the scene the Mac's camera, if this needs it to be. What else the file says stays.
pub fn show(dir: &Path, s: &Setup) -> io::Result<()> {
    if (s.front, s.back) != (Eye::Mac, Eye::Mac) || scene(dir) { return Ok(()); }
    let raw = fs::read_to_string(dir.join(FILE)).unwrap_or_default();
    let of = |l: &str| l.split_once('=').map(|l| l.0.trim().to_owned());
    let mut out: String = raw.lines().filter(|l| of(l).as_deref() != Some("scene.mode")).flat_map(|l| [l, "\n"]).collect();
    if value(&raw, "version").is_none() { out += "version=1\n"; }
    out += "scene.mode=webcam\n";
    write(dir, FILE, out.as_bytes())
}

/// Whether what `hw.camera.back` or `hw.camera.front` says is a camera of the Mac. `scene`: the device's scene is one.
pub fn real(value: &str, scene: bool) -> bool { value.starts_with("webcam") || value == SCENE && scene }

/// The arguments that a start needs for its cameras, and why there is a made-up picture instead of the Mac's.
/// `access` may ask the user. `list` is what `emulator -webcam-list` says.
pub fn at_start(back: &str, front: &str, scene: bool, access: impl FnOnce() -> Access, own: impl FnOnce() -> Option<String>, list: impl FnOnce() -> String) -> (Vec<String>, Option<&'static str>) {
    let sides = [("-camera-back", back), ("-camera-front", front)];
    if !sides.iter().any(|c| real(c.1, scene)) { return (vec![], None); }
    let drawn = |why| (sides.iter().filter(|c| real(c.1, scene)).flat_map(|c| [c.0.to_owned(), "emulated".into()]).collect(), Some(why));
    match access() {
        Access::Yes => {}
        Access::No => return drawn("macOS does not let apksim UI use the camera. Allow it in System Settings, under Privacy & Security, Camera, and start the device again."),
        _ => return drawn("apksim UI has to be opened from Finder or the Dock to ask for the camera."),
    }
    let all = cameras(&list());
    let Some(first) = all.first() else { return drawn("there is no camera on this Mac.") };
    // Two of them, one a side, were chosen by someone. Another number than the first was too.
    let mut webcams = sides.iter().filter(|c| c.1.starts_with("webcam"));
    let (Some((side, now)), None) = (webcams.next(), webcams.next()) else { return (vec![], None) };
    if *now != "webcam0" && all.iter().any(|c| c.0 == *now) { return (vec![], None); }
    // Which number a camera has changes with what is plugged in: an iPhone can come before the one built in.
    let own = own();
    let pick = all.iter().find(|c| own.as_deref() == Some(&c.1)).unwrap_or(first);
    (if pick.0 == *now { vec![] } else { vec![(*side).to_owned(), pick.0.clone()] }, None)
}

/// The labels and unique IDs in `Camera 'FaceTime HD Camera' can be specified by label as 'webcam0' or by id as '1FD4…' and …`.
fn cameras(list: &str) -> Vec<(String, String)> {
    let after = |l: &str, k: &str| Some(l.split_once(k)?.1.split_once('\'')?.0.to_owned());
    list.lines().filter_map(|l| {
        // One without an ID has a number still. The name comes first, and can have anything in it.
        let label = after(l, " as 'webcam")?;
        Some((format!("webcam{label}"), after(l, " by id as '").unwrap_or_default()))
    }).collect()
}

/// Opens the page of System Settings where the camera is allowed.
pub fn settings() -> Result<(), String> {
    let done = std::process::Command::new("/usr/bin/open").arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Camera").status();
    if done.as_ref().is_ok_and(|s| s.success()) { Ok(()) } else { Err("System Settings did not open. The camera is under Privacy & Security there.".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO: &str = "List of web cameras connected to the computer:\n Camera 'Jo's iPhone Camera' can be specified by label as 'webcam0' or by id as '0A' and will use pixel format 'NV12'\n Camera 'FaceTime HD Camera' can be specified by label as 'webcam1' or by id as '1F' and will use pixel format 'NV12'\n";

    fn start(back: &str, front: &str, access: Access, own: Option<&str>, list: &str) -> (String, bool) {
        let (args, why) = at_start(back, front, true, || access, || own.map(Into::into), || list.into());
        (args.join(" "), why.is_some())
    }

    #[test]
    fn the_built_in_camera_is_used_whatever_its_number() {
        assert_eq!(start("emulated", "webcam0", Access::Yes, Some("1F"), TWO), ("-camera-front webcam1".into(), false));
        assert_eq!(start("emulated", "webcam0", Access::Yes, Some("0A"), TWO), (String::new(), false));
        // A Mac mini has none: the first of the others.
        assert_eq!(start("emulated", "webcam0", Access::Yes, None, TWO), (String::new(), false));
        // Chosen elsewhere, and gone since.
        assert_eq!(start("emulated", "webcam1", Access::Yes, Some("0A"), TWO), (String::new(), false));
        assert_eq!(start("emulated", "webcam4", Access::Yes, Some("1F"), TWO), ("-camera-front webcam1".into(), false));
        assert_eq!(start("webcam1", "webcam0", Access::Yes, Some("1F"), TWO), (String::new(), false));
        assert_eq!(start("webcam0", "none", Access::Yes, Some("1F"), TWO), ("-camera-back webcam1".into(), false));
        assert_eq!(start(SCENE, "webcam0", Access::Yes, Some("1F"), TWO), ("-camera-front webcam1".into(), false));
    }

    #[test]
    fn without_the_camera_the_picture_is_made_up() {
        for a in [Access::No, Access::CannotAsk, Access::NotAsked] { assert_eq!(start("emulated", "webcam0", a, Some("1F"), TWO), ("-camera-front emulated".into(), true)); }
        assert_eq!(start("webcam0", "none", Access::No, None, TWO), ("-camera-back emulated".into(), true));
        assert_eq!(start(SCENE, "webcam0", Access::No, None, TWO), ("-camera-back emulated -camera-front emulated".into(), true));
        assert_eq!(start("emulated", "webcam0", Access::Yes, None, "No webcams detected\n"), ("-camera-front emulated".into(), true));
    }

    #[test]
    fn other_devices_are_not_asked_about() {
        for (back, front) in [("emulated", "none"), ("virtualscene", "emulated"), (SCENE, "none"), ("", "")] {
            assert_eq!(at_start(back, front, false, || unreachable!(), || unreachable!(), || unreachable!()), (vec![], None));
        }
    }

    /// Looks, and asks nothing.
    #[test]
    #[ignore = "reads this Mac's cameras"]
    fn real_cameras() {
        println!("{:?}, own {:?}", access(false), ffi::camera_own());
        println!("{:?}", cameras(&super::super::virt::webcams()));
    }
}
