//! Package Manager commands for managing Arca dependencies, lockfiles, and publishing.

use crate::lockfile::{LockPackage, Lockfile};
use arca_capabilities::{
    CapViolation, CapabilityGrant, CapabilityGraph, DepCapSpec, HostCap, PackageCapNode,
};
use arca_modules::{DependencySource, PackageManifest};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub struct PackageManager;

impl PackageManager {
    pub fn add_dependency<P: AsRef<Path>>(
        dir: P,
        dep_name: &str,
        version: Option<&str>,
    ) -> Result<(), String> {
        let manifest_path = dir.as_ref().join("Arca.toml");
        if !manifest_path.exists() {
            return Err(format!("Arca.toml not found in '{}'", dir.as_ref().display()));
        }

        let mut manifest = PackageManifest::load_from_dir(&dir)?;
        let ver_str = version.unwrap_or("0.1.0").to_string();

        manifest.dependencies.insert(dep_name.to_string(), ver_str.clone());

        // Rewrite Arca.toml
        let mut content = fs::read_to_string(&manifest_path)
            .map_err(|e| format!("Failed to read Arca.toml: {}", e))?;

        if !content.contains("[dependencies]") {
            content.push_str("\n[dependencies]\n");
        }

        let dep_line = format!("{} = \"{}\"\n", dep_name, ver_str);
        if !content.contains(&format!("{} =", dep_name)) {
            content.push_str(&dep_line);
        }

        fs::write(&manifest_path, content)
            .map_err(|e| format!("Failed to update Arca.toml: {}", e))?;

        // Update Lockfile
        let mut lockfile = Lockfile::load_from_dir(&dir)?;
        lockfile.packages.insert(
            dep_name.to_string(),
            LockPackage {
                name: dep_name.to_string(),
                version: ver_str,
                checksum: format!("sha256:{:x}", dep_name.len() * 42),
            },
        );
        lockfile.save_to_dir(&dir)?;

        Ok(())
    }

    pub fn remove_dependency<P: AsRef<Path>>(dir: P, dep_name: &str) -> Result<(), String> {
        let manifest_path = dir.as_ref().join("Arca.toml");
        if !manifest_path.exists() {
            return Err(format!("Arca.toml not found in '{}'", dir.as_ref().display()));
        }

        let mut manifest = PackageManifest::load_from_dir(&dir)?;
        if manifest.dependencies.remove(dep_name).is_none() {
            return Err(format!("Dependency '{}' not found in Arca.toml", dep_name));
        }

        let content = fs::read_to_string(&manifest_path)
            .map_err(|e| format!("Failed to read Arca.toml: {}", e))?;

        let filtered: Vec<&str> = content
            .lines()
            .filter(|line| !line.trim().starts_with(&format!("{} =", dep_name)))
            .collect();

        fs::write(&manifest_path, filtered.join("\n"))
            .map_err(|e| format!("Failed to update Arca.toml: {}", e))?;

        let mut lockfile = Lockfile::load_from_dir(&dir)?;
        lockfile.packages.remove(dep_name);
        lockfile.save_to_dir(&dir)?;

        Ok(())
    }

    pub fn update_dependencies<P: AsRef<Path>>(dir: P) -> Result<(), String> {
        let manifest = PackageManifest::load_from_dir(&dir)?;
        let mut lockfile = Lockfile::new();

        for (name, ver) in manifest.dependencies {
            lockfile.packages.insert(
                name.clone(),
                LockPackage {
                    name: name.clone(),
                    version: ver,
                    checksum: format!("sha256:{:x}", name.len() * 42),
                },
            );
        }

        lockfile.save_to_dir(&dir)?;
        Ok(())
    }

    pub fn publish_package<P: AsRef<Path>>(dir: P) -> Result<String, String> {
        let manifest = PackageManifest::load_from_dir(&dir)?;
        let main_arca = dir.as_ref().join("src").join("main.arca");
        let lib_arca = dir.as_ref().join("src").join("lib.arca");

        if !main_arca.exists() && !lib_arca.exists() {
            return Err("Cannot publish: Package must contain 'src/main.arca' or 'src/lib.arca'".to_string());
        }

        Ok(format!(
            "Package '{}-{}' validated and ready for distribution.",
            manifest.package.name, manifest.package.version
        ))
    }

    pub fn resolve_dependencies<P: AsRef<Path>>(&self, dir: P) -> Result<Vec<(String, String)>, String> {
        let manifest = PackageManifest::load_from_dir(&dir)?;
        let mut resolved = Vec::new();

        for (name, constraint) in &manifest.dependencies {
            let version = resolve_version_constraint(constraint);
            resolved.push((name.clone(), version));
        }

        Ok(resolved)
    }

    /// Audit the full direct + transitive capability graph of a package directory.
    pub fn audit_capabilities<P: AsRef<Path>>(dir: P) -> Result<(), Vec<CapViolation>> {
        let root_dir = dir.as_ref();
        let root_manifest = match PackageManifest::load_from_dir(root_dir) {
            Ok(m) => m,
            Err(e) => {
                return Err(vec![CapViolation {
                    code: "E0900".into(),
                    package: "<root>".into(),
                    via: vec![],
                    missing_caps: vec![],
                    missing_ffi: false,
                    message: e,
                    suggestion: "Ensure arca.toml exists in this directory.".into(),
                }])
            }
        };

        let mut nodes: HashMap<String, PackageCapNode> = HashMap::new();
        let mut visited: HashSet<String> = HashSet::new();
        Self::collect_cap_nodes(root_dir, &root_manifest, &mut nodes, &mut visited);

        CapabilityGraph::verify(&root_manifest.package.name, &nodes)
    }

