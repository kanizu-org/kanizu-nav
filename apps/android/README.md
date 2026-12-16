# Sta.Navi — Android shell (Block 6, gate B6.0)

The Native/Android leg of the Block 6 three-way UI shell comparison
(Native vs Expo vs NitroUI, [ADR note](../../docs/architecture-decisions.md)).
It is Kotlin and Jetpack Compose on top of the shared Rust core and renderer.
Both are reached through the `knz-ffi` C ABI (`crates/knz-ffi/include/knz_ffi.h`, ABI 3, feature `render`).

What it does:

- Draws the station with `KnzMap` on a `SurfaceView` (wgpu: Vulkan, with GLES 3 as the fallback).
  Labels and the position dot are drawn by Compose at the positions each frame reports.
- In demo mode, the map opens close to the blue dot. **Locate** returns to that view after you pan.
- The 3D map places bus signs at boarding points with map coordinates. It paints a numbered bay
  when the floor drawing has a matching outline. A sign alone means the bay outline is unavailable or ambiguous.
  A stop that the floor model already draws keeps that artwork.
- Gestures: drag with one finger to pan. With two fingers, pinch to zoom, twist to rotate,
  and slide up or down side by side to tilt in 3D. Tap to pick a POI.
- Floor rail, 2D/3D toggle, and search (`search.query`, ja/en).
- POI detail sheet, then a route preview with **最短 Shortest / 段差なし Step-free**.
  A refused step-free request is shown as refused and is never replaced by a stepped route.
- **案内開始** starts a heading-up nav HUD (残り / m / 着, progress, **全体** overview, **終了**),
  driven by the demo auto-walk (`position.scrub` along the active route).
- Menu: language, the demo walk simulator (auto-walk, speed, pause/resume/replay,
  move starting point, reset), and the station data picker.
- ja/en copy is taken from the web prototype (`apps/web/src/i18n/strings.ts`).

## One design with the iOS shell

The chrome, the sheets and the menu follow the [iOS shell](../ios/README.md), which is the reference:

- `ui/Tokens.kt` holds the same colour, type, spacing, radius and shadow values as the iOS `UI/Tokens.swift`.
  Type sizes are those of the Dynamic Type styles iOS names, in sp.
- The bottom sheet in `ui/StationSheet.kt` opens at 188 dp for the station (with a dedicated 48 dp grabber band above the chips), 230 dp for a place,
  and 132 dp for navigation (expanding to fit active warnings and 48 dp actions, and switching to Flat/Tight compact layouts on short windows). These heights grow with the font scale.
  Search results and route previews open at medium height. Drag the handle down to uncover the map.
  Tap the strip or drag it up to restore the sheet.
  Search is the sheet at its large height. The map stays live up to the medium height and dims above it.
- The menu is a second sheet over it, laid out as a grouped list (`ui/MenuSheet.kt`), not a drawer.
- Icons are drawn in `ui/Icons.kt` after the SF Symbols iOS uses in the same places. No icon font is bundled.
- A press dims the control as the iOS button styles do; there is no ripple.

What stays Android: system back (it closes the menu; in every phase it first brings a pulled-up station
sheet down to where that phase opened it, then steps back through the phases) with the predictive back
gesture, 48 dp touch targets around smaller controls, edge-to-edge insets and the gesture bar, TalkBack
labels, roles and sheet actions, font scale, the animator duration scale (off means no sheet or camera
animation), and the system font. Corners are circular arcs, not the continuous curve of iOS, and the
floating chrome is the iOS material's tint without its blur (a `SurfaceView` cannot be blurred).

On a phone (OPPO Find X9, Android 17), with the synthetic fixture.

| Map | POI detail | Preview: shortest | Preview: step-free | Nav HUD | Walking |
|---|---|---|---|---|---|
| ![](docs/screenshots/1-map.png) | ![](docs/screenshots/2-poi-detail.png) | ![](docs/screenshots/3-route-preview-shortest.png) | ![](docs/screenshots/4-route-preview-step-free.png) | ![](docs/screenshots/5-nav-hud.png) | ![](docs/screenshots/6-nav-hud-walking.png) |

## Prerequisites

The following are already installed on the reference build machine. Nothing else is needed.
The Gradle wrapper downloads Gradle itself.

