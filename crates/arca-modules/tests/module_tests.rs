use arca_modules::PackageManifest;
use std::fs;

#[test]
fn test_package_manifest_parsing() {
    let toml_str = r#"
[package]
name = "my-arca-app"
version = "0.1.0"
edition = "2026"

[dependencies]
http = "1.0"
"#;
    let manifest = PackageManifest::parse(toml_str).unwrap();
    assert_eq!(manifest.package.name, "my-arca-app");
    assert_eq!(manifest.package.version, "0.1.0");
    assert_eq!(manifest.package.edition, "2026");
    assert_eq!(manifest.dependencies.get("http"), Some(&"1.0".to_string()));
}

mod loader {
    use arca_modules::{LoadError, ModuleLoader, PackageManifest};
    use std::fs;
    use std::path::{Path, PathBuf};

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("arca_loader_{}_{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(dir: &Path, rel: &str, contents: &str) -> PathBuf {
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
        path
    }

    fn messages(errors: &[LoadError]) -> Vec<String> {
        errors.iter().map(|e| e.diagnostic.message.clone()).collect()
    }

    /// The names in the merged program that came from `name`: `name` itself
    /// in the entry file, and the prefixed form in an imported module.
    fn merged_names(program: &arca_modules::LoadedProgram, name: &str) -> Vec<String> {
        let tail = format!("_{}", name);
        let mut names: Vec<String> = program
            .hir
            .functions
            .keys()
            .filter(|k| k.as_str() == name || (k.starts_with("arca_m") && k.ends_with(&tail)))
            .cloned()
            .collect();
        names.sort();
        names
    }

    #[test]
    fn named_imports_merge_the_module_and_check_exports() {
        let dir = scratch("named");
        write(&dir, "util.arca", "export fn add(a: i64, b: i64) -> i64 {\n    a + b\n}\nfn hidden() -> i64 {\n    1\n}\n");
        let main = write(&dir, "main.arca", "import { add } from \"./util\"\nfn main() {\n    println(add(2, 3))\n}\n");
        let program = ModuleLoader::new().load(&main).unwrap();
        // A function of an imported module keeps its name only behind the
        // prefix of that module; the entry file keeps plain names.
        let names = merged_names(&program, "add");
        assert_eq!(names.len(), 1, "{:?}", names);
        assert!(names[0].starts_with("arca_m1_add"));
        assert!(program.hir.functions.contains_key("main"));
        // The call in the entry file names the prefixed function.
        let main_src = format!("{:?}", program.hir.functions["main"].body);
        assert!(main_src.contains(&format!("VarRef(\"{}\")", names[0])), "{}", main_src);
        assert_eq!(program.files.len(), 2, "dependencies and the entry point");
        assert_eq!(program.files.last().unwrap(), &main.canonicalize().unwrap());

        let bad = write(&dir, "bad.arca", "import { hidden } from \"./util\"\nfn main() {\n    println(1)\n}\n");
        let errors = ModuleLoader::new().load(&bad).unwrap_err();
        assert_eq!(
            messages(&errors),
            vec!["`hidden` is not exported by `util.arca`; declare it with `export`".replace("util.arca", &dir.join("util.arca").canonicalize().unwrap().display().to_string())]
        );

        let missing = write(&dir, "missing.arca", "import { nope } from \"./util\"\nfn main() {\n    println(1)\n}\n");
        let errors = ModuleLoader::new().load(&missing).unwrap_err();
        assert!(messages(&errors)[0].contains("does not define `nope`"), "{:?}", messages(&errors));
    }

    #[test]
    fn a_module_that_exports_nothing_exposes_everything() {
        let dir = scratch("legacy");
        write(&dir, "legacy.arca", "fn old() -> i64 {\n    7\n}\n");
        let main = write(&dir, "main.arca", "import { old } from \"./legacy\"\nfn main() {\n    println(old())\n}\n");
        assert!(ModuleLoader::new().load(&main).is_ok());
    }

    #[test]
    fn an_import_of_a_missing_module_is_an_error() {
        let dir = scratch("missing_module");
        let main = write(&dir, "main.arca", "import { add } from \"./nope\"\nfn main() {\n    println(1)\n}\n");
        let errors = ModuleLoader::new().load(&main).unwrap_err();
        assert!(messages(&errors)[0].contains("no module './nope'"), "{:?}", messages(&errors));
    }

