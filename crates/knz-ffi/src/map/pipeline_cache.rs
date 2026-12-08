//! Persistent Vulkan `VkPipelineCache` storage with Godot-#125523 corruption guards.
//!
//! Only active on native Vulkan devices that advertise `wgpu::Features::PIPELINE_CACHE`
//! (e.g. Android Mali/Adreno). Metal, GLES, and WebGPU bypass this module completely.
//!
//! Three non-negotiable corruption guards:
//! 1. **Keyed filename:** `knz-vk-pso-<shader_layout_fingerprint>-v<vendor>-d<device>.bin`
//!    so shader/layout updates and GPU hardware changes automatically roll over to a fresh file.
//! 2. **Quiescent single-shot serialization:** `cache.get_data()` is called once synchronously
//!    *after* `Renderer::new_with_cache` finishes compiling every pipeline, never concurrently.
//! 3. **Atomic write:** exact bytes written to a sibling `.tmp.<pid>.<seq>`, `sync_all()` (`fsync`),
//!    then POSIX `rename(2)`. All cache I/O is strictly best-effort and never fails surface attach.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use knz_render::{pipeline_cache_fingerprint, Gpu, RenderError, Renderer, RendererOptions};

use crate::api::ApiError;

/// Sanity cap on persisted pipeline cache size (16 MiB) so corrupt/truncated or
/// tampered files cannot OOM the app on load or write.
pub(crate) const MAX_CACHE_BYTES: u64 = 16 * 1024 * 1024;

const FILE_PREFIX: &str = "knz-vk-pso-";

static GLOBAL_CACHE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Validates a host-supplied pipeline cache directory path.
pub(crate) fn validate_dir(dir: &str) -> Result<PathBuf, ApiError> {
    if dir.trim().is_empty() {
        return Err(ApiError::new("invalid_request", "pipeline cache dir must not be empty"));
    }
    if dir.as_bytes().contains(&0) {
        return Err(ApiError::new("invalid_request", "pipeline cache dir must not contain NUL bytes"));
    }
    Ok(PathBuf::from(dir))
}

/// Updates the process-wide fallback cache directory used by new maps and recovery.
pub(crate) fn set_global_dir(dir: PathBuf) {
    *GLOBAL_CACHE_DIR.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(dir);
}

/// Reads the process-wide fallback cache directory, if configured.
pub(crate) fn global_dir() -> Option<PathBuf> {
    GLOBAL_CACHE_DIR.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
}

/// Deterministic cache filename keyed by shader/layout fingerprint + PCI/Vulkan vendor & device IDs.
pub(crate) fn cache_filename(fingerprint: &str, vendor: u32, device: u32) -> String {
    format!("{FILE_PREFIX}{fingerprint}-v{vendor:x}-d{device:x}.bin")
}

/// Reads an existing pipeline cache blob if present, non-empty, and within [`MAX_CACHE_BYTES`].
pub(crate) fn read_cache_bytes(path: &Path) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let meta_len = file.metadata().ok()?.len();
    if meta_len == 0 || meta_len > MAX_CACHE_BYTES {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta_len as usize);
    file.take(MAX_CACHE_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_CACHE_BYTES {
        return None;
    }
    Some(bytes)
}

