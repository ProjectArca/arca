//! Incremental verdict store (`.arca/store/verdicts.json`) with symbol-level reaching graph.

use crate::toolchain::ARCA_VERSION;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VerdictStore {
    pub version: String,
    pub ok_hashes: HashMap<String, String>,
    /// Per-symbol content hashes (`file::symbol -> hash`).
    #[serde(default)]
    pub symbol_hashes: HashMap<String, String>,
    /// Reverse call graph (`callee -> [callers]`) for reaching-test selection.
    #[serde(default)]
    pub reverse_deps: HashMap<String, Vec<String>>,
}

impl VerdictStore {
    fn store_path() -> PathBuf {
        PathBuf::from(".arca").join("store").join("verdicts.json")
    }

    pub fn load() -> Self {
        let path = Self::store_path();
        if let Ok(txt) = fs::read_to_string(&path) {
            if let Ok(store) = serde_json::from_str::<Self>(&txt) {
                if store.version == ARCA_VERSION {
                    return store;
                }
            }
        }
        Self {
            version: ARCA_VERSION.to_string(),
            ok_hashes: HashMap::new(),
            symbol_hashes: HashMap::new(),
            reverse_deps: HashMap::new(),
        }
    }

    pub fn save(&self) {
        let path = Self::store_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }

    pub fn content_hash(source: &str) -> String {
        let mut h: u64 = 0xcbf29ce484222325;
        for b in source.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        format!("{:016x}", h)
    }

    pub fn is_cached_ok(&self, filepath: &str, source: &str) -> bool {
        let hash = Self::content_hash(source);
        self.ok_hashes.get(filepath).map(|h| h == &hash).unwrap_or(false)
    }

    pub fn record_ok(&mut self, filepath: &str, source: &str) {
        let hash = Self::content_hash(source);
        self.ok_hashes.insert(filepath.to_string(), hash);
    }

    pub fn invalidate(&mut self, filepath: &str) {
        self.ok_hashes.remove(filepath);
    }

    /// Record a call edge `caller -> callee` for reaching-test invalidation.
    #[allow(dead_code)]
    pub fn record_call_edge(&mut self, caller: &str, callee: &str) {
        let callers = self.reverse_deps.entry(callee.to_string()).or_default();
        if !callers.iter().any(|c| c == caller) {
            callers.push(caller.to_string());
        }
    }

    /// Compute the transitive set of symbols/tests reachable from `changed` symbols.
    #[allow(dead_code)]
    pub fn reaching_symbols(&self, changed: &[String]) -> HashSet<String> {
        let mut reached = HashSet::new();
        let mut queue = VecDeque::new();
        for s in changed {
            if reached.insert(s.clone()) {
                queue.push_back(s.clone());
            }
        }
        while let Some(cur) = queue.pop_front() {
            if let Some(callers) = self.reverse_deps.get(&cur) {
                for c in callers {
                    if reached.insert(c.clone()) {
                        queue.push_back(c.clone());
                    }
                }
            }
        }
        reached
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reaching_symbols_computes_transitive_callers() {
        let mut store = VerdictStore::default();
        store.record_call_edge("parse_header", "skip_ws");
        store.record_call_edge("test_http_parse", "parse_header");
        store.record_call_edge("test_unrelated", "math_add");

        let reached = store.reaching_symbols(&["skip_ws".to_string()]);
        assert!(reached.contains("skip_ws"));
        assert!(reached.contains("parse_header"));
        assert!(reached.contains("test_http_parse"));
        assert!(!reached.contains("test_unrelated"));
    }
}
