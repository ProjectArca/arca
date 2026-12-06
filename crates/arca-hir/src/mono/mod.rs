//! Monomorphization pass for user-defined generic structs, extend blocks, and functions.

mod infer;
mod rewrite;

use crate::*;
use arca_ast::TypeAnnotation;
use infer::mangle_name;
use std::collections::{HashMap, HashSet, VecDeque};

pub(super) enum WorkItem {
    Struct(String),
    Fn(String),
}

pub(super) struct MonoCtx {
    pub(super) struct_templates: HashMap<String, HirStruct>,
    pub(super) fn_templates: HashMap<String, HirFn>,
    pub(super) inst_structs: HashMap<String, HirStruct>,
    pub(super) inst_fns: HashMap<String, HirFn>,
    pub(super) concrete_structs: HashMap<String, HirStruct>,
    pub(super) concrete_fns: HashMap<String, HirFn>,
    queue: VecDeque<WorkItem>,
    seen: HashSet<String>,
    struct_subs: HashMap<String, HashMap<String, TypeAnnotation>>,
    fn_subs: HashMap<String, HashMap<String, TypeAnnotation>>,
}

/// Monomorphizes all user-defined generic structs and functions in `hir` into concrete HIR items.
pub fn monomorphize_program(hir: &mut HirProgram) {
    let (mut struct_templates, mut concrete_structs) = (HashMap::new(), HashMap::new());
    for (name, s) in std::mem::take(&mut hir.structs) {
        if s.type_params.is_empty() {
            concrete_structs.insert(name, s);
        } else {
            struct_templates.insert(name, s);
        }
    }

    let (mut fn_templates, mut concrete_fns) = (HashMap::new(), HashMap::new());
    for (name, f) in std::mem::take(&mut hir.functions) {
        if f.type_params.is_empty() {
            concrete_fns.insert(name, f);
        } else {
            fn_templates.insert(name, f);
        }
    }

    let mut ctx = MonoCtx {
        struct_templates,
        fn_templates,
        inst_structs: HashMap::new(),
        inst_fns: HashMap::new(),
        concrete_structs: HashMap::new(),
        concrete_fns: HashMap::new(),
        queue: VecDeque::new(),
        seen: HashSet::new(),
        struct_subs: HashMap::new(),
        fn_subs: HashMap::new(),
    };

    // Pass 1: resolve concrete signatures so call/field type inference sees exact types.
    for (name, mut s) in concrete_structs.drain() {
        for f in &mut s.fields {
            ctx.resolve_type(&mut f.type_ann, &HashMap::new());
        }
        for m in s.methods.values_mut() {
            ctx.resolve_fn_sig(m, &HashMap::new());
        }
        ctx.concrete_structs.insert(name, s);
    }
    for (name, mut f) in concrete_fns.drain() {
        ctx.resolve_fn_sig(&mut f, &HashMap::new());
        ctx.concrete_fns.insert(name, f);
    }
    for payloads in hir.enum_payloads.values_mut() {
        for ty in payloads.values_mut() {
            ctx.resolve_type(ty, &HashMap::new());
        }
    }
    for ext in &mut hir.externs {
        for p in &mut ext.params {
            ctx.resolve_type(&mut p.type_ann, &HashMap::new());
        }
        if let Some(t) = &mut ext.return_type {
            ctx.resolve_type(t, &HashMap::new());
        }
    }

    // Pass 2: rewrite concrete bodies to discover generic instantiations.
    let s_keys: Vec<String> = ctx.concrete_structs.keys().cloned().collect();
    for key in s_keys {
        if let Some(mut s) = ctx.concrete_structs.remove(&key) {
            for m in s.methods.values_mut() {
                ctx.rewrite_fn(m, &HashMap::new());
            }
            ctx.concrete_structs.insert(key, s);
        }
    }
    let f_keys: Vec<String> = ctx.concrete_fns.keys().cloned().collect();
    for key in f_keys {
        if let Some(mut f) = ctx.concrete_fns.remove(&key) {
            ctx.rewrite_fn(&mut f, &HashMap::new());
            ctx.concrete_fns.insert(key, f);
        }
    }

    // Pass 3: drain queue to fixpoint for transitive instantiations.
    while let Some(item) = ctx.queue.pop_front() {
        match item {
            WorkItem::Struct(mangled) => {
                let subs = ctx.struct_subs.get(&mangled).cloned().unwrap_or_default();
                if let Some(mut s) = ctx.inst_structs.remove(&mangled) {
                    for m in s.methods.values_mut() {
                        ctx.rewrite_fn(m, &subs);
                    }
                    ctx.inst_structs.insert(mangled, s);
                }
            }
            WorkItem::Fn(mangled) => {
                let subs = ctx.fn_subs.get(&mangled).cloned().unwrap_or_default();
                if let Some(mut f) = ctx.inst_fns.remove(&mangled) {
                    ctx.rewrite_fn(&mut f, &subs);
                    ctx.inst_fns.insert(mangled, f);
                }
            }
        }
    }

    hir.structs = ctx.concrete_structs;
    hir.structs.extend(ctx.inst_structs);
    hir.functions = ctx.concrete_fns;
    hir.functions.extend(ctx.inst_fns);
}

