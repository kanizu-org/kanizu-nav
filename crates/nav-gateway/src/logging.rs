//! The process log, and the one rule it enforces.
//!
//! The upstream's base URL is a secret (ADR-04). This crate never logs it,
//! but the HTTP client underneath does: at `DEBUG` and `TRACE` it prints the
//! host of every connection it opens. Those targets are therefore capped at
//! `WARN` by a filter that sits outside the `RUST_LOG` directives, so no
//! verbosity setting — however specific — can switch them back on.

use tracing::{Level, Metadata, Subscriber};
use tracing_subscriber::filter::{filter_fn, EnvFilter};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::prelude::*;

/// Crates that handle the upstream connection.
const HTTP_CLIENT_TARGETS: [&str; 6] = ["hyper", "hyper_util", "reqwest", "rustls", "h2", "tokio_rustls"];

fn may_log(metadata: &Metadata<'_>) -> bool {
    let target = metadata.target();
    let from_http_client = HTTP_CLIENT_TARGETS.iter().any(|name| target.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with("::")));
    !from_http_client || *metadata.level() <= Level::WARN
}

/// The subscriber the server installs. `directives` is `RUST_LOG` syntax;
/// absent or unparseable, it means `info`.
pub fn subscriber<W>(directives: Option<&str>, writer: W, ansi: bool) -> impl Subscriber + Send + Sync
where
    W: for<'writer> MakeWriter<'writer> + Send + Sync + 'static,
{
    let levels = directives.and_then(|text| EnvFilter::try_new(text).ok()).unwrap_or_else(|| EnvFilter::new("info"));
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_writer(writer).with_ansi(ansi).with_filter(filter_fn(may_log)).with_filter(levels))
}
