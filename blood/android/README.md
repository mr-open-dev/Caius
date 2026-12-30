/// Android wrapper for the Blood port of Caius.

This folder is **not** a port. No Caius logic lives here.

The Blood port has no windowing toolkit in this repository, so the desktop shell (`blood/desktop.blood`)
runs as a program that listens on loopback and serves its own page. This folder wraps exactly that
program: `MainActivity.java` starts the bundled Blood binary, waits for its port, and points a `WebView`
at `http://127.0.0.1:39017/`. Every decision — what a message may do, which page a link may open, how an
artifact is sandboxed — is made by the Blood code, and the Java only carries it.

| File | What it is |
|---|---|
| `settings.gradle`, `build.gradle`, `gradle.properties` | A plain Android application module, no AndroidX, no Kotlin |
| `app/build.gradle` | `arm64-v8a` only, `minSdk 24`, `targetSdk 28` (see the note below) |
| `app/src/main/AndroidManifest.xml` | One activity, one permission: `INTERNET`, for loopback |
| `app/src/main/java/dev/mropen/caiusblood/MainActivity.java` | Start the binary, wait for its port, show its page |
| `app/src/main/jniLibs/arm64-v8a/` | Where the CI job puts `libcaius_blood.so`, the Blood build (not committed) |

## Why `targetSdk` is 28

Android 10 refuses to execute a file an app unpacked into its own data directory. A bundled binary has
to ride in the native library directory instead, and that rule is applied to apps targeting API 29 or
newer. Sideloaded test builds are unaffected by the lower target.

## Build it

`.github/workflows/blood-android.yml` does this end to end and uploads the APK as a build artifact:

```sh
blood build caius.desktop.main --target android-arm64 -o ./out/caius-desktop
cp ./out/caius-desktop android/app/src/main/jniLibs/arm64-v8a/libcaius_blood.so
cd android && gradle assembleDebug     # app/build/outputs/apk/debug/app-debug.apk
```

The Blood toolchain lists `android-arm64` (`aarch64-unknown-linux-android28`) as a cross-compile target
that links through the Android NDK, so `ANDROID_NDK_HOME` has to point at one. Then:

```sh
adb install -r android/app/build/outputs/apk/debug/app-debug.apk
```

State lives in the app's own files directory (`CAIUS_HOME` is set to it), so a phone running this build
is separate from any Caius on a computer, and uninstalling removes it.
