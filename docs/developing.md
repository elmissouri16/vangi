# Working on Vangi

Vangi is written in Rust with [Rune](https://github.com/anomalyco/rune). How the disk image is made: [packaging/README.md](../packaging/README.md).
The plan and what was found on the way: [PLAN.md](../PLAN.md).

## Run from source

```sh
cargo run --release             # the real thing: gets apksim when there is none
VANGI_MOCK=1 cargo run      # a window against a built-in fake simulator; VANGI_MOCK=emulator has a fake emulator too
```

`APKSIM_BIN_PATH` names another `apksim` program to use, and `APKSIM_HOME` another folder for what apksim writes. An installed one is never looked for.

The screen is apksim's own frames, shared as IOSurfaces (`surfacewatch`) and drawn with no copy in this app; if an
instance refuses, it polls screenshots instead and says so in the Log tab. `VANGI_STATS=1` prints frame rates.

## The server for AI assistants

`vangi mcp` is the same program without a window (`src/mcp.rs`): JSON-RPC over its standard input and output. By hand, against the fake simulator:

```sh
echo '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"phones"}}' | VANGI_MOCK=1 cargo run -q -- mcp
```

## Check it headlessly

No display, no simulator needed:

```sh
cargo test                                                   # UI driven through Rune's Runtime + the wire protocol
cargo run -- --list-scenes
cargo run -- --snap shots/inspector.png --scene inspector    # --list-scenes has the rest; debug builds only
cargo run -- --scene device --script shots/steps.json --tree tree.json
```

## Control tokens

For a simulator started with `--control-token-file`, the token file is found by itself where possible. Otherwise start this app
with `APKSIM_CONTROL_TOKEN_FILE` set to it.

## Checks against a real apksim

Opt in; each launches and quits its own instance:

```sh
VANGI_REAL_APK=/path/to/app.apk cargo test -- --ignored --test-threads=1 real_
```

The emulator checks install and erase apps, so they take only the running device named in `VANGI_REAL_AVD`, started with
`-grpc-use-token` and with `dev.apksim.composeapp` open in it: `cargo test -- --ignored --test-threads=1 real_emulator`. They also need
`VANGI_REAL_OTHER_KEY`, the same APK signed with another key, and `VANGI_REAL_ELSEWHERE`, an app that only Android runs.
`real_start_that_hangs` makes a device in `ANDROID_AVD_HOME`, a scratch folder, with the version `VANGI_REAL_WHICH` (such as
`android-36.1/google_apis_playstore/arm64-v8a`), and leaves it running for the others as `VANGI_REAL_AVD="Hang Test"`.
`real_emulator_turns_copies_and_is_set` is run by itself, with an app in front that has a plain Android text field (`EditText`): the
sample app's own search field loses letters typed right after a paste. `real_emulator_opens_apps_in_parts` and
`real_manage_opens_apps_in_parts` need `VANGI_REAL_PARTS`, a folder with the files that the first of them lists.

`real_flutter_run` needs `VANGI_REAL_FLUTTER`, a project fresh from `flutter create`, here with `dev.probe.demo` as its application id,
and its debug build as `VANGI_REAL_APK`. It runs by itself.

The instrumented-test check also needs `VANGI_REAL_TESTS=TEST.apk` and `VANGI_REAL_APP=APP.apk`, else it is skipped. Set
`APKSIM_HOME` to a scratch folder to keep the checks' data out of Vangi's, and `APKSIM_BIN_PATH` unless Vangi has got apksim on this Mac.
