//! Host capability model and transitive package capability graph verifier.
//!
//! Mirrors Blood's compile-time supply-chain capability model:
//! - Packages declare `caps` (`[]` = pure / sans-I/O).
//! - Direct dependencies must be explicitly granted any host caps or FFI they require.
//! - Transitive dependencies requiring host caps or FFI must be explicitly approved via `[[grant]]`.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;

/// Canonical host capabilities that a package can request or be granted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum HostCap {
    Fs,
    Net,
    Process,
    Env,
    Stdio,
    Tty,
    Ui,
    Clipboard,
    Audio,
    Clock,
    Random,
    Db,
    Scheduler,
    Ffi,
}

impl HostCap {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
            "fs" => Some(Self::Fs),
            "net" => Some(Self::Net),
            "process" => Some(Self::Process),
            "env" => Some(Self::Env),
            "stdio" => Some(Self::Stdio),
            "tty" => Some(Self::Tty),
            "ui" => Some(Self::Ui),
            "clipboard" => Some(Self::Clipboard),
            "audio" => Some(Self::Audio),
            "clock" => Some(Self::Clock),
            "random" => Some(Self::Random),
            "db" => Some(Self::Db),
            "scheduler" => Some(Self::Scheduler),
            "ffi" => Some(Self::Ffi),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Fs => "Fs",
            Self::Net => "Net",
            Self::Process => "Process",
            Self::Env => "Env",
            Self::Stdio => "Stdio",
            Self::Tty => "Tty",
            Self::Ui => "Ui",
            Self::Clipboard => "Clipboard",
            Self::Audio => "Audio",
            Self::Clock => "Clock",
            Self::Random => "Random",
            Self::Db => "Db",
            Self::Scheduler => "Scheduler",
            Self::Ffi => "Ffi",
        }
    }

    pub fn all() -> Vec<Self> {
        vec![
            Self::Fs,
            Self::Net,
            Self::Process,
            Self::Env,
            Self::Stdio,
            Self::Tty,
            Self::Ui,
            Self::Clipboard,
            Self::Audio,
            Self::Clock,
            Self::Random,
            Self::Db,
            Self::Scheduler,
            Self::Ffi,
        ]
    }
}

impl fmt::Display for HostCap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Direct dependency capability allowance declared in a package manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DepCapSpec {
    pub name: String,
    pub caps: Vec<HostCap>,
    pub allow_ffi: bool,
}

/// Transitive capability grant declared in the root package or workspace manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityGrant {
    pub via: Vec<String>,
    pub caps: Vec<HostCap>,
    pub allow_ffi: bool,
}

/// A node in the package capability graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageCapNode {
    pub name: String,
    /// `None` = unrestricted (legacy/unannotated); `Some(vec![])` = pure / sans-I/O.
    pub declared_caps: Option<Vec<HostCap>>,
    pub uses_ffi: bool,
    pub deps: Vec<DepCapSpec>,
    pub grants: Vec<CapabilityGrant>,
}

/// A structured capability audit violation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapViolation {
    pub code: String,
    pub package: String,
    pub via: Vec<String>,
    pub missing_caps: Vec<HostCap>,
    pub missing_ffi: bool,
    pub message: String,
    pub suggestion: String,
}

/// Verifies that every direct and transitive dependency's host capabilities and FFI usage
/// are explicitly authorized by the root package's `caps`, `deps`, and `grants`.
pub struct CapabilityGraph;

