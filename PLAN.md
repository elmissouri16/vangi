# Vangi plan

A native Rune console for [apksim](https://github.com/aglose/apksim). It talks to running instances over
the `--control` channel (one line out, one line back, `127.0.0.1:PORT`).

Verification rules for every phase: `cargo test` stays green, and each new screen has a `--scene` that
renders headlessly. Anything that depends on apksim's real behaviour is checked against a real instance and
recorded under "Findings" below, not assumed.

## Status

| Phase | State |
|---|---|
| v1 slice: instances, screen, Device tab, inspector, log, APK launcher | done |
| 0. Run against a real apksim | done, on apksim 0.109.0 |
| 1. Touch the screen | done; right-click left out (apksim's control channel has no mouse buttons) |
| 2. Real device state | done except what apksim does not report (see there) |
| 3. Better inspector | done |
| 4. Managing instances | done |
| 5. Testing and debugging | done |
| 6. Shipping | done except signing for other Macs |
| adb | done; works with `flutter run`; not tried with Android Studio |
| Google's Android Emulator | done: screen and input, apps, controls |
| Apps in several files | done: `.apks`, `.xapk`, `.apkm`, in apksim and the emulator |
| Android versions and devices, folding sidebar | done |
| Rooted emulators | planned for later, not started |
| One app to install, with all it needs | done; signing left for later |
| A small download, apksim on first start | done |
| AI assistants (MCP) | done |

**Not yet tried in a real window** (all of it is tested headlessly, most of it against a real apksim): the trackpad pinch, the
menu bar and its shortcuts, files dropped from Finder, the Debug tab's file dialogs, a click on the menu bar item and an APK dropped on it, giving up control when the window closes,
and whether the picture still flickers.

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
      `VANGI_REAL_APK=/path/app.apk cargo test -- --ignored --test-threads=1 real_apksim` launches, drives and quits real instances.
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
- [x] Two fingers: a trackpad pinch, or a drag with Option held (phase 6). Right-click is left out: no mouse buttons in the control channel.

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
    stream and stops the timers. A simulator in its own window (`src/detach.rs`) is streamed while that window can be seen: Rune's app
    waker wakes only the console, so each frame also bumps its simulator's `LiveRev`, which redraws that window without building its view.
    Measured in a real window with the console covered: 60 drawn a second while scrolling, no frames asked for while it is covered.
    With several simulators on the stage (`src/beside.rs`) each has a stream of its own, which ends when it is taken off the
    stage or the console is hidden; of those not selected only `info` is read, once a second. Measured with two scrolling at once: 84 frames a second each.
12. `VANGI_STATS=1` prints frames in, frames drawn, delay and drops each second.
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

- [x] Search with match stepping, composable names, recomposition counts, details of the picked element, and only the rows in
      sight are built (tried with 4000 nodes).
- [ ] Not tried on a real release build or an app without Compose. A Flutter app shows its semantics only, not its widgets.

28. `testTag` and `desc` are inside `semantics`. Trees deeper than about 60 levels go past serde_json's usual limit.
29. `calls` comes only when it changed. Bare `ui` is a safe read. Without Compose, `ui names` first says off, then unavailable.
30. `recreate` changes every node's id. Names can stay pending on a screen that never stops animating.

## Phase 4: managing instances

- [x] Native file picker, recent APKs, launch options, Quit with a second click.
- [x] The App tab: the app's version and package, what it has stored, and erasing it.
- [x] The write lease: take control, release, take over. While another program has it, nothing typed here is sent.

31. The lease belongs to a connection: each new one says `claim use ID`. Any command under it renews it. `claim status` says
    `free`, `owned` or `busy`. The bare `timezone` counts as a write.
32. A bad `--locale` or `--permissions` is ignored without a word, so the UI checks them. The control port opens even for an APK
    that is not there.
33. A simulator leaves the list a moment before it lets go of its data. An empty `APKSIM_HOME` makes the first launch download 22 MB.

## Phase 5: testing and debugging

- [x] The app's log with levels, a filter and crashes; events and failed requests; recordings; instrumented tests.

34. Bare `record` **toggles**; bare `rec` is a safe read. `already recording` and `not recording` have no `error:` prefix.
35. `logwatch` replays the whole log to each new connection. A crash saves a replay even after `rec off`. Headless movies are AVI,
    about 2 MB a second.
36. macOS refuses to set a timeout on a connection that was reset, though its last lines can still be read.
37. apksim 0.109.0 fails tests that read their arguments in a `@ClassRule`.

## Phase 6: shipping

- [x] A simulator that hangs, refuses or wants a token is covered and comes back by itself; the others go on meanwhile.
- [x] Control tokens, finding the `apksim` program, menus and shortcuts, saved screenshots, dropped and opened APKs.
- [x] `rune bundle` metadata and icon: `packaging/README.md`. The app was built and inspected, not opened.
- [x] Menu bar item (`src/tray.rs`). Closing the console keeps the app and the simulators' own windows; with none of those left it gives up
      control, holds no stream and only looks for instances once a second. Its menu's commands were run in a real app, not clicked.
- [ ] Signing and notarising: needs an Apple Developer ID and a bundle id of its own (`app.vangi` for now).

38. `touch` ignores extra words, and bare `pinch` answers with a Java exception.
43. macOS hides menu bar items that do not fit beside the notch, newest first, and tells the app nothing.

## adb

- [x] Launches with `--adb auto` unless told otherwise; the App tab connects, disconnects, and relaunches one that has none.

39. adb cannot be turned on in a running simulator: a relaunch takes about 0.8 s. The port is in `tmp/PID/adb.port`.
40. `--adb auto` is not in `adb devices` until `adb connect localhost:PORT`. `--adb emulator` lists itself.
41. `adb install` and a force-stop change the process, not the port. The new one runs a copy, `cache/updates/ID/base.apk`.
42. Debuggers cannot attach over it: `jdwp` fails.

## Google's Android Emulator

- [x] 1. Screen and input (`src/emulator/`): virtual devices in the sidebar, started without a window; live screen, fingers, wheel, keys;
      side by side, own windows, quitting.
- [x] 2. Apps (`src/emulator/apps.rs`): **Run in** sends a launch to apksim or a device, starting that first; the emulator is offered for
      an app that apksim cannot run. Stremio, which fails in apksim, was open in a device that was off 25 s after the click.
- [x] 3. Controls (`src/emulator/device.rs`, `logcat.rs`): turning, battery, location, ⌘C/⌘X/⌘V with the Mac, the log of the app in front.
      A copy takes 30 to 60 ms. A new place reached a program in about 0.3 s.

Measured with emulator 37.3.10, Android 14 (API 34, ATD image), 1080×2340: 55 to 57 frames a second in a drag, about 5 ms from drawn to
here, 0.5 ms to copy a frame; about 2 GB of memory; 14 s to start, 50 s the first time; at rest 4 % of a core, and this app 0 %.

44. A running emulator writes `~/Library/Caches/TemporaryItems/avd/running/pid_PID.ini` with its gRPC port and, started with
    `-grpc-use-token`, the token. Without a token this app does not control it.
45. `streamScreenshot` can put its frames into POSIX shared memory; its messages then carry only sizes and times.
46. Without a window, `-gpu auto` picks software graphics: about 20 frames a second on nearly 4 cores. So `-gpu host`.
47. ATD images do not draw apps until `setprop debug.hwui.drawing_enabled 1`, on every start, and only apps opened afterwards. It is set for
    the devices started here.
48. Phones ignore `wheel` events, so a finger stands in. A touch cannot be cancelled, only lifted.
49. Touches count in the device's upright pixels, also when it is turned, while the picture turns. So fingers are turned back.
50. `sendKey` types ASCII only. Accents work as real keys: Alt and dead keys of Android's US keyboard. The rest is pasted.
51. The adb server streams an install with `exec:cmd package install -r -t -S SIZE`, then the file: no `adb` program, nothing left behind.
    31 MB takes about 3 s, 78 MB 8 s. Android does not say which package it was; the newest `base.apk` of the same size tells.
52. Whichever emulator starts first is `emulator-5554`. Checks that install or erase must find theirs by its name.
53. `sendKey` with evdev codes is a trap: 102 and 107, Home and End on a keyboard, press the phone's HOME and ENDCALL, which turns the
    screen off. Those, Page Up, Page Down and forward Delete go through `input keyevent`, about 40 ms.
54. Two quick pastes both gave the second text, as an app reads the clipboard late. `dumpsys appops --op READ_CLIPBOARD` says when the app
    has read it (about 21 ms a question), so the next one waits for that and not for a fixed time.
55. Nothing says whether Ctrl+C copied. The phone's clipboard is emptied first, and put back when nothing was selected.
56. `logcat --uid` follows an app through restarts; `--pid` does not. Old Androids only have the second.
57. Apps in the background get a new location every 30 minutes.
58. Typing into the sample app's Compose field loses letters near a paste. A plain `EditText` took 10 ms a key on a busy Mac.
59. apksim opens `.apks`, `.xapk` and `.apkm` itself, but not a game's `.obb`, and `apksim compat` refuses them. The emulator gets the parts
    chosen here (`src/emulator/parts.rs`), in one `cmd package` session. The choice agrees with bundletool's own on 17 devices.
60. A session that fails stays on the device until `install-abandon`.
61. `adb install`, `flutter run` and `am force-stop` end the app's process and start another on the same ports 0.04 to 0.8 s later. Until
    then its folder and `control.port` stay, as after a crash; one that quits removes them itself. So a dead one is listed for up to 4 s.
62. Quitting `flutter run` leaves the simulator running with `activity=none` and a black screen, which `restart` opens again. A starting app
    says `none` too, so it counts as closed only after 3 s.
63. Flutter's screen is one `FlutterView` with `virtual` nodes from its accessibility labels.

## Android versions and devices

What was asked for: fold the Launch part of the sidebar away; get, manage and delete Android versions for the emulator; set up devices in detail.

- [x] A. **Folding sidebar.** Launch, Recent, Simulators and Android Emulator each fold with a click on their name. Folded, Launch is one line: the
      chosen APK and the Launch button, with the options in use in grey beneath. What is folded is remembered. View menu item with a shortcut.
- [x] B. **The Android window: see and delete.** (`src/emulator/disk.rs`, `manager.rs`) A window of its own (View menu, and **Manage…** beside "Android Emulator"), as the sidebar is
      too narrow. Two lists, Devices and Versions, with sizes on disk and a total. Deleting asks first and says what goes and how much it frees.
      Not while the device runs; a version that devices need names them, and goes only together with them. Only inside the SDK's `system-images`
      and the devices' own folders, never through a link out of them.
- [x] C. **Download versions.** (`src/emulator/store.rs`, `getting.rs`) Android 5 to the newest, by Android's name. Type: Plain, Google APIs, Google Play, For tests. Only the newest
      revision of finished versions; betas and 16 KB page variants behind a switch. Progress, cancel, going on after a break, and a check of
      the space first. Google's licence is shown when it has not been accepted yet. An installed version with a newer revision offers an update.
- [x] D. **Make and edit devices.** (`src/emulator/make.rs`, `editor.rs`) New: name, version (one not installed is downloaded first), model. More: screen size and density, memory, cores,
      storage, keyboard, cameras, sound, full start or quick start. Edit, Duplicate, Erase Data, Show in Finder. Changes count from the next start.
      Left out: foldables, and the Mac's microphone (the emulator passes on silence unless started with a flag that lets it listen).
- [x] **The Mac's camera** (`src/emulator/camera.rs`, `native/camera.m`), asked for on the way: front, back or both, each set for itself.
- [x] E. **Leftovers.** (`src/emulator/left.rs`) A second copy of the emulator, folders with nothing in them, what is left of devices that are none,
      broken downloads: a list of their own with sizes, deleted one by one after a question, never by themselves. Versions no device uses and
      devices whose version is gone stand in the two lists above it already, and can be deleted there.

How: without Google's `sdkmanager`. It needs Java, shows no usable progress and unpacks to full size. The lists are public XML, the packages
zip files with a SHA-1. macOS has `curl` and `tar`. `package.xml` is written as Google's tools write it, so Android Studio sees the same versions.
A download is unpacked in a folder beside its place and moved there last, so that a broken one never looks installed.

Tests: a scratch SDK and a scratch `ANDROID_AVD_HOME` throughout, a small server for the downloads; then one real old and one real new version. The
user's own versions and devices are only ever read by checks.

64. A running emulator has its process in `hardware-qemu.ini.lock` in the device's folder, also when it does not announce itself.
65. Sizes are what the blocks on the disk take: 8.7 GB for the installed version. Reading them all takes 16 ms.
66. Deleting renames first (`.vangi-deleting-PID-…`), so that half of a version never looks like one; the next deletion clears up after a crash.

67. The hash of a licence in `SDK/licenses` is of its text with the blanks at the edges of lines gone and each paragraph on one line.
68. Finished versions are those with no `codename`, no `_ps16k` in their tag and `base-extension` not `false`: 67 of the 112 for arm64. Some are
    listed several times, once a revision; some have an archive for each system.
69. The emulator starts from an image with holes (17 s for the downloaded test image). APFS leaves out only long stretches of zeros: none in a
    file of 16 MB, all in one of 32 MB. The Android 14 for tests takes 1.2 GB where `sdkmanager` made 8.3 GB of it.
70. Measured: Android 5, 211 MB, there after 29 s and 0.5 GB on the disk; Android 14 for tests, 599 MB, after 52 s. `sdkmanager --list_installed`
    knows both. Killed with -9 in the middle, `curl` ends too (it writes to this app, not to the file) and the next try goes on.
71. All that is on its way is in `system-images/.vangi-get`, with a lock, so two copies of this app take turns.

72. The emulator (37.3.10) raises what a device is set to. Memory: 1 GB up to Android 7, 1.5 GB for 8 and 9, 2 GB for 10 to 13, 2.5 GB
    for 14 to 16, 4 GB from 17 on. Storage: 6 GB from Android 7 on. The menus start there and say so.
73. It needs few lines in `config.ini` and never writes to it. `target` is the name of the platform's folder.
74. Measured with Android 17 and 5: first start 7 to 15 s, quick start 2 to 3 s, start after a change 8 to 25 s. When the settings differ from
    the saved state, it starts cold by itself. The saved state takes 2 to 3 GB on the disk, as much as the device's memory in use.
75. `hw.keyboard=no`, the default where the line is missing, drops every key sent from the Mac. The keyboard on the screen shows either way.
76. A keyed button that moves slides to its new place. **Make Device** slid past where **Close** had been and took a click meant for **Cancel**,
    so the editor's buttons keep their places.
77. The emulator gives one webcam to one side only: with `webcam0` on both, Android 14 has a single camera, at the back, and its camera app does
    not run. The way round it is `hw.camera.back=environment` with `version=1` and `scene.mode=webcam` in the device's `environment.ini`,
    which opens the camera a second time. Undocumented; tried with 37.3.10 and Android 14. It takes the emulator's first camera, and none of
    22 likely names for a setting that would choose another was read.
78. Tried for real with this app's window and no window of the emulator's: both sides arrive upright, also with the phone turned. The front
    preview is mirrored by Android's camera app, the back one is not. While a camera is open the emulator takes 85 % of one core, else 8 %.
79. macOS asks in this app's name, and only of an app opened from Finder or the Dock. Once a device has the camera, it keeps it after this
    app has quit, and can close and open it again. Not settled: whether macOS asks again after a new build, as the signature for this
    Mac only changes with it.
80. A webcam's number goes by its ID, so an iPhone nearby can be `webcam0`. A start looks up the built-in one and passes its number.

81. Google's tools put an update beside the emulator as `emulator-2` when they cannot replace it. On this Mac both are the same build, but only
    the second has the `package.xml` by which Google's tools know it. With just the first left, `sdkmanager` would list no emulator. So the file is
    handed over before the copy goes, if both are the same build. Tried on clones: listed in its proper place then, without the two warnings.
82. What counts as left over is looked up again at the moment of deleting. Not among them: anything a running program comes from, what changed in
    the last ten minutes (Google's downloads, devices without their file), devices on a disk that is not there, links, and folders with any file in
    them. Finding it all takes 13 ms.

Measured before planning:
- Lists for arm64: four XML files, about 850 KB, 0.3 s each. Android 14 plain is a 705 MB download, Google Play versions up to 2.4 GB. Google's
  server lets a download go on from the middle.
- The installed Android 14 (ATD) takes 8.1 GB, but 87 % of its `system.img` is zeros: about 1.1 GB is real. `tar -xS` leaves such holes out
  (tried with a made-up file: 3 MB instead of 477 MB), `ditto` does not. That the emulator starts from such an image: finding 69.
- `sdkmanager` 19 runs with the Java inside apksim, but warns that it is too old for the present format.

## One app to install

Asked for on 2026-12-28: one download that works on a Mac with nothing on it. No Homebrew, Terminal, Android Studio, Java, Python or Xcode.
Signing with an Apple Developer ID comes later.

- [x] A. **apksim is in the app** (`Contents/Resources/apksim`, with its Java and its test app). An installed one is never used (since 2026-12-29).
      The test app doubles as a sample to open when there is no APK at hand.
- [x] B. **Google's part comes by itself.** Its licence does not let others pass on the emulator and `adb`, so the app loads them from Google, after showing
      the licence: with the first Android version or device, or alone. An emulator too old for a version is updated with it.
- [x] C. **Flutter apps.** They draw with a library that apksim takes from Google (4 MB). When it is missing, the app offers to get it, then starts the app again.
- [x] D. **No dead ends.** Nothing says "install with brew" or "Android Studio has it". Python, which only a Mac with developer tools has, is never asked for.
- [x] E. **A disk image to give away** (`packaging/make.sh`), with all licences inside, macOS 15 as its least, and signatures of apksim's own programs kept.
- [x] F. **Tried on a bare Mac**, or as near to one as this Mac comes: an empty home folder, and no access to Homebrew, SDK, developer tools or Python.

Tried on 2026-12-29 through the packed app's own window: sample app; both licences, emulator, `adb` and Android 9 loaded with the window closed; a new Pixel 9
started to its home screen; a Flutter app that got its library and started by itself. **Not tried:** a second Mac, a downloaded copy with macOS's warning,
apksim's own sandbox from inside the app (the check needed one of its own, and they do not nest), Relaunch with adb there.
Open: signing. The name is Vangi since 2026-12-29 (before: apksim UI), with the `id` `app.vangi`; the project's folder is still `apksim-ui`.

83. **Google has two nearly equal SDK licences.** Versions with Google's services are under `android-sdk-arm-dbt-license`, which is
    `android-sdk-license` plus clause 4.7. One after the other they looked as if "Agree" had not worked, so what is new is now shown and agreed to at once.
84. **Downloads always went on with the window closed, but nothing said so.** The sidebar, the top of the window without it, and the menu bar's menu show them now,
    and how they ended.
85. **apksim looks for ANGLE in `ANDROID_HOME` and in `user.home`/Library/Android/sdk.** Java takes `user.home` from the account, not from `$HOME`. The app now sets
    `ANDROID_HOME` for apksim to the SDK it uses itself, so an SDK elsewhere works too.
86. **macOS asks for the local network when a virtual device starts**, in the name of the app that started it. `NSLocalNetworkUsageDescription` says why.
87. **Rune's bundler refuses symlinks in resources**, and apksim's notarised programs must keep their signatures, so `make.sh` moves apksim in afterwards and signs only the app.

## A small download

Asked for on 2026-12-29: 341 MB is too much for an app. Measured that day, as each part takes in a strongly compressed download:

| | On the disk | In the download |
|---|---|---|
| apksim with its Java | 488 MB | 283 MB |
| Its test app | 31 MB | about 31 MB |
| This app itself | 60 MB (49 without its symbols) | 15 MB |

So only leaving apksim out makes a real difference. Packing its jars anew would take it to 198 MB, but changes its files and needs a server of ours: not now.

- [x] A. **The app alone.** `make.sh` leaves apksim out and strips the symbols. `packaging/apksim.txt` names one apksim release, with its size and SHA-256.
- [x] B. **The first start gets it** from apksim's own GitHub release (320 MB), by itself (`src/emulator/store/own.rs`). The empty stage says how far it is, with Pause, Go On
      and Try Again. An APK opened meanwhile starts when it is there, with the options chosen for it.
- [x] C. **Safe to use.** Checked against the SHA-256 before it is unpacked, unpacked beside, and only then put in place, a folder for each release.
- [x] D. **Updates.** Only when a new version of the app names another apksim is that loaded; the old one is
      deleted once nothing runs from it. The Android window has a part for apksim.
- [x] E. **No test app** (the user, 2026-12-29: "we dont need test app"): not packed, not loaded, and no button for it. apksim itself still loads it once, in the
      background after the first launch, to make its later starts faster (`scripts/train.sh`).
- [x] F. **A second file with apksim in it**, for Macs without a network: `make.sh full`.
- [x] G. **Tried as on an empty Mac**: an empty home folder, no Homebrew.
- [x] H. **An apksim of its own** (the user, 2026-12-29): only the release that the app was tried with, never an installed one, and with a folder of its own
      for the apps' data (`~/Library/Application Support/Vangi/data`).

Tried on 2026-12-29 through the packed app: opened with an APK, it loaded the real 320 MB in about 20 s, went on from the same byte after its `curl` was killed, and
the APK started by itself. The second start loaded nothing. No network and a 700 MB disk each said so. A wrong file, a missing one and a damaged one are
covered by tests against a small server. **Not tried:** a disk that fills up halfway, a proxy (`curl` does not use the one set in System Settings), a second Mac.

A release that its author deletes would break new installs. Against that: a copy of the file beside our own release, which Apache-2.0 allows, and its address in `apksim.txt`.

88. **GitHub sends the file from elsewhere**, by an address that is good for an hour. Each go asks GitHub again, so a download can go on a day later.
89. **Two apksims share more than a program.** Their state folder (`APKSIM_HOME`) holds the apps' data and a startup cache that is good for one folder only, so each
    would throw the other's away. `apksim use` swaps the release, `~/.config/apksim` adds options and a device to every launch. Vangi sets `APKSIM_HOME`,
    `APKSIM_NO_PIN`, `APKSIM_NO_DEFAULTS` and an empty `APKSIM_DEVICE_PROFILE`. Tried with a pin and with saved options for a tablet: they had no effect, and nothing was written to the
    installed one's folder. Still shared: `~/.apksim-versions/gles`, Google's library for Flutter apps, whose place is fixed.
90. **Measured for the README** on 2026-12-29 (M3 Pro, load 8 to 10, both without a window, the same Compose sample). apksim 0.109.0, command to first frame: 5.3 s
    the very first time, 1.0 s the next, then 0.36, 0.37, 0.37 and 0.49 s; 90 MB, and 56 MB for its warm spare. Emulator 37.3.10 with Android 14 for tests (3 GB, 4 cores):
    10.1 s to start from cold, 1.6 and 1.7 s with quick start, then 0.2 to 1.6 s to install and 1 s to open; 1.7 GB from cold, 2.7 and 2.8 GB with quick start.
91. **Several screens get the same area each.** Equal boxes, in the columns that filled the most of the stage, made a phone 119x258 points beside an emulator that was
    turned, 468 wide, in a window as it first opens. Now both are about 350 long there. Phones of one shape stand as before.
92. **A phone's own window opens as large as the one sized last.** A simulator that is launched anew has another port, so nothing was known of its window and it
    opened at the standard size, small beside an emulator's that had been made larger. Upright on the stage the two were equal all along (tried with real ones).
93. **apksim has an MCP server, but not for every Mac:** it is a Python script, and Macs without developer tools have no Python. It also knows only
    the simulators it launched itself, and ends them with the assistant. So Vangi has its own.
94. **An emulator tells its screen only through `uiautomator dump`:** 2 s each time, half of it waiting for the screen to stand still. `/dev/tty` as its file
    works only with a terminal; a file in `/data/local/tmp` does. An app that never stands still cannot be read, only photographed.
95. **Ctrl+A, then Delete, needs a pause in the emulator:** sent at once, a Compose field lost its last letter only. 400 ms was enough each time.
96. **A child in the same process group dies with it.** Assistants end their servers by the group, so simulators are now started in one of their own.
97. **apksim crashes on a path with `..` in it** ("Failed adding asset path"). Assistants write such paths, so they are resolved first.
98. **Tried** with a real apksim 0.109.0 and a real Android 17 for tests, in both: open, tap, type, replace, swipe, turn, dark, logs, links, closing, and a second session going
    on with the phone of the first. A simulator answers in 0.4 to 1.2 s, the emulator in 2 to 5 s. Claude Code 2 connects to it.
99. **`ui find` does not say how a thing is set; `ui tree` does,** for Compose: `toggle`, `selected`, `stateDesc` (a slider's number). A fresh Claude that tested an app
    was told "nothing changed" after each switch. Both are read now, 3 ms together. For Android's older controls apksim says it nowhere on its control port, so
    the answer sends to a screenshot. An emulator says it for both kinds.
100. **What apksim shares goes only to its own output** (`[apksim] shared: …`): not into the log, nor into `events`. A Share button looks dead there.
101. **An app's question for a permission is not on the screen that is read.** apksim keeps it by itself, so `permission` is asked with every reading and
    each answer says so until it is allowed or denied.
102. **Some apps never stand still,** such as one with a turning globe: `settle` then fails with "not settled" after all of its time. So what can be read is compared
    too, and half a second without a change is enough. In one such app a tap went from 3.0 s to 0.9, and opening it from 20 s to 5.
103. **A swipe on a thing smaller than the swipe** began beside it. It now begins on it, at its edge, and goes as far as before.
104. **`logcat -T 5000 --uid=…` does not give an app's last 5000 lines:** it counts over everyone's first. On a Google Play phone with 112 000 lines that left 3 of an app's 67. One app's log is now asked for from a time long past, which is as fast; the window keeps the last 5000 of it as before.
105. **Apple's map costs about 200 MB while it is in sight** (114 MB without, 324 MB with it) and gives it back within ten seconds. So MapKit is not linked but loaded when the map is first opened, and the map is dropped when it goes out of sight. A click counts only after 0.25 s without a second one, so that a double click still zooms, and never on the map's own buttons.
106. **apksim keeps a simulator warm for the next launch:** some 360 MB, for up to an hour after the last one has quit. Quit All lets go of it too, with `--stop-standbys`, which only knows those of its own folder. That takes five seconds, so Vangi does not wait for it.
107. **A frame's surface can be gone before it is shown:** apksim's client frees a ring of surfaces as soon as it reads of a new size, also with no frame of that size yet. So the frame in hand is retained before the client is asked for a newer one. Before that, a phone that turned at the wrong moment could end the app.
108. **A path that ends in a slash hides a link:** the system then says what it leads to. Checks before a deletion go by the path without it, and two devices are compared by where their folders really are.
109. **Android waits for all of an APK that it was told the size of.** A part that ends early has to be an error here, or the installation hangs for five minutes.
110. **macOS ends copies of its own programs** (a copied `/bin/sleep` is killed at once), so tests that need a program running in a folder copy themselves there.
111. **Apple's map throws at a place beyond 85 degrees:** no region fits there. It shows its edge then, with the pin beyond it.
112. **The emulator's connection takes 16 KB in a frame** and 65,535 bytes before it makes room, for the connection and for each call. Longer requests, such as a pasted text, are cut.
113. **A crashed emulator leaves its announcement**, and its process number may be another program's by now. Of two files for one port the newer counts.
114. **Fingers go by how the emulator is turned**, which it only says with a picture. When nobody watches it, it is asked before a finger comes down.
115. **From Android 16 on, keys with Alt type nothing on the emulator's keyboard,** and on 17 what follows them is lost too. So finding 50 holds up to 14; above, accents are pasted. 15 has not been tried.
116. **Google's keyboard on Android 16 loses text:** a letter, End, another letter, and what lies between is gone. It does so also with the emulator keyboard's own End (code 453), so nothing can be done here. Android's plain keyboard does not.
117. **Two emulators that are tested at once disturb each other's pastes.** One after the other they do not.

## AI assistants (MCP)

Asked for on 2026-12-29: assistants manage Vangi. Done, in `src/mcp.rs` and `src/mcp/`.

- [x] A. **`vangi mcp`**, the same program without a window, on its standard input and output. Protocol 2026-07-28 and the four with a handshake before it.
      It uses the window's own backend, so both see the same phones; what it starts lives on when the assistant goes.
- [x] B. **17 tools** for simulators and emulators alike: phones, open_app, start_phone, quit_phone, screen, screenshot, tap, type_text, swipe, press,
      change_setting, phone_info, open_link, logs, android_versions, get_android, make_phone.
- [x] C. **What stays the user's:** licences, deleting, the Mac's camera, and control of a simulator they have claimed.
- [x] D. **Setup** copied from the Help menu, one line for Claude Code and JSON for others.
- [ ] Not built, none of it asked for: the inspector's tree, recordings, two fingers, faster reading of an emulator's screen (a helper app on the device would do it).

## Rooted emulators (planned for later)

Asked for on 2026-12-28, to be built when the user says so. For Google's Android Emulator only; root in apksim's own simulators has not been
looked at. Each step can be shipped alone.

- [ ] A. **Root from the Mac.** No change to Android. The version list says "Root from the Mac" where it is possible. A running device gets a
      **Root Shell** button that opens Terminal. The question goes to the device itself (`su 0 id`), not only to the version's type.
- [ ] B. **System files can be changed**, a switch for each device. It starts with `-writable-system`, then needs `adb root` and `adb remount`, which
      restarts the device once. To find out first: what it takes on the disk, whether quick start still works, and how to undo it. The shared
      version must stay as it is.
- [ ] C. **Trial of Magisk, by hand.** On a new throwaway device with a version downloaded for it, plain Android 14 first, then one with Google
      Play, then Android 17. Patch a copy of `ramdisk.img` with Magisk's own current files, not rootAVD's, and start with `-ramdisk COPY`. It passes when an
      app gets root after being allowed to, a refusal holds, root is still there after a cold and a quick start, and the version's folder is
      unchanged. **If this fails, D is not built** and A and B are the whole of it.
- [ ] D. **Rooted**, a switch when making or changing a device. The patched copy lies in the device's own folder, so other devices with the same
      version are not touched, and off means starting with the original again. Magisk is downloaded from its GitHub releases only when the switch
      is turned on, with a fixed version and SHA-256. An update of the Android version patches anew. Duplicate and Erase keep the switch.
      The switch says that banking apps and some games refuse to run on a rooted device.

Known (read from the user's Android 14 for tests, nothing changed):
- It is a `userdebug` build with `ro.debuggable=1`. `/system/xbin/su` is `rwsr-x--- root shell`, so `adb shell su 0 id` is root and apps cannot run it.
- SELinux is enforcing there, and that `su` runs as `u:r:su:s0`.
- The emulator has `-ramdisk FILE`, `-writable-system` and `-selinux`. `ramdisk.img` is 1.8 MB, packed with LZ4.

Not known yet:
- That Google Play versions refuse root from the Mac and all others allow it is expected, but only the one above was looked at.
- Magisk on these images. One write-up from 2026 says that rootAVD, with its old Magisk 26.4, failed on Android 17 without a workaround.
- Which Magisk is current: its release page showed 30.7, two other sites speak of 31.0.

Rules: tests use a scratch SDK and devices of their own. `pm_test` and the real versions are only read. Nothing is rooted unless its switch is on.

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
