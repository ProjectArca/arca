//! Program loader: reads the entry file, follows its `import` declarations and
//! merges every module into one HIR program.

mod merge;
mod resolve;

use crate::manifest::PackageManifest;
use arca_ast::{Decl, Program, Span};
use arca_diagnostics::Diagnostic;
use arca_hir::{HirProgram, Lowerer};
use arca_lexer::Lexer;
use arca_parser::Parser;
use merge::merge;
pub use resolve::package_cache_dir;
use resolve::{absolute, decl_span, declared_name, display, import_item};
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
    pub(crate) fn new(file: &Path, diagnostic: Diagnostic) -> Self {
        let diagnostic = if diagnostic.file_path.is_some() {
            diagnostic
        } else {
            diagnostic.with_file(display(file))
        };
        LoadError { file: file.to_path_buf(), diagnostic }
    }
}

pub(crate) struct Module {
    pub(crate) path: PathBuf,
    pub(crate) program: Program,
    pub(crate) declared: HashMap<String, Span>,
    pub(crate) exported: HashSet<String>,
    pub(crate) externs: HashSet<String>,
}

pub(crate) struct NamedImport {
    pub(crate) importer: PathBuf,
    pub(crate) target: PathBuf,
    pub(crate) items: Vec<String>,
    pub(crate) span: Span,
}

pub(crate) struct NamespaceImport {
    pub(crate) target: PathBuf,
    pub(crate) namespace: String,
}

#[derive(Default)]
pub struct ModuleLoader {
    pub(crate) std_dir: Option<PathBuf>,
    pub(crate) manifest: Option<(PathBuf, PackageManifest)>,
}

impl ModuleLoader {
    pub fn new() -> Self {
        Self::default()
    }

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

        let visible = |idx: usize| -> HashSet<String> {
            let module = &modules[idx];
            if module.exported.is_empty() {
                module.declared.keys().cloned().collect()
            } else {
                module.exported.clone()
            }
        };

        for imp in &named {
            if imp.items.is_empty() { continue; }
            let module = &modules[by_path[&imp.target]];
            let vis = visible(by_path[&imp.target]);
            for item in &imp.items {
                let (name, _) = import_item(item);
                let problem = if !module.declared.contains_key(name) {
                    Some((
                        format!("`{}` does not define `{}`", display(&imp.target), name),
                        Some("Check exported symbols in the target module".to_string()),
                    ))
                } else if !vis.contains(name) {
                    Some((
                        format!("`{}` is not exported by `{}`; declare it with `export`", name, display(&imp.target)),
                        Some(format!("Add `export` before the declaration of `{}`", name)),
                    ))
                } else {
                    None
                };
                if let Some((message, hint)) = problem {
                    let mut d = Diagnostic::error(message).with_span(imp.span).with_code("E0401");
                    if let Some(h) = hint { d = d.with_hint(h); }
                    errors.push(LoadError::new(&imp.importer.clone(), d));
                }
            }
        }

        let _entry_path = modules[0].path.clone();
        let prefix_of = |idx: usize| -> String {
            if idx == 0 { String::new() } else { format!("arca_m{}_", idx) }
        };

        let mut brought: Vec<HashMap<String, (usize, bool, String)>> = vec![HashMap::new(); modules.len()];
        let items_of = |imp: &NamedImport| -> Vec<String> {
            if imp.items.is_empty() {
                let mut all: Vec<String> = visible(by_path[&imp.target]).into_iter().collect();
                all.sort();
                all
            } else {
                imp.items.clone()
            }
        };
        let usable = |imp: &NamedImport| -> Option<usize> {
            let target = by_path[&imp.target];
            if modules[target].declared.is_empty() { return None; }
            by_path.get(&imp.importer).copied()
        };

        for imp in named.iter().filter(|imp| imp.items.is_empty()) {
            if let Some(importer) = usable(imp) {
                let target = by_path[&imp.target];
                for item in items_of(imp) {
                    if !modules[target].externs.contains(&item) {
                        merge::bring(&mut brought, &modules, importer, &item, &item, target, false, &imp.importer, imp.span, &mut errors);
                    }
                }
            }
        }
        for imp in named.iter().filter(|imp| !imp.items.is_empty()) {
            if let Some(importer) = usable(imp) {
                let target = by_path[&imp.target];
                for item in &imp.items {
                    let (name, alias) = import_item(item);
                    if !modules[target].externs.contains(name) {
                        merge::bring(&mut brought, &modules, importer, alias.unwrap_or(name), name, target, true,
                            &imp.importer, imp.span, &mut errors);
                    }
                    let local = alias.unwrap_or(name);
                    if importer == 0 && modules[0].declared.contains_key(local) {
                        errors.push(LoadError::new(&imp.importer.clone(), Diagnostic::error(format!(
                            "`{}` is imported from {} and also declared in this file; rename one of them",
                            local, display(&imp.target)
                        )).with_span(imp.span).with_code("E0402")));
                    }
                }
            }
        }

