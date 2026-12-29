#!/bin/bash
# Makes the disk image to give away: this app with apksim in it, so that a Mac needs nothing else.
#   packaging/make.sh            target/pack/apksim-UI-VERSION.dmg
#   packaging/make.sh app        only the app, target/pack/apksim UI.app
#   FORMAT=ULFO packaging/make.sh   in 10 s instead of 100, and a tenth larger
# Needs Rust, Python 3 and Rune's own `rune` (packaging/README.md), or RUNE=/path/to/rune.
set -euo pipefail
cd "$(dirname "$0")/.."

# The apksim release that goes in, with the hashes GitHub lists for its files. Change the three together.
APKSIM=0.109.0
APKSIM_SHA=7485404f17abce4ed5e85b903f89e80d079cda49934358dc73607b3691e9b14c
TESTAPP_SHA=ab830e050b29cacae01ac5085c647e33166fdf3c9c74c20820395b0fea5bc956
FROM="https://github.com/aglose/apksim/releases/download/v$APKSIM"

RUNE="${RUNE:-$(command -v rune || true)}"
[[ -x "$RUNE" ]] || { echo "make.sh: rune is missing. packaging/README.md says how to install it." >&2; exit 1; }
[[ "$(uname -m)" == arm64 ]] || { echo "make.sh: apksim is for Macs with Apple silicon, and so is this app." >&2; exit 1; }
PACK=target/pack
mkdir -p "$PACK/loaded"

# get NAME HASH: loads it once, and never uses one that is not what it should be.
get() {
  local file="$PACK/loaded/$1"
  [[ -f "$file" ]] || { echo "Loading $1"; curl -fL --progress-bar -o "$file.part" "$FROM/$1"; mv "$file.part" "$file"; }
  [[ "$(shasum -a 256 "$file" | cut -d' ' -f1)" == "$2" ]] || { rm -f "$file"; echo "make.sh: $1 is not the file it should be, and was deleted. Try again." >&2; exit 1; }
}
NAME="apksim-$APKSIM-macos-arm64"
get "$NAME.tar.gz" "$APKSIM_SHA"
get "apksim-testapp-$APKSIM.apk" "$TESTAPP_SHA"

echo "Unpacking apksim $APKSIM"
rm -rf "$PACK/res"
mkdir -p "$PACK/res/Licences/apksim"
tar -xzf "$PACK/loaded/$NAME.tar.gz" -C "$PACK/res"
mv "$PACK/res/$NAME" "$PACK/res/apksim"
[[ "$(cat "$PACK/res/apksim/work/release")" == "$APKSIM" ]]
# It trains its startup cache on this app. With it there, it does not have to load it, and there is something to try.
cp "$PACK/loaded/apksim-testapp-$APKSIM.apk" "$PACK/res/apksim/work/testapp.apk"

cp LICENSE "$PACK/res/Licences/apksim UI.txt"
cp -R "$PACK/res/apksim/"{LICENSE,NOTICE,THIRD-PARTY-NOTICES.md,licenses} "$PACK/res/Licences/apksim/"
cp packaging/Fonts.txt "$PACK/res/Licences/"
python3 -I packaging/licences.py "$PACK/res/Licences"

echo "Building"
cargo build --release --target-dir target/rel
rm -rf "$PACK/apksim UI.app"
"$RUNE" bundle --bin-path target/rel/release/apksim-ui --format app -o "$PACK"
APP="$PACK/apksim UI.app"
# Not by `rune bundle --resource`, which takes no links, and Java's folder has some. Only the app itself is signed again:
# apksim's own programs are notarised already, and Java's signature says that it may make code.
mv "$PACK/res/apksim" "$PACK/res/Licences" "$APP/Contents/Resources/"
rmdir "$PACK/res"
codesign --force --sign - "$APP"
codesign --verify --strict "$APP"
codesign --verify --strict "$APP/Contents/Resources/apksim/work/jre/bin/java"
[[ "$("$APP/Contents/Resources/apksim/apksim" --version)" == "apksim $APKSIM" ]]
[[ "${1:-}" == app ]] && { du -sh "$APP"; exit; }

VERSION="$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$APP/Contents/Info.plist")"
DMG="$PACK/apksim-UI-$VERSION.dmg"
echo "Making the disk image"
rm -rf "$PACK/disk" "$DMG"
mkdir "$PACK/disk"
cp -c -R "$APP" "$PACK/disk/"
ln -s /Applications "$PACK/disk/Applications"
cp "packaging/How to Open.txt" "$PACK/disk/"
hdiutil create -quiet -volname "apksim UI" -srcfolder "$PACK/disk" -fs APFS -format "${FORMAT:-ULMO}" "$DMG"
rm -rf "$PACK/disk"
(cd "$PACK" && shasum -a 256 "$(basename "$DMG")" | tee "$(basename "$DMG").sha256")
du -h "$DMG"
