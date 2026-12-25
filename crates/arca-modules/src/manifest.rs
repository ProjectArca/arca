//! `arca.toml` (and legacy `Arca.toml`) package manifest definition and lightweight zero-dependency parser.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackageMetadata {
    pub name: String,
    pub version: String,
    pub arca: Option<String>,
    pub edition: String,
    #[serde(default)]
    pub entry: Option<String>,
    #[serde(default)]
    pub caps: Option<Vec<String>>,
    #[serde(default)]
    pub test_caps: Option<Vec<String>>,
    #[serde(default)]
    pub allow_ffi: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct CSourcesConfig {
    pub files: Vec<String>,
    pub include_dirs: Vec<String>,
    pub flags: Vec<String>,
    #[serde(default)]
    pub files_macos: Vec<String>,
    #[serde(default)]
    pub files_linux: Vec<String>,
    #[serde(default)]
    pub files_windows: Vec<String>,
    #[serde(default)]
    pub flags_macos: Vec<String>,
    #[serde(default)]
    pub flags_linux: Vec<String>,
    #[serde(default)]
    pub flags_windows: Vec<String>,
}

impl CSourcesConfig {
    /// Resolve common + host OS-specific `[c_sources]` files and flags.
    pub fn for_host(&self) -> Self {
        let os = if cfg!(target_os = "macos") {
            "macos"
        } else if cfg!(target_os = "windows") {
            "windows"
        } else {
            "linux"
        };
        self.for_os(os)
    }

