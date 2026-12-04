# Sta.Navi shared core (Block 2)

| Crate | Role |
|---|---|
| `knz-core` | Pure-compute, synchronous core: `.knznav` reader, CSR graph + overlay mask + A*, bilingual POI search, guidance and route tracking. No async runtime, no network, no text shaping, no clock. |
| `knz-ffi` | The one native library clients link: C ABI (default), UniFFI (`--features uniffi`), wasm-bindgen (`--features wasm`). All three are shells over one JSON bridge. |

## Commands

```sh
cargo test --workspace                 # synthetic fixtures only; works offline
cargo clippy --workspace --all-targets --all-features
cargo build --release                  # libknz_ffi.a / libknz_ffi.so
crates/knz-ffi/size-gate.sh            # ADR-01: stripped staticlib < 6 MB
wasm-pack build crates/knz-ffi --target web -- --no-default-features --features wasm
```

## Benchmark and verification harness

`knz_bench` opens packages read-only and checks the latency gates (A* < 5 ms,
search < 2 ms), zero-copy mesh slices, and the step-free safety contract. It
reports each package under the label you give it and never prints a path, an
id, a name or a coordinate from inside a package.

```sh
# Synthetic stations built in memory:
cargo run --release -p knz-core --features testkit --example knz_bench

# Your own packages (also via KNZ_BENCH_PACKAGES="Pkg-S=/path/a.knznav:Pkg-M=/path/b.knznav"):
cargo run --release -p knz-core --features testkit --example knz_bench -- Pkg-S=/path/a.knznav /path/b.knznav
```

The exit status is non-zero when a check fails or a gate is missed.

## Design notes

- **Packages are immutable.** `LoadedPackage` is opened once (mmap or owned
  bytes), verified, indexed and then shared behind an `Arc`. GLB meshes are
  slices of the archive memory; a floor mesh shared by several levels is one
  slice. A new package is a new `Arc` with a higher `package_generation`.
- **Overlays never touch the graph.** Outages, one-tap blocks, escalator
  direction and congestion live in a per-session `GraphOverlayMask`. Every
  result carries a `Fence { package_generation, overlay_revision }` so a UI
  can drop answers computed against an older state.
- **Step-free is a hard filter, not a cost** (ADR-05). A `StepFree` request
  is answered with a route that has no steps, or with a typed refusal
  (`StepFreeBlockedByOutage` naming the blocking assets, or `NoRoute`). The
  refusal may say that a stepped alternative exists; it never returns one.
- **The core never reads a clock.** Callers pass `now_unix_ms`; an overlay
  older than ten minutes, expired or missing sets `stale_overlay_warning` on
  every outcome while its outages keep masking.
- **One JSON bridge for every binding.** Requests and results cross the FFI as
  JSON through `Session::call(method, payload)`; mesh bytes cross as pointers
  (C, wasm) or file offsets (UniFFI). Adding a method does not change the ABI.