    fn collect_cap_nodes(
        dir: &Path,
        manifest: &PackageManifest,
        nodes: &mut HashMap<String, PackageCapNode>,
        visited: &mut HashSet<String>,
    ) {
        if !visited.insert(manifest.package.name.clone()) {
            return;
        }
        let declared_caps = manifest
            .package
            .caps
            .as_ref()
            .map(|list| list.iter().filter_map(|s| HostCap::parse(s)).collect());

        let mut deps = Vec::new();
        let mut sub_dirs: Vec<(String, PathBuf)> = Vec::new();

        for (dep_name, dep_raw) in &manifest.dependencies {
            let (raw_caps, allow_ffi) = PackageManifest::parse_dependency_caps(dep_raw);
            let caps = raw_caps.iter().filter_map(|s| HostCap::parse(s)).collect();
            deps.push(DepCapSpec {
                name: dep_name.clone(),
                caps,
                allow_ffi,
            });
            if let Some(sub_dir) = Self::locate_dep_dir(dir, dep_name, dep_raw) {
                sub_dirs.push((dep_name.clone(), sub_dir));
            }
        }

        let grants = manifest
            .grants
            .iter()
            .map(|g| CapabilityGrant {
                via: g.via.clone(),
                caps: g.caps.iter().filter_map(|s| HostCap::parse(s)).collect(),
                allow_ffi: g.allow_ffi,
            })
            .collect();

        let uses_ffi = manifest.package.allow_ffi || manifest.c_sources.is_some();

        nodes.insert(
            manifest.package.name.clone(),
            PackageCapNode {
                name: manifest.package.name.clone(),
                declared_caps,
                uses_ffi,
                deps,
                grants,
            },
        );

        for (_dep_name, sub_dir) in sub_dirs {
            if let Ok(sub_manifest) = PackageManifest::load_from_dir(&sub_dir) {
                Self::collect_cap_nodes(&sub_dir, &sub_manifest, nodes, visited);
            }
        }
    }

    fn locate_dep_dir(manifest_dir: &Path, dep_name: &str, dep_raw: &str) -> Option<PathBuf> {
        match PackageManifest::parse_dependency(dep_raw)? {
            DependencySource::Path(rel) => {
                let p = manifest_dir.join(rel);
                if p.exists() { Some(p) } else { None }
            }
            DependencySource::Arca => {
                let mut cur = Some(manifest_dir);
                while let Some(d) = cur {
                    let cand = d.join("pkg").join(dep_name);
                    if cand.exists() {
                        return Some(cand);
                    }
                    cur = d.parent();
                }
                None
            }
            DependencySource::Git { .. } => None,
        }
    }

    /// Explain why a dependency is in the graph (direct or transitive chain).
    pub fn why_dependency<P: AsRef<Path>>(dir: P, target: &str) -> Result<Vec<Vec<String>>, String> {
        let root_dir = dir.as_ref();
        let root_manifest = PackageManifest::load_from_dir(root_dir)?;
        let mut chains = Vec::new();
        let mut path = vec![root_manifest.package.name.clone()];
        let mut visited = HashSet::new();
        Self::find_dep_chains(root_dir, &root_manifest, target, &mut path, &mut visited, &mut chains);
        Ok(chains)
    }

    fn find_dep_chains(
        dir: &Path,
        manifest: &PackageManifest,
        target: &str,
        path: &mut Vec<String>,
        visited: &mut HashSet<String>,
        chains: &mut Vec<Vec<String>>,
    ) {
        for (dep_name, dep_raw) in &manifest.dependencies {
            path.push(dep_name.clone());
            if dep_name == target {
                chains.push(path.clone());
            } else if visited.insert(format!("{}->{}", manifest.package.name, dep_name)) {
                if let Some(sub_dir) = Self::locate_dep_dir(dir, dep_name, dep_raw) {
                    if let Ok(sub_manifest) = PackageManifest::load_from_dir(&sub_dir) {
                        Self::find_dep_chains(&sub_dir, &sub_manifest, target, path, visited, chains);
                    }
                }
            }
            path.pop();
        }
    }
}

fn resolve_version_constraint(constraint: &str) -> String {
    // Simple version constraint resolver
    // Supports: "1.0.0", "^1.0.0", "~1.0.0", ">=1.0.0", ">1.0.0", "<=1.0.0", "<1.0.0"
    let constraint = constraint.trim();
    if constraint.starts_with('^') {
        // Caret: ^1.0.0 -> >=1.0.0 <2.0.0
        let base = constraint.trim_start_matches('^');
        format!(">={},<{}", base, increment_major(base))
    } else if constraint.starts_with('~') {
        // Tilde: ~1.0.0 -> >=1.0.0 <1.1.0
        let base = constraint.trim_start_matches('~');
        format!(">={},<{}", base, increment_minor(base))
    } else if constraint.starts_with(">=") {
        constraint.to_string()
    } else if constraint.starts_with('>') {
        constraint.to_string()
    } else if constraint.starts_with("<=") {
        constraint.to_string()
    } else if constraint.starts_with('<') {
        constraint.to_string()
    } else {
        // Exact version
        constraint.to_string()
    }
}

fn increment_major(v: &str) -> String {
    let parts: Vec<&str> = v.split('.').collect();
    if parts.len() >= 1 {
        let major: u32 = parts[0].parse().unwrap_or(0);
        format!("{}.0.0", major + 1)
    } else {
        "2.0.0".to_string()
    }
}

fn increment_minor(v: &str) -> String {
    let parts: Vec<&str> = v.split('.').collect();
    if parts.len() >= 2 {
        let major: u32 = parts[0].parse().unwrap_or(0);
        let minor: u32 = parts[1].parse().unwrap_or(0);
        format!("{}.{}.0", major, minor + 1)
    } else {
        "1.1.0".to_string()
    }
}
