//! Module path resolution, manifest lookup, and AST symbol helpers.

use super::ModuleLoader;
use crate::manifest::{DependencySource, PackageManifest};
use arca_ast::{Decl, Span};
use std::path::{Path, PathBuf};

impl ModuleLoader {
    /// The file an import path refers to.
    pub(crate) fn resolve(&mut self, source: &str, importer: &Path) -> Result<PathBuf, String> {
        if let Some(rest) = source.strip_prefix("./").or_else(|| source.strip_prefix("../")) {
            let base = importer.parent().unwrap_or(Path::new(".")).join(rest);
            return module_file(&base)
                .ok_or_else(|| format!("no module '{}' next to {}", source, display(importer)));
        }
        if let Some(rest) = source.strip_prefix("@/") {
            let (manifest_dir, _) = self.package_manifest(importer)?;
            return module_file(&manifest_dir.join(rest))
                .or_else(|| module_file(&manifest_dir.join("src").join(rest)))
                .ok_or_else(|| {
                    format!(
                        "no module '{}' under project root {}",
                        source,
                        display(&manifest_dir)
                    )
                });
        }
        if source == "std" || source.starts_with("std/") {
            let std_dir = self.std_dir()?;
            let rest = source.strip_prefix("std").unwrap_or("").trim_start_matches('/');
            return module_file(&std_dir.join(rest))
                .ok_or_else(|| format!("the standard library has no module `{}`", source));
        }

        let (package, rest) = source.split_once('/').unwrap_or((source, ""));
        // Prefer the importing package's own `arca.toml` so transitive deps (e.g. `ui` -> `react`)
        // resolve without requiring downstream apps to declare every transitive dep explicitly.
        let (manifest_dir, manifest) = match find_nearest_manifest(importer) {
            Some((d, m)) if m.dependencies.contains_key(package) => (d, m),
            _ => self.package_manifest(importer)?,
        };
        // JS-style single-manifest fallback: allow local project-root paths (e.g. `core/sessions`)
        // when not declared as an external package dependency.
        if !manifest.dependencies.contains_key(package) {
            if let Some(local) = module_file(&manifest_dir.join(source))
                .or_else(|| module_file(&manifest_dir.join("src").join(source)))
            {
                return Ok(local);
            }
        }
        let raw = manifest.dependencies.get(package).ok_or_else(|| {
            format!(
                "`{}` is not a dependency of package `{}`; add it to [dependencies] in {}",
                package,
                manifest.package.name,
                display(&manifest_dir.join("arca.toml"))
            )
        })?;
        let dep_source = PackageManifest::parse_dependency(raw).ok_or_else(|| {
            format!("dependency `{}` has no `path` or `git` source in arca.toml", package)
        })?;
        let root = match &dep_source {
            DependencySource::Arca => {
                let mut found = manifest_dir.join("pkg").join(package);
                let mut cur = Some(manifest_dir.as_path());
                while let Some(d) = cur {
                    let cand = d.join("pkg").join(package);
                    if cand.is_dir() {
                        found = cand;
                        break;
                    }
                    cur = d.parent();
                }
                found
            }
            DependencySource::Path(path) => manifest_dir.join(path),
            DependencySource::Git { tag, .. } => {
                package_cache_dir().join(format!("{}-{}", package, tag.clone().unwrap_or_else(|| "head".to_string())))
            }
        };
        if !root.is_dir() {
            return Err(match dep_source {
                DependencySource::Arca => format!(
                    "first-party Arca package `{}` not found under `pkg/{}`",
                    package, package
                ),
                DependencySource::Path(_) => format!("dependency directory `{}` does not exist", display(&root)),
                DependencySource::Git { .. } => format!(
                    "dependency `{}` has not been fetched into {}",
                    package,
                    display(&root)
                ),
            });
        }
        let base = if rest.is_empty() { root.join("src").join("lib") } else { root.join("src").join(rest) };
        module_file(&base).or_else(|| module_file(&root.join("src").join(package))).ok_or_else(|| {
            format!("dependency `{}` has no module `{}`", package, if rest.is_empty() { "lib" } else { rest })
        })
    }

