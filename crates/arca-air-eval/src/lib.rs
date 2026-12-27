//! Reference interpreter for Arca Intermediate Representation (AIR).
//!
//! Serves as the semantic oracle for 2-way differential testing against `arca-backend`.

mod eval_inst;
mod eval_intrinsics;

use arca_air::{AirFunction, AirModule, AirTerminator, AirValue, BlockId, RegisterId};
use arca_typechecker::{PrimitiveType, Type};
use std::collections::HashMap;

const MAX_STEPS: usize = 10_000_000;
const MAX_CALL_DEPTH: usize = 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Fn(String),
    Closure { fn_name: String, env: Vec<Value> },
    Struct(String, HashMap<String, Value>),
    Ptr(usize),
    Void,
}

impl Value {
    pub(crate) fn default_for_type(ty: &Type) -> Self {
        match ty {
            Type::Primitive(PrimitiveType::F32 | PrimitiveType::F64) => Value::Float(0.0),
            Type::Primitive(PrimitiveType::Bool) => Value::Bool(false),
            Type::Primitive(PrimitiveType::String) => Value::Str(String::new()),
            Type::Primitive(PrimitiveType::Void) => Value::Void,
            _ => Value::Int(0),
        }
    }

    pub(crate) fn as_int(&self) -> Result<i64, EvalError> {
        match self {
            Value::Int(n) => Ok(*n),
            Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
            Value::Float(f) => Ok(*f as i64),
            other => Err(EvalError(format!("expected int, got {:?}", other))),
        }
    }

    pub(crate) fn as_bool(&self) -> Result<bool, EvalError> {
        match self {
            Value::Bool(b) => Ok(*b),
            Value::Int(n) => Ok(*n != 0),
            other => Err(EvalError(format!("expected bool, got {:?}", other))),
        }
    }

    fn format_for_print(&self) -> String {
        match self {
            Value::Int(n) => n.to_string(),
            Value::Float(f) => f.to_string(),
            Value::Bool(b) => if *b { "1".to_string() } else { "0".to_string() },
            Value::Str(s) => s.clone(),
            Value::Fn(name) => format!("fn({})", name),
            Value::Closure { fn_name, .. } => format!("closure({})", fn_name),
            Value::Struct(name, fields) => format!("{}({:?})", name, fields),
            Value::Ptr(addr) => format!("0x{:x}", addr),
            Value::Void => String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvalError(pub String);

impl std::fmt::Display for EvalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AIR eval error: {}", self.0)
    }
}

impl std::error::Error for EvalError {}

#[derive(Debug, Clone, PartialEq)]
pub struct EvalOutput {
    pub stdout: String,
    pub exit_code: i32,
    pub return_value: Value,
}

pub struct AirEvaluator<'a> {
    pub(crate) module: &'a AirModule,
    pub(crate) memory: Vec<Value>,
    pub(crate) vecs: Vec<Vec<Value>>,
    pub(crate) stdout: String,
    pub(crate) last_error: i64,
    pub(crate) steps: usize,
    pub(crate) handlers: Vec<Handler>,
    pub(crate) pending_throw: Option<Value>,
    pub(crate) current_throw: Option<Value>,
}

pub(crate) struct Handler {
    pub(crate) depth: usize,
    pub(crate) block: BlockId,
}

impl<'a> AirEvaluator<'a> {
    pub fn new(module: &'a AirModule) -> Self {
        Self {
            module,
            memory: Vec::new(),
            vecs: Vec::new(),
            stdout: String::new(),
            last_error: 0,
            steps: 0,
            handlers: Vec::new(),
            pending_throw: None,
            current_throw: None,
        }
    }

    pub fn eval_main(&mut self) -> Result<EvalOutput, EvalError> {
        let main_fn = self.module.functions.get("main")
            .ok_or_else(|| EvalError("no 'main' function in AIR module".to_string()))?;

        let ret = self.eval_function(main_fn, &[], 0).map_err(|e| match &self.pending_throw {
            Some(v) => EvalError(format!("uncaught exception: {}", v.format_for_print())),
            None => e,
        })?;
        let exit_code = match &ret {
            Value::Int(n) => *n as i32,
            _ => 0,
        };
        Ok(EvalOutput {
            stdout: std::mem::take(&mut self.stdout),
            exit_code,
            return_value: ret,
        })
    }

