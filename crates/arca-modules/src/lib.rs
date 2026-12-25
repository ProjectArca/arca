//! Package manifest, program loader and module resolution for Arca.

pub mod loader;
pub mod manifest;

pub use loader::{LoadError, LoadedProgram, ModuleLoader};
pub use manifest::{CSourcesConfig, DependencySource, ManifestGrant, PackageManifest, PackageMetadata};
