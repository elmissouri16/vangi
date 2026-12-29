# Vangi

**The complete way to run Android apps on your Mac.**

Drop in an APK and it opens in seconds. After that, in under one. No Android Studio, no virtual device to set up.

**[Download for Mac](https://github.com/elmissouri16/vangi/releases/latest)** · Apple silicon, macOS 15 or later

![Vangi showing one app on three phones at once, with its controls beside them](docs/vangi.png)

## Two ways to run an app

- **The simulator** runs just the app, without a whole Android phone around it. It is fast and light, and the one to start with.
- **The emulator** is Google's own, the same one that Android Studio uses for its virtual devices (AVDs). It is a complete Android phone: slower and
  heavier, but it runs what the simulator can't.

## Why the simulator is faster than an AVD

An AVD has to start a whole phone before it can show your app. The simulator skips that.

The same small app, on the same Mac:

| | Vangi's simulator | Emulator (AVD) |
|---|---|---|
| Open the app | **0.4 s** | 3 s with quick start, 13 s from cold |
| Memory | **150 MB** | 1.7 to 2.8 GB |

So you can keep several phones open side by side, and see a change right after you build it.

<sub>M3 Pro, December 2026: from starting the simulator or device to the app on screen, for an app opened before. Its first start takes a few seconds.
Bigger apps take longer and use more memory. The AVD ran a slim Android 14.</sub>

## When you need full Android

Some apps need Google Play or a complete Android system. Open those in the emulator, in the same window. It is as fast as in Android Studio, not faster,
but you don't need Android Studio for it: Vangi finds the AVDs you already have, downloads Android versions and makes new devices.

## What you can do

- **Open** APK, APKS, XAPK and APKM files.
- **Try** phones, tablets, dark mode, languages, text sizes, slow networks and permissions with a click.
- **Look inside** with the layout inspector, logs, screenshots and recordings.
- **Develop** with `adb` and `flutter run`, including hot reload.
- **Let an AI assistant do it**: Claude and others can open your app, tap through it and tell you what broke. [Set it up](docs/guide.md#ai-assistants) with one line.
- **Get help** when an app won't start: Vangi says why, and tries a fix or offers the emulator.

## Install

1. [Download Vangi](https://github.com/elmissouri16/vangi/releases/latest) (the `.dmg`, 17 MB), open it and drag Vangi to Applications.
2. Open Vangi. The first time, it downloads its simulator by itself.
3. Drop in an APK.

You need a Mac with Apple silicon and macOS 15 or later. Vangi isn't signed by Apple yet, so macOS blocks the first start: "How to Open" on the disk image
shows what to do.

## More

[Guide](docs/guide.md) · [Working on Vangi](docs/developing.md)

Built on [apksim](https://github.com/aglose/apksim) and [Rune](https://github.com/anomalyco/rune).

## Licence

[MIT](LICENSE), except for two files from apksim, which are [Apache 2.0](native/README.md). Android is a trademark of Google LLC.
Vangi is not affiliated with Google.