    pub(crate) fn eval_function(
        &mut self,
        func: &AirFunction,
        args: &[Value],
        depth: usize,
    ) -> Result<Value, EvalError> {
        if depth >= MAX_CALL_DEPTH {
            return Err(EvalError(format!("call stack overflow in '{}'", func.name)));
        }

        let mut regs: HashMap<RegisterId, Value> = HashMap::new();
        for (i, reg) in func.param_registers.iter().enumerate() {
            regs.insert(*reg, args.get(i).cloned().unwrap_or(Value::Void));
        }

        let block_map: HashMap<BlockId, usize> = func.blocks.iter().enumerate().map(|(i, b)| (b.id, i)).collect();
        let mut current_block_id = func.entry_block;

        'blocks: loop {
            let block_idx = *block_map.get(&current_block_id).ok_or_else(|| {
                EvalError(format!("missing block {:?} in function '{}'", current_block_id, func.name))
            })?;
            let block = &func.blocks[block_idx];

            for instr in &block.instructions {
                self.steps += 1;
                if self.steps > MAX_STEPS {
                    return Err(EvalError("execution step limit exceeded".to_string()));
                }
                if let Err(err) = self.exec_instruction(instr, &mut regs, depth) {
                    let thrown = match self.pending_throw.take() {
                        Some(v) => v,
                        None => return Err(err),
                    };
                    while self.handlers.last().map_or(false, |h| h.depth > depth) {
                        self.handlers.pop();
                    }
                    match self.handlers.last() {
                        Some(h) if h.depth == depth => {
                            self.current_throw = Some(thrown);
                            current_block_id = h.block;
                            continue 'blocks;
                        }
                        _ => {
                            self.pending_throw = Some(thrown);
                            return Err(err);
                        }
                    }
                }
            }

            self.steps += 1;
            if self.steps > MAX_STEPS {
                return Err(EvalError("execution step limit exceeded".to_string()));
            }

            match &block.terminator {
                AirTerminator::Br(next) => current_block_id = *next,
                AirTerminator::CondBr { cond, then_block, else_block } => {
                    let c = self.resolve_val(cond, &regs)?.as_bool()?;
                    current_block_id = if c { *then_block } else { *else_block };
                }
                AirTerminator::Ret(opt_val) => {
                    return match opt_val {
                        Some(v) => self.resolve_val(v, &regs),
                        None => Ok(Value::Void),
                    };
                }
                AirTerminator::Unreachable => {
                    return Err(EvalError(format!("reached Unreachable in '{}'", func.name)));
                }
            }
        }
    }

    pub(crate) fn resolve_val(
        &self,
        val: &AirValue,
        regs: &HashMap<RegisterId, Value>,
    ) -> Result<Value, EvalError> {
        match val {
            AirValue::ConstInt(n) => Ok(Value::Int(*n)),
            AirValue::ConstFloat(f) => Ok(Value::Float(*f)),
            AirValue::ConstBool(b) => Ok(Value::Bool(*b)),
            AirValue::ConstString(s) => Ok(Value::Str(s.clone())),
            AirValue::FnRef(name) => Ok(Value::Fn(name.clone())),
            AirValue::Register(r) => regs.get(r).cloned()
                .ok_or_else(|| EvalError(format!("uninitialized register {:?}", r))),
        }
    }
}

pub fn eval_module(module: &AirModule) -> Result<EvalOutput, EvalError> {
    AirEvaluator::new(module).eval_main()
}

#[cfg(test)]
mod tests {
    use super::*;
    use arca_air::AirBuilder;
    use arca_hir::Lowerer;
    use arca_lexer::Lexer;
    use arca_parser::Parser;

    fn run_src(src: &str) -> EvalOutput {
        let mut parser = Parser::new(Lexer::new(src));
        let prog = parser.parse_program();
        assert!(parser.diagnostics().is_empty(), "parse errors: {:?}", parser.diagnostics());
        let hir = Lowerer::new().lower_program(&prog);
        let air = AirBuilder::new().build_module(&hir);
        eval_module(&air).expect("AIR eval failed")
    }

    #[test]
    fn test_eval_fib_and_println() {
        let out = run_src(r#"
            fn fib(n: i32) -> i32 { if n <= 1 { n } else { fib(n - 1) + fib(n - 2) } }
            fn main() { println(fib(10)); }
        "#);
        assert_eq!(out.stdout, "55\n");
        assert_eq!(out.exit_code, 0);
    }

    #[test]
    fn test_eval_string_concat() {
        let out = run_src(r#"fn main() { let s = "hello " + "arca"; println(s); }"#);
        assert_eq!(out.stdout, "hello arca\n");
    }
}