impl CapabilityGraph {
    pub fn verify(
        root_name: &str,
        nodes: &HashMap<String, PackageCapNode>,
    ) -> Result<(), Vec<CapViolation>> {
        let root = match nodes.get(root_name) {
            Some(r) => r,
            None => return Ok(()),
        };

        let root_allowed: BTreeSet<HostCap> = match &root.declared_caps {
            Some(c) => c.iter().copied().collect(),
            None => HostCap::all().into_iter().collect(),
        };

        let mut violations = Vec::new();
        let mut visited = HashSet::new();
        visited.insert(root_name.to_string());

        for dep in &root.deps {
            if let Some(dep_node) = nodes.get(&dep.name) {
                let dep_needed: BTreeSet<HostCap> = dep_node
                    .declared_caps
                    .clone()
                    .unwrap_or_default()
                    .into_iter()
                    .collect();
                let dep_granted: BTreeSet<HostCap> = dep.caps.iter().copied().collect();

                // 1. Check direct dep caps against DepCapSpec and root's own caps.
                let missing_caps: Vec<HostCap> = dep_needed
                    .iter()
                    .copied()
                    .filter(|c| !dep_granted.contains(c) || !root_allowed.contains(c))
                    .collect();
                let missing_ffi = dep_node.uses_ffi && !dep.allow_ffi;

                if !missing_caps.is_empty() || missing_ffi {
                    let cap_list = missing_caps
                        .iter()
                        .map(|c| format!("\"{}\"", c.as_str()))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let code = if missing_ffi && missing_caps.is_empty() {
                        "E0903"
                    } else {
                        "E0901"
                    };
                    violations.push(CapViolation {
                        code: code.to_string(),
                        package: dep.name.clone(),
                        via: vec![dep.name.clone()],
                        missing_caps: missing_caps.clone(),
                        missing_ffi,
                        message: format!(
                            "Direct dependency '{}' requires ungranted capabilities (caps: [{}], ffi: {})",
                            dep.name,
                            missing_caps.iter().map(|c| c.as_str()).collect::<Vec<_>>().join(", "),
                            missing_ffi
                        ),
                        suggestion: format!(
                            "{} = {{ source = \"arca\", caps = [{}]{} }}",
                            dep.name,
                            cap_list,
                            if missing_ffi { ", allow_ffi = true" } else { "" }
                        ),
                    });
                }

                // 2. Walk transitive dependencies.
                let mut chain = vec![dep.name.clone()];
                Self::walk_transitive(
                    root,
                    &root_allowed,
                    dep_node,
                    nodes,
                    &mut chain,
                    &mut visited,
                    &mut violations,
                );
            }
        }

        if violations.is_empty() {
            Ok(())
        } else {
            Err(violations)
        }
    }

