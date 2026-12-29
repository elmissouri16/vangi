# Vangi

**The complete way to run Android apps on your Mac.**

Open an APK in a fast, lightweight simulator, or switch to Google's Android Emulator when an app needs the full system. Phones, tablets, Android
versions and testing tools are all in one window, and Vangi downloads what it needs for you.

The simulator is [apksim](https://github.com/aglose/apksim), and the app is built with [Rune](https://github.com/anomalyco/rune). A few apps do not run in
the simulator; Vangi then says why, and offers the emulator where that can help.

## What is in it

- **Simulators**: every running instance; pick one, show several side by side, or quit one. Launch an APK with options (device, appearance, locale,
  permissions, adb, fresh data), or again from the recent ones.
- **Device**: appearance, device or custom size, frame, text size, language, time zone, network, permissions, memory warnings, process death.
- **App**: the app and what it has stored, who is in control of the simulator, and adb.
- **Inspector**: the UI tree with search, composable names, recomposition counts and each element's details.
- **Debug**: the app's log, events and failed requests, recordings, and instrumented tests.
- **Log**: every command sent and what apksim answered.

Google's Android Emulator can stand beside them, with its screen, apps, settings and log: see [below](#googles-android-emulator).

## Install

Open the disk image, drag Vangi onto Applications, and open it from there. It needs a Mac with Apple silicon and macOS 15 or later, and nothing
else has to be installed.

On the first start it gets apksim, with its Java, from [apksim's own releases](https://github.com/aglose/apksim/releases): 320 MB, once. The window
shows how far that is; it can be paused, and goes on after a lost connection. An APK opened meanwhile starts as soon as apksim is there. Only the
exact file that this version of Vangi names, by its SHA-256, is ever unpacked. It goes into `~/Library/Application Support/Vangi/apksim`. A new Vangi
loads apksim again only when it was made for another release, and deletes the old one once nothing runs from it.

**An apksim that you installed yourself is neither used nor changed.** Vangi runs only the release that it was tried with, and keeps the data of your
apps apart, in `~/Library/Application Support/Vangi/data`. So apps start fresh in Vangi, `apksim use` and `apksim config` have no effect on it, and
simulators that you start in the Terminal are not listed. To remove all of it, delete Vangi and `~/Library/Application Support/Vangi`.

For Macs without a network there is a second, large disk image with apksim inside.

What Google does not let others pass on is loaded from Google when it is first needed, after its licence has been shown:

- the Android Emulator and `adb` (440 MB) with your first Android version or virtual device;
- a small library (4 MB) for apps made with Flutter, unless the emulator is there already.

Until the app is signed with an Apple Developer ID, macOS blocks it the first time; "How to Open" on the disk image says what to do. macOS may also ask
whether the app may find devices on the local network. That is for the virtual devices, which use your network as a phone does.
**Help > Licences** shows the licences of all that is inside. To make the disk image, see [packaging/README.md](packaging/README.md).

## Run from source

```sh
cargo run --release             # the real thing: gets apksim when there is none
VANGI_MOCK=1 cargo run      # a window against a built-in fake simulator
```

`APKSIM_BIN_PATH` names another `apksim` program to use, and `APKSIM_HOME` another folder for what apksim writes. An installed one is never looked for.

The screen is apksim's own frames, shared as IOSurfaces (`surfacewatch`) and drawn with no copy in this app; if an
instance refuses, it polls screenshots instead and says so in the Log tab. `VANGI_STATS=1` prints frame rates.

## Check it headlessly

No display, no simulator needed:

```sh
cargo test                                                   # UI driven through Rune's Runtime + the wire protocol
cargo run -- --list-scenes
cargo run -- --snap shots/inspector.png --scene inspector    # --list-scenes has the rest; debug builds only
cargo run -- --scene device --script shots/steps.json --tree tree.json
```

## Using the screen

The pointer is a finger: click to tap, hold to long-press, drag to scroll. The wheel or trackpad scrolls too. Click the screen once to give it keyboard focus,
then type (Esc is Back). **Pick** turns a click into "select the element under it" in the Inspector tab.

**Several at once:** the two-screens button on a simulator's row shows it beside the others, and **Show All** shows every one, all live.
The controls are for the marked one; click another screen to work with it. The × under a screen takes it away and leaves it running.
A simulator launched here joins the others while there are fewer than four.

Both sides close, with the buttons at the top, and the screens take their room.

**Detach**, or with several the arrow beside the ×, moves a simulator into a window of its own, to keep beside an editor while the
console is covered or minimised. Each can have one, and a window stays on its simulator. Click one and the console's controls and the
menus are for it. Closing the window, or the blue arrow on its row, brings it back. Closing the console leaves these windows open.

Two of the same app are numbered, `app.apk (1)` and `(2)`.

**In the menu bar** a small phone lists what is running: show one, give it its own window, or quit it. It also launches a recent APK or
one you choose, and takes an APK dropped on it. Closing the console leaves the app there, doing next to nothing; **Show the Console** or
a click in the Dock brings it back, and Cmd+Q quits. The simulators go on either way. If the icon is missing, the menu bar is full: macOS
hides what does not fit beside the notch, so remove another icon or quit its app.

Pinch on the trackpad for two fingers, or drag with Option held: the second finger mirrors the first through the middle of the screen.

| | |
|---|---|
| Cmd+O | Launch an APK (or drop one on the window) |
| Cmd+S | Save a screenshot, in `screenshots` in apksim's state folder |
| Cmd+Backspace, Cmd+Shift+H | Back, Home |
| Cmd+Shift+U | Return to the app |
| Cmd+R | Restart the app |
| Cmd+Shift+] and [ | Next, previous simulator |
| Cmd+Shift+D | The selected simulator in its own window, and back |
| Cmd+Shift+A | All simulators at once |
| Cmd+Option+S, Cmd+Option+I | Sidebar, controls |
| Cmd+1 to 5 | Tabs |

When a simulator stops answering, its last picture is covered and input is not sent. It goes on by itself when the simulator does.

## When an app does not start

A new file is looked at first (`apksim compat`, under a second). One that cannot run here, such as a build for another processor, is not
started unless you insist.

If an app ends within 30 seconds and apksim's output points to a fix, it is started once more with it: without a native library that
crashed (`--skip-library`), or with libraries rearranged that a Mac cannot map (`--move-shared-data`, experimental). The sidebar says so.
A fix that keeps the app running for 30 seconds is used at once the next time, until the file changes.

Erasing the app's data, and starting it in Google's own simulator (`--engine droidsim`, which needs Google's Android CLI), are
offered where they may help, and done only after a second click.

## Apps in several files

`.apks` (Google's bundletool, backup apps), `.xapk` (APKPure) and `.apkm` (APKMirror) open like an APK: chosen, dropped, from the recent
ones, or with **Open With** in Finder. They run in apksim and in Google's Android Emulator.

- **In the emulator** only the parts for that device are installed: its processor, its screen density, its Android version, and all
  languages. Large data files of games (`.obb`) are copied too, once.
- **In apksim** those data files are left out, so a game that needs them runs only in the emulator.
- **Not opened:** loose parts dropped together, `.aab` files (bundletool makes an `.apks` from one), and `.apkm` files from before
  APKMirror stopped encrypting them.

## Google's Android Emulator

The virtual devices made with Android Studio or `avdmanager` are listed under **Android Emulator** in the sidebar. A click starts one
without a window of its own, and it joins the simulators here: live screen, taps, drags, pinch, wheel, typing, Back, Home and Recents,
several at once, a window of its own, and Quit. The SDK's `emulator` is looked for where Android Studio puts it and in
`ANDROID_HOME`; without one, it is loaded with the first version or device.

**What it keeps on the Mac:** **Manage…** beside "Android Emulator" (or ⌥⌘A) opens a window with the virtual devices and the Android versions,
each with what it takes of the disk. Start or show a device there, and delete either for good after one question. A device that runs has to be
quit first. A version that devices need goes only together with them, and says which. The versions are Android Studio's too.

**Get a Version…** there has the Android versions that Google offers, from Android 5 on: with Google Play, with Google's services only, plain, or
for automated tests; betas and special builds when switched on. Google's licence is shown first if this Mac has not agreed to it yet. A download
can be paused, and goes on where it was, also after a lost connection or a restart of this app; it goes on when the window is closed, and the main window's
sidebar and the menu bar show how far it is. Quitting the app pauses it. An installed version that Google has newer images of offers **Update**; the devices keep their data. Images are unpacked
without their zeros, so some take a fraction of what Android Studio makes of them. For all this, `dl.google.com` is asked for its lists when the window
is opened, at most once a day.

**Leftovers** are listed below the versions when there are any: a second copy of the emulator, broken downloads, what is left of devices that
no longer work, and folders with nothing in them. Each is deleted only when you say so. If Android Studio knows the emulator only by its second
copy, the one in use gets the file that says so first.

**New Device…** makes one: its name, its Android version (one that is not installed is downloaded first) and its model, a phone or tablet or a
screen of your own. Memory, processor cores, storage, keyboard, sound, cameras and quick start can be set there too. The sliders beside a device
change the same things later; changes count from its next start. The Android version and the storage can only change after **Erase…** has
emptied the device. **Duplicate…** makes another with the same settings and nothing in it. Android raises too little memory or storage to what it needs,
so the menus start at that. With quick start a device goes on where it was within 2 to 3 seconds, and keeps 2 to 3 GB on the Mac for it.

**This Mac's camera** can be the front camera, the back camera or both (**Cameras**, when making or changing a device). macOS asks once
whether Vangi may use it; if that was refused, **Allow…** opens the page in System Settings. The camera is on only while an app in
the device uses it. The front camera's preview is mirrored, as on a phone. With more than one camera connected, the built-in one is
used, except for the back one of two: there the emulator takes its first.

**Opening an app in one:** choose it under **Run in**, above Launch, or **Choose an APK…** in its panel. A device that is off is started
first. Launch, the recent APKs and dropped files then all go there, until **Run in** says apksim again. What the app has stored in the
device stays; a build signed with another key can only replace it with its data, which is asked first. When apksim cannot run an app,
the sidebar offers **Open in** a virtual device under the reason. An app that crashes within four seconds says why.

**Its panel:**

- **Device:** turn it upright, left or right (**Rotate** under the screen does the same), battery level, charging, and location: a city
  or your own `latitude, longitude`. All of it is read back from the device.
- **Clipboard:** click the phone, then ⌘C, ⌘X and ⌘V work between it and the Mac, ⌘A and ⌘Z inside it. The buttons do the same. Nothing
  is shared until you ask, and what you copy is not written to the log. Up to 200,000 characters.
- **App Log:** the log of the app in front, following along when that changes, or **Everything**; with search, level, pause and clear.

Accented letters are typed as keys. Other scripts and emoji go through the phone's clipboard.

- **Names:** one that nobody named goes by its Android, "Android 14 Emulator", with its id in its tooltip while it is off. The panel says what adb calls a running one.
- **It is a whole Android**, so it costs more than an apksim: 14 to 50 seconds to start and about 2 GB of memory. At rest it
  uses a few percent of one core.
- **One started elsewhere** is listed and says that its owner keeps control. Quit it there and start it here.
- **Devices for automated tests** ("ATD" images) have no home screen. They stay blank until an app is opened, and one that was open
  before Android had fully started has to be opened again.
- **Location:** Android itself gives apps in the background a new place only every half hour.
- **Not for it:** the inspector, network conditions and recordings. They are for apksim's simulators.

## The sidebar

A click on Simulators, Android Emulator, Launch or Recent folds that part away, and it stays so the next time. Folded, Launch (⌥⌘L) is one line:
the APK, the button, and what it will be launched with.

## adb

Simulators launched here can be reached with adb. **Connect** in the App tab adds one to `adb devices` as `localhost:PORT`;
launched **As emulator**, it lists itself. One started without adb has to be relaunched with it, which the App tab does.

**Flutter:** once connected, `flutter run -d localhost:PORT` installs the app and starts it, and hot reload and hot restart work.
The phone keeps its place and its last picture while the new build starts. Quitting `flutter run` closes the app; click the phone to open it
again. Tried with a fresh project's debug build on Flutter 3.50 and apksim 0.109.0, without breakpoints or profile and release builds.

Android Studio has not been tried, and Java debuggers cannot attach.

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
`real_emulator_turns_copies_and_is_set` is run by itself, with an app in front that has a plain Android text field (`EditText`): the
sample app's own search field loses letters typed right after a paste. `real_emulator_opens_apps_in_parts` and
`real_manage_opens_apps_in_parts` need `VANGI_REAL_PARTS`, a folder with the files that the first of them lists.

`real_flutter_run` needs `VANGI_REAL_FLUTTER`, a project fresh from `flutter create`, here with `dev.probe.demo` as its application id,
and its debug build as `VANGI_REAL_APK`. It runs by itself.

The instrumented-test check also needs `VANGI_REAL_TESTS=TEST.apk` and `VANGI_REAL_APP=APP.apk`, else it is skipped. Set
`APKSIM_HOME` to a scratch folder to keep the checks' data out of Vangi's, and `APKSIM_BIN_PATH` unless Vangi has got apksim on this Mac.
