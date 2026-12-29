#!/bin/bash
# Makes the disk image to give away.
#   packaging/make.sh            the app alone: it gets apksim itself on its first start
#   packaging/make.sh full       with apksim in it, for Macs without a network
#   packaging/make.sh [full] app only the app, target/pack/Vangi.app (with apksim in it: target/pack/full/Vangi.app)
#   FORMAT=ULFO packaging/make.sh full   in 10 s instead of 100, and a tenth larger
# Needs Rust, Python 3 and Rune's own `rune` (packaging/README.md), or RUNE=/path/to/rune.
set -euo pipefail
cd "$(dirname "$0")/.."

FULL=""
if [[ "${1:-}" == full ]]; then FULL=1; shift; fi
[[ $# -eq 0 || "$*" == app ]] || { echo "make.sh: it takes full, app, or both" >&2; exit 1; }

RUNE="${RUNE:-$(command -v rune || true)}"
[[ -x "$RUNE" ]] || { echo "make.sh: rune is missing. packaging/README.md says how to install it." >&2; exit 1; }
[[ "$(uname -m)" == arm64 ]] || { echo "make.sh: apksim is for Macs with Apple silicon, and so is this app." >&2; exit 1; }
PACK="target/pack${FULL:+/full}"
rm -rf "$PACK/res"
mkdir -p "$PACK/res/Licences/apksim" target/pack/loaded

if [[ -n "$FULL" ]]; then
  # The same release that the app would get, and the same check.
  pin() { sed -n "s/^$1=//p" packaging/apksim.txt; }
  APKSIM="$(pin RELEASE)"
  FILE="target/pack/loaded/$(basename "$(pin URL)")"
  [[ -f "$FILE" ]] || { echo "Loading apksim $APKSIM"; curl -fL --progress-bar -o "$FILE.part" "$(pin URL)"; mv "$FILE.part" "$FILE"; }
  [[ "$(shasum -a 256 "$FILE" | cut -d' ' -f1)" == "$(pin SHA256)" ]] || { rm -f "$FILE"; echo "make.sh: $FILE is not the file it should be, and was deleted. Try again." >&2; exit 1; }
  echo "Unpacking apksim $APKSIM"
  tar -xzf "$FILE" -C "$PACK/res"
  mv "$PACK/res/$(basename "$FILE" .tar.gz)" "$PACK/res/apksim"
  [[ "$(cat "$PACK/res/apksim/work/release")" == "$APKSIM" ]]
  cp -R "$PACK/res/apksim/"{LICENSE,NOTICE,THIRD-PARTY-NOTICES.md,licenses} "$PACK/res/Licences/apksim/"
fi

cp LICENSE "$PACK/res/Licences/Vangi.txt"
# Two files of apksim are part of Vangi itself, also without apksim in it.
cp native/LICENSE native/NOTICE "$PACK/res/Licences/apksim/"
cp packaging/Fonts.txt "$PACK/res/Licences/"
python3 -I packaging/licences.py "$PACK/res/Licences"

echo "Building"
# Rust writes the path of every library into the program, and with it the name of whoever builds it.
RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$PWD=/vangi" \
  cargo build --release --target-dir target/rel
rm -rf "$PACK/Vangi.app"
"$RUNE" bundle --bin-path target/rel/release/vangi --format app -o "$PACK"
APP="$PACK/Vangi.app"
# The names of its functions are of no use to anyone but a debugger, and a fifth of it.
strip -x "$APP/Contents/MacOS/"*
! grep -qaF "$HOME/" "$APP/Contents/MacOS/"* || { echo "make.sh: the program names your home folder." >&2; exit 1; }
# Not by `rune bundle --resource`, which takes no links, and Java's folder has some. Only the app itself is signed again:
# apksim's own programs are notarised already, and Java's signature says that it may make code.
mv "$PACK/res/"* "$APP/Contents/Resources/"
rmdir "$PACK/res"
codesign --force --sign - "$APP"
codesign --verify --strict "$APP"
if [[ -n "$FULL" ]]; then
  codesign --verify --strict "$APP/Contents/Resources/apksim/work/jre/bin/java"
  [[ "$("$APP/Contents/Resources/apksim/apksim" --version)" == "apksim $APKSIM" ]]
fi
[[ "${1:-}" == app ]] && { du -sh "$APP"; exit; }

VERSION="$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$APP/Contents/Info.plist")"
DMG="target/pack/Vangi-$VERSION${FULL:+-with-apksim}.dmg"
echo "Making the disk image"
rm -rf "$PACK/disk" "$DMG"
mkdir "$PACK/disk"
cp -c -R "$APP" "$PACK/disk/"
ln -s /Applications "$PACK/disk/Applications"
cp "packaging/How to Open.txt" "$PACK/disk/"
hdiutil create -quiet -volname "Vangi" -srcfolder "$PACK/disk" -fs APFS -format "${FORMAT:-ULMO}" "$DMG"
rm -rf "$PACK/disk"
(cd target/pack && shasum -a 256 "$(basename "$DMG")" | tee "$(basename "$DMG").sha256")
du -h "$DMG"