    #[test]
    fn a_namespace_import_puts_the_module_under_a_prefix() {
        let dir = scratch("namespace");
        write(&dir, "util.arca", "fn add(a: i64, b: i64) -> i64 {\n    a + b\n}\nfn twice(n: i64) -> i64 {\n    add(n, n)\n}\nstruct Point {\n    x: i64\n}\nfn origin() -> Point {\n    Point { x: 0 }\n}\n");
        let main = write(&dir, "main.arca", "import util from \"./util\"\nfn main() {\n    println(util.twice(4))\n}\n");
        let program = ModuleLoader::new().load(&main).unwrap();
        let names: Vec<&String> = program.hir.functions.keys().collect();
        assert!(names.contains(&&"util.twice".to_string()), "{:?}", names);
        assert!(!names.contains(&&"twice".to_string()), "the module is only visible through its namespace: {:?}", names);
        assert!(program.hir.structs.contains_key("util.Point"));
        // Inside the module, `add` and `Point` resolve to the prefixed names.
        let twice = &program.hir.functions["util.twice"];
        let twice_src = format!("{:?}", twice.body);
        assert!(twice_src.contains("VarRef(\"util.add\")"), "{}", twice_src);
        let origin = &program.hir.functions["util.origin"];
        let origin_src = format!("{:?}", origin.return_type);
        assert!(origin_src.contains("\"util.Point\""), "{}", origin_src);
    }

    #[test]
    fn two_modules_can_each_define_the_same_name() {
        let dir = scratch("same_name");
        write(&dir, "a.arca", "export fn shared() -> i64 {\n    1\n}\n");
        write(&dir, "b.arca", "export fn shared() -> i64 {\n    2\n}\n");
        let main = write(
            &dir,
            "main.arca",
            "import { shared } from \"./a\"\nimport \"./b\"\nfn main() {\n    println(shared())\n}\n",
        );
        let program = ModuleLoader::new().load(&main).unwrap();
        // Both functions are in the program, under different names, and the
        // call uses the one that was chosen by name.
        let names = merged_names(&program, "shared");
        assert_eq!(names.len(), 2, "{:?}", names);
        let main_src = format!("{:?}", program.hir.functions["main"].body);
        assert!(main_src.contains("arca_m1_shared"), "{}", main_src);
        let a = &program.hir.functions["arca_m1_shared"];
        let b = &program.hir.functions["arca_m2_shared"];
        assert_ne!(format!("{:?}", a.body), format!("{:?}", b.body));
    }

    #[test]
    fn the_same_name_from_two_imports_is_an_error() {
        let dir = scratch("ambiguous");
        write(&dir, "a.arca", "fn shared() -> i64 {\n    1\n}\n");
        write(&dir, "b.arca", "fn shared() -> i64 {\n    2\n}\n");
        // Both modules export nothing, so each brings `shared` into the entry.
        let main = write(&dir, "main.arca", "import \"./a\"\nimport \"./b\"\nfn main() {\n    println(1)\n}\n");
        let errors = ModuleLoader::new().load(&main).unwrap_err();
        assert!(messages(&errors)[0].contains("`shared` is provided by both"), "{:?}", messages(&errors));

        // Naming the one to use resolves it.
        let chosen = write(&dir, "chosen.arca", "import { shared } from \"./a\"\nimport \"./b\"\nfn main() {\n    println(shared())\n}\n");
        assert!(ModuleLoader::new().load(&chosen).is_ok());
    }

    #[test]
    fn an_imported_name_cannot_also_be_declared_by_the_importer() {
        let dir = scratch("import_and_declare");
        write(&dir, "util.arca", "export fn add(a: i64, b: i64) -> i64 {\n    a + b\n}\n");
        let main = write(&dir, "main.arca", "import { add } from \"./util\"\nfn add(a: i64) -> i64 {\n    a\n}\nfn main() {\n    println(1)\n}\n");
        let errors = ModuleLoader::new().load(&main).unwrap_err();
        assert!(messages(&errors)[0].contains("`add` is imported from"), "{:?}", messages(&errors));
        assert!(messages(&errors)[0].contains("also declared in this file"), "{:?}", messages(&errors));
    }

    #[test]
    fn an_import_alias_gives_the_name_another_name_in_the_importer() {
        let dir = scratch("alias");
        write(&dir, "a.arca", "export fn get() -> i64 {\n    1\n}\n");
        write(&dir, "b.arca", "export fn get() -> i64 {\n    2\n}\n");
        // Two modules export `get`; each is used here under its own name.
        let main = write(
            &dir,
            "main.arca",
            "import { get as first } from \"./a\"\nimport { get } from \"./b\"\nfn main() {\n    println(first() + get())\n}\n",
        );
        let program = ModuleLoader::new().load(&main).unwrap();
        let main_src = format!("{:?}", program.hir.functions["main"].body);
        assert!(main_src.contains("arca_m1_get"), "{}", main_src);
        assert!(main_src.contains("arca_m2_get"), "{}", main_src);
        assert!(!main_src.contains("first"), "the alias itself is not a function name: {}", main_src);
    }

