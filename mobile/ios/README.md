# KGetMini: the bindings on iOS

The smallest iOS app that downloads a file with the KGet engine, through
[`crates/kget-ffi`](../../crates/kget-ffi): one URL, one button, the progress. It proves the
bindings; it is not the KGet app for iPhone.

## Run it

You need a Mac with Apple silicon, Xcode with an iOS simulator runtime, and the Rust target:

```bash
xcodebuild -downloadPlatform iOS -architectureVariant arm64   # about 9 GB
rustup target add aarch64-apple-ios-sim
mobile/ios/run-simulator.sh
```

The script builds the engine and the app, starts a simulated iPhone, downloads a file from a
server on this Mac and compares it with the original. The first start of a new simulated iPhone
takes a few minutes. `--build-only` stops before the simulator.
Set `KGET_SIM_SET` to a folder to keep the simulated devices on another disk.

If you set `CARGO_TARGET_DIR`, do not use `/tmp`: the simulator does not write the log of the app
there, and the script fails. Write the path with the same upper and lower case as on the disk, or the
app does not open ("No such process").

There is no Xcode project: the app is one Swift file. A real device needs signing, so it needs one.

Tested on 2026-12-26 in the iOS 27.3 simulator (Xcode's arm64 runtime): 20 MB downloaded, with
progress events, and the saved file equal to the one served.

## What the bindings lack

Found while writing this app and by reading the engine. An app for users needs the first group.

**Needed for an app**

- **Downloads in the background.** The engine uses its own sockets, so iOS stops a transfer soon after
  the app leaves the screen. Only a `URLSession` background session goes on. Either the app asks for
  a little more time and resumes when it is back, or the engine lets the system do the transfer.
- **The queue is lost when the app ends.** `KgetEngine` keeps jobs in memory. The engine can put a job
  back (`JobManager::restore`), but the bindings do not offer it.
- **Settings.** No call reads or changes them: speed limit, proxy, connections, bandwidth profiles. An
  app would have to write `config.json` before it creates the engine.
- **Passwords.** The engine has no keychain on iOS, and the message says that KGet "was built without
  the `keychain` feature". There is no call to save or ask for a password either; only a login in the
  URL or a header works.
- **Metered network.** The engine can slow down on mobile data (`set_metered`); the bindings cannot
  tell it.

**Smaller**

- Scheduled downloads: a snapshot has `scheduled_at`, but `submit` takes no time.
- The history can be read, not cleaned.
- No ZIP preview, URL patterns or list of the protocols that work on the device.
- Magnet links: this build has no torrent client and tries to open another program, which iOS does
  not allow. Video links need `yt-dlp`, another program, so they do not work either. The app only
  finds out when the job fails.
- Paths are absolute, and the folder of an iOS app can change with an update. An app should keep the
  part after its own folder.
- A new field or event breaks apps already written, as `types.rs` says. Decide what goes in before 2.0.
- `scripts/build-xcframework.sh` does not set the oldest iOS version; this script does.
- An app that links the static library must add `-lz` itself: the OpenSSL inside needs zlib, and
  nothing says so.

## Not done

- A real iPhone.
- Android.
