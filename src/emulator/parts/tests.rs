use super::super::archive::tests::zip;
use super::*;

/// What bundletool 1.18.1 itself takes for these devices (`extract-apks --device-spec`) from an app with two processors,
/// seven densities, two further languages, a module installed with the app and one that is fetched later.
const BUNDLETOOL: [(&str, u64, u64, &str); 17] = [
    ("arm64-v8a", 440, 34, "base-arm64_v8a base-de base-fr base-master_2 base-xxhdpi extra-master"),
    ("arm64-v8a,armeabi-v7a", 440, 34, "base-arm64_v8a base-de base-fr base-master_2 base-xxhdpi extra-master"),
    ("armeabi-v7a", 440, 34, "base-armeabi_v7a base-de base-fr base-master_2 base-xxhdpi extra-master"),
    ("x86_64", 440, 34, ""),
    ("arm64-v8a", 120, 34, "base-arm64_v8a base-de base-fr base-ldpi base-master_2 extra-master"),
    ("arm64-v8a", 160, 26, "base-arm64_v8a base-de base-fr base-master base-mdpi extra-master"),
    ("arm64-v8a", 200, 28, "base-arm64_v8a base-de base-fr base-master base-tvdpi extra-master"),
    ("arm64-v8a", 213, 29, "base-arm64_v8a base-de base-fr base-master_2 base-tvdpi extra-master"),
    ("arm64-v8a", 240, 30, "base-arm64_v8a base-de base-fr base-hdpi base-master_2 extra-master"),
    ("arm64-v8a", 280, 31, "base-arm64_v8a base-de base-fr base-master_2 base-xhdpi extra-master"),
    ("arm64-v8a", 320, 33, "base-arm64_v8a base-de base-fr base-master_2 base-xhdpi extra-master"),
    ("arm64-v8a", 360, 34, "base-arm64_v8a base-de base-fr base-master_2 base-xhdpi extra-master"),
    ("arm64-v8a", 420, 23, ""),
    ("arm64-v8a", 480, 35, "base-arm64_v8a base-de base-fr base-master_2 base-xxhdpi extra-master"),
    ("arm64-v8a", 560, 34, "base-arm64_v8a base-de base-fr base-master_2 base-xxxhdpi extra-master"),
    ("arm64-v8a", 640, 37, "base-arm64_v8a base-de base-fr base-master_2 base-xxxhdpi extra-master"),
    ("arm64-v8a", 640, 25, ""),
];

fn device(abis: &str, dpi: u64, sdk: u64) -> Device { Device { abis: abis.split(',').map(str::to_owned).collect(), dpi, sdk } }

fn made(name: &str, entries: &[(&str, &[u8])]) -> Archive {
    let file = crate::tests::scratch(name).join(name);
    std::fs::write(&file, zip(entries)).unwrap();
    open(&file).unwrap().expect("a set")
}

/// The names of what is taken, without folder and ending.
fn taken(a: &Archive, d: &Device) -> Result<String, String> {
    let mut all: Vec<&str> = choose(a, d)?.apks.iter().map(|e| e.name.rsplit('/').next().unwrap().trim_end_matches(".apk")).collect();
    all.sort_unstable();
    Ok(all.join(" "))
}

