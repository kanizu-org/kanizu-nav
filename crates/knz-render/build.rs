//! Build-time WGSL comment and leading-whitespace stripper so the shader source
//! files stay richly documented while the compiled native and WASM binaries ship
//! lean `.rodata` payloads.

use std::env;
use std::fs;
use std::path::Path;

const SHADERS: [&str; 4] = ["mesh.wgsl", "overlay.wgsl", "plan.wgsl", "pip.wgsl"];

fn is_safe_punct(b: u8) -> bool {
    matches!(b, b',' | b';' | b':' | b'(' | b')' | b'{' | b'}' | b'[' | b']')
}

fn strip_wgsl(name: &str, src: &str) -> String {
    assert!(!src.contains("/*"), "{name}: block comments (`/* ... */`) are not supported by build.rs strip_wgsl");
    let mut out = String::with_capacity(src.len());
    for line in src.lines() {
        let code = line.split_once("//").map_or(line, |(head, _)| head).trim();
        if code.is_empty() {
            continue;
        }
        let bytes = code.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let b = bytes[i];
            if b == b' ' || b == b'\t' {
                while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
                    i += 1;
                }
                let prev = out.as_bytes().last().copied();
                let next = bytes.get(i).copied();
                if !prev.is_some_and(is_safe_punct) && !next.is_some_and(is_safe_punct) {
                    out.push(' ');
                }
            } else {
                out.push(b as char);
                i += 1;
            }
        }
        out.push('\n');
    }
    out
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out_dir = env::var("OUT_DIR").expect("OUT_DIR");
    for name in SHADERS {
        let src_path = format!("src/shaders/{name}");
        println!("cargo:rerun-if-changed={src_path}");
        let raw = fs::read_to_string(&src_path).unwrap_or_else(|e| panic!("read {src_path}: {e}"));
        let stripped = strip_wgsl(name, &raw);
        let dst = Path::new(&out_dir).join(name);
        fs::write(&dst, stripped).unwrap_or_else(|e| panic!("write {}: {e}", dst.display()));
    }
}
