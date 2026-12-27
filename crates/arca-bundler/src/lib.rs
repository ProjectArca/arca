//! Fast zero-`node_modules` JS/TS/JSX bundler & HMR dev server (`arca bundle` / `arca dev`).

pub mod bundle;
pub mod dev_server;
pub mod transform;

pub use bundle::{bundle_entry, BundleFormat, BundleOptions, BundleOutput};
pub use dev_server::serve_dev;
pub use transform::{minify_js, strip_typescript, transform_jsx};

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn test_strip_ts_and_transform_jsx() {
        let tsx = r#"
interface Props { title: string; count: number }
export function Card(title: string, count: number): string {
  const label: string = title as string;
  return <div className="card"><h1>{label}</h1><span>{count}</span></div>;
}
"#;
        let js = transform_jsx(&strip_typescript(tsx), "h");
        assert!(!js.contains("interface Props"));
        assert!(!js.contains(": string"));
        assert!(!js.contains("as string"));
        assert!(js.contains("h(\"div\", { className: \"card\" }"), "got: {js}");
        assert!(js.contains("h(\"h1\", null, label)"), "got: {js}");
    }

    #[test]
    fn test_bundle_multi_file_and_minify() {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("arca_bundler_test_{ts}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("style.css"), "body { color: white; }").unwrap();
        fs::write(dir.join("math.ts"), "export function add(a: number, b: number): number { return a + b; }\n").unwrap();
        fs::write(
            dir.join("main.tsx"),
            "import \"./style.css\"\nimport { add } from \"./math\"\nconst out = add(20, 22);\nconsole.log(\"SUM=\" + out);\n",
        )
        .unwrap();

        let res = bundle_entry(&BundleOptions {
            entry: dir.join("main.tsx"),
            minify: true,
            sourcemap: true,
            format: BundleFormat::Iife,
            jsx_factory: "h".into(),
        })
        .unwrap();

        assert_eq!(res.module_count, 2);
        assert!(res.css.contains("color: white"));
        assert!(res.sourcemap_json.as_deref().unwrap().contains("\"version\":3"));
        assert!(res.js.contains("SUM="));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_single_line_import_preserves_trailing_statement() {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("arca_bundler_sl_{ts}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("mod.ts"), "export function answer(): number { return 42; }\n").unwrap();
        fs::write(
            dir.join("entry.ts"),
            "import { answer } from \"./mod\"; console.log(\"ANS=\" + answer());\n",
        )
        .unwrap();
        let res = bundle_entry(&BundleOptions {
            entry: dir.join("entry.ts"),
            minify: true,
            sourcemap: false,
            format: BundleFormat::Iife,
            jsx_factory: "h".into(),
        })
        .unwrap();
        assert!(res.js.contains("console.log(\"ANS=\"+answer())"), "got: {}", res.js);
        assert!(res.js.contains("__exports.answer=answer"), "got: {}", res.js);
        let _ = fs::remove_dir_all(&dir);
    }
}