| Tool | Version |
|---|---|
| Android SDK (`ANDROID_HOME=~/Android/Sdk`) | platform `android-36`, build-tools `36.0.0`, platform-tools |
| NDK | `29.0.14206865` (`$ANDROID_HOME/ndk/29.0.14206865`) |
| JDK | Temurin 21 (`mise where java@temurin-21`) |
| Rust | stable with the `aarch64-linux-android` target (and `x86_64-linux-android` for an emulator) |
| cargo-ndk | `4.1.2` |

## Build

```sh
cd apps/android
export ANDROID_HOME=~/Android/Sdk
export JAVA_HOME=$(mise where java@temurin-21)
echo "sdk.dir=$ANDROID_HOME" > local.properties   # once; gitignored

./gradlew assembleDebug            # app/build/outputs/apk/debug/app-debug.apk
./gradlew testDebugUnitTest -x knzNative   # JVM tests of the state layer (skips the cargo-ndk build)
./gradlew assembleRelease          # R8-minified, signed with the debug key for side-loading
```

`preBuild` depends on the `knzNative` task, which runs
[`scripts/build-native.sh`](scripts/build-native.sh). The script does three things:

1. `cargo ndk -t <abi> -P 29 build --release -p knz-ffi --features render` produces `libknz_ffi.so` for each ABI.
2. The NDK's clang compiles [`app/src/main/c/knz_jni.c`](app/src/main/c/knz_jni.c) against
   `knz_ffi.h` into `libknz_jni.so`. The flags are `-Wall -Wextra -Werror`, `--no-undefined` and 16 KB page alignment.
3. `cargo run -p knz-scene --features testkit --example knz_scene_fixture` writes the synthetic
   four-storey interchange, in v1.2 and v1.1, as APK assets.

All three outputs go to `app/build/generated/knz/` and are never checked in.
The Rust side is always built with the release profile, because the debug build of wgpu is too slow to use and too big.
Cargo's own change tracking keeps a no-op rebuild to about a second.

### ABIs: phone and emulator

`KNZ_ABIS` selects the ABIs, space-separated. The default is `arm64-v8a`, for phones.
`x86_64` is for an x86_64 emulator. Gradle uses the list for `abiFilters` and passes it to
`build-native.sh`, so the APK holds exactly the libraries that were built. Both reject an empty
list, an unsupported ABI and a repeated one, and print the supported list.

```sh
./gradlew assembleDebug                                   # arm64-v8a: phones, as in CI
rustup target add x86_64-linux-android                    # once
KNZ_ABIS=x86_64 ./gradlew assembleDebug                   # emulator only
KNZ_ABIS="arm64-v8a x86_64" ./gradlew assembleDebug       # one APK for both
unzip -l app/build/outputs/apk/debug/app-debug.apk 'lib/*'  # check the ABIs packaged
```

Every selection writes the same `app-debug.apk`, so install it before you build for another ABI.
The next build after a change of `KNZ_ABIS` removes the libraries of ABIs that are no longer selected.
`scripts/build-native.test.sh` checks the script's handling of `KNZ_ABIS` with stand-in tools,
without the SDK.

### Why a C JNI shim

The glue is one C file, compiled by the NDK's clang straight from the build script.
The other options were a Rust `jni`-crate cdylib or a CMake project:

- It includes `knz_ffi.h` as is, so the compiler checks every signature and struct layout
  against the header, as it would for any third-party consumer of the C ABI.
  A Rust shim would redeclare the same `extern "C"` items and structs by hand.
- `knz-ffi` stays untouched. It deliberately builds no `rlib` (that would defeat LTO),
  so a Rust shim could not depend on it as a crate anyway. It would have to link the
  `.so` by name, which is what the C file does with less machinery.
- No SDK CMake package is needed. AGP's `externalNativeBuild` would want one installed,
  and the shim is a single translation unit.

The shim holds no logic. It converts arrays to (pointer, length) pairs, `KnzBuffer`s to
`byte[]`, and statuses to a thrown `KnzException`. It also owns the `ANativeWindow`
reference: the reference is acquired at attach and released only after
`knz_map_detach_surface` has returned. The frame loop passes a direct `ByteBuffer`
(`KnzFrameOut` followed by the label records), so no allocation happens on either side
of JNI.

## Install and run on a phone (USB)

