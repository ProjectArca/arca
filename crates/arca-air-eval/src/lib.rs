//! Reference interpreter for Arca Intermediate Representation (AIR).
//!
//! Serves as the semantic oracle for 2-way differential testing against `arca-backend`.

use arca_air::{AirFunction, AirInstruction, AirModule, AirTerminator, AirValue, BlockId, RegisterId};
use arca_ast::BinaryOp;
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
    Struct(String, HashMap<String, Value>),
    Ptr(usize),
    Void,
}

impl Value {
    fn default_for_type(ty: &Type) -> Self {
        match ty {
            Type::Primitive(PrimitiveType::F32 | PrimitiveType::F64) => Value::Float(0.0),
            Type::Primitive(PrimitiveType::Bool) => Value::Bool(false),
            Type::Primitive(PrimitiveType::String) => Value::Str(String::new()),
            Type::Primitive(PrimitiveType::Void) => Value::Void,
            _ => Value::Int(0),
        }
    }

    fn as_int(&self) -> Result<i64, EvalError> {
        match self {
            Value::Int(n) => Ok(*n),
            Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
            Value::Float(f) => Ok(*f as i64),
            other => Err(EvalError(format!("expected int, got {:?}", other))),
        }
    }

    fn as_bool(&self) -> Result<bool, EvalError> {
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
    module: &'a AirModule,
    memory: Vec<Value>,
    vecs: Vec<Vec<Value>>,
    stdout: String,
    last_error: i64,
    steps: usize,
    /// `try` handlers currently armed, innermost last.
    handlers: Vec<Handler>,
    /// Value in flight while a `throw` unwinds to a handler.
    pending_throw: Option<Value>,
    /// Value delivered to the handler that is being entered.
    current_throw: Option<Value>,
}

/// A `try` handler armed in the frame at call depth `depth`; a `throw` jumps to
/// its block, whatever AIR frames it has to leave first.
struct Handler {
    depth: usize,
    block: BlockId,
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
        let main_fn = self
            .module
            .functions
            .get("main")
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

    fn eval_function(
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
            let val = args.get(i).cloned().unwrap_or(Value::Void);
            regs.insert(*reg, val);
        }

        let block_map: HashMap<BlockId, usize> = func
            .blocks
            .iter()
            .enumerate()
            .map(|(idx, b)| (b.id, idx))
            .collect();

        let mut current_block_id = func.entry_block;

        'blocks: loop {
            let block_idx = *block_map.get(&current_block_id).ok_or_else(|| {
                EvalError(format!(
                    "missing block {:?} in function '{}'",
                    current_block_id, func.name
                ))
            })?;
            let block = &func.blocks[block_idx];

