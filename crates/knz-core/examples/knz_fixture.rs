//! `knz_fixture` — writes the synthetic demo station to a `.knznav` file.
//!
//! ```text
//! cargo run -p knz-core --features testkit --example knz_fixture -- OUT.knznav [1.0|1.1]
//! ```
//!
//! For driving a binding surface from outside Rust (the WASM smoke test, a
//! Swift or Kotlin harness) without a real package. Everything in the file
//! is invented; see `knz_core::testkit`.

use knz_core::testkit::{demo_station, DemoOptions};

fn main() -> std::process::ExitCode {
    let mut args = std::env::args().skip(1);
    let (Some(out), schema) = (args.next(), args.next()) else {
        eprintln!("usage: knz_fixture OUT.knznav [1.0|1.1]");
        return std::process::ExitCode::from(2);
    };
    let options = match schema.as_deref() {
        None | Some("1.1") => DemoOptions::v1_1(),
        Some("1.0") => DemoOptions::v1_0(),
        Some(other) => {
            eprintln!("unknown schema version {other:?}: expected 1.0 or 1.1");
            return std::process::ExitCode::from(2);
        }
    };
    let bytes = demo_station(&options).build();
    if let Err(error) = std::fs::write(&out, &bytes) {
        eprintln!("cannot write {out}: {error}");
        return std::process::ExitCode::FAILURE;
    }
    println!("wrote {} bytes of synthetic schema {} package to {out}", bytes.len(), options.schema_version);
    std::process::ExitCode::SUCCESS
}