    /// Resolve common + target OS-specific `[c_sources]` files and flags (`macos`, `linux`, `windows`).
    pub fn for_os(&self, os: &str) -> Self {
        let mut files = self.files.clone();
        let mut flags = self.flags.clone();
        match os {
            "macos" => {
                files.extend(self.files_macos.iter().cloned());
                flags.extend(self.flags_macos.iter().cloned());
            }
            "windows" => {
                files.extend(self.files_windows.iter().cloned());
                flags.extend(self.flags_windows.iter().cloned());
            }
            _ => {
                files.extend(self.files_linux.iter().cloned());
                flags.extend(self.flags_linux.iter().cloned());
            }
        }
        Self {
            files,
            include_dirs: self.include_dirs.clone(),
            flags,
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LanguageConfig {
    pub version: String,
    pub capabilities: Vec<String>,
}

/// How a dependency is obtained.
#[derive(Debug, Clone, PartialEq)]
pub enum DependencySource {
    /// A first-party package bundled in the Arca monorepo (`pkg/<name>`).
    Arca,
    /// A directory on this machine, relative to the manifest that declares it.
    Path(String),
    /// A git repository, optionally at a tag or branch.
    Git { url: String, tag: Option<String> },
}

/// Transitive capability grant in `arca.toml` (`[[grant]]`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ManifestGrant {
    pub via: Vec<String>,
    pub caps: Vec<String>,
    #[serde(default)]
    pub allow_ffi: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackageManifest {
    pub package: PackageMetadata,
    pub language: LanguageConfig,
    pub dependencies: HashMap<String, String>,
    #[serde(default)]
    pub test_dependencies: HashMap<String, String>,
    #[serde(default)]
    pub grants: Vec<ManifestGrant>,
    pub c_sources: Option<CSourcesConfig>,
    pub workspace: Option<Vec<String>>,
}

fn parse_string_array(raw: &str) -> Vec<String> {
    let inner = raw.trim().trim_start_matches('[').trim_end_matches(']');
    inner
        .split(',')
        .map(|s| s.trim().trim_matches('"').trim_matches('\'').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

impl PackageManifest {
    pub fn parse<S: AsRef<str>>(content: S) -> Result<Self, String> {
        let mut name = String::new();
        let mut version = "0.2027.01".to_string();
        let mut arca: Option<String> = None;
        let mut edition = "2026".to_string();
        let mut entry: Option<String> = None;
        let mut caps: Option<Vec<String>> = None;
        let mut test_caps: Option<Vec<String>> = None;
        let mut allow_ffi = false;
        let mut dependencies = HashMap::new();
        let mut test_dependencies = HashMap::new();
        let mut grants: Vec<ManifestGrant> = Vec::new();
        let mut c_sources: Option<CSourcesConfig> = None;
        let mut workspace: Option<Vec<String>> = None;

        let mut lang_version = "1.0".to_string();
        let capabilities = vec!["ffi".to_string(), "comptime".to_string(), "actors".to_string()];

        let mut current_section = "";

        for line in content.as_ref().lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }

            if trimmed == "[[grant]]" {
                current_section = "grant";
                grants.push(ManifestGrant::default());
                continue;
            }

            if trimmed.starts_with('[') && trimmed.ends_with(']') {
                current_section = &trimmed[1..trimmed.len() - 1];
                continue;
            }

            if let Some((key, val)) = trimmed.split_once('=') {
                let k = key.trim();
                let v = val.trim().trim_matches('"').trim_matches('\'');

                match current_section {
                    "package" => match k {
                        "name" => name = v.to_string(),
                        "version" => version = v.to_string(),
                        "arca" => arca = Some(v.to_string()),
                        "edition" => edition = v.to_string(),
                        "entry" => entry = Some(v.to_string()),
                        "caps" => caps = Some(parse_string_array(val)),
                        "test_caps" => test_caps = Some(parse_string_array(val)),
                        "allow_ffi" => allow_ffi = v == "true",
                        _ => {}
                    },
                    "language" => match k {
                        "version" => lang_version = v.to_string(),
                        _ => {}
                    },
                    "dependencies" => {
                        dependencies.insert(k.to_string(), val.trim().trim_matches('"').trim_matches('\'').to_string());
                    }
                    "test_dependencies" | "dev-dependencies" => {
                        test_dependencies.insert(k.to_string(), val.trim().trim_matches('"').trim_matches('\'').to_string());
                    }
                    "grant" => {
                        if let Some(g) = grants.last_mut() {
                            match k {
                                "via" => g.via = parse_string_array(val),
                                "caps" => g.caps = parse_string_array(val),
                                "allow_ffi" => g.allow_ffi = v == "true",
                                _ => {}
                            }
                        }
                    }
                    "c_sources" => {
                        let cs = c_sources.get_or_insert_with(CSourcesConfig::default);
                        match k {
                            "files" => cs.files = parse_string_array(val),
                            "files_macos" => cs.files_macos = parse_string_array(val),
                            "files_linux" => cs.files_linux = parse_string_array(val),
                            "files_windows" => cs.files_windows = parse_string_array(val),
                            "include_dirs" => cs.include_dirs = parse_string_array(val),
                            "flags" => cs.flags = parse_string_array(val),
                            "flags_macos" => cs.flags_macos = parse_string_array(val),
                            "flags_linux" => cs.flags_linux = parse_string_array(val),
                            "flags_windows" => cs.flags_windows = parse_string_array(val),
                            _ => {}
                        }
                    }
                    "workspace" => match k {
                        "members" => {
                            workspace = Some(parse_string_array(val));
                        }
                        _ => {}
                    }
                    _ => {}
                }
             }
         }

        if name.is_empty() {
            return Err("Missing required field 'name' in [package] section of arca.toml".to_string());
        }

        Ok(Self {
            package: PackageMetadata {
                name,
                version,
                arca,
                edition,
                entry,
                caps,
                test_caps,
                allow_ffi,
            },
            language: LanguageConfig {
                version: lang_version,
                capabilities,
            },
            dependencies,
            test_dependencies,
            grants,
            c_sources,
            workspace,
        })
    }

    pub fn parse_git_dependency(raw: &str) -> Option<(String, Option<String>)> {
        match Self::parse_dependency(raw)? {
            DependencySource::Git { url, tag } => Some((url, tag)),
            DependencySource::Path(_) | DependencySource::Arca => None,
        }
    }

    /// Parse `caps = [...]` and `allow_ffi = true` from an inline dependency table.
    pub fn parse_dependency_caps(raw: &str) -> (Vec<String>, bool) {
        let trimmed = raw.trim();
        if !trimmed.starts_with('{') {
            return (Vec::new(), false);
        }
        let inner = trimmed.trim_start_matches('{').trim_end_matches('}');
        let mut caps = Vec::new();
        let mut allow_ffi = false;
        if let Some(idx) = inner.find("caps") {
            let rest = &inner[idx..];
            if let (Some(lb), Some(rb)) = (rest.find('['), rest.find(']')) {
                caps = parse_string_array(&rest[lb..=rb]);
            }
        }
        if inner.contains("allow_ffi") && inner.contains("true") {
            allow_ffi = true;
        }
        (caps, allow_ffi)
    }

    /// The source of a `[dependencies]` entry:
    ///
    /// * `csv = { source = "arca" }` — first-party monorepo package under `pkg/<name>`
    /// * `arca-web = { path = "../libs/arca-web" }` — a directory on this machine
    /// * `arca-sqlite = { git = "https://...", branch = "main" }` — a git repository
    ///   at a tag or branch (`tag` / `branch` mean the same thing here)
    ///
    /// `None` for anything else (a bare version string has no source yet).
    pub fn parse_dependency(raw: &str) -> Option<DependencySource> {
        let trimmed = raw.trim();
        if !trimmed.starts_with('{') {
            return None;
        }
        let inner = trimmed.trim_start_matches('{').trim_end_matches('}');
        let mut git_url: Option<String> = None;
        let mut tag: Option<String> = None;
        let mut path: Option<String> = None;
        let mut is_arca = false;
        for part in inner.split(',') {
            if let Some((k, v)) = part.split_once('=') {
                let key = k.trim();
                let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
                match key {
                    "source" if val == "arca" => is_arca = true,
                    "git" => git_url = Some(val),
                    "tag" | "branch" | "rev" => tag = Some(val),
                    "path" => path = Some(val),
                    _ => {}
                }
            }
        }
        if is_arca {
            return Some(DependencySource::Arca);
        }
        if let Some(p) = path {
            return Some(DependencySource::Path(p));
        }
        git_url.map(|url| DependencySource::Git { url, tag })
    }

    pub fn load_from_dir<P: AsRef<Path>>(dir: P) -> Result<Self, String> {
        let lower_path = dir.as_ref().join("arca.toml");
        let legacy_path = dir.as_ref().join("Arca.toml");
        let manifest_path = if lower_path.exists() {
            lower_path
        } else if legacy_path.exists() {
            legacy_path
        } else {
            return Err(format!(
                "Manifest file arca.toml (or Arca.toml) not found in directory '{}'",
                dir.as_ref().display()
            ));
        };

        let content = fs::read_to_string(&manifest_path)
            .map_err(|e| format!("Failed to read '{}': {}", manifest_path.display(), e))?;
        Self::parse(content)
    }

    pub fn generate_default(name: &str) -> String {
        format!(
            r#"[package]
name = "{}"
version = "0.2026.12"
arca = "0.2026.12"
edition = "2026"

[language]
version = "1.0"
capabilities = ["ffi", "comptime", "actors", "simd"]

[dependencies]
"#,
            name
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_arca_toml_with_c_sources_and_git_deps() {
        let toml = r#"
[package]
name = "my-ai-router"
version = "0.2026.12"
arca = "0.2026.12"
edition = "2026"

[dependencies]
arca-web = { git = "https://github.com/Haslab-dev/arca-web", tag = "0.2026.12" }

[c_sources]
files = ["vendor/sqlite3.c"]
include_dirs = ["vendor/include"]
flags = ["-DSQLITE_THREADSAFE=1", "-O2"]
"#;
        let m = PackageManifest::parse(toml).unwrap();
        assert_eq!(m.package.name, "my-ai-router");
        assert_eq!(m.package.version, "0.2026.12");
        assert_eq!(m.package.arca.as_deref(), Some("0.2026.12"));
        assert!(m.dependencies.contains_key("arca-web"));
        let cs = m.c_sources.expect("expected c_sources");
        assert_eq!(cs.files, vec!["vendor/sqlite3.c"]);
        assert_eq!(cs.include_dirs, vec!["vendor/include"]);
        assert_eq!(cs.flags, vec!["-DSQLITE_THREADSAFE=1", "-O2"]);
    }

    #[test]
    fn test_os_conditional_c_sources_resolution() {
        let toml = r#"
[package]
name = "arca-desk"
version = "0.2026.12"

[c_sources]
files = ["csrc/desk_ipc.c"]
files_macos = ["csrc/desk_macos.m"]
files_linux = ["csrc/desk_linux.c"]
files_windows = ["csrc/desk_win.c"]
flags_macos = ["-framework", "WebKit"]
flags_linux = ["-ldl"]
flags_windows = ["-lole32"]
"#;
        let m = PackageManifest::parse(toml).unwrap();
        let cs = m.c_sources.expect("expected c_sources");
        let mac = cs.for_os("macos");
        assert_eq!(mac.files, vec!["csrc/desk_ipc.c", "csrc/desk_macos.m"]);
        assert_eq!(mac.flags, vec!["-framework", "WebKit"]);
        let lin = cs.for_os("linux");
        assert_eq!(lin.files, vec!["csrc/desk_ipc.c", "csrc/desk_linux.c"]);
        assert_eq!(lin.flags, vec!["-ldl"]);
        let win = cs.for_os("windows");
        assert_eq!(win.files, vec!["csrc/desk_ipc.c", "csrc/desk_win.c"]);
        assert_eq!(win.flags, vec!["-lole32"]);
    }
}
