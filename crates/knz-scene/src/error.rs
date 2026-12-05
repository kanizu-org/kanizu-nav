//! Typed scene errors. Nothing here panics on hostile input.

use std::fmt;

#[derive(Debug)]
pub enum SceneError {
    /// The package itself could not be read.
    Package(knz_core::PackageError),
    /// A GLB container, its glTF JSON or one of its (possibly
    /// meshopt-compressed) buffer views is malformed.
    Glb { entry: String, reason: String },
    /// The GLB requires a glTF extension this decoder does not implement
    /// (Draco, `KHR_meshopt_compression`).
    UnsupportedExtension { entry: String, extension: String },
    /// A v1.2 JSON member (`circulation_spec`, `instances`) violates its schema.
    Schema { entry: String, message: String },
    /// The package's props come from an asset catalog this build does not bundle.
    UnsupportedCatalog { entry: String, version: String },
}

impl SceneError {
    pub(crate) fn glb(entry: &str, reason: impl Into<String>) -> Self {
        Self::Glb { entry: entry.to_owned(), reason: reason.into() }
    }

    pub(crate) fn schema(entry: &str, message: impl Into<String>) -> Self {
        Self::Schema { entry: entry.to_owned(), message: message.into() }
    }
}

impl fmt::Display for SceneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Package(e) => write!(f, "package: {e}"),
            Self::Glb { entry, reason } => write!(f, "{entry}: invalid GLB: {reason}"),
            Self::UnsupportedExtension { entry, extension } => write!(f, "{entry}: requires unsupported glTF extension {extension}"),
            Self::Schema { entry, message } => write!(f, "{entry}: {message}"),
            Self::UnsupportedCatalog { entry, version } => write!(f, "{entry}: unsupported asset catalog {version}"),
        }
    }
}

impl std::error::Error for SceneError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Package(e) => Some(e),
            _ => None,
        }
    }
}

impl From<knz_core::PackageError> for SceneError {
    fn from(e: knz_core::PackageError) -> Self {
        Self::Package(e)
    }
}
