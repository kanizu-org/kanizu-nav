# Sta.Navi — iOS shell (Block 6, gate B6.1)

The Native/iOS leg of the Block 6 three-way UI shell comparison
(Native vs Expo vs NitroUI, [ADR note](../../docs/architecture-decisions.md)).
It is SwiftUI on top of the shared Rust core and renderer, reached through the
`knz-ffi` C ABI (`crates/knz-ffi/include/knz_ffi.h`, ABI 2, feature `render`).
It has the same screens, flows and state rules as the [Android shell](../android/README.md).

What it does:

- Draws the station with `KnzMap` on a `CAMetalLayer`-backed `UIView`
  (`knz_map_attach_metal_layer`, wgpu on Metal). Labels and the position dot are
  drawn by SwiftUI at the positions each frame reports.
- A `CADisplayLink` runs only while the renderer asks for frames:
  `KNZ_PACING_FULL` runs at up to 120 Hz, `SLOW` at 30 Hz, and `IDLE` pauses the
  link until the next state change or gesture.
- Gestures: drag with one finger to pan. With two fingers, pinch to zoom, twist to
  rotate, and slide up or down side by side to tilt in 3D. Tap to pick a POI.
- Floor rail, 2D/3D toggle, and search (`search.query`, ja/en).
- POI detail, then a route preview with **最短 Shortest / 段差なし Step-free**.
  A refused step-free request is shown as refused and is never replaced by a stepped route.
- **案内開始** starts the heading-up nav HUD (remaining distance, arrival time,
  progress, **全体** overview, **終了**), driven by the demo walk
  (`position.scrub` along the active route). A zero-length trip arrives at once.
  Ending a trip returns to the 2D station view.
- Menu: language, the demo walk simulator (auto-walk, speed, pause/resume/replay,
  move starting point, reset), and the station data picker.

## iOS idioms (ADR-01)

| Android shell | iOS shell |
|---|---|
| Custom bottom sheet | One persistent native `.sheet` with detents per phase; the map stays interactive under the small and medium detents |
| Navigation drawer | The menu is a nested sheet with a `Form`. iOS has no drawer idiom. |
| Vibration | `.sensoryFeedback` on floor change, trip start and end, arrival, refused route, and toasts |
| Font scale | Dynamic Type text styles everywhere; map labels scale with Dynamic Type up to 1.5× |
| TalkBack labels | VoiceOver labels, values and traits (`isSelected`, `isHeader`, `allowsDirectInteraction`) on every control, plus an accessibility identifier for the UI test |
| Animator scale | Reduce Motion turns on `map.set_reduced_motion` in the renderer |

Installed package files use `NSFileProtectionCompleteUntilFirstUserAuthentication`
(ADR-02). The bundled fixtures are installed atomically into Application Support:
each is copied to a temporary file, given the protection class, and then
`rename()`d into place. A stamp of the bundle version, size and mtime skips the
copy when nothing changed. Packages copied into the app's Documents folder
(Finder or the Files app) appear under **Station data**. Finder and Files can
write over a file in Documents at any time, and an open package must stay
unmodified, so a picked package is first copied the same way into Application
Support (named after its size and mtime, so an unchanged file reuses its copy)
and the copy is opened. Temporary files left by an interrupted install are
removed at launch. The first open of a file verifies every byte. Later opens of
the same file (same size and modification time) check only the index; the
verified files are kept in the user defaults (`VerifiedPackages`).

## Layout

| Path | What |
|---|---|
| `StaNavi/Core/Knz.swift` | The only file that imports the C module. `Knz.Package`, `Knz.Session` and `Knz.Map` own their handles, close them once and deterministically, and turn `KnzStatus` into a typed `KnzError`. |
| `StaNavi/Core/Models.swift`, `MapFrame.swift` | Decodable JSON replies and the Swift form of `KnzFrameOut` |
| `StaNavi/State/` | `StationController` (the phase machine: browse, search, detail, preview, navigating), `DemoWalk`, route geometry and formatting. No UIKit or SwiftUI. |
| `StaNavi/App/` | `StationStore` (opens packages through `LatestLoad`: the newest pick wins, a superseded or cancelled load closes what it built), fixture install |
| `StaNavi/Map/` | `MetalMapView` (the layer and gestures), `MapHost` (attach/detach, display link, suspend), `MapOverlay` (labels and the dot) |
| `StaNavi/UI/` | SwiftUI screens and the design tokens (ported from `apps/web/src/styles/tokens.css`) |
| `StaNaviTests/` | XCTest: the controller transitions, the demo walk, latest-load, formatting, and a smoke test of the real library in the simulator |
| `StaNaviUITests/` | One XCUITest that walks the main flow and attaches a screenshot at each step |
| `native/` | The Clang module (`KnzFFI`) over `knz_ffi.h` with `KNZ_FFI_RENDER` defined |
| `project.yml` | The XcodeGen spec. The `.xcodeproj` is generated and never checked in. |

### Surface lifecycle

| Event | Call |
|---|---|
| The view enters a window and has a non-zero size | `knz_map_attach_metal_layer(map, layer, viewport)` |
| Layout or safe area or sheet height changes | `knz_map_set_viewport` |
| `willResignActive` | `knz_map_set_suspended(1)`, the display link pauses |
| `didBecomeActive` | `knz_map_set_suspended(0)`, one frame is requested |
| A frame reports `KNZ_SURFACE_LOST` | detach, then attach again |
| The view leaves its window, or a new package replaces the map | `knz_map_detach_surface`, then `knz_map_free` |

