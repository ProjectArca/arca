//! Program loader: reads the entry file, follows its `import` declarations and
//! merges every module into one HIR program.
//!
//! An import names a module by path:
//!
//! * `"./util"`, `"../shared/geo"` — relative to the importing file
//! * `"std/fs"`, `"std/time"` — the standard library
//! * `"arca-web"`, `"arca-web/router"` — a dependency of the package, declared
//!   in `[dependencies]` of the nearest `arca.toml` (a `path = "..."` directory
//!   or a `git` dependency already fetched into `~/.arca/pkg`)
//!
//! and says what it brings in:
//!
//! * `import { a, b } from "m"` — `a` and `b`, which `m` must `export`
//! * `import ns from "m"` — the module under the name `ns` (`ns.a`)
//! * `import "m"` — the module itself

use crate::manifest::{DependencySource, PackageManifest};
use arca_ast::{Decl, Program, Span};
use arca_diagnostics::Diagnostic;
use arca_hir::{HirExternFn, HirProgram, Lowerer};
use arca_lexer::Lexer;
use arca_parser::Parser;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// A program with all of its modules merged.
#[derive(Debug)]
pub struct LoadedProgram {
    pub hir: HirProgram,
    /// Every file of the program, dependencies first and the entry point last.
    pub files: Vec<PathBuf>,
}

/// An error located in one file of the program.
#[derive(Debug)]
pub struct LoadError {
    pub file: PathBuf,
    pub diagnostic: Diagnostic,
}

impl LoadError {
    fn new(file: &Path, diagnostic: Diagnostic) -> Self {
        let diagnostic = if diagnostic.file_path.is_some() {
            diagnostic
        } else {
            diagnostic.with_file(display(file))
        };
        LoadError { file: file.to_path_buf(), diagnostic }
    }
}

struct Module {
    path: PathBuf,
    /// Declarations of the file, without its `import` lines.
    program: Program,
    /// Every top-level name of the file.
    declared: HashMap<String, Span>,
    /// The names declared with `export`.
    exported: HashSet<String>,
}

struct NamedImport {
    importer: PathBuf,
    target: PathBuf,
    items: Vec<String>,
    span: Span,
}

struct NamespaceImport {
    target: PathBuf,
    namespace: String,
}

#[derive(Default)]
pub struct ModuleLoader {
    std_dir: Option<PathBuf>,
    /// Directory of the manifest of the package being compiled, and the manifest.
    manifest: Option<(PathBuf, PackageManifest)>,
}

impl ModuleLoader {
    pub fn new() -> Self {
        Self::default()
    }

    /// Use this directory as the standard library instead of the default.
    pub fn with_std_dir(mut self, dir: PathBuf) -> Self {
        self.std_dir = Some(dir);
        self
    }