```sh
$ANDROID_HOME/platform-tools/adb devices -l
$ANDROID_HOME/platform-tools/adb install -r app/build/outputs/apk/debug/app-debug.apk
$ANDROID_HOME/platform-tools/adb shell am start -n dev.kanizu.nav/.MainActivity
./gradlew connectedDebugAndroidTest   # JNI smoke test: real libknz_ffi.so, fixture, both profiles, frames
```

### Loading your own `.knznav`

The APK bundles only the synthetic fixtures generated from `knz_scene::testkit`.
To try another package, push it to the app's external files directory and pick it under
**駅データ / Station data** in the menu:

```sh
adb push my-station.knznav /sdcard/Android/data/dev.kanizu.nav/files/
```

The list is refreshed every time the app comes to the foreground. A pushed package is
opened from a private copy in the app's own files (`Packages.openableCopy`): packages are
memory-mapped and read again whenever the map builds a renderer, and adb or a file manager
may rewrite the original at any time. The copy costs the package's size in app storage once
per version of the file. The first open of a file verifies every byte. Later opens of the
same file (same size and modification time) check only the index, the manifest and the
JSON entries, not the meshes (`VerifiedPackages`); a failure to open the package, build its
map or draw it forgets the file, so its next open verifies every byte again. Real station packages belong on the device
(or in the gitignored `local-data/`), never in this repository or the APK.

## Layout

| Path | What |
|---|---|
| `app/src/main/c/knz_jni.c` | JNI glue over `knz_ffi.h` |
| `core/` | `KnzNative` (externals), `KnzPackage` / `KnzSession` / `KnzMap` wrappers, JSON models, `MapFrame` (reads `KnzFrameOut` at the header's offsets) |
| `map/MapHost.kt` | Surface lifecycle and the render thread (its own `Choreographer`, paced by `KNZ_PACING_*`) |
| `map/MapSurfaceView.kt` | Touch input converted to `knz_map_gesture` steps; tap to pick |
| `map/MapOverlay.kt` | Labels and the position dot, drawn by Compose |
| `state/` | `StationController` (phases: browse, search, detail, preview, navigating), `DemoWalk`, `Format`. Pure Kotlin behind `JsonCaller`, unit-tested with fakes |
| `ui/` | Tokens, icons, components, chrome (top bar, floor rail, nav banner), the station sheet and its contents, search, the menu sheet |

### Surface lifecycle

| Host event | Call |
|---|---|
| `surfaceChanged` (first) | `knz_map_attach_android_window` with `ANativeWindow_fromSurface`, then `map.frame_station` once per map |
| `surfaceChanged`, chrome or sheet resized | `knz_map_set_viewport` (padding is the top bar, the floor rail and the sheet, in points); a previewed route is framed again |
| `Choreographer` tick (render thread) | `knz_map_render_frame` |
| `onPause` / `onResume` | `knz_map_set_suspended(1 / 0)`. Suspending returns once the GPU is idle |
| `surfaceDestroyed` | `knz_map_detach_surface`, then `ANativeWindow_release`, both before the callback returns |
| package switch, `onCleared` | The map is removed from the render thread under a lock, then `knz_map_free` |

## Additions to the C ABI made for this shell

Both are JSON methods, so the ABI version (3) and the exported symbols are unchanged.
Both are tested in `knz-ffi`.

- `"map.fly_to" {east?, north?, span_m?, azimuth_rad?, tilt_rad?, follow?}` eases the camera to a
  given point, scale and bearing. The ABI had no way to place the camera, and the
  heading-up nav HUD needs one: `azimuth_rad = -heading`. With `follow: true` (sent with
  every position fix) the point and bearing glide after the traveller at a steady pace
  instead of starting a fresh eased move per fix.
- `"route.clear"` ends the active guidance and removes its route from every map. Before
  this, the only way to drop a drawn route was a refused plan. Backing out of a preview
  and pressing **終了** both use it.

## Not in B6.0

TalkBack walkthrough and Dynamic Type audit, the background lock/resume SIGBUS stress test,
the iOS shell, the Expo and NitroUI legs, live positioning (sensors, BLE, QR anchors),
outage overlays and off-route simulation, bundled fonts (M PLUS 2 and Barlow; system fonts
are used), and a blurred material (a `SurfaceView` cannot be blurred, so the material is the
tint alone).
