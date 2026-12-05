//! `knz_scene_fixture` — writes the synthetic four-storey interchange of
//! [`knz_scene::testkit`] to a `.knznav` file.
//!
//! ```text
//! cargo run -p knz-scene --features testkit --example knz_scene_fixture -- OUT.knznav [1.2|1.1]
//! ```
//!
//! Unlike `knz-core`'s `knz_fixture`, this station carries real floor meshes,
//! so a map view (`knz_map_*`) has something to draw: the Android shell
//! bundles it. Everything in the file is invented.

use knz_scene::testkit::{synthetic_station, StationOptions};

fn main() -> std::process::ExitCode {
    let mut args = std::env::args().skip(1);
    let (Some(out), schema) = (args.next(), args.next()) else {
        eprintln!("usage: knz_scene_fixture OUT.knznav [1.2|1.1]");
        return std::process::ExitCode::from(2);
    };
    let options = match schema.as_deref() {
        None | Some("1.2") => StationOptions::v1_2(),
        Some("1.1") => StationOptions::legacy(),
        Some(other) => {
            eprintln!("unknown schema version {other:?}: expected 1.2 or 1.1");
            return std::process::ExitCode::from(2);
        }
    };
    let bytes = synthetic_station(&options).build();
    if let Err(error) = std::fs::write(&out, &bytes) {
        eprintln!("cannot write {out}: {error}");
        return std::process::ExitCode::FAILURE;
    }
    println!("wrote {} bytes of the synthetic interchange to {out}", bytes.len());
    std::process::ExitCode::SUCCESS
}