impl MonoCtx {
    pub(super) fn resolve_fn_sig(&mut self, f: &mut HirFn, subs: &HashMap<String, TypeAnnotation>) {
        for p in &mut f.params {
            self.resolve_type(&mut p.type_ann, subs);
        }
        if let Some(rt) = &mut f.return_type {
            self.resolve_type(rt, subs);
        }
        if let Some(tt) = &mut f.throws_type {
            self.resolve_type(tt, subs);
        }
    }

    pub(super) fn resolve_type(&mut self, ty: &mut TypeAnnotation, subs: &HashMap<String, TypeAnnotation>) {
        match ty {
            TypeAnnotation::Named(name) => {
                if let Some(rep) = subs.get(name) {
                    *ty = rep.clone();
                }
            }
            TypeAnnotation::Generic { name, args } => {
                for a in args.iter_mut() {
                    self.resolve_type(a, subs);
                }
                if self.struct_templates.contains_key(name) {
                    let mangled = self.request_struct(name, args);
                    *ty = TypeAnnotation::Named(mangled);
                }
            }
            TypeAnnotation::Ref { inner } | TypeAnnotation::Ptr { inner } | TypeAnnotation::Dyn(inner) => {
                self.resolve_type(inner, subs);
            }
            TypeAnnotation::Fn { params, return_type } => {
                for p in params {
                    self.resolve_type(p, subs);
                }
                self.resolve_type(return_type, subs);
            }
            TypeAnnotation::Union(variants) => {
                for v in variants {
                    self.resolve_type(v, subs);
                }
            }
            TypeAnnotation::ErrorUnion { ok, err } => {
                self.resolve_type(ok, subs);
                self.resolve_type(err, subs);
            }
        }
    }

    pub(super) fn request_struct(&mut self, base: &str, args: &[TypeAnnotation]) -> String {
        let mangled = mangle_name(base, args);
        if self.seen.insert(mangled.clone()) {
            if let Some(mut s) = self.struct_templates.get(base).cloned() {
                let mut subs: HashMap<String, TypeAnnotation> =
                    s.type_params.iter().cloned().zip(args.iter().cloned()).collect();
                subs.insert("Self".to_string(), TypeAnnotation::Named(mangled.clone()));

                s.name = mangled.clone();
                s.type_params.clear();
                for f in &mut s.fields {
                    self.resolve_type(&mut f.type_ann, &subs);
                }
                for m in s.methods.values_mut() {
                    self.resolve_fn_sig(m, &subs);
                }
                self.struct_subs.insert(mangled.clone(), subs);
                self.inst_structs.insert(mangled.clone(), s);
                self.queue.push_back(WorkItem::Struct(mangled.clone()));
            }
        }
        mangled
    }

    pub(super) fn request_fn(&mut self, base: &str, args: &[TypeAnnotation]) -> String {
        let mangled = mangle_name(base, args);
        if self.seen.insert(mangled.clone()) {
            if let Some(mut f) = self.fn_templates.get(base).cloned() {
                let subs: HashMap<String, TypeAnnotation> =
                    f.type_params.iter().cloned().zip(args.iter().cloned()).collect();
                f.name = mangled.clone();
                f.type_params.clear();
                self.resolve_fn_sig(&mut f, &subs);
                self.fn_subs.insert(mangled.clone(), subs);
                self.inst_fns.insert(mangled.clone(), f);
                self.queue.push_back(WorkItem::Fn(mangled.clone()));
            }
        }
        mangled
    }
}
