//! C struct, enum, union, and function-pointer typedef emission helpers.

use crate::CodeGenerator;
use arca_air::AirValue;
use std::collections::HashSet;

impl CodeGenerator {
    /// Emit struct and error-union typedefs. Structs that embed another struct by
    /// value are emitted after the embedded one.
    pub(crate) fn emit_type_definitions(&mut self) {
        // Payload-less enums are plain tags: their values are the constants themselves.
        let mut plain = self.plain_enums.clone();
        plain.sort();
        for name in plain {
            self.emit(&format!("typedef int32_t {};\n", self.p(&name)));
        }
        if !self.plain_enums.is_empty() {
            self.emit("\n");
        }

        let fn_defs = self.fn_typedefs.clone();
        for (td_name, _) in &fn_defs {
            self.emit(&format!("typedef ArcaClosure* {};\n", td_name));
        }
        if !fn_defs.is_empty() {
            self.emit("\n");
        }

        let mut pending: Vec<String> = self.struct_fields.keys().cloned().collect();
        pending.sort();
        let mut done: HashSet<String> = HashSet::new();
        while !pending.is_empty() {
            let before = pending.len();
            let mut deferred = Vec::new();
            for name in std::mem::take(&mut pending) {
                let embedded: Vec<String> = self.struct_fields[&name]
                    .iter()
                    .filter(|(_, t)| self.struct_fields.contains_key(t) && !done.contains(t))
                    .map(|(_, t)| t.clone())
                    .collect();
                if embedded.is_empty() {
                    self.emit_struct_typedef(&name);
                    done.insert(name);
                } else {
                    deferred.push(name);
                }
            }
            // A cycle cannot exist by value; emit what is left as declared.
            if deferred.len() == before {
                for name in &deferred {
                    self.emit_struct_typedef(name);
                }
                break;
            }
            pending = deferred;
        }
        if !self.struct_fields.is_empty() {
            self.emit("\n");
        }

        let mut unions: Vec<(String, (String, String))> =
            self.eu_members.iter().map(|(n, m)| (n.clone(), m.clone())).collect();
        unions.sort();
        for (name, (ok, err)) in unions {
            self.emit(&format!(
                "typedef struct {{ bool is_err; {} ok; {} err; }} {};\n",
                ok, err, name
            ));
        }
        if !self.eu_members.is_empty() {
            self.emit("\n");
        }
        let fn_defs = self.fn_typedefs.clone();
        for (_, line) in &fn_defs {
            self.emit(line);
        }
        if !fn_defs.is_empty() {
            self.emit("\n");
        }
    }

    fn emit_struct_typedef(&mut self, name: &str) {
        let fields = self.struct_fields[name].clone();
        self.emit(&format!("typedef struct {{ /* {} */ ", name));
        for (fname, fty) in &fields {
            self.emit(&format!("{} {}; ", fty, fname));
        }
        self.emit(&format!("}} {};\n", name));
    }
}

/// Field type inferred from a struct literal when the struct has no declared definition.
pub(crate) fn infer_field_c_type(value: &AirValue) -> String {
    match value {
        AirValue::ConstString(_) => "const char*".to_string(),
        AirValue::ConstFloat(_) => "double".to_string(),
        _ => "int64_t".to_string(),
    }
}