    #[test]
    fn an_alias_must_name_a_real_item() {
        let dir = scratch("alias_missing");
        write(&dir, "a.arca", "export fn get() -> i64 {\n    1\n}\n");
        let main = write(&dir, "main.arca", "import { nope as other } from \"./a\"\nfn main() {\n    println(1)\n}\n");
        let errors = ModuleLoader::new().load(&main).unwrap_err();
        assert!(messages(&errors)[0].contains("does not define `nope`"), "{:?}", messages(&errors));
    }

    #[test]
    fn a_local_that_shares_its_name_with_a_function_stays_a_local() {
        let dir = scratch("shadowing");
        // `sub` is a parameter of `contains` and the name of a function.
        write(
            &dir,
            "str.arca",
            "extern fn arca_str_contains(s: string, sub: string) -> i32\nexport fn contains(s: string, sub: string) -> i32 {\n    arca_str_contains(s, sub)\n}\nexport fn sub(s: string, a: i64, b: i64) -> string {\n    s\n}\n",
        );
        let main = write(&dir, "main.arca", "import { contains } from \"./str\"\nfn main() {\n    println(contains(\"a\", \"b\"))\n}\n");
        let program = ModuleLoader::new().load(&main).unwrap();
        let names = merged_names(&program, "contains");
        let src = format!("{:?}", program.hir.functions[&names[0]].body);
        assert!(src.contains("VarRef(\"sub\")"), "the parameter keeps its name: {}", src);
        assert!(!src.contains("VarRef(\"arca_m1_sub\")"), "the parameter is not the function: {}", src);
    }

    #[test]
    fn the_same_extern_declaration_in_two_modules_is_kept_once() {
        let dir = scratch("externs");
        write(&dir, "a.arca", "extern fn ext_fn(n: i64) -> i64\n");
        write(&dir, "b.arca", "extern fn ext_fn(n: i64) -> i64\n");
        let main = write(&dir, "main.arca", "import \"./a\"\nimport \"./b\"\nfn main() {\n    println(ext_fn(1))\n}\n");
        let program = ModuleLoader::new().load(&main).unwrap();
        assert_eq!(program.hir.externs.len(), 1);

        write(&dir, "c.arca", "extern fn ext_fn(n: string) -> i64\n");
        let bad = write(&dir, "bad.arca", "import \"./a\"\nimport \"./c\"\nfn main() {\n    println(1)\n}\n");
        let errors = ModuleLoader::new().load(&bad).unwrap_err();
        assert!(messages(&errors)[0].contains("declared with two different signatures"), "{:?}", messages(&errors));
    }

    #[test]
    fn imports_are_transitive_and_cycles_are_fine() {
        let dir = scratch("cycle");
        write(&dir, "a.arca", "import { ping } from \"./b\"\nexport fn pong() -> i64 {\n    ping() + 1\n}\n");
        write(&dir, "b.arca", "import { pong } from \"./a\"\nexport fn ping() -> i64 {\n    1\n}\n");
        let main = write(&dir, "main.arca", "import { pong } from \"./a\"\nfn main() {\n    println(pong())\n}\n");
        let program = ModuleLoader::new().load(&main).unwrap();
        assert_eq!(program.files.len(), 3);
        assert_eq!(merged_names(&program, "ping").len(), 1);
        assert_eq!(merged_names(&program, "pong").len(), 1);
        // `pong` calls the `ping` of the module it imports.
        let pong = &program.hir.functions[&merged_names(&program, "pong")[0]];
        let pong_src = format!("{:?}", pong.body);
        assert!(pong_src.contains("arca_m2_ping"), "{}", pong_src);
    }

    #[test]
    fn a_module_can_live_in_a_directory() {
        let dir = scratch("dir_module");
        write(&dir, "geo/mod.arca", "export fn area() -> i64 {\n    42\n}\n");
        let main = write(&dir, "main.arca", "import { area } from \"./geo\"\nfn main() {\n    println(area())\n}\n");
        assert!(ModuleLoader::new().load(&main).is_ok());
    }