#[test]
fn the_same_parts_as_bundletool() {
    let toc = include_bytes!("splits.toc.pb");
    let names = ["arm64_v8a", "armeabi_v7a", "de", "fr", "ldpi", "mdpi", "tvdpi", "hdpi", "xhdpi", "xxhdpi", "xxxhdpi", "master", "master_2"].map(|n| format!("splits/base-{n}.apk"));
    let mut entries: Vec<(&str, &[u8])> = vec![("toc.pb", toc), ("splits/extra-master.apk", b"e"), ("splits/later-master.apk", b"l")];
    entries.extend(names.iter().map(|n| (n.as_str(), &b"x"[..])));
    let a = made("splits.apks", &entries);
    for (abis, dpi, sdk, want) in BUNDLETOOL {
        let got = taken(&a, &device(abis, dpi, sdk));
        match want { "" => assert!(got.is_err(), "{abis} {dpi} {sdk}: {got:?}"), _ => assert_eq!(got.as_deref(), Ok(want), "{abis} {dpi} {sdk}") }
    }
    assert!(taken(&a, &device("x86_64", 440, 34)).unwrap_err().contains("processor"));
    assert!(taken(&a, &device("arm64-v8a", 440, 23)).unwrap_err().contains("newer Android"));
    entries.remove(1);
    assert_eq!(taken(&made("short.apks", &entries), &device("arm64-v8a", 440, 34)).unwrap_err(), "splits/extra-master.apk is missing in it");
    // All in one.
    let a = made("universal.apks", &[("toc.pb", include_bytes!("universal.toc.pb")), ("universal.apk", b"u")]);
    assert_eq!(taken(&a, &device("arm64-v8a", 440, 34)).unwrap(), "universal");
}

#[test]
fn without_a_list_the_names_tell() {
    let store = made("a.apkm", &[("info.json", b"{}"), ("base.apk", b"b"), ("split_config.arm64_v8a.apk", b"1"), ("split_config.armeabi_v7a.apk", b"2"), ("split_config.xhdpi.apk", b"3"), ("split_config.xxhdpi.apk", b"4"),
        ("split_config.fr.apk", b"5"), ("split_camera.apk", b"6"), ("split_camera.config.x86_64.apk", b"7"), ("split_camera.config.arm64_v8a.apk", b"8")]);
    assert_eq!(taken(&store, &device("arm64-v8a,armeabi-v7a", 440, 34)).unwrap(), "base split_camera split_camera.config.arm64_v8a split_config.arm64_v8a split_config.fr split_config.xxhdpi");
    let game = made("b.xapk", &[("manifest.json", b"{}"), ("com.a.b.apk", b"b"), ("config.armeabi_v7a.apk", b"1"), ("config.mdpi.apk", b"2"), ("Android/obb/com.a.b/main.12.com.a.b.obb", b"data"), ("Android/obb/com.a.b/../x.obb", b"no")]);
    assert_eq!(taken(&game, &device("armeabi-v7a", 440, 34)).unwrap(), "com.a.b config.armeabi_v7a config.mdpi");
    assert!(taken(&game, &device("arm64-v8a", 440, 34)).unwrap_err().contains("processor"));
    let d = device("armeabi-v7a", 440, 34);
    assert_eq!(choose(&game, &d).unwrap().data.iter().map(|e| data_name(e).unwrap()).collect::<Vec<_>>(), [("com.a.b", "main.12.com.a.b.obb")]);
}

#[test]
fn what_is_no_set() {
    let dir = crate::tests::scratch("no-parts");
    let put = |name: &str, b: &[u8]| { let f = dir.join(name); std::fs::write(&f, b).unwrap(); f };
    // An ordinary app, whatever it is called, and what Android should judge.
    assert!(open(&put("a.xapk", &zip(&[("AndroidManifest.xml", b"")]))).unwrap().is_none());
    assert!(open(&put("a.apk", b"hello")).unwrap().is_none() && open(&dir.join("none.apk")).unwrap().is_none());
    assert!(open(&put("old.APKM", b"hello")).err().unwrap().contains("older .apkm"));
    assert!(open(&dir.join("none.apks")).err().unwrap().starts_with("could not read it: No such file"));
    let empty = open(&put("b.apks", &zip(&[("readme", b"")]))).unwrap().unwrap();
    assert_eq!(choose(&empty, &device("arm64-v8a", 440, 34)).unwrap_err(), "there is no Android app in this file");
}

#[test]
fn a_device_says_what_it_is() {
    assert_eq!(Device::read("arm64-v8a\n34\nPhysical density: 440\n"), Some(device("arm64-v8a", 440, 34)));
    assert_eq!(Device::read("arm64-v8a,armeabi-v7a\n36\nPhysical density: 440\nOverride density: 360\n"), Some(device("arm64-v8a,armeabi-v7a", 360, 36)));
    assert_eq!(Device::read("sh: no\n"), None);
}