    /// Load `entry` and every module it imports, directly or transitively.
    pub fn load(&mut self, entry: &Path) -> Result<LoadedProgram, Vec<LoadError>> {
        let entry = absolute(entry);
        let mut modules: Vec<Module> = Vec::new();
        let mut by_path: HashMap<PathBuf, usize> = HashMap::new();
        let mut named: Vec<NamedImport> = Vec::new();
        let mut namespaced: Vec<NamespaceImport> = Vec::new();
        let mut plain: HashSet<PathBuf> = HashSet::new();
        let mut errors: Vec<LoadError> = Vec::new();

        self.load_module(&entry, &mut modules, &mut by_path, &mut named, &mut namespaced,
            &mut plain, &mut errors);

        // Every named import must name something the module declares and exports.
        // A module that exports nothing exposes everything (modules written
        // before `export` existed).
        for imp in &named {
            let module = &modules[by_path[&imp.target]];
            let visible: HashSet<String> = if module.exported.is_empty() {
                module.declared.keys().cloned().collect()
            } else {
                module.exported.clone()
            };
            for item in &imp.items {
                let problem = if !module.declared.contains_key(item) {
                    Some(format!(
                        "`{}` does not define `{}`",
                        display(&imp.target),
                        item
                    ))
                } else if !visible.contains(item) {
                    Some(format!(
                        "`{}` is not exported by `{}`; declare it with `export`",
                        item,
                        display(&imp.target)
                    ))
                } else {
                    None
                };
                if let Some(message) = problem {
                    errors.push(LoadError::new(&imp.importer.clone(), Diagnostic::error(message).with_span(imp.span)));
                }
            }
        }

        let mut merged = HirProgram {
            structs: HashMap::new(),
            enums: HashMap::new(),
            functions: HashMap::new(),
            externs: Vec::new(),
        };
        // Where each merged name came from, for duplicate reports.
        let mut origin: HashMap<String, String> = HashMap::new();

        // A module imported as a namespace is added once per namespace, with
        // its names prefixed, and is not also merged plain.
        let mut seen_namespaces: HashSet<(PathBuf, String)> = HashSet::new();
        for ns in &namespaced {
            if !seen_namespaces.insert((ns.target.clone(), ns.namespace.clone())) {
                continue;
            }
            let module = &modules[by_path[&ns.target]];
            let mut copy = Lowerer::new().lower_program(&module.program);
            let names: HashSet<String> = copy
                .functions
                .keys()
                .chain(copy.structs.keys())
                .chain(copy.enums.keys())
                .cloned()
                .collect();
            let prefix = format!("{}.", ns.namespace);
            copy.rename_symbols(&|n: &str| names.contains(n).then(|| format!("{}{}", prefix, n)));
            let label = format!("{} (as `{}`)", display(&ns.target), ns.namespace);
            merge(&mut merged, copy, &label, &mut origin, &mut errors, &module.path);
        }

        for (idx, module) in modules.iter().enumerate() {
            let path = by_path
                .iter()
                .find(|(_, i)| **i == idx)
                .map(|(p, _)| p.clone())
                .unwrap_or_default();
            let is_namespaced = namespaced.iter().any(|ns| ns.target == path);
            if is_namespaced && !plain.contains(&path) {
                continue;
            }
            let hir = Lowerer::new().lower_program(&module.program);
            merge(&mut merged, hir, &display(&path), &mut origin, &mut errors, &path);
        }

        if errors.is_empty() {
            let mut files: Vec<PathBuf> = by_path.keys().cloned().collect();
            files.sort();
            files.retain(|f| f != &entry);
            files.push(entry);
            Ok(LoadedProgram { hir: merged, files })
        } else {
            Err(errors)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn load_module(
        &mut self,
        path: &Path,
        modules: &mut Vec<Module>,
        by_path: &mut HashMap<PathBuf, usize>,
        named: &mut Vec<NamedImport>,
        namespaced: &mut Vec<NamespaceImport>,
        plain: &mut HashSet<PathBuf>,
        errors: &mut Vec<LoadError>,
    ) {
        if by_path.contains_key(path) {
            return;
        }
        let source = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                errors.push(LoadError::new(&path.to_path_buf(), Diagnostic::error(format!("Failed to read module '{}': {}", display(path), e))));
                return;
            }
        };
        let mut parser = Parser::new(Lexer::new(&source)).with_file(&display(path));
        let program = parser.parse_program();
        let mut failed = false;
        for diag in parser.diagnostics() {
            errors.push(LoadError::new(&path.to_path_buf(), diag.clone()));
            failed = true;
        }
        if failed {
            // Remember the file so that imports of it have something to point at.
            by_path.insert(path.to_path_buf(), modules.len());
            modules.push(Module {
                path: path.to_path_buf(),
                program: Program { declarations: Vec::new() },
                declared: HashMap::new(),
                exported: HashSet::new(),
            });
            return;
        }

        let mut declared: HashMap<String, Span> = HashMap::new();
        let mut exported: HashSet<String> = HashSet::new();
        let mut imports: Vec<(Option<String>, Vec<String>, String, Span)> = Vec::new();
        let mut body = Vec::new();
        for decl in program.declarations {
            let (decl, is_export) = match decl {
                Decl::Export { decl, .. } => (*decl, true),
                other => (other, false),
            };
            if let Decl::Import { namespace, items, source, span } = decl {
                imports.push((namespace, items, source, span));
                continue;
            }
            if let Some(name) = declared_name(&decl) {
                declared.insert(name.clone(), decl_span(&decl));
                if is_export {
                    exported.insert(name);
                }
            }
            body.push(decl);
        }

        let idx = modules.len();
        by_path.insert(path.to_path_buf(), idx);
        modules.push(Module { path: path.to_path_buf(), program: Program { declarations: body }, declared, exported });

        for (namespace, items, source, span) in imports {
            match self.resolve(&source, path) {
                Ok(target) => {
                    match namespace {
                        Some(namespace) => namespaced.push(NamespaceImport { target: target.clone(), namespace }),
                        None if !items.is_empty() => {
                            plain.insert(target.clone());
                            named.push(NamedImport { importer: path.to_path_buf(), target: target.clone(), items, span });
                        }
                        None => {
                            plain.insert(target.clone());
                        }
                    }
                    self.load_module(&target, modules, by_path, named, namespaced, plain, errors);
                }
                Err(message) => errors.push(LoadError::new(&(path.to_path_buf()), Diagnostic::error(message).with_span(span))),
            }
        }
    }

