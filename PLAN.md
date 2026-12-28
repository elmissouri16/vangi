# apksim-ui plan

A native Rune console for [apksim](https://github.com/aglose/apksim). It talks to running instances over
the `--control` channel (one line out, one line back, `127.0.0.1:PORT`).

Verification rules for every phase: `cargo test` stays green, and each new screen has a `--scene` that
renders headlessly. Anything that depends on apksim's real behaviour is checked against a real instance and
recorded under "Findings" below, not assumed.

## Status

| Phase | State |
|---|---|
| v1 slice: instances, screen (polled `shot`), Device tab, `ui tree` inspector, log, APK launcher | built; verified against real apksim 0.109.0 |
| 0. Run against a real apksim | done; real-window flicker still unobserved |
| 1. Touch the screen | done except multi-touch and right-click |
| 2. Real device state | settings are read back; more controls not started |
| 3. Better inspector | not started |
| 4. Managing instances | not started |
| 5. Testing and debugging | not started |
| 6. Shipping | not started |

## Open decisions

1. **Role:** companion to apksim's own Mac window (remote + inspector), or replacement that embeds the live
   screen? Replacement makes the frame stream (phase 1) mandatory.
2. **Priority after phase 0:** interaction (phase 1) or inspection (phase 3) first.

## Phase 0: run against a real apksim — done (apksim 0.109.0, macOS arm64, test app 0.109.0)

- [x] Install apksim (`brew install aglose/apksim/apksim`) and launch a sample APK with `--control auto`.
- [x] Instance discovery: `<state>/tmp/<pid>/control.port` and `launch.info` are where `Live::instances` looks.
      A warm-standby folder with neither file is skipped correctly.
- [x] `shot FILE`: works, but see Findings 1.
- [x] `ui tree`: parsed a real answer (fixture `tests/fixtures/real-ui-tree.json`); see Findings 2.
- [x] Device-tab commands answer as assumed: `appearance`, `device`, `fontscale`, `locale`, `animscale`, `lock`,
      `unlock`, `restart`, `home`, `back`, `resume`. Replies start with `ok` or are plain text.
- [x] Launcher: spawns an instance that is discoverable ~2 s later; see Findings 3.
- [x] Cost: `shot` ≈ 50 ms, `ui tree` ≈ 10 ms (182 nodes, 29 KB) per call, so a 1 s poll is cheap.
- [x] Learned things are tests. `cargo test` covers the fixture; the opt-in end-to-end test
      `APKSIM_UI_REAL_APK=/path/app.apk cargo test -- --ignored --test-threads=1 real_apksim` launches, drives and quits real instances.
- [ ] Not observed: whether the real window still flickers on the 1 s timer. Stale-frame blanking on switch and
      per-poll texture re-upload are fixed; this needs eyes on a real window.

Out of scope for now (decision): fold postures and foldable device profiles.

## Phase 1: touch the screen — mostly done (apksim 0.109.0)

- [x] The pointer is a finger: press, move and release send `touch down`, `move` and `up` as they happen, so content
      follows the drag, and the app itself decides what is a tap, a long press, a scroll or a fling. Switching simulator,
      hiding the window or a cancelled press sends `touch cancel`.
- [x] Scroll wheel / trackpad: small deltas accumulate, then `wheel X Y AMOUNT` (one unit ≈ 128 device px).
- [x] Keyboard: click the screen to focus it, then text, Enter, Backspace, Delete, arrows, Home/End, PageUp/Down,
      Tab (and Shift-Tab) go to the device; Esc is Back. Cmd/Ctrl/Alt chords stay with the app.
- [x] Pick: the **Pick** button makes a click run `ui at X Y` and select that node in the inspector, unfolding the
      path to it and opening the Inspector tab.
- [x] Input is ordered (one worker queue), only failures reach the log, and the screen is re-read ten times a
      second for ~1.2 s after each input so scrolls and flings are seen settling.
- [x] Real-app checks (`--ignored real_apksim`): a swipe and the wheel move the real list, typing into the focused
      search field filters it and Backspace restores it, and Pick selects the real node under a click.
- [x] **Frame stream** through `surfacewatch`: apksim's IOSurfaces go straight to Rune's `NativeSurface`, so this app
      copies no pixels. `shot` polling is only the fallback (stream refused, retried every 5 s). See finding 10.
- [ ] Multi-touch (`touch second-down`), right-click.

Findings from this phase:

7. `type TEXT` is one line of the protocol: a newline in it would end the command, so text is split at newlines into
   `type` chunks and `key ENTER`.
8. A quick swipe flings the list (as on a device), so a short fast drag can move it far; a slow drag moves it by
   about the distance dragged.
9. The mouse position is on the screen element, so the pick outline and the tap use one mapping, from on-screen
   points to the screenshot's pixels (which equal `ui tree`'s `display`).

10. **Frame paths.** `surfacewatch` (Mac only, one watcher per instance) hands over IOSurfaces; `framewatch` is a shared
    file that would cost a copy and a BGRA-to-RGBA pass per frame here. Measured on 0.109.0, 822x1782: about 0.4-0.6 ms
    from present to this process, 119 frames a second while scrolling, none dropped. A buffer is given back (`r SEQ`)
    when Rune's GPU work on it is done. The client is apksim's own C file, vendored in `native/`; all unsafe code is in
    `src/ffi.rs`.
11. **What runs when nothing changes:** nothing but a look for instances once a second. The UI tree is read only after a
    frame came (`since=REV`, at most 4 times a second in the inspector, else once). A covered or hidden window closes the
    stream and stops the timers.
12. `APKSIM_UI_STATS=1` prints frames in, frames drawn, delay and drops each second.
13. Rune's native dialogs need its `native-file-dialog` feature (off by default). Headless tests answer the dialog
    themselves, so they pass without it: check dialogs in a real window.
