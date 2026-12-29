# Making the Mac app

```sh
cargo install --git https://github.com/anomalyco/rune --rev 0d37cf922cfcb891d4fad74a70f79cd95b99cd72 rune-cli   # once
packaging/make.sh          # target/pack/apksim-UI-VERSION.dmg, about 320 MB, in two to three minutes
packaging/make.sh app      # only the app
```

`rune` is Rune's own command, at the revision `Cargo.toml` pins; the app's name, id, icon, file types and the reasons it gives for
permissions are in `Cargo.toml` too, under `[package.metadata.rune.bundle]`. `rune bundle` alone makes an app without apksim, which then has to be installed.

## What is in it

- **apksim**, unchanged, with its Java and its test app, in `Contents/Resources/apksim`. The script loads it from its GitHub release and checks its
  SHA-256. For a newer one change the version and both hashes at the top of `make.sh`, and run the checks against a real apksim (README).
- **Licences** of apksim, Java, the fonts and all Rust libraries, in `Contents/Resources/Licences`. `licences.py` collects the last and stops at one it does not know.
- **Not in it:** Google's emulator, `adb`, Android versions and the library for Flutter apps. Google's licence does not let others pass them on, so the
  app loads them itself.

apksim's own programs are signed and notarised by its maker. They must not be signed again: `make.sh` signs only the app around them.

`.apk` files open with the app: double-click one, drop it on the icon, or drop it on the window.

## Signing

The disk image is not signed with a Developer ID yet. It works on other Macs, but each has to allow it once in System Settings ("How to Open.txt",
which is on the disk image), and macOS may ask for the camera and the local network again after each update. To change that you need:

- a paid Apple Developer membership and its "Developer ID Application" certificate in the keychain, and an `id` of
  your own in `Cargo.toml` in place of `dev.rune.apksim-ui`;
- a notary login stored once with `xcrun notarytool store-credentials NAME`, which needs Xcode's tools.

```sh
codesign --force --options runtime --timestamp --entitlements FILE --sign "Developer ID Application: ..." "target/pack/apksim UI.app"
xcrun notarytool submit target/pack/apksim-UI-VERSION.dmg --keychain-profile NAME --wait && xcrun stapler staple target/pack/apksim-UI-VERSION.dmg
```

This has not been tried. In `make.sh` the first line takes the place of `codesign --sign -`, without `--deep`. Such a signature also needs `com.apple.security.device.camera` among its entitlements, or virtual devices get no picture from the Mac's camera.

## The icon

`apksim-ui.icns` is drawn by `icon.swift`: `swift icon.swift apksim-ui.icns`.