No ABI change was needed for iOS: `knz_map_attach_metal_layer` was already in ABI 2.

## Build on a Mac

Requirements: Xcode 16 or newer, Rust stable, and [XcodeGen](https://github.com/yonaskolb/XcodeGen).

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
brew install xcodegen

cd apps/ios
scripts/build-native.sh        # build/KnzFFI.xcframework and build/fixtures/*.knznav
xcodegen generate              # StaNavi.xcodeproj
open StaNavi.xcodeproj         # or build and test from the command line:
xcodebuild test -project StaNavi.xcodeproj -scheme StaNavi \
  -destination 'platform=iOS Simulator,name=iPhone 16'
```

The deployment target is iOS 17 (for `@Observable` and the sheet and haptics
modifiers). Locally only the simulator is set up: ad-hoc signing, no team, no
provisioning profile. Bundle id `dev.kanizu.nav`. For a real iPhone, see
[Sideload onto an iPhone](#sideload-onto-an-iphone).

[`scripts/build-native.sh`](scripts/build-native.sh) does three things:

1. `cargo build --release -p knz-ffi --features render` for `aarch64-apple-ios`
   and `aarch64-apple-ios-sim` produces two `libknz_ffi.a` static libraries.
2. `xcodebuild -create-xcframework` packages them, with `knz_ffi.h` and the
   module map, as `build/KnzFFI.xcframework`.
3. `cargo run -p knz-scene --features testkit --example knz_scene_fixture` writes
   the synthetic four-storey interchange, in v1.2 and v1.1, to `build/fixtures/`.
   The app bundles that folder.

The Rust side is always built with the release profile. Only arm64 is built, so
the simulator needs an Apple Silicon Mac. To add an Intel simulator slice, set
`KNZ_IOS_TARGETS="aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios"`
and remove `EXCLUDED_ARCHS` from `project.yml`.

To see the frame counters on screen (presented, skipped and lost frames, and any
attach error), launch with `-KNZDiagnostics YES`.

## CI

There is no Mac in the project, so [`.github/workflows/ios.yml`](../../.github/workflows/ios.yml)
is the build and test path. It runs on a `macos-15` (Apple Silicon) runner for pull
requests that touch `apps/ios/**`, a crate `knz-ffi` is built from (`knz-core`,
`knz-ffi`, `knz-position`, `knz-render`, `knz-scene`), `Cargo.toml`, `Cargo.lock`
or the workflow, and on manual dispatch. Draft pull requests are skipped until
they are marked ready. A newer push cancels the running job. A push to `main`
on the same paths builds only the Rust half, to keep a Cargo cache that new
pull requests can restore (a pull request cannot read another pull request's
cache).

The job does the steps from the section above, then:

1. Builds for testing on the newest available iPhone simulator and runs
   the unit tests and the UI test, writing `StaNavi.xcresult`.
2. Exports the UI test's screenshots and diagnostics notes from the result bundle.
3. Builds the app in Release and writes the sizes (both static libraries, the
   stripped device `libknz_ffi.dylib` that ADR-01's size budget measures, and the
   simulator app) to the job summary.
4. Uploads `ios-simulator-results` (screenshots, `.xcresult`, sizes) as
   an artifact, kept for 14 days.
5. If the tests passed, builds the app for a real iPhone (Release, arm64,
   signing off), packs it as `Payload/StaNavi.app` into `KanizuNav-unsigned.ipa`,
   and uploads it as the `KanizuNav-unsigned-ipa` artifact, kept for 14 days.

macOS runner minutes cost ten times Linux minutes on a private repository, so the
workflow is one job, caches Cargo with `Swatinem/rust-cache`, and only runs on the
paths above. XcodeGen is installed with Homebrew on the runner; it is the only
tool the workflow adds.

To see the app from a run:

```sh
gh run download <run-id> -n ios-simulator-results -D /tmp/ios-results
open /tmp/ios-results/screenshots          # 01-map-2d.png … 12-trip-ended.png
open /tmp/ios-results/StaNavi.xcresult     # in Xcode, on a Mac
```

## Sideload onto an iPhone

The IPA from CI is unsigned. A free Apple ID is enough to sign it: the app needs
no entitlements (no App Groups, push, iCloud or associated domains) and does not
read its own bundle id, so it works under the bundle id the signing tool picks.

1. Download the IPA from a green run:
   `gh run download <run-id> -n KanizuNav-unsigned-ipa -D ~/Downloads/kanizu-ipa`.
2. Connect the iPhone by USB, open [Impactor](https://github.com/khcrysalis/Impactor)
   (or use its `plumesign` CLI), sign in with the Apple ID, and install
   `KanizuNav-unsigned.ipa`. Impactor signs it with a free development
   certificate and may change the bundle id.
3. On the iPhone, trust the developer: Settings → General → VPN & Device
   Management → your Apple ID → Trust.
4. On iOS 16 and later, turn on Developer Mode: Settings → Privacy & Security →
   Developer Mode, then restart and confirm.
5. A free account's signature expires after 7 days. Install again from step 2 to
   renew it. A free account can have at most 3 sideloaded
   apps on a device at once.
