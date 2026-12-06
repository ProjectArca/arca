//! Built-in and intrinsic function calls for the AIR reference evaluator.

use crate::{AirEvaluator, EvalError, Handler, Value};
use arca_air::BlockId;

impl<'a> AirEvaluator<'a> {
    pub(crate) fn exec_call(
        &mut self,
        fn_name: &str,
        args: &[Value],
        depth: usize,
    ) -> Result<Value, EvalError> {
        let str_arg = |i: usize| -> &str {
            match args.get(i) {
                Some(Value::Str(s)) => s.as_str(),
                _ => "",
            }
        };
        let int_arg = |i: usize| -> Result<i64, EvalError> {
            Ok(args.get(i).map(|v| v.as_int()).transpose()?.unwrap_or(0))
        };

        match fn_name {
            "println" => {
                for a in args { self.stdout.push_str(&a.format_for_print()); }
                self.stdout.push('\n');
                Ok(Value::Void)
            }
            "print" => {
                for a in args { self.stdout.push_str(&a.format_for_print()); }
                Ok(Value::Void)
            }
            "__arca_to_string" | "__arca_int_to_str" => Ok(Value::Str(int_arg(0)?.to_string())),
            "__arca_f64_to_str" => {
                let f = match args.first() {
                    Some(Value::Float(v)) => *v,
                    Some(Value::Int(n)) => *n as f64,
                    _ => 0.0,
                };
                Ok(Value::Str(format!("{}", f)))
            }
            "__arca_bool_to_str" => {
                let b = args.first().map(|v| v.as_bool()).transpose()?.unwrap_or(false);
                Ok(Value::Str(if b { "true" } else { "false" }.to_string()))
            }
            "unix_ms" | "arca_unix_ms" => {
                let ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64)
                    .unwrap_or(0);
                Ok(Value::Int(ms))
            }
            "__arca_parse_int" | "__arca_parse_i64" | "arca_parse_i64" => {
                let s = match args.first() {
                    Some(Value::Str(s)) => s.trim().parse::<i64>().unwrap_or(0),
                    Some(v) => v.as_int().unwrap_or(0),
                    None => 0,
                };
                Ok(Value::Int(s))
            }
            "__arca_starts_with" => Ok(Value::Int(if str_arg(0).starts_with(str_arg(1)) { 1 } else { 0 })),
            "__arca_ends_with" => Ok(Value::Int(if str_arg(0).ends_with(str_arg(1)) { 1 } else { 0 })),
            "__arca_str_contains" => Ok(Value::Int(if str_arg(0).contains(str_arg(1)) { 1 } else { 0 })),
            "__arca_str_trim" => Ok(Value::Str(str_arg(0).trim().to_string())),
            "__arca_str_slice" => {
                let s = str_arg(0);
                let start = int_arg(1)? as usize;
                Ok(Value::Str(if start <= s.len() { s[start..].to_string() } else { String::new() }))
            }
            "__arca_str_rfind" => {
                let pat = str_arg(1).chars().next().unwrap_or('\0');
                Ok(Value::Int(str_arg(0).rfind(pat).map(|i| i as i64).unwrap_or(-1)))
            }
            "__enum_tag" => Ok(Value::Int(int_arg(0)?)),
            "fail" => {
                let mut m = std::collections::HashMap::new();
                m.insert("is_err".to_string(), Value::Bool(true));
                m.insert("err".to_string(), args.first().cloned().unwrap_or(Value::Str("error".to_string())));
                Ok(Value::Struct("__arca_eu".to_string(), m))
            }
            "__arca_eu_into_err" => Ok(args.first().cloned().unwrap_or(Value::Void)),
            "__arca_eu_is_err" => {
                let is_err = matches!(
                    args.first(),
                    Some(Value::Struct(n, f)) if n == "__arca_eu" && f.get("is_err") == Some(&Value::Bool(true))
                );
                Ok(Value::Bool(is_err))
            }
            "__arca_eu_unwrap" => match args.first() {
                Some(Value::Struct(n, f)) if n == "__arca_eu" => Ok(f.get("ok").cloned().unwrap_or(Value::Int(0))),
                Some(v) => Ok(v.clone()),
                None => Ok(Value::Int(0)),
            },
            "__arca_throw" => {
                self.pending_throw = Some(args.first().cloned().unwrap_or(Value::Int(0)));
                Err(EvalError("throw".to_string()))
            }
            "__arca_try_push" => {
                self.handlers.push(Handler { depth, block: BlockId(int_arg(0)? as u32) });
                Ok(Value::Int(0))
            }
            "__arca_try_pop" => {
                self.handlers.pop();
                Ok(Value::Int(0))
            }
            "__arca_setjmp" => Ok(Value::Int(1)),
            "__arca_try_value" => Ok(self.current_throw.take().unwrap_or(Value::Int(0))),
            "__arca_clear_last_error" => { self.last_error = 0; Ok(Value::Void) }
            "__arca_get_last_error" => Ok(Value::Int(self.last_error)),
            "__arca_uncaught_throw" => Err(EvalError("uncaught exception".to_string())),
            "abs" => Ok(Value::Int(int_arg(0)?.abs())),
            "min" => Ok(Value::Int(int_arg(0)?.min(int_arg(1)?))),
            "max" => Ok(Value::Int(int_arg(0)?.max(int_arg(1)?))),
            "clamp" => Ok(Value::Int(int_arg(0)?.clamp(int_arg(1)?, int_arg(2)?))),
            "sqrt" => Ok(Value::Int((int_arg(0)? as f64).sqrt() as i64)),
            "pow" => Ok(Value::Int((int_arg(0)? as f64).powf(int_arg(1)? as f64) as i64)),
            "arca_vec_new" => {
                let handle = self.vecs.len() as i64;
                self.vecs.push(Vec::new());
                Ok(Value::Int(handle))
            }
            "arca_vec_push" => {
                let handle = int_arg(0)? as usize;
                let val = args.get(1).cloned().unwrap_or(Value::Int(0));
                let vec = self.vecs.get_mut(handle)
                    .ok_or_else(|| EvalError(format!("invalid vec handle {}", handle)))?;
                vec.push(val);
                Ok(Value::Void)
            }
            "arca_vec_get" => {
                let handle = int_arg(0)? as usize;
                let idx = int_arg(1)? as usize;
                let vec = self.vecs.get(handle)
                    .ok_or_else(|| EvalError(format!("invalid vec handle {}", handle)))?;
                Ok(vec.get(idx).cloned().unwrap_or(Value::Int(0)))
            }
            "arca_vec_set" => {
                let handle = int_arg(0)? as usize;
                let idx = int_arg(1)? as usize;
                let val = args.get(2).cloned().unwrap_or(Value::Int(0));
                let vec = self.vecs.get_mut(handle)
                    .ok_or_else(|| EvalError(format!("invalid vec handle {}", handle)))?;
                if idx < vec.len() { vec[idx] = val; }
                Ok(Value::Void)
            }
            "arca_vec_len" => {
                let handle = int_arg(0)? as usize;
                let vec = self.vecs.get(handle)
                    .ok_or_else(|| EvalError(format!("invalid vec handle {}", handle)))?;
                Ok(Value::Int(vec.len() as i64))
            }
            _ => {
                if let Some(callee) = self.module.functions.get(fn_name) {
                    self.eval_function(callee, args, depth + 1)
                } else {
                    Err(EvalError(format!("unknown function '{}'", fn_name)))
                }
            }
        }
    }
}
