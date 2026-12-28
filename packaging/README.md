# Making the Mac app

The metadata is in `Cargo.toml`, under `[package.metadata.rune.bundle]`. The command comes from Rune's own source,
at the revision `Cargo.toml` pins:

```sh
cargo install --git https://github.com/anomalyco/rune --rev 0d37cf922cfcb891d4fad74a70f79cd95b99cd72 rune-cli
rune bundle        # target/bundle/apksim UI.app
```

The app needs `apksim` installed; it is not in the bundle. An app opened from Finder does not see your shell's
`PATH`, so it also looks in Homebrew's folders and `~/.local/bin`. For another place set `APKSIM_BIN_PATH`.

`.apk` files open with the app: double-click one, drop it on the icon, or drop it on the window.

## Signing

What `rune bundle` makes is signed for this Mac only. To give it to others you need:

- a paid Apple Developer membership and its "Developer ID Application" certificate in the keychain, and an `id` of
  your own in `Cargo.toml` in place of `dev.rune.apksim-ui`;
- a notary login stored once with `xcrun notarytool store-credentials NAME`, which needs Xcode's tools.

```sh
APPLE_SIGN_IDENTITY="Developer ID Application: ..." APPLE_NOTARY_PROFILE=NAME rune bundle --notarize --format dmg
```

This has not been tried. Such a signature also needs `com.apple.security.device.camera` among its entitlements (key `entitlements`
in `Cargo.toml`), or virtual devices get no picture from the Mac's camera. Without one, macOS may ask for the camera again after a new build.

## The icon

`apksim-ui.icns` is drawn by `icon.swift`: `swift icon.swift apksim-ui.icns`.