    /// The file an import path refers to.
    fn resolve(&mut self, source: &str, importer: &Path) -> Result<PathBuf, String> {
        if let Some(rest) = source.strip_prefix("./").or_else(|| source.strip_prefix("../")) {
            let base = importer.parent().unwrap_or(Path::new(".")).join(rest);
            return module_file(&base)
                .ok_or_else(|| format!("no module '{}' next to {}", source, display(importer)));
        }
        if source == "std" || source.starts_with("std/") {
            let std_dir = self.std_dir()?;
            let rest = source.strip_prefix("std").unwrap_or("").trim_start_matches('/');
            return module_file(&std_dir.join(rest))
                .ok_or_else(|| format!("the standard library has no module `{}`", source));
        }

        // `<package>` or `<package>/<module>`: a dependency of the package.
        let (package, rest) = source.split_once('/').unwrap_or((source, ""));
        let (manifest_dir, manifest) = self.package_manifest(importer)?;
        let raw = manifest.dependencies.get(package).ok_or_else(|| {
            format!(
                "`{}` is not a dependency of package `{}`; add it to [dependencies] in {}",
                package,
                manifest.package.name,
                display(&manifest_dir.join("arca.toml"))
            )
        })?;
        let source = PackageManifest::parse_dependency(raw).ok_or_else(|| {
            format!("dependency `{}` has no `path` or `git` source in arca.toml", package)
        })?;
        let root = match &source {
            DependencySource::Path(path) => manifest_dir.join(path),
            DependencySource::Git { tag, .. } => {
                package_cache_dir().join(format!("{}-{}", package, tag.clone().unwrap_or_else(|| "head".to_string())))
            }
        };
        if !root.is_dir() {
            return Err(match source {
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

    fn std_dir(&self) -> Result<PathBuf, String> {
        if let Some(dir) = &self.std_dir {
            return Ok(dir.clone());
        }
        if let Ok(dir) = std::env::var("ARCA_STD_DIR") {
            return Ok(PathBuf::from(dir));
        }
        // The compiler is normally run from its own repository, where the
        // runtime is looked up the same way.
        let dir = PathBuf::from("library/std");
        if dir.is_dir() {
            return Ok(dir);
        }
        Err("the standard library was not found; set ARCA_STD_DIR to its directory".to_string())
    }

    /// The manifest of the package that owns `file`: the nearest `arca.toml`
    /// above it, else the one in the working directory.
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

/// Where fetched git dependencies live, as `<name>-<tag or branch>`.
pub fn package_cache_dir() -> PathBuf {
    std::env::var("HOME")
        .map(|home| PathBuf::from(home).join(".arca").join("pkg"))
        .unwrap_or_else(|_| std::env::temp_dir().join("arca_pkg"))
}

fn absolute(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir().map(|cwd| cwd.join(path)).unwrap_or_else(|_| path.to_path_buf())
        }
    })
}

/// A path as written in messages: relative to the working directory when possible.
fn display(path: &Path) -> String {
    path.to_string_lossy().to_string()
}

/// The file a module path denotes: `<base>.arca`, `<base>/mod.arca`,
/// `<base>/lib.arca` or `<base>` itself.
fn module_file(base: &Path) -> Option<PathBuf> {
    let base_no_ext = base.with_extension("");
    [base_no_ext.with_extension("arca"), base.join("mod.arca"), base.join("lib.arca"), base.to_path_buf()]
        .into_iter()
        .find(|p| p.is_file())
        .and_then(|p| std::fs::canonicalize(p).ok())
}

/// The top-level name a declaration introduces.
fn declared_name(decl: &Decl) -> Option<String> {
    match decl {
        Decl::Struct { name, .. }
        | Decl::Enum { name, .. }
        | Decl::Capability { name, .. }
        | Decl::Extern { name, .. } => Some(name.clone()),
        Decl::Fn(f) => Some(f.name.clone()),
        // `extend S { fn m() }` adds to S; it introduces no name of its own.
        Decl::Extend { .. } | Decl::Import { .. } | Decl::Export { .. } => None,
    }
}

fn decl_span(decl: &Decl) -> Span {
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

#[allow(clippy::too_many_arguments)]
fn merge(
    into: &mut HirProgram,
    from: HirProgram,
    label: &str,
    origin: &mut HashMap<String, String>,
    errors: &mut Vec<LoadError>,
    file: &Path,
) {
    for (name, f) in from.functions {
        if let Some(first) = origin.insert(format!("fn {}", name), label.to_string()) {
            errors.push(LoadError::new(&(file.to_path_buf()), Diagnostic::error(format!(
                    "`{}` is defined twice: in {} and in {}",
                    name, first, label
                ))));
            continue;
        }
        into.functions.insert(name, f);
    }
    for (name, s) in from.structs {
        if let Some(first) = origin.insert(format!("struct {}", name), label.to_string()) {
            errors.push(LoadError::new(&(file.to_path_buf()), Diagnostic::error(format!(
                    "`{}` is defined twice: in {} and in {}",
                    name, first, label
                ))));
            continue;
        }
        into.structs.insert(name, s);
    }
    for (name, e) in from.enums {
        if into.enums.contains_key(&name) {
            errors.push(LoadError::new(&file.to_path_buf(), Diagnostic::error(format!("enum `{}` is defined twice (second time in {})", name, label))));
            continue;
        }
        into.enums.insert(name, e);
    }
    for ext in from.externs {
        match into.externs.iter().find(|e| e.name == ext.name) {
            None => into.externs.push(ext),
            Some(existing) if same_signature(existing, &ext) => {}
            Some(existing) => errors.push(LoadError::new(&(file.to_path_buf()), Diagnostic::error(format!(
                    "`extern fn {}` is declared with two different signatures (second one in {})",
                    existing.name, label
                )))),
        }
    }
}

fn same_signature(a: &HirExternFn, b: &HirExternFn) -> bool {
    let params = |f: &HirExternFn| f.params.iter().map(|p| p.type_ann.clone()).collect::<Vec<_>>();
    params(a) == params(b) && a.return_type == b.return_type
}
