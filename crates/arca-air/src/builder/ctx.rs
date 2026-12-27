//! Per-function SSA lowering context, block builder, and loop frames.

use crate::nodes::*;
use arca_hir::HirExpr;
use arca_typechecker::Type;
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
pub(crate) struct BlockBuilder {
    pub(crate) id: BlockId,
    pub(crate) instrs: Vec<AirInstruction>,
}

impl BlockBuilder {
    pub(crate) fn new(id: BlockId) -> Self {
        Self { id, instrs: Vec::new() }
    }
    pub(crate) fn push(&mut self, instr: AirInstruction) {
        self.instrs.push(instr);
    }
    pub(crate) fn finish(self, terminator: AirTerminator) -> BasicBlock {
        BasicBlock { id: self.id, instructions: self.instrs, terminator }
    }
}

pub(crate) struct LoopFrame {
    pub(crate) header_block: BlockId,
    pub(crate) exit_block: BlockId,
    pub(crate) try_depth: usize,
}

pub(crate) struct LoweringCtx {
    pub(crate) blocks: Vec<BasicBlock>,
    pub(crate) current: BlockBuilder,
    pub(crate) loop_stack: Vec<LoopFrame>,
    pub(crate) try_depth: usize,
    pub(crate) param_regs: Vec<RegisterId>,
    pub(crate) last_expr_value: Option<AirValue>,
    pub(crate) defer_stack: Vec<HirExpr>,
    pub(crate) owned_drops: Vec<(String, String, RegisterId)>,
    pub(crate) moved_vars: HashSet<String>,
    pub(crate) reg_structs: HashMap<RegisterId, String>,
    pub(crate) eu_ok_structs: HashMap<RegisterId, String>,
    pub(crate) reg_types: HashMap<RegisterId, Type>,
    pub(crate) slot_types: HashMap<RegisterId, Type>,
}

impl LoweringCtx {
    pub(crate) fn new(entry_id: BlockId) -> Self {
        Self {
            blocks: Vec::new(),
            current: BlockBuilder::new(entry_id),
            loop_stack: Vec::new(),
            try_depth: 0,
            param_regs: Vec::new(),
            last_expr_value: None,
            defer_stack: Vec::new(),
            owned_drops: Vec::new(),
            moved_vars: HashSet::new(),
            reg_structs: HashMap::new(),
            eu_ok_structs: HashMap::new(),
            reg_types: HashMap::new(),
            slot_types: HashMap::new(),
        }
    }

    pub(crate) fn push_loop(&mut self, header: BlockId, exit: BlockId) {
        self.loop_stack.push(LoopFrame {
            header_block: header,
            exit_block: exit,
            try_depth: self.try_depth,
        });
    }

    pub(crate) fn try_pops_for_loop_exit(&self) -> usize {
        self.loop_stack.last().map_or(0, |f| self.try_depth.saturating_sub(f.try_depth))
    }

    pub(crate) fn pop_loop(&mut self) {
        self.loop_stack.pop();
    }
    pub(crate) fn loop_exit(&self) -> Option<BlockId> {
        self.loop_stack.last().map(|f| f.exit_block)
    }
    pub(crate) fn loop_header(&self) -> Option<BlockId> {
        self.loop_stack.last().map(|f| f.header_block)
    }

    pub(crate) fn set_terminator_and_switch(&mut self, terminator: AirTerminator, next_block: BlockId) {
        let new_current = BlockBuilder::new(next_block);
        let old = std::mem::replace(&mut self.current, new_current);
        self.blocks.push(old.finish(terminator));
    }

    pub(crate) fn finish_all(mut self, final_terminator: AirTerminator) -> Vec<BasicBlock> {
        self.blocks.push(self.current.finish(final_terminator));
        self.blocks
    }
}
