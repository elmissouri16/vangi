# apksim-ui

A native console for [apksim](https://github.com/aglose/apksim), built with
[Rune](https://github.com/anomalyco/rune) (started from `examples/hello`).

It finds running simulators the way `scripts/ctl.py` does (`<state>/tmp/<pid>/control.port`),
shows the live screen, and drives the instance over its `--control` channel:

- **Simulators** — every running instance, with device and owner; pick one. Choose an APK with the system's file
  dialog and launch it (`apksim --control auto APK`).
- **Device** — appearance, device profile (phone, tablet, tv, desktop), font scale, locale, animation speed, lock.
  Back / Home / Resume / Restart under the screen.
- **Inspector** — the `ui tree` outline (collapsible), with the selected node outlined on the screen and
  its fields below.
- **Log** — every command sent and what apksim answered.

## Run

```sh
cargo run --release             # the real thing: needs apksim installed and an instance with --control
APKSIM_UI_MOCK=1 cargo run      # a window against a built-in fake simulator
```

`APKSIM_HOME` overrides apksim's state folder.

The screen is apksim's own frames, shared as IOSurfaces (`surfacewatch`) and drawn with no copy in this app; if an
instance refuses, it polls screenshots instead and says so in the Log tab. `APKSIM_UI_STATS=1` prints frame rates.

## Check it headlessly

No display, no simulator needed:

```sh
cargo test                                                   # UI driven through Rune's Runtime + the wire protocol
cargo run -- --list-scenes
cargo run -- --snap shots/inspector.png --scene inspector    # also: empty, device, dark, settings, skin, watch, ask, log
cargo run -- --scene device --script shots/steps.json --tree tree.json
```

On macOS without the Xcode license accepted, build with
`DEVELOPER_DIR=/Library/Developer/CommandLineTools cargo ...`.

## Using the screen

The pointer is a finger: click to tap, hold to long-press, drag to scroll. The wheel or trackpad scrolls too. Click the screen once to give it keyboard focus,
then type (Esc is Back). **Pick** turns a click into "select the element under it" in the Inspector tab.

Checks against a real apksim (opt in; each launches and quits its own instance):

```sh
APKSIM_UI_REAL_APK=/path/to/app.apk cargo test -- --ignored --test-threads=1 real_apksim
```
