use arca_modules::ModuleLoader;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_project(name: &str) -> PathBuf {
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("arca_v2_mod_{}_{}", name, ts));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn single_manifest_supports_at_root_index_arca_and_barrel_reexports() {
    let root = temp_project("barrel");
    fs::write(
        root.join("arca.toml"),
        "[package]\nname = \"demo_app\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("core/math")).unwrap();
    fs::create_dir_all(root.join("app")).unwrap();

    fs::write(
        root.join("core/math/ops.arca"),
        "export fn add(a: i64, b: i64) -> i64 { return a + b }\nexport fn mul(a: i64, b: i64) -> i64 { return a * b }\n",
    )
    .unwrap();
    fs::write(
        root.join("core/math/index.arca"),
        "export { add as sum } from \"./ops\"\nexport * from \"./ops\"\n",
    )
    .unwrap();
    fs::write(
        root.join("app/main.arca"),
        "import { sum, mul } from \"@/core/math\"\nfn main() -> i64 { return sum(2, mul(3, 4)) }\n",
    )
    .unwrap();

    let mut loader = ModuleLoader::new();
    let loaded = loader.load(&root.join("app/main.arca")).expect("should load single-manifest project");
    assert!(loaded.hir.functions.contains_key("main"));
    assert!(loaded.hir.functions.keys().any(|k| k.ends_with("_add")));
    assert!(loaded.hir.functions.keys().any(|k| k.ends_with("_mul")));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn single_manifest_supports_js_star_as_namespace_and_local_folder_fallback() {
    let root = temp_project("star_as");
    fs::write(
        root.join("arca.toml"),
        "[package]\nname = \"ns_app\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("src/utils")).unwrap();
    fs::write(
        root.join("src/utils/index.arca"),
        "export fn double(x: i64) -> i64 { return x * 2 }\n",
    )
    .unwrap();
    fs::write(
        root.join("src/main.arca"),
        "import * as u from \"utils\"\nfn main() -> i64 { return u.double(21) }\n",
    )
    .unwrap();

    let mut loader = ModuleLoader::new();
    let loaded = loader.load(&root.join("src/main.arca")).expect("should resolve import * as from local folder");
    assert!(loaded.hir.functions.contains_key("u.double"));

    let _ = fs::remove_dir_all(&root);
}
