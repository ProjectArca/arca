//! Symbol bringing and HIR merging across loaded modules.

use super::{display, LoadError, Module};
use arca_ast::Span;
use arca_diagnostics::Diagnostic;
use arca_hir::{HirExternFn, HirProgram};
use std::collections::HashMap;
use std::path::Path;

#[allow(clippy::too_many_arguments)]
pub(crate) fn bring(
    brought: &mut Vec<HashMap<String, (usize, bool, String)>>,
    modules: &[Module],
    importer: usize,
    item: &str,
    original: &str,
    target: usize,
    chosen: bool,
    importer_path: &Path,
    span: Span,
    errors: &mut Vec<LoadError>,
) {
    if let Some(&(first, first_chosen, _)) = brought[importer].get(item) {
        if first != target && first_chosen == chosen {
            errors.push(LoadError::new(
                importer_path,
                Diagnostic::error(format!(
                    "`{}` is provided by both {} and {}; import the one you need by name",
                    item, display(&modules[first].path), display(&modules[target].path)
                ))
                .with_span(span)
                .with_code("E0405"),
            ));
        }
    }
    if !brought[importer].contains_key(item) || chosen {
        brought[importer].insert(item.to_string(), (target, chosen, original.to_string()));
    }
}

pub(crate) fn merge(
    into: &mut HirProgram,
    from: HirProgram,
    label: &str,
    origin: &mut HashMap<String, String>,
    errors: &mut Vec<LoadError>,
    file: &Path,
) {
    for (name, f) in from.functions {
        if let Some(first) = origin.insert(format!("fn {}", name), label.to_string()) {
            errors.push(LoadError::new(
                &file.to_path_buf(),
                Diagnostic::error(format!("`{}` is defined twice: in {} and in {}", name, first, label))
                    .with_code("E0406"),
            ));
            continue;
        }
        into.functions.insert(name, f);
    }
    for (name, c) in from.consts {
        if let Some(first) = origin.insert(format!("const {}", name), label.to_string()) {
            errors.push(LoadError::new(
                &file.to_path_buf(),
                Diagnostic::error(format!("const `{}` is defined twice: in {} and in {}", name, first, label))
                    .with_code("E0406"),
            ));
            continue;
        }
        into.consts.insert(name, c);
    }
    for (name, s) in from.structs {
        if let Some(first) = origin.insert(format!("struct {}", name), label.to_string()) {
            errors.push(LoadError::new(
                &file.to_path_buf(),
                Diagnostic::error(format!("`{}` is defined twice: in {} and in {}", name, first, label))
                    .with_code("E0406"),
            ));
            continue;
        }
        into.structs.insert(name, s);
    }
    for (name, e) in from.enums {
        if into.enums.contains_key(&name) {
            errors.push(LoadError::new(
                &file.to_path_buf(),
                Diagnostic::error(format!("enum `{}` is defined twice (second time in {})", name, label))
                    .with_code("E0406"),
            ));
            continue;
        }
        into.enums.insert(name.clone(), e);
        if let Some(payloads) = from.enum_payloads.get(&name) {
            into.enum_payloads.insert(name, payloads.clone());
        }
    }
    for ext in from.externs {
        match into.externs.iter().find(|e| e.name == ext.name) {
            None => into.externs.push(ext),
            Some(existing) if same_signature(existing, &ext) => {}
            Some(existing) => errors.push(LoadError::new(
                &file.to_path_buf(),
                Diagnostic::error(format!(
                    "`extern fn {}` is declared with two different signatures (second one in {})",
                    existing.name, label
                ))
                .with_code("E0407"),
            )),
        }
    }
}

fn same_signature(a: &HirExternFn, b: &HirExternFn) -> bool {
    let params = |f: &HirExternFn| f.params.iter().map(|p| p.type_ann.clone()).collect::<Vec<_>>();
    params(a) == params(b) && a.return_type == b.return_type
}