/// Persists `data` atomically (`tmp` -> `write_all` -> `sync_all` -> `rename`), cleaning up `tmp` on error.
pub(crate) fn write_cache_atomic(dir: &Path, filename: &str, data: &[u8]) -> std::io::Result<()> {
    if data.is_empty() || data.len() as u64 > MAX_CACHE_BYTES {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = dir.join(format!("{filename}.tmp.{}.{seq}", std::process::id()));
    let final_path = dir.join(filename);
    let write_res = (|| -> std::io::Result<()> {
        let mut file = OpenOptions::new().write(true).create(true).truncate(true).open(&tmp_path)?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, &final_path)
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

/// Best-effort sweep of superseded `knz-vk-pso-*.bin` files and leftover foreign-PID `.bin.tmp.*` files in `dir`.
pub(crate) fn prune_stale_files(dir: &Path, keep_filename: &str) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let current_pid = std::process::id();
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else { continue };
        if name == keep_filename || !name.starts_with(FILE_PREFIX) {
            continue;
        }
        if let Some((_, suffix)) = name.split_once(".bin.tmp.") {
            let pid_str = suffix.split('.').next().unwrap_or("");
            if pid_str.parse::<u32>().ok() != Some(current_pid) {
                let _ = fs::remove_file(entry.path());
            }
        } else if name.ends_with(".bin") {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Builds a [`Renderer`] for `gpu`, using a persistent Vulkan `VkPipelineCache`
/// when `cache_dir` is configured and `gpu` is Vulkan with `Features::PIPELINE_CACHE`.
pub(crate) fn build_renderer(gpu: &Gpu, format: wgpu::TextureFormat, options: RendererOptions, cache_dir: Option<&Path>) -> Result<Renderer, RenderError> {
    let Some(dir) = cache_dir.filter(|_| gpu.info.backend == wgpu::Backend::Vulkan && gpu.device.features().contains(wgpu::Features::PIPELINE_CACHE)) else {
        return gpu.validated(|| Renderer::new(gpu, format, options));
    };

    let filename = cache_filename(pipeline_cache_fingerprint(), gpu.info.vendor, gpu.info.device);
    let path = dir.join(&filename);
    let existing = read_cache_bytes(&path);

    // SAFETY: `create_pipeline_cache` is marked unsafe because buggy Vulkan drivers
    // may misbehave on corrupted cache bytes. We enforce all Godot-#125523 guards:
    // keyed by shader/layout fingerprint + vendor/device ID, bounded <= 16 MiB,
    // written atomically with fsync + rename, and `fallback: true` so wgpu recovers
    // cleanly with a fresh cache if the driver rejects the blob.
    let cache = unsafe {
        gpu.device.create_pipeline_cache(&wgpu::PipelineCacheDescriptor {
            label: Some("knz-pso"),
            data: existing.as_deref(),
            fallback: true,
        })
    };

    let renderer = gpu.validated(|| Renderer::new_with_cache(gpu, format, options, Some(&cache)))?;

    // Quiescent single-shot serialization strictly after all pipelines have compiled.
    if let Some(data) = cache.get_data() {
        if !data.is_empty()
            && data.len() as u64 <= MAX_CACHE_BYTES
            && existing.as_deref() != Some(data.as_slice())
            && write_cache_atomic(dir, &filename, &data).is_ok()
        {
            prune_stale_files(dir, &filename);
        }
    }

    Ok(renderer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("knz-pso-test-{tag}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create test temp dir");
        dir
    }

    #[test]
    fn validate_dir_rejects_empty_and_nul_bytes() {
        assert!(validate_dir("").is_err());
        assert!(validate_dir("   \t\n").is_err());
        assert!(validate_dir("/tmp/bad\0dir").is_err());
        assert_eq!(validate_dir("/tmp/wgpu_pipeline_cache").unwrap(), PathBuf::from("/tmp/wgpu_pipeline_cache"));
    }

    #[test]
    fn cache_filename_keys_fingerprint_vendor_and_device() {
        let a = cache_filename("0123456789abcdef", 0x5143, 0x0630_0000);
        let b = cache_filename("fedcba9876543210", 0x5143, 0x0630_0000);
        let c = cache_filename("0123456789abcdef", 0x13b5, 0x0630_0000);
        assert_eq!(a, "knz-vk-pso-0123456789abcdef-v5143-d6300000.bin");
        assert_ne!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn atomic_write_read_and_stale_pruning_enforce_godot_125523_guards() {
        let dir = unique_temp_dir("atomic");
        let name = cache_filename("aaaa1111bbbb2222", 0x5143, 0x0740);
        let path = dir.join(&name);

        // Missing or empty files return None.
        assert_eq!(read_cache_bytes(&path), None);
        fs::write(&path, []).unwrap();
        assert_eq!(read_cache_bytes(&path), None);

        // Atomic write stores exact bytes and leaves zero sibling `.tmp.*` files.
        let payload = b"VK_PIPELINE_CACHE_BLOB_V1";
        write_cache_atomic(&dir, &name, payload).expect("atomic write");
        assert_eq!(read_cache_bytes(&path).as_deref(), Some(payload.as_slice()));
        let tmp_count = fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".tmp.")).count();
        assert_eq!(tmp_count, 0, "atomic rename must leave no sibling temp files");

        // Atomic overwrite replaces previous contents cleanly.
        let updated = b"VK_PIPELINE_CACHE_BLOB_V2_LONGER";
        write_cache_atomic(&dir, &name, updated).expect("atomic overwrite");
        assert_eq!(read_cache_bytes(&path).as_deref(), Some(updated.as_slice()));

        // Oversized (> 16 MiB) files are rejected safely on read without OOM.
        let oversized = dir.join("oversized.bin");
        let f = fs::File::create(&oversized).unwrap();
        f.set_len(MAX_CACHE_BYTES + 1).unwrap();
        assert_eq!(read_cache_bytes(&oversized), None);

        // Stale cache files & crashed foreign-PID `.tmp.*` siblings are pruned while keeping active & unrelated files.
        let other_pid = if std::process::id() == 99999 { 99998 } else { 99999 };
        let stale_bin = dir.join(cache_filename("0000000000000000", 0x5143, 0x0740));
        let stale_tmp = dir.join(format!("{name}.tmp.{other_pid}.0"));
        let unrelated = dir.join("other-host-file.dat");
        fs::write(&stale_bin, b"old").unwrap();
        fs::write(&stale_tmp, b"partial").unwrap();
        fs::write(&unrelated, b"keep-me").unwrap();

        prune_stale_files(&dir, &name);
        assert!(path.exists(), "active cache file must survive prune");
        assert!(!stale_bin.exists(), "superseded cache file must be pruned");
        assert!(!stale_tmp.exists(), "foreign-PID leftover tmp file must be pruned");
        assert!(unrelated.exists(), "unrelated files in cache dir must never be deleted");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn prune_stale_files_preserves_current_process_tmp_files() {
        let dir = unique_temp_dir("prune-pid");
        let name = cache_filename("1111222233334444", 0x5143, 0x0740);
        let active_bin = dir.join(&name);
        let current_pid = std::process::id();
        let other_pid = current_pid.wrapping_add(1).max(1);
        assert_ne!(current_pid, other_pid);

        let own_tmp = dir.join(format!("{name}.tmp.{current_pid}.7"));
        let own_tmp_no_seq = dir.join(format!("{name}.tmp.{current_pid}"));
        let foreign_tmp = dir.join(format!("{name}.tmp.{other_pid}.3"));
        let unparseable_tmp = dir.join(format!("{name}.tmp.notapid.0"));
        let outdated_bin = dir.join(cache_filename("deadbeefdeadbeef", 0x5143, 0x0740));
        let unrelated = dir.join("keep.txt");

        fs::write(&active_bin, b"active").unwrap();
        fs::write(&own_tmp, b"in-flight-same-process").unwrap();
        fs::write(&own_tmp_no_seq, b"in-flight-same-process-no-seq").unwrap();
        fs::write(&foreign_tmp, b"crashed-other-process").unwrap();
        fs::write(&unparseable_tmp, b"corrupt-tmp-name").unwrap();
        fs::write(&outdated_bin, b"old-shader-fp").unwrap();
        fs::write(&unrelated, b"host").unwrap();

        prune_stale_files(&dir, &name);

        assert!(active_bin.exists(), "active cache file must survive");
        assert!(own_tmp.exists(), "current-process .bin.tmp.<pid>.<seq> must survive");
        assert!(own_tmp_no_seq.exists(), "current-process .bin.tmp.<pid> must survive");
        assert!(!foreign_tmp.exists(), "foreign-PID .bin.tmp.<other_pid>.<seq> must be pruned");
        assert!(!unparseable_tmp.exists(), "unparseable .bin.tmp.* must be pruned");
        assert!(!outdated_bin.exists(), "outdated .bin must be pruned");
        assert!(unrelated.exists(), "unrelated file must survive");

        let _ = fs::remove_dir_all(&dir);
    }
}
