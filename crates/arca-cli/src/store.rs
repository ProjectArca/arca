//! Incremental verdict store (`.arca/store/verdicts.json`) for sub-second `arca check`.

use crate::toolchain::ARCA_VERSION;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VerdictStore {
    pub version: String,
    pub ok_hashes: HashMap<String, String>,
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
        // Fast deterministic 64-bit FNV-1a hash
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
}
