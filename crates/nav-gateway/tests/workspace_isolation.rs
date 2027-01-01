//! ADR-01 / ADR-02: `knz-core`, `knz-nav`, `knz-ffi`, `knz-position`, `knz-scene`, `knz-render` and `knz-transit` ship
//! inside every client. Adding a server crate to the workspace must not put
//! an async runtime, an HTTP stack, TLS or a database into any of them.
//!
//! Checked on the feature-resolved dependency graph (`cargo tree`, every
//! target platform, normal and build edges) twice over: each client crate
//! built on its own, as the size gate and the app builds do, and the whole
//! workspace built together, where Cargo unifies features across members.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

const CLIENT_CRATES: [&str; 7] = ["knz-core", "knz-nav", "knz-ffi", "knz-position", "knz-scene", "knz-render", "knz-transit"];

/// Exact crate names, and prefixes ending in `-`, that must not appear.
const BANNED: [&str; 24] = [
    "nav-gateway",
    "tokio",
    "tokio-",
    "axum",
    "axum-",
    "reqwest",
    "sqlx",
    "sqlx-",
    "rusqlite",
    "libsqlite3-sys",
    "hyper",
    "hyper-",
    "h2",
    "tower",
    "tower-",
    "rustls",
    "rustls-",
    "native-tls",
    "openssl",
    "openssl-",
    "webpki-roots",
    "mio",
    "socket2",
    "async-std",
];

fn is_banned(name: &str) -> bool {
    BANNED.iter().any(|banned| if banned.ends_with('-') { name.starts_with(banned) } else { name == *banned })
}

/// `name → direct dependency names` of the graph `cargo tree` resolves for `selection`.
fn resolved_graph(workspace: &Path, selection: &[&str]) -> BTreeMap<String, BTreeSet<String>> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
    let output = Command::new(cargo)
        .current_dir(workspace)
        .args(["tree", "--offline", "--edges", "normal,build", "--target", "all", "--prefix", "depth"])
        .args(selection)
        .output()
        .expect("cargo tree runs");
    assert!(output.status.success(), "cargo tree {selection:?} failed: {}", String::from_utf8_lossy(&output.stderr));

    // Each line is `<depth><name> v<version> …`; a line's parent is the
    // nearest line above it that is one level shallower.
    let mut graph: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut ancestors: Vec<String> = Vec::new();
    for line in String::from_utf8(output.stdout).expect("utf-8").lines().filter(|line| !line.trim().is_empty()) {
        let digits = line.bytes().take_while(u8::is_ascii_digit).count();
        let depth: usize = line[..digits].parse().unwrap_or_else(|_| panic!("unexpected cargo tree line: {line}"));
        let name = line[digits..].split(' ').next().unwrap_or_default().to_owned();
        assert!(!name.is_empty() && depth <= ancestors.len(), "unexpected cargo tree line: {line}");
        ancestors.truncate(depth);
        if let Some(parent) = ancestors.last() {
            graph.entry(parent.clone()).or_default().insert(name.clone());
        }
        graph.entry(name.clone()).or_default();
        ancestors.push(name);
    }
    graph
}

fn closure(graph: &BTreeMap<String, BTreeSet<String>>, root: &str) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut queue = vec![root.to_owned()];
    while let Some(name) = queue.pop() {
        for dependency in graph.get(&name).into_iter().flatten() {
            if seen.insert(dependency.clone()) {
                queue.push(dependency.clone());
            }
        }
    }
    seen
}

#[test]
fn client_crates_stay_free_of_async_network_and_database_code() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let unified = resolved_graph(&workspace, &["--workspace"]);

    // The parser sees what it should: this crate does pull the server stack in.
    let gateway = closure(&unified, "nav-gateway");
    for expected in ["tokio", "axum", "reqwest", "rustls", "rusqlite", "knz-core"] {
        assert!(gateway.contains(expected), "nav-gateway should depend on {expected}; the cargo tree parser is broken");
    }

    for name in CLIENT_CRATES {
        let alone = resolved_graph(&workspace, &["--package", name]);
        for (how, graph) in [("built on its own", &alone), ("built with the whole workspace", &unified)] {
            let dependencies = closure(graph, name);
            assert!(
                graph.contains_key(name)
                    && (name != "knz-ffi" || (dependencies.contains("knz-core") && dependencies.contains("knz-nav") && dependencies.contains("knz-position"))),
                "{name} is missing from the graph"
            );
            if name == "knz-position" {
                assert!(!dependencies.contains("knz-nav"), "knz-position must not depend on knz-nav");
            }
            if name == "knz-transit" {
                // SPEC §3: the transit engine joins plain cost tables; knz-ffi converts to scene types.
                for engine in ["knz-nav", "knz-position", "knz-scene", "knz-render"] {
                    assert!(!dependencies.contains(engine), "knz-transit must not depend on {engine}");
                }
            }
            let offenders: Vec<&String> = dependencies.iter().filter(|dependency| is_banned(dependency)).collect();
            assert!(offenders.is_empty(), "{name}, {how}, reaches {offenders:?} — ADR-01/ADR-02 forbid server dependencies in client crates");
        }

        // And nothing in its own manifest names one, optional or not.
        let manifest = std::fs::read_to_string(workspace.join("crates").join(name).join("Cargo.toml")).expect("crate manifest");
        for line in manifest.lines() {
            let key = line.split(['=', '.', ' ']).next().unwrap_or_default().trim();
            assert!(!is_banned(key), "{name}/Cargo.toml declares `{key}`");
        }
    }
}

#[test]
fn the_banned_list_matches_what_it_means_to() {
    for name in ["tokio", "tokio-util", "axum-core", "hyper-util", "rustls-webpki", "sqlx-core", "tower-http", "openssl-sys"] {
        assert!(is_banned(name), "{name}");
    }
    for name in ["serde", "towel", "hyperbole", "miow", "h2o", "tokioish"] {
        assert!(!is_banned(name), "{name}");
    }
}