14. A release build ignores `--snap` and the other headless flags and opens a window: render scenes with a debug build.

15. **Touch cost:** a `touch move` is answered in about 0.4 ms (median). Moves that wait behind another are merged, so
    input never queues up behind a slow app. Commands reuse one connection per instance. A drag moves a list by the
    drag less Android's touch slop (16 px at density 2).

## Phase 2: real device state

- [x] Controls show what the instance is set to: read with `info` on selecting it, after a command, after frames, and with
      the once-a-second look for instances. A value without a chip is named beside its heading. Locked or sent home, the
      screen is covered by a panel that brings the app back.
- [ ] Animation speed: apksim does not report it, so its chip shows what this window last set.
- [x] Network: Online, 3G, Lossy, Offline, and the Wi-Fi and mobile data switches.
- [x] Permissions: grant and revoke, reset, and an Allow / Don't allow prompt over the screen when the app asks.
- [x] Process death, with what it rebuilt.
- [ ] Permission chips are a fixed list of common ones plus whatever else is granted: apksim has no command that lists what
      the app declares.
- [x] Skins: the device's picture around the live screen, camera included. Folding ones are left out for now.
- [x] Time zone, with a chip for the Mac's own. [x] Memory warnings: moderate, low, critical.
- [x] The full device list, asked from the instance itself, and custom sizes. Folding devices are left out for now.

16. **`info`** answers settings as `KEY=VALUE` words in about 0.1 ms (`night`, `fontScale`, `locales`, `behind`, `name`).
    Do not read with bare commands: `appearance` alone **toggles** the theme and `animscale` alone resets it to 1.
17. **Locked or at home, a headless instance sends no frames** on `surfacewatch`, not even the first one to a new watcher,
    and `shot` still shows the app. The UI draws its own panel and opens no stream until the app is back.
18. Some refusals have no `error:` prefix (`unknown command: `, `unknown key: `, `usage: `); they count as failures now.
    `no permission request is waiting` is another.
19. **Bare `network` and `permission` are safe reads.** With `info`, all three take about 0.4 ms together.
20. **Conditions and radios are separate.** With Wi-Fi and mobile data both off the app is offline, and `network online` answers
    ok without changing that. The UI says so beside the heading.
21. **A permission request draws no frame**, and headless shows nothing at all: the app just waits. The settings are read
    0.25 s after input so the prompt comes soon (measured: 0.29 s after the tap). Requests come one at a time and outlive
    process death.
22. `process-death` rebuilds activities from saved state; statics and the Application survive. The frame stream stays open.
23. **Bare `timezone` and `skin` are safe reads; bare `memory` is not** (it sends the critical warning). All five questions
    go out in one write: about 0.5 ms on a warm instance, 1.6 ms on one just launched.
24. `skin` alone gives the picture's size, turn and where the screen falls, in display pixels. Built-in pictures are inside
    apksim's archive, so they come from `apksim skin export` (about 0.4 s, once per skin and turn, kept after that) and are
    halved before use (11 MB to under 3). `apksim skin list --json` has the titles and kinds.
25. `skin NAME` also switches the device; `skin off` leaves it, and another `device` takes the skin off.
26. **Bare `device` is a safe read** and lists the presets. **`device` takes any size and draws it in full:** 99999x99999 killed
    the instance and the app in it. The UI refuses more than 4096 px a side (4096x4096 was tried and is fine).
27. A round watch sends square frames; `info` says `round=true` and the UI rounds them itself.

## Phase 3: a better inspector

- Poll with `ui tree since=REV` so a still screen costs nothing; virtualise large trees (`El::virtual_rows`).
- `ui node` details, `ui find` search, composable names and recomposition counts (`ui names`, `ui recompositions`).

## Phase 4: managing instances

- [x] Native file picker for the APK (Launch with nothing chosen opens it, then launches the choice).
- Recent APKs; launch options; quit an instance.
- App data list and erase (what `ctl.py apps` / `erase` do).
- Write lease (`claim`) so this UI and an agent do not fight over one instance.

## Phase 5: testing and debugging

- Log tail, the event feed, network failures.
- Flight recorder start / stop / save.
- Run instrumented tests.

## Phase 6: shipping

- Reconnect and error handling, control authentication.
- Menu-bar or tray item, shortcuts, packaging with `rune bundle`.

## Findings

1. **`shot FILE` takes one whitespace-free token.** apksim's state folder on macOS is
   `~/Library/Application Support/apksim`, so writing the screenshot beside the instance's control files failed
   with `usage: shot ...`. The instance writes anywhere, so `Live` now uses the system temp folder.
2. **Compose nodes have no `name` or `class` while composable names are off (the default)**; 173 of 182 nodes in the
   test app. Labels now come from `semantics.role`, `semantics.text`, then the modifiers (`TextStringSimple` → Text),
   and the detail card shows semantics and modifiers. Turning names on is `ui names on` + `recreate` (phase 3).
3. **Flags go before the APK:** `apksim --control auto APK` opens a control port; `apksim APK --control auto` does not.
4. `device` accepts `phone`, `tablet`, `tv`, `desktop` (and `WxH`); each answers with the new size in dp and px, so
   the screen's aspect ratio changes and the UI must refit (it does).
5. `ui rev` is a cheap change counter; `ui tree since=REV` returns the whole tree when the revision moved. Polling
   `ui rev` first would let a still screen skip `shot` and `ui tree` entirely (phase 3).
6. `config` returns a long free-text dump, not key/value, so reading settings back (phase 2) needs a parser or the
   specific commands that answer in short form. (`display` answers just `headless` on a headless instance.)