    fn walk_transitive(
        root: &PackageCapNode,
        root_allowed: &BTreeSet<HostCap>,
        current: &PackageCapNode,
        nodes: &HashMap<String, PackageCapNode>,
        chain: &mut Vec<String>,
        visited: &mut HashSet<String>,
        violations: &mut Vec<CapViolation>,
    ) {
        for sub_dep in &current.deps {
            if !visited.insert(format!("{}->{}", current.name, sub_dep.name)) {
                continue;
            }
            if let Some(sub_node) = nodes.get(&sub_dep.name) {
                chain.push(sub_dep.name.clone());

                let needed: BTreeSet<HostCap> = sub_node
                    .declared_caps
                    .clone()
                    .unwrap_or_default()
                    .into_iter()
                    .collect();

                if !needed.is_empty() || sub_node.uses_ffi {
                    // Find matching grant in root for this exact `via` chain or target.
                    let matching_grant = root
                        .grants
                        .iter()
                        .find(|g| g.via == *chain || g.via.last() == Some(&sub_dep.name));

                    let granted_caps: BTreeSet<HostCap> = matching_grant
                        .map(|g| g.caps.iter().copied().collect())
                        .unwrap_or_default();
                    let granted_ffi = matching_grant.map(|g| g.allow_ffi).unwrap_or(false);

                    let missing_caps: Vec<HostCap> = needed
                        .iter()
                        .copied()
                        .filter(|c| !granted_caps.contains(c) || !root_allowed.contains(c))
                        .collect();
                    let missing_ffi = sub_node.uses_ffi && !granted_ffi;

                    if !missing_caps.is_empty() || missing_ffi {
                        let via_str = chain
                            .iter()
                            .map(|s| format!("\"{}\"", s))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let cap_str = missing_caps
                            .iter()
                            .map(|c| format!("\"{}\"", c.as_str()))
                            .collect::<Vec<_>>()
                            .join(", ");
                        let code = if missing_ffi && missing_caps.is_empty() {
                            "E0903"
                        } else {
                            "E0902"
                        };
                        violations.push(CapViolation {
                            code: code.to_string(),
                            package: sub_dep.name.clone(),
                            via: chain.clone(),
                            missing_caps: missing_caps.clone(),
                            missing_ffi,
                            message: format!(
                                "Transitive dependency '{}' (via {}) requires ungranted capabilities",
                                sub_dep.name,
                                chain.join(" -> ")
                            ),
                            suggestion: format!(
                                "[[grant]]\nvia = [{}]\ncaps = [{}]{}",
                                via_str,
                                cap_str,
                                if missing_ffi { "\nallow_ffi = true" } else { "" }
                            ),
                        });
                    }
                }

                Self::walk_transitive(
                    root,
                    root_allowed,
                    sub_node,
                    nodes,
                    chain,
                    visited,
                    violations,
                );
                chain.pop();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_sans_io_dep_requires_no_grants() {
        let mut nodes = HashMap::new();
        nodes.insert(
            "app".into(),
            PackageCapNode {
                name: "app".into(),
                declared_caps: Some(vec![]),
                uses_ffi: false,
                deps: vec![DepCapSpec {
                    name: "mcp".into(),
                    caps: vec![],
                    allow_ffi: false,
                }],
                grants: vec![],
            },
        );
        nodes.insert(
            "mcp".into(),
            PackageCapNode {
                name: "mcp".into(),
                declared_caps: Some(vec![]),
                uses_ffi: false,
                deps: vec![],
                grants: vec![],
            },
        );
        assert!(CapabilityGraph::verify("app", &nodes).is_ok());
    }

    #[test]
    fn ungranted_transitive_cap_is_rejected_with_suggestion() {
        let mut nodes = HashMap::new();
        nodes.insert(
            "app".into(),
            PackageCapNode {
                name: "app".into(),
                declared_caps: Some(vec![HostCap::Net, HostCap::Fs]),
                uses_ffi: false,
                deps: vec![DepCapSpec {
                    name: "http".into(),
                    caps: vec![HostCap::Net],
                    allow_ffi: false,
                }],
                grants: vec![],
            },
        );
        nodes.insert(
            "http".into(),
            PackageCapNode {
                name: "http".into(),
                declared_caps: Some(vec![HostCap::Net]),
                uses_ffi: false,
                deps: vec![DepCapSpec {
                    name: "tls".into(),
                    caps: vec![HostCap::Fs],
                    allow_ffi: false,
                }],
                grants: vec![],
            },
        );
        nodes.insert(
            "tls".into(),
            PackageCapNode {
                name: "tls".into(),
                declared_caps: Some(vec![HostCap::Fs]),
                uses_ffi: false,
                deps: vec![],
                grants: vec![],
            },
        );

        let err = CapabilityGraph::verify("app", &nodes).unwrap_err();
        assert_eq!(err.len(), 1);
        assert_eq!(err[0].code, "E0902");
        assert_eq!(err[0].package, "tls");
        assert_eq!(err[0].via, vec!["http", "tls"]);
        assert!(err[0].suggestion.contains("[[grant]]"));

        // Now add the grant and verify it passes.
        nodes.get_mut("app").unwrap().grants.push(CapabilityGrant {
            via: vec!["http".into(), "tls".into()],
            caps: vec![HostCap::Fs],
            allow_ffi: false,
        });
        assert!(CapabilityGraph::verify("app", &nodes).is_ok());
    }
}