        let mut merged = HirProgram {
            structs: HashMap::new(),
            enums: HashMap::new(),
            enum_payloads: HashMap::new(),
            functions: HashMap::new(),
            externs: Vec::new(),
        };
        let mut origin: HashMap<String, String> = HashMap::new();
        let mut seen_namespaces: HashSet<(PathBuf, String)> = HashSet::new();

        for ns in &namespaced {
            if !seen_namespaces.insert((ns.target.clone(), ns.namespace.clone())) { continue; }
            let module = &modules[by_path[&ns.target]];
            let mut copy = Lowerer::new().lower_program_raw(&module.program);
            let names: HashSet<String> = copy.functions.keys()
                .chain(copy.structs.keys()).chain(copy.enums.keys()).cloned().collect();
            let prefix = format!("{}.", ns.namespace);
            copy.rename_symbols(&|n: &str| names.contains(n).then(|| format!("{}{}", prefix, n)));
            let label = format!("{} (as `{}`)", display(&ns.target), ns.namespace);
            merge(&mut merged, copy, &label, &mut origin, &mut errors, &module.path);
        }

        for (idx, module) in modules.iter().enumerate() {
            let path = module.path.clone();
            let is_namespaced = namespaced.iter().any(|ns| ns.target == path);
            if is_namespaced && !plain.contains(&path) { continue; }
            let mut hir = Lowerer::new().lower_program_raw(&module.program);
            let own = prefix_of(idx);
            let declared: HashSet<String> = hir.functions.keys()
                .chain(hir.structs.keys()).chain(hir.enums.keys()).cloned().collect();
            let b_map = brought[idx].clone();
            hir.rename_symbols(&|n: &str| {
                if declared.contains(n) {
                    return if own.is_empty() { None } else { Some(format!("{}{}", own, n)) };
                }
                b_map.get(n).map(|(from, _, original)| format!("{}{}", prefix_of(*from), original))
            });
            merge(&mut merged, hir, &display(&path), &mut origin, &mut errors, &path);
        }

        arca_hir::monomorphize_program(&mut merged);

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
        if by_path.contains_key(path) { return; }
        let source = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                errors.push(LoadError::new(&path.to_path_buf(), Diagnostic::error(format!("Failed to read module '{}': {}", display(path), e)).with_code("E0404")));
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
            by_path.insert(path.to_path_buf(), modules.len());
            modules.push(Module {
                path: path.to_path_buf(),
                program: Program { declarations: Vec::new() },
                declared: HashMap::new(),
                exported: HashSet::new(),
                externs: HashSet::new(),
            });
            return;
        }

        let mut declared: HashMap<String, Span> = HashMap::new();
        let mut exported: HashSet<String> = HashSet::new();
        let mut externs: HashSet<String> = HashSet::new();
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
                if is_export { exported.insert(name.clone()); }
                if matches!(decl, Decl::Extern { .. }) { externs.insert(name); }
            }
            body.push(decl);
        }

        by_path.insert(path.to_path_buf(), modules.len());
        modules.push(Module { path: path.to_path_buf(), program: Program { declarations: body }, declared, exported, externs });

        for (namespace, items, source, span) in imports {
            match self.resolve(&source, path) {
                Ok(target) => {
                    match namespace {
                        Some(namespace) => namespaced.push(NamespaceImport { target: target.clone(), namespace }),
                        None => {
                            plain.insert(target.clone());
                            named.push(NamedImport { importer: path.to_path_buf(), target: target.clone(), items, span });
                        }
                    }
                    self.load_module(&target, modules, by_path, named, namespaced, plain, errors);
                }
                Err(message) => errors.push(LoadError::new(&(path.to_path_buf()), Diagnostic::error(message).with_span(span).with_code("E0403"))),
            }
        }
    }
}
