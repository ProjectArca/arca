//! Package manifest, program loader and module resolution for Arca.

pub mod loader;
pub mod manifest;

pub use loader::{LoadError, LoadedProgram, ModuleLoader};
pub use manifest::{CSourcesConfig, DependencySource, ManifestGrant, PackageManifest, PackageMetadata};

use std::path::{Path, PathBuf};

/// Locate a first-party `source = "arca"` package directory by checking:
/// 1. Ancestor directories of `manifest_dir` for `pkg/<dep_name>` (monorepo / local workspace)
/// 2. `ARCA_PKG_DIR/<dep_name>` environment override
/// 3. Ancestor directories of the running `arca` executable for `pkg/<dep_name>`
/// 4. `$HOME/.arca/pkg/<dep_name>`
/// 5. Sibling `pkg/<dep_name>` of canonicalized `$HOME/.arca/library`
pub fn resolve_arca_first_party_pkg(manifest_dir: &Path, dep_name: &str) -> Option<PathBuf> {
    let mut cur = Some(manifest_dir);
    while let Some(d) = cur {
        let cand = d.join("pkg").join(dep_name);
        if cand.is_dir() {
            return Some(cand);
        }
        cur = d.parent();
    }
    if let Ok(pkg_dir) = std::env::var("ARCA_PKG_DIR") {
        let cand = PathBuf::from(pkg_dir).join(dep_name);
        if cand.is_dir() {
            return Some(cand);
        }
    }
    if let Ok(exe) = std::env::current_exe().and_then(std::fs::canonicalize) {
        let mut p = exe.parent();
        while let Some(d) = p {
            let cand = d.join("pkg").join(dep_name);
            if cand.is_dir() {
                return Some(cand);
            }
            p = d.parent();
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let arca_home = PathBuf::from(home).join(".arca");
        let direct = arca_home.join("pkg").join(dep_name);
        if direct.is_dir() {
            return Some(direct);
        }
        if let Ok(lib_real) = std::fs::canonicalize(arca_home.join("library")) {
            if let Some(repo_root) = lib_real.parent() {
                let cand = repo_root.join("pkg").join(dep_name);
                if cand.is_dir() {
                    return Some(cand);
                }
            }
        }
    }
    None
}