    #[test]
    fn package_dependencies_resolve_through_path_and_git_sources() {
        let dir = scratch("package");
        write(&dir, "dep/src/lib.arca", "export fn token() -> string {\n    \"t\"\n}\n");
        write(&dir, "dep/src/sub/extra.arca", "export fn extra() -> i64 {\n    3\n}\n");
        write(&dir, "dep/arca.toml", "[package]\nname = \"dep\"\nversion = \"0.2026.12\"\nedition = \"2026\"\n");
        write(
            &dir,
            "app/arca.toml",
            "[package]\nname = \"app\"\nversion = \"0.2026.12\"\nedition = \"2026\"\n\n[dependencies]\ndep = { path = \"../dep\" }\nother = { git = \"https://example.invalid/other.git\", branch = \"main\" }\n",
        );
        let main = write(
            &dir,
            "app/src/main.arca",
            "import { token } from \"dep\"\nimport { extra } from \"dep/sub/extra\"\nfn main() {\n    println(token())\n    println(extra())\n}\n",
        );
        let program = ModuleLoader::new().load(&main).unwrap();
        assert_eq!(merged_names(&program, "token").len(), 1);
        assert_eq!(merged_names(&program, "extra").len(), 1);

        // A package that is not a dependency cannot be imported.
        let unknown = write(&dir, "app/src/unknown.arca", "import { token } from \"dep\"\nimport { x } from \"elsewhere\"\nfn main() {\n    println(1)\n}\n");
        let errors = ModuleLoader::new().load(&unknown).unwrap_err();
        assert!(messages(&errors)[0].contains("`elsewhere` is not a dependency of package `app`"), "{:?}", messages(&errors));

        // A git dependency that was never fetched is reported, not guessed.
        let unfetched = write(&dir, "app/src/unfetched.arca", "import { y } from \"other\"\nfn main() {\n    println(1)\n}\n");
        let errors = ModuleLoader::new().load(&unfetched).unwrap_err();
        assert!(messages(&errors)[0].contains("has not been fetched"), "{:?}", messages(&errors));

        // A missing path dependency is reported with its directory.
        write(&dir, "app2/arca.toml", "[package]\nname = \"app2\"\nversion = \"0.2026.12\"\nedition = \"2026\"\n\n[dependencies]\ndep = { path = \"../nowhere\" }\n");
        let gone = write(&dir, "app2/src/main.arca", "import { token } from \"dep\"\nfn main() {\n    println(1)\n}\n");
        let errors = ModuleLoader::new().load(&gone).unwrap_err();
        assert!(messages(&errors)[0].contains("does not exist"), "{:?}", messages(&errors));
    }

    #[test]
    fn standard_library_modules_resolve_in_the_std_directory() {
        let dir = scratch("std");
        let std_dir = write(&dir, "std/time.arca", "export fn now_ms() -> i64 {\n    0\n}\n");
        let main = write(&dir, "app/main.arca", "import { now_ms } from \"std/time\"\nfn main() {\n    println(now_ms())\n}\n");
        let program = ModuleLoader::new().with_std_dir(std_dir.parent().unwrap().to_path_buf()).load(&main).unwrap();
        assert_eq!(merged_names(&program, "now_ms").len(), 1);

        let no_std = write(&dir, "app/none.arca", "import { now_ms } from \"std/nope\"\nfn main() {\n    println(1)\n}\n");
        let errors = ModuleLoader::new().with_std_dir(std_dir.parent().unwrap().to_path_buf()).load(&no_std).unwrap_err();
        assert!(messages(&errors)[0].contains("has no module `std/nope`"), "{:?}", messages(&errors));
    }

    #[test]
    fn a_parse_error_in_an_imported_module_is_reported_in_that_file() {
        let dir = scratch("syntax");
        write(&dir, "broken.arca", "fn broken() -> i64 {\n    1 +\n}\n");
        let main = write(&dir, "main.arca", "import { broken } from \"./broken\"\nfn main() {\n    println(1)\n}\n");
        let errors = ModuleLoader::new().load(&main).unwrap_err();
        assert_eq!(errors[0].file, dir.join("broken.arca").canonicalize().unwrap());
    }

    #[test]
    fn dependency_sources_are_parsed_from_the_manifest() {
        use arca_modules::DependencySource;
        assert_eq!(
            PackageManifest::parse_dependency("{ path = \"../libs/arca-web\" }"),
            Some(DependencySource::Path("../libs/arca-web".to_string()))
        );
        assert_eq!(
            PackageManifest::parse_dependency("{ git = \"https://x/y.git\", branch = \"main\" }"),
            Some(DependencySource::Git { url: "https://x/y.git".to_string(), tag: Some("main".to_string()) })
        );
        assert_eq!(PackageManifest::parse_dependency("1.0"), None);
    }
}
