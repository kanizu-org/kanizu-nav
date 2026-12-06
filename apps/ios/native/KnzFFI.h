/*
 * KnzFFI.h — the header of the KnzFFI Clang module (module.modulemap).
 *
 * The XCFramework carries knz-ffi built with feature `render`, so the map
 * view (knz_map_*) is declared here. knz_ffi.h itself is copied unchanged
 * from crates/knz-ffi/include by scripts/build-native.sh.
 */
#define KNZ_FFI_RENDER 1
#include "knz_ffi.h"