            for instr in &block.instructions {
                self.steps += 1;
                if self.steps > MAX_STEPS {
                    return Err(EvalError("execution step limit exceeded".to_string()));
                }
                if let Err(err) = self.exec_instruction(instr, &mut regs, depth) {
                    // A `throw` unwinds to the innermost handler. Handlers armed by
                    // frames that are being left no longer have a live frame.
                    let thrown = match self.pending_throw.take() {
                        Some(v) => v,
                        None => return Err(err),
                    };
                    while self.handlers.last().map_or(false, |h| h.depth > depth) {
                        self.handlers.pop();
                    }
                    match self.handlers.last() {
                        Some(h) if h.depth == depth => {
                            // Not popped here: the handler block pops it itself,
                            // exactly like the C runtime leaves the frame on the
                            // stack for the handler to release.
                            self.current_throw = Some(thrown);
                            current_block_id = h.block;
                            continue 'blocks;
                        }
                        _ => {
                            // Not ours: keep unwinding through the caller.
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
                AirTerminator::Br(next) => {
                    current_block_id = *next;
                }
                AirTerminator::CondBr {
                    cond,
                    then_block,
                    else_block,
                } => {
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
                    return Err(EvalError(format!(
                        "reached Unreachable in '{}'",
                        func.name
                    )));
                }
            }
        }
    }

    fn resolve_val(
        &self,
        val: &AirValue,
        regs: &HashMap<RegisterId, Value>,
    ) -> Result<Value, EvalError> {
        match val {
            AirValue::ConstInt(n) => Ok(Value::Int(*n)),
            AirValue::ConstFloat(f) => Ok(Value::Float(*f)),
            AirValue::ConstBool(b) => Ok(Value::Bool(*b)),
            AirValue::ConstString(s) => Ok(Value::Str(s.clone())),
            AirValue::Register(r) => regs
                .get(r)
                .cloned()
                .ok_or_else(|| EvalError(format!("uninitialized register {:?}", r))),
        }
    }

    fn exec_instruction(
        &mut self,
        instr: &AirInstruction,
        regs: &mut HashMap<RegisterId, Value>,
        depth: usize,
    ) -> Result<(), EvalError> {
        match instr {
            AirInstruction::Alloca { target, ty } => {
                let slot = self.memory.len();
                self.memory.push(Value::default_for_type(ty));
                regs.insert(*target, Value::Ptr(slot));
            }
            AirInstruction::Load { target, ptr, .. } => {
                let val = match regs.get(ptr) {
                    Some(Value::Ptr(slot)) => self
                        .memory
                        .get(*slot)
                        .cloned()
                        .ok_or_else(|| EvalError(format!("dangling ptr slot {}", slot)))?,
                    Some(other) => other.clone(),
                    None => return Err(EvalError(format!("load from uninitialized {:?}", ptr))),
                };
                regs.insert(*target, val);
            }
            AirInstruction::Store { ptr, val } => {
                let resolved = self.resolve_val(val, regs)?;
                match regs.get(ptr).cloned() {
                    Some(Value::Ptr(slot)) => {
                        if slot >= self.memory.len() {
                            return Err(EvalError(format!("out of bounds ptr slot {}", slot)));
                        }
                        self.memory[slot] = resolved;
                    }
                    _ => {
                        regs.insert(*ptr, resolved);
                    }
                }
            }
            AirInstruction::Binary {
                target,
                op,
                left,
                right,
            } => {
                let l = self.resolve_val(left, regs)?;
                let r = self.resolve_val(right, regs)?;
                let out = eval_binary(*op, l, r)?;
                regs.insert(*target, out);
            }
            AirInstruction::Call {
                target,
                fn_name,
                args,
            } => {
                let mut eval_args = Vec::with_capacity(args.len());
                for a in args {
                    eval_args.push(self.resolve_val(a, regs)?);
                }
                let result = self.exec_call(fn_name, &eval_args, depth)?;
                if let Some(t) = target {
                    regs.insert(*t, result);
                }
            }
            AirInstruction::StructInit {
                target,
                struct_name,
                fields,
            } => {
                let mut map = HashMap::new();
                for (fname, fval) in fields {
                    map.insert(fname.clone(), self.resolve_val(fval, regs)?);
                }
                regs.insert(*target, Value::Struct(struct_name.clone(), map));
            }
            AirInstruction::FieldLoad {
                target,
                object,
                field,
            } => {
                let obj_val = match regs.get(object) {
                    Some(Value::Ptr(slot)) => self
                        .memory
                        .get(*slot)
                        .cloned()
                        .ok_or_else(|| EvalError(format!("dangling ptr slot {}", slot)))?,
                    Some(other) => other.clone(),
                    None => {
                        return Err(EvalError(format!(
                            "field load on uninitialized {:?}",
                            object
                        )))
                    }
                };
                match obj_val {
                    Value::Struct(_, fields) => {
                        let fval = fields.get(field).cloned().unwrap_or(Value::Int(0));
                        regs.insert(*target, fval);
                    }
                    other => {
                        return Err(EvalError(format!(
                            "field '{}' access on non-struct {:?}",
                            field, other
                        )))
                    }
                }
            }
            AirInstruction::Ref { target, source } => {
                let val = regs
                    .get(source)
                    .cloned()
                    .ok_or_else(|| EvalError(format!("ref of uninitialized {:?}", source)))?;
                match val {
                    Value::Ptr(slot) => {
                        regs.insert(*target, Value::Ptr(slot));
                    }
                    other => {
                        let slot = self.memory.len();
                        self.memory.push(other);
                        regs.insert(*target, Value::Ptr(slot));
                    }
                }
            }
            AirInstruction::Deref { target, ptr } => {
                let val = match regs.get(ptr) {
                    Some(Value::Ptr(slot)) => self
                        .memory
                        .get(*slot)
                        .cloned()
                        .ok_or_else(|| EvalError(format!("dangling ptr slot {}", slot)))?,
                    Some(other) => other.clone(),
                    None => return Err(EvalError(format!("deref of uninitialized {:?}", ptr))),
                };
                regs.insert(*target, val);
            }
        }
        Ok(())
    }

    fn exec_call(
        &mut self,
        fn_name: &str,
        args: &[Value],
        depth: usize,
    ) -> Result<Value, EvalError> {
        match fn_name {
            "println" => {
                for a in args {
                    self.stdout.push_str(&a.format_for_print());
                }
                self.stdout.push('\n');
                Ok(Value::Void)
            }
            "print" => {
                for a in args {
                    self.stdout.push_str(&a.format_for_print());
                }
                Ok(Value::Void)
            }
            "__arca_to_string" | "__arca_int_to_str" => {
                let n = args.first().map(|v| v.as_int()).transpose()?.unwrap_or(0);
                Ok(Value::Str(n.to_string()))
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
            "__arca_starts_with" => {
                let s = match args.first() {
                    Some(Value::Str(s)) => s.as_str(),
                    _ => "",
                };
                let p = match args.get(1) {
                    Some(Value::Str(p)) => p.as_str(),
                    _ => "",
                };
                Ok(Value::Int(if s.starts_with(p) { 1 } else { 0 }))
            }
            "__arca_ends_with" => {
                let s = match args.first() {
                    Some(Value::Str(s)) => s.as_str(),
                    _ => "",
                };
                let p = match args.get(1) {
                    Some(Value::Str(p)) => p.as_str(),
                    _ => "",
                };
                Ok(Value::Int(if s.ends_with(p) { 1 } else { 0 }))
            }
            "__arca_str_contains" => {
                let s = match args.first() {
                    Some(Value::Str(s)) => s.as_str(),
                    _ => "",
                };
                let p = match args.get(1) {
                    Some(Value::Str(p)) => p.as_str(),
                    _ => "",
                };
                Ok(Value::Int(if s.contains(p) { 1 } else { 0 }))
            }
            "__arca_str_trim" => {
                let s = match args.first() {
                    Some(Value::Str(s)) => s.trim().to_string(),
                    _ => String::new(),
                };
                Ok(Value::Str(s))
            }
            "__arca_str_slice" => {
                let s = match args.first() {
                    Some(Value::Str(s)) => s.as_str(),
                    _ => "",
                };
                let start = args.get(1).map(|v| v.as_int()).transpose()?.unwrap_or(0) as usize;
                let sliced = if start <= s.len() { &s[start..] } else { "" };
                Ok(Value::Str(sliced.to_string()))
            }
            "__arca_str_rfind" => {
                let s = match args.first() {
                    Some(Value::Str(s)) => s.as_str(),
                    _ => "",
                };
                let pat = match args.get(1) {
                    Some(Value::Str(p)) => p.chars().next().unwrap_or('\0'),
                    _ => '\0',
                };
                let idx = s.rfind(pat).map(|i| i as i64).unwrap_or(-1);
                Ok(Value::Int(idx))
            }
            "__enum_tag" => {
                let tag = args.first().map(|v| v.as_int()).transpose()?.unwrap_or(0);
                Ok(Value::Int(tag))
            }
            "__arca_throw" => {
                self.pending_throw = Some(args.first().cloned().unwrap_or(Value::Int(0)));
                Err(EvalError("throw".to_string()))
            }
            "__arca_try_push" => {
                let block = BlockId(args.first().map(|v| v.as_int()).transpose()?.unwrap_or(0) as u32);
                self.handlers.push(Handler { depth, block });
                Ok(Value::Int(0))
            }
            "__arca_try_pop" => {
                self.handlers.pop();
                Ok(Value::Int(0))
            }
            // The body is entered first; a `throw` jumps to the handler directly.
            "__arca_setjmp" => Ok(Value::Int(1)),
            "__arca_try_value" => Ok(self.current_throw.take().unwrap_or(Value::Int(0))),
            "__arca_clear_last_error" => {
                self.last_error = 0;
                Ok(Value::Void)
            }
            "__arca_get_last_error" => Ok(Value::Int(self.last_error)),
            "__arca_uncaught_throw" => Err(EvalError("uncaught exception".to_string())),
            "abs" => {
                let x = args.first().map(|v| v.as_int()).transpose()?.unwrap_or(0);
                Ok(Value::Int(x.abs()))
            }
            "min" => {
                let a = args.first().map(|v| v.as_int()).transpose()?.unwrap_or(0);
                let b = args.get(1).map(|v| v.as_int()).transpose()?.unwrap_or(0);
                Ok(Value::Int(a.min(b)))
            }
            "max" => {
                let a = args.first().map(|v| v.as_int()).transpose()?.unwrap_or(0);
                let b = args.get(1).map(|v| v.as_int()).transpose()?.unwrap_or(0);
                Ok(Value::Int(a.max(b)))
            }
            "clamp" => {
                let x = args.first().map(|v| v.as_int()).transpose()?.unwrap_or(0);
                let lo = args.get(1).map(|v| v.as_int()).transpose()?.unwrap_or(0);
                let hi = args.get(2).map(|v| v.as_int()).transpose()?.unwrap_or(0);
                Ok(Value::Int(x.clamp(lo, hi)))
            }
            "sqrt" => {
                let x = args.first().map(|v| v.as_int()).transpose()?.unwrap_or(0) as f64;
                Ok(Value::Int(x.sqrt() as i64))
            }
            "pow" => {
                let x = args.first().map(|v| v.as_int()).transpose()?.unwrap_or(0) as f64;
                let y = args.get(1).map(|v| v.as_int()).transpose()?.unwrap_or(0) as f64;
                Ok(Value::Int(x.powf(y) as i64))
            }
            "arca_vec_new" => {
                let handle = self.vecs.len() as i64;
                self.vecs.push(Vec::new());
                Ok(Value::Int(handle))
            }
            "arca_vec_push" => {
                let handle = args.first().map(|v| v.as_int()).transpose()?.unwrap_or(-1) as usize;
                let val = args.get(1).cloned().unwrap_or(Value::Int(0));
                let vec = self
                    .vecs
                    .get_mut(handle)
                    .ok_or_else(|| EvalError(format!("invalid vec handle {}", handle)))?;
                vec.push(val);
                Ok(Value::Void)
            }
            "arca_vec_get" => {
                let handle = args.first().map(|v| v.as_int()).transpose()?.unwrap_or(-1) as usize;
                let idx = args.get(1).map(|v| v.as_int()).transpose()?.unwrap_or(-1) as usize;
                let vec = self
                    .vecs
                    .get(handle)
                    .ok_or_else(|| EvalError(format!("invalid vec handle {}", handle)))?;
                Ok(vec.get(idx).cloned().unwrap_or(Value::Int(0)))
            }
            "arca_vec_set" => {
                let handle = args.first().map(|v| v.as_int()).transpose()?.unwrap_or(-1) as usize;
                let idx = args.get(1).map(|v| v.as_int()).transpose()?.unwrap_or(-1) as usize;
                let val = args.get(2).cloned().unwrap_or(Value::Int(0));
                let vec = self
                    .vecs
                    .get_mut(handle)
                    .ok_or_else(|| EvalError(format!("invalid vec handle {}", handle)))?;
                if idx < vec.len() {
                    vec[idx] = val;
                }
                Ok(Value::Void)
            }
            "arca_vec_len" => {
                let handle = args.first().map(|v| v.as_int()).transpose()?.unwrap_or(-1) as usize;
                let vec = self
                    .vecs
                    .get(handle)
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

fn eval_binary(op: BinaryOp, left: Value, right: Value) -> Result<Value, EvalError> {
    if let (Value::Str(ls), Value::Str(rs)) = (&left, &right) {
        return match op {
            BinaryOp::Add => Ok(Value::Str(format!("{}{}", ls, rs))),
            BinaryOp::Equal => Ok(Value::Bool(ls == rs)),
            BinaryOp::NotEqual => Ok(Value::Bool(ls != rs)),
            _ => Err(EvalError(format!("unsupported string binary op {:?}", op))),
        };
    }

    if let (Value::Float(lf), Value::Float(rf)) = (&left, &right) {
        return match op {
            BinaryOp::Add => Ok(Value::Float(lf + rf)),
            BinaryOp::Sub => Ok(Value::Float(lf - rf)),
            BinaryOp::Mul => Ok(Value::Float(lf * rf)),
            BinaryOp::Div => Ok(Value::Float(lf / rf)),
            BinaryOp::Rem => Ok(Value::Float(lf % rf)),
            BinaryOp::Equal => Ok(Value::Bool(lf == rf)),
            BinaryOp::NotEqual => Ok(Value::Bool(lf != rf)),
            BinaryOp::Less => Ok(Value::Bool(lf < rf)),
            BinaryOp::LessEqual => Ok(Value::Bool(lf <= rf)),
            BinaryOp::Greater => Ok(Value::Bool(lf > rf)),
            BinaryOp::GreaterEqual => Ok(Value::Bool(lf >= rf)),
            _ => Err(EvalError(format!("unsupported float binary op {:?}", op))),
        };
    }

    let l = left.as_int()?;
    let r = right.as_int()?;
    Ok(match op {
        BinaryOp::Add => Value::Int(l.wrapping_add(r)),
        BinaryOp::Sub => Value::Int(l.wrapping_sub(r)),
        BinaryOp::Mul => Value::Int(l.wrapping_mul(r)),
        BinaryOp::Div => {
            if r == 0 {
                return Err(EvalError("division by zero".to_string()));
            }
            Value::Int(l.wrapping_div(r))
        }
        BinaryOp::Rem => {
            if r == 0 {
                return Err(EvalError("modulo by zero".to_string()));
            }
            Value::Int(l.wrapping_rem(r))
        }
        BinaryOp::Equal => Value::Bool(l == r),
        BinaryOp::NotEqual => Value::Bool(l != r),
        BinaryOp::Less => Value::Bool(l < r),
        BinaryOp::LessEqual => Value::Bool(l <= r),
        BinaryOp::Greater => Value::Bool(l > r),
        BinaryOp::GreaterEqual => Value::Bool(l >= r),
        BinaryOp::And => Value::Bool((l != 0) && (r != 0)),
        BinaryOp::Or => Value::Bool((l != 0) || (r != 0)),
    })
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
        let out = run_src(
            r#"
            fn fib(n: i32) -> i32 {
                if n <= 1 { n } else { fib(n - 1) + fib(n - 2) }
            }
            fn main() {
                println(fib(10));
            }
            "#,
        );
        assert_eq!(out.stdout, "55\n");
        assert_eq!(out.exit_code, 0);
    }

    #[test]
    fn test_eval_string_concat() {
        let out = run_src(
            r#"
            fn main() {
                let s = "hello " + "arca";
                println(s);
            }
            "#,
        );
        assert_eq!(out.stdout, "hello arca\n");
    }
}