    pub(crate) fn std_dir(&self) -> Result<PathBuf, String> {
        if let Some(dir) = &self.std_dir {
            return Ok(dir.clone());
        }
        if let Ok(dir) = std::env::var("ARCA_STD_DIR") {
            return Ok(PathBuf::from(dir));
        }
        if let Ok(dir) = std::env::var("ARCA_LIB_DIR") {
            let cand = PathBuf::from(dir).join("std");
            if cand.is_dir() {
                return Ok(cand);
            }
        }
        let dir = PathBuf::from("library/std");
        if dir.is_dir() {
            return Ok(dir);
        }
        if let Ok(exe) = std::env::current_exe().and_then(std::fs::canonicalize) {
            let mut cur = exe.parent();
            while let Some(p) = cur {
                let cand = p.join("library/std");
                if cand.is_dir() {
                    return Ok(cand);
                }
                cur = p.parent();
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            let global_std = PathBuf::from(home).join(".arca/library/std");
            if global_std.is_dir() {
                return Ok(global_std);
            }
        }
        Err("the standard library was not found; set ARCA_STD_DIR to its directory".to_string())
    }

    fn package_manifest(&mut self, file: &Path) -> Result<(PathBuf, PackageManifest), String> {
        if let Some(found) = &self.manifest {
            return Ok((found.0.clone(), found.1.clone()));
        }
        let mut dir = file.parent().map(|p| p.to_path_buf());
        let mut found: Option<(PathBuf, PackageManifest)> = None;
        while let Some(d) = dir {
            if let Ok(m) = PackageManifest::load_from_dir(&d) {
                found = Some((d.clone(), m));
                break;
            }
            dir = d.parent().map(|p| p.to_path_buf());
        }
        if found.is_none() {
            if let Ok(m) = PackageManifest::load_from_dir(".") {
                found = Some((PathBuf::from("."), m));
            }
        }
        let found = found.ok_or_else(|| {
            "this file has no arca.toml, so it has no dependencies to import from".to_string()
        })?;
        self.manifest = Some(found.clone());
        Ok(found)
    }
}

fn find_nearest_manifest(file: &Path) -> Option<(PathBuf, PackageManifest)> {
    let mut dir = file.parent().map(|p| p.to_path_buf());
    while let Some(d) = dir {
        if let Ok(m) = PackageManifest::load_from_dir(&d) {
            return Some((d, m));
        }
        dir = d.parent().map(|p| p.to_path_buf());
    }
    None
}

pub fn package_cache_dir() -> PathBuf {
    std::env::var("HOME")
        .map(|home| PathBuf::from(home).join(".arca").join("pkg"))
        .unwrap_or_else(|_| std::env::temp_dir().join("arca_pkg"))
}

pub(crate) fn absolute(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir().map(|cwd| cwd.join(path)).unwrap_or_else(|_| path.to_path_buf())
        }
    })
}

pub(crate) fn display(path: &Path) -> String {
    path.to_string_lossy().to_string()
}

pub(crate) fn module_file(base: &Path) -> Option<PathBuf> {
    let base_no_ext = base.with_extension("");
    [
        base_no_ext.with_extension("arca"),
        base_no_ext.with_extension("arcax"),
        base.join("index.arca"),
        base.join("index.arcax"),
        base.join("mod.arca"),
        base.join("lib.arca"),
        base.join("src").join("index.arca"),
        base.join("src").join("index.arcax"),
        base.join("src").join("lib.arca"),
        base.join("src").join("lib.arcax"),
        base.to_path_buf(),
    ]
        .into_iter()
        .find(|p| p.is_file())
        .and_then(|p| std::fs::canonicalize(p).ok())
}

pub(crate) fn import_item(item: &str) -> (&str, Option<&str>) {
    match item.split_once(" as ") {
        Some((name, alias)) => (name, Some(alias)),
        None => (item, None),
    }
}

pub(crate) fn declared_name(decl: &Decl) -> Option<String> {
    match decl {
        Decl::Struct { name, .. }
        | Decl::Enum { name, .. }
        | Decl::Capability { name, .. }
        | Decl::Extern { name, .. } => Some(name.clone()),
        Decl::Fn(f) => Some(f.name.clone()),
        Decl::Extend { .. } | Decl::Import { .. } | Decl::Export { .. } => None,
    }
}

pub(crate) fn decl_span(decl: &Decl) -> Span {
    match decl {
        Decl::Struct { span, .. }
        | Decl::Extend { span, .. }
        | Decl::Enum { span, .. }
        | Decl::Capability { span, .. }
        | Decl::Import { span, .. }
        | Decl::Export { span, .. }
        | Decl::Extern { span, .. } => *span,
        Decl::Fn(f) => f.span,
    }
}
