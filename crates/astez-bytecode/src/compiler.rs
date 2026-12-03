use std::collections::HashMap;

use astez_ast::*;
use astez_diagnostics::{Diagnostic, Span};

use crate::chunk::{CompiledModule, Constant, FnProto, TypeDesc, UpvalDesc};
use crate::opcode::{Instr, OpCode};

#[derive(Debug, Clone)]
pub struct CompileOutput {
    pub module: CompiledModule,
    pub diagnostics: Vec<Diagnostic>,
}

/// Compiles a parsed Astez [`Program`] into register bytecode with indexed global slots
/// and immediate integer fast-paths.
pub fn compile_program(program: &Program) -> CompileOutput {
    let mut compiler = Compiler::new();
    let main_proto = compiler.compile_top_level(program);
    CompileOutput {
        module: CompiledModule {
            protos: compiler.protos,
            global_names: compiler.global_names,
            main_proto,
        },
        diagnostics: compiler.diagnostics,
    }
}

#[derive(Debug, Clone)]
struct Local {
    name: String,
    reg: u8,
    depth: usize,
    is_mut: bool,
    is_captured: bool,
}

#[derive(Debug, Clone)]
struct LoopCtx {
    continue_target: Option<usize>,
    continue_jumps: Vec<usize>,
    break_jumps: Vec<usize>,
}

#[derive(Debug, Clone, Copy)]
enum VarLoc {
    Local { reg: u8, is_mut: bool },
    Upval { idx: u8, is_mut: bool },
    Global,
}

struct FnState {
    proto: FnProto,
    locals: Vec<Local>,
    next_reg: u8,
    scope_depth: usize,
    scope_reg_marks: Vec<u8>,
    is_top_level: bool,
    loops: Vec<LoopCtx>,
}

impl FnState {
    fn new(name: impl Into<String>, is_top_level: bool) -> Self {
        Self {
            proto: FnProto::new(name),
            locals: Vec::new(),
            next_reg: 0,
            scope_depth: 0,
            scope_reg_marks: Vec::new(),
            is_top_level,
            loops: Vec::new(),
        }
    }

    fn alloc_reg(&mut self) -> u8 {
        let r = self.next_reg;
        self.next_reg = self.next_reg.checked_add(1).expect("register overflow (>255)");
        if self.next_reg > self.proto.max_regs {
            self.proto.max_regs = self.next_reg;
        }
        r
    }

    fn reserve_up_to(&mut self, reg_end: u8) {
        if reg_end > self.next_reg {
            self.next_reg = reg_end;
        }
        if reg_end > self.proto.max_regs {
            self.proto.max_regs = reg_end;
        }
    }

    fn emit(&mut self, instr: Instr) -> usize {
        self.proto.emit(instr)
    }

    fn add_const(&mut self, c: Constant) -> u16 {
        self.proto.add_constant(c)
    }

    fn current_pc(&self) -> usize {
        self.proto.code.len()
    }

    fn emit_jmp(&mut self, op: OpCode, a: u8) -> usize {
        match op {
            OpCode::Jmp => self.emit(Instr::sj(OpCode::Jmp, 0)),
            _ => self.emit(Instr::asbx(op, a, 0)),
        }
    }

    fn patch_jmp(&mut self, jmp_pc: usize) {
        let target = self.current_pc();
        self.patch_jmp_to(jmp_pc, target);
    }

    fn patch_jmp_to(&mut self, jmp_pc: usize, target_pc: usize) {
        let instr = self.proto.code[jmp_pc];
        let op = instr.opcode();
        let offset = target_pc as isize - (jmp_pc as isize + 1);
        self.proto.code[jmp_pc] = match op {
            OpCode::Jmp => Instr::sj(OpCode::Jmp, offset as i32),
            _ => Instr::asbx(op, instr.a(), offset as i16),
        };
    }

    fn emit_jmp_back(&mut self, target_pc: usize) {
        let pc = self.current_pc();
        let offset = target_pc as isize - (pc as isize + 1);
        self.emit(Instr::sj(OpCode::Jmp, offset as i32));
    }

    fn add_local(&mut self, name: String, reg: u8, is_mut: bool) {
        self.locals.push(Local {
            name,
            reg,
            depth: self.scope_depth,
            is_mut,
            is_captured: false,
        });
    }

    fn begin_scope(&mut self) {
        self.scope_depth += 1;
        self.scope_reg_marks.push(self.next_reg);
    }

    fn end_scope(&mut self) {
        let depth = self.scope_depth;
        self.scope_depth = self.scope_depth.saturating_sub(1);

        let mut lowest_captured: Option<u8> = None;
        while let Some(last) = self.locals.last() {
            if last.depth == depth {
                let loc = self.locals.pop().unwrap();
                if loc.is_captured {
                    lowest_captured = Some(match lowest_captured {
                        Some(prev) => prev.min(loc.reg),
                        None => loc.reg,
                    });
                }
            } else {
                break;
            }
        }
        if let Some(reg) = lowest_captured {
            self.emit(Instr::abc(OpCode::CloseUpvals, reg, 0, 0));
        }
        let mark = self.scope_reg_marks.pop().unwrap_or(0);
        let local_top = self.locals.last().map(|l| l.reg + 1).unwrap_or(0);
        self.next_reg = mark.max(local_top);
    }
}

struct Compiler {
    frames: Vec<FnState>,
    protos: Vec<FnProto>,
    global_names: Vec<String>,
    global_slots: HashMap<String, u16>,
    global_mutability: HashMap<String, bool>,
    diagnostics: Vec<Diagnostic>,
}

impl Compiler {
    fn new() -> Self {
        Self {
            frames: Vec::new(),
            protos: Vec::new(),
            global_names: Vec::new(),
            global_slots: HashMap::new(),
            global_mutability: HashMap::new(),
            diagnostics: Vec::new(),
        }
    }

    fn cur(&self) -> &FnState {
        self.frames.last().expect("no active function frame")
    }

    fn cur_mut(&mut self) -> &mut FnState {
        self.frames.last_mut().expect("no active function frame")
    }

    fn intern_global(&mut self, name: &str) -> u16 {
        if let Some(&slot) = self.global_slots.get(name) {
            return slot;
        }
        let slot = self.global_names.len() as u16;
        self.global_names.push(name.to_string());
        self.global_slots.insert(name.to_string(), slot);
        slot
    }

    fn error(&mut self, code: &str, msg: impl Into<String>, span: Span, label: impl Into<String>) {
        self.diagnostics.push(
            Diagnostic::error(msg)
                .with_code(code)
                .with_label(span, label),
        );
    }

    fn compile_top_level(&mut self, program: &Program) -> usize {
        self.frames.push(FnState::new("<main>", true));

        let len = program.items.len();
        let mut last_value_reg: Option<u8> = None;

        for (idx, stmt) in program.items.iter().enumerate() {
            let is_last = idx + 1 == len;
            if is_last {
                if let StmtKind::ExprStmt(expr) = &stmt.kind {
                    let r = self.cur_mut().alloc_reg();
                    self.compile_expr(expr, r);
                    last_value_reg = Some(r);
                    continue;
                }
            }
            self.compile_stmt(stmt);
        }

        if program.should_auto_call_main() {
            let slot = self.intern_global("main");
            let r = self.cur_mut().alloc_reg();
            self.cur_mut().emit(Instr::abx(OpCode::GetGlobal, r, slot));
            self.cur_mut().emit(Instr::abc(OpCode::Call, r, 0, 0));
            if last_value_reg.is_none() {
                last_value_reg = Some(r);
            }
        }

        if let Some(r) = last_value_reg {
            self.cur_mut().emit(Instr::abc(OpCode::Return, r, 0, 0));
        } else {
            self.cur_mut().emit(Instr::abc(OpCode::ReturnNil, 0, 0, 0));
        }

        let main_state = self.frames.pop().unwrap();
        let idx = self.protos.len();
        self.protos.push(main_state.proto);
        idx
    }

    fn resolve_var(&mut self, frame_idx: usize, name: &str) -> VarLoc {
        for loc in self.frames[frame_idx].locals.iter().rev() {
            if loc.name == name {
                return VarLoc::Local {
                    reg: loc.reg,
                    is_mut: loc.is_mut,
                };
            }
        }

        if frame_idx > 0 && !self.frames[frame_idx - 1].is_top_level {
            match self.resolve_var(frame_idx - 1, name) {
                VarLoc::Local { reg, is_mut } => {
                    for loc in self.frames[frame_idx - 1].locals.iter_mut().rev() {
                        if loc.name == name && loc.reg == reg {
                            loc.is_captured = true;
                            break;
                        }
                    }
                    let up_idx = self.add_upvalue(frame_idx, true, reg);
                    return VarLoc::Upval {
                        idx: up_idx,
                        is_mut,
                    };
                }
                VarLoc::Upval { idx, is_mut } => {
                    let up_idx = self.add_upvalue(frame_idx, false, idx);
                    return VarLoc::Upval {
                        idx: up_idx,
                        is_mut,
                    };
                }
                VarLoc::Global => {}
            }
        }

        VarLoc::Global
    }

    fn add_upvalue(&mut self, frame_idx: usize, is_local: bool, index: u8) -> u8 {
        let upvals = &mut self.frames[frame_idx].proto.upvalues;
        let desc = UpvalDesc { is_local, index };
        if let Some(pos) = upvals.iter().position(|u| *u == desc) {
            return pos as u8;
        }
        let pos = upvals.len();
        assert!(pos <= u8::MAX as usize, "too many captured upvalues (>255)");
        upvals.push(desc);
        pos as u8
    }

    fn is_global_scope(&self) -> bool {
        self.cur().is_top_level && self.cur().scope_depth == 0
    }

    /// If `expr` is a direct local variable (or `self`), returns its register without emitting `MOVE`.
    fn try_local_reg(&mut self, expr: &Expr) -> Option<u8> {
        let name = match &expr.kind {
            ExprKind::Ident(id) => id.name.as_str(),
            ExprKind::SelfRef => "self",
            _ => return None,
        };
        let frame_idx = self.frames.len() - 1;
        match self.resolve_var(frame_idx, name) {
            VarLoc::Local { reg, .. } => Some(reg),
            _ => None,
        }
    }

    /// Compiles an operand into either an existing local register (zero `MOVE`) or a freshly allocated temp.
    fn compile_operand(&mut self, expr: &Expr) -> u8 {
        if let Some(reg) = self.try_local_reg(expr) {
            return reg;
        }
        let r = self.cur_mut().alloc_reg();
        self.compile_expr(expr, r);
        r
    }

    fn literal_to_const(expr: &Expr) -> Option<Constant> {
        match &expr.kind {
            ExprKind::Literal(Literal::Int(v)) => Some(Constant::Int(*v)),
            ExprKind::Literal(Literal::UInt(v)) => Some(Constant::UInt(*v)),
            ExprKind::Literal(Literal::Float(v)) => Some(Constant::Float(*v)),
            ExprKind::Literal(Literal::Bool(b)) => Some(Constant::Bool(*b)),
            ExprKind::Literal(Literal::Nil) => Some(Constant::Nil),
            ExprKind::Literal(Literal::Str(s)) => Some(Constant::Str(s.clone())),
            ExprKind::Literal(Literal::Char(c)) => Some(Constant::Char(*c)),
            _ => None,
        }
    }

    fn emit_named_abc(
        &mut self,
        short_op: OpCode,
        reg_op: OpCode,
        a: u8,
        other: u8,
        name_in_b: bool,
        name: String,
    ) {
        let k = self.cur_mut().add_const(Constant::Str(name));
        if let Ok(k8) = u8::try_from(k) {
            let instr = if name_in_b {
                Instr::abc(short_op, a, k8, other)
            } else {
                Instr::abc(short_op, a, other, k8)
            };
            self.cur_mut().emit(instr);
        } else {
            let saved = self.cur().next_reg;
            let r_k = self.cur_mut().alloc_reg();
            self.cur_mut().emit(Instr::abx(OpCode::LoadConst, r_k, k));
            let instr = if name_in_b {
                Instr::abc(reg_op, a, r_k, other)
            } else {
                Instr::abc(reg_op, a, other, r_k)
            };
            self.cur_mut().emit(instr);
            self.cur_mut().next_reg = saved;
        }
    }

    fn compile_stmt(&mut self, stmt: &Stmt) {
        let saved_reg = self.cur().next_reg;
        match &stmt.kind {
            StmtKind::VarDecl {
                is_mut,
                pattern,
                value,
                ..
            } => {
                // Fast path: local identifier binding compiles directly into its own local register
                if !self.is_global_scope() {
                    if let PatternKind::Ident(ident) = &pattern.kind {
                        let reg = self.cur_mut().alloc_reg();
                        self.compile_expr(value, reg);
                        self.cur_mut().add_local(ident.name.clone(), reg, *is_mut);
                        let local_top = self.cur().locals.last().map(|l| l.reg + 1).unwrap_or(0);
                        self.cur_mut().next_reg = saved_reg.max(local_top);
                        return;
                    }
                }
                let val_reg = self.cur_mut().alloc_reg();
                self.compile_expr(value, val_reg);
                self.bind_pattern(pattern, val_reg, *is_mut);
            }
            StmtKind::FnDecl {
                name,
                params,
                body,
                ..
            } => {
                if self.is_global_scope() {
                    let slot = self.intern_global(&name.name);
                    let proto_idx = self.compile_function(&name.name, params, body);
                    let r = self.cur_mut().alloc_reg();
                    let k_proto = self.cur_mut().add_const(Constant::Proto(proto_idx));
                    self.cur_mut().emit(Instr::abx(OpCode::Closure, r, k_proto));
                    self.cur_mut().emit(Instr::abx(OpCode::SetGlobal, r, slot));
                } else {
                    let fn_reg = self.cur_mut().alloc_reg();
                    self.cur_mut().add_local(name.name.clone(), fn_reg, false);
                    let proto_idx = self.compile_function(&name.name, params, body);
                    let k_proto = self.cur_mut().add_const(Constant::Proto(proto_idx));
                    self.cur_mut()
                        .emit(Instr::abx(OpCode::Closure, fn_reg, k_proto));
                }
            }
            StmtKind::TypeDecl { name, fields, .. } => {
                let desc = TypeDesc {
                    name: name.name.clone(),
                    field_names: fields.iter().map(|f| f.name.name.clone()).collect(),
                    field_defaults: fields
                        .iter()
                        .map(|f| f.default.as_ref().and_then(Self::literal_to_const))
                        .collect(),
                };
                let r = self.cur_mut().alloc_reg();
                let k_desc = self.cur_mut().add_const(Constant::TypeDesc(desc));
                self.cur_mut().emit(Instr::abx(OpCode::DefType, r, k_desc));
                if self.is_global_scope() {
                    let slot = self.intern_global(&name.name);
                    self.cur_mut().emit(Instr::abx(OpCode::SetGlobal, r, slot));
                } else {
                    self.cur_mut().add_local(name.name.clone(), r, false);
                }
            }
            StmtKind::OnDecl {
                target, methods, ..
            } => {
                let target_name = match &target.kind {
                    TypeKind::Named { name, .. } => name.name.clone(),
                    _ => {
                        self.error(
                            "E0205",
                            "`on` target must be a named type",
                            target.span,
                            "expected a named type here",
                        );
                        return;
                    }
                };
                let r_type = self.cur_mut().alloc_reg();
                self.emit_load_var(&target_name, r_type);

                for m in methods {
                    if let StmtKind::FnDecl {
                        name, params, body, ..
                    } = &m.kind
                    {
                        let proto_idx = self.compile_function(
                            &format!("{}.{}", target_name, name.name),
                            params,
                            body,
                        );
                        let r_fn = self.cur_mut().alloc_reg();
                        let k_proto = self.cur_mut().add_const(Constant::Proto(proto_idx));
                        self.cur_mut().emit(Instr::abx(OpCode::Closure, r_fn, k_proto));
                        self.emit_named_abc(
                            OpCode::BindMethod,
                            OpCode::BindMethodReg,
                            r_type,
                            r_fn,
                            true,
                            name.name.clone(),
                        );
                        self.cur_mut().next_reg = r_type + 1;
                    }
                }
            }
            StmtKind::EnumDecl { name, variants, .. } => {
                let r_map = self.cur_mut().alloc_reg();
                let start_pairs = self.cur().next_reg;
                let count = variants.len();
                self.cur_mut()
                    .reserve_up_to(start_pairs + (count as u8) * 2);

                for (i, variant) in variants.iter().enumerate() {
                    let k_reg = start_pairs + (i as u8) * 2;
                    let v_reg = k_reg + 1;
                    let k_vname = self
                        .cur_mut()
                        .add_const(Constant::Str(variant.name.name.clone()));
                    self.cur_mut()
                        .emit(Instr::abx(OpCode::LoadConst, k_reg, k_vname));

                    let full_tag = format!("{}.{}", name.name, variant.name.name);
                    if variant.fields.is_empty() {
                        self.emit_named_abc(
                            OpCode::MakeEnum,
                            OpCode::MakeEnumReg,
                            v_reg,
                            0,
                            true,
                            full_tag,
                        );
                    } else {
                        let arity = variant.fields.len() as u8;
                        let mut ctor = FnState::new(full_tag.clone(), false);
                        ctor.proto.arity = arity;
                        ctor.proto.min_arity = arity;
                        ctor.reserve_up_to(arity + 1);
                        for idx in (0..arity).rev() {
                            ctor.emit(Instr::abc(OpCode::Move, idx + 1, idx, 0));
                        }
                        let k_tag = u8::try_from(ctor.add_const(Constant::Str(full_tag)))
                            .expect("fresh enum ctor constant fits in u8");
                        ctor.emit(Instr::abc(OpCode::MakeEnum, 0, k_tag, arity));
                        ctor.emit(Instr::abc(OpCode::Return, 0, 0, 0));
                        let proto_idx = self.protos.len();
                        self.protos.push(ctor.proto);
                        let k_proto = self.cur_mut().add_const(Constant::Proto(proto_idx));
                        self.cur_mut()
                            .emit(Instr::abx(OpCode::Closure, v_reg, k_proto));
                    }
                }

                self.cur_mut().emit(Instr::abc(
                    OpCode::MakeMap,
                    r_map,
                    start_pairs,
                    count as u8,
                ));

                if self.is_global_scope() {
                    let slot = self.intern_global(&name.name);
                    self.cur_mut()
                        .emit(Instr::abx(OpCode::SetGlobal, r_map, slot));
                } else {
                    self.cur_mut().add_local(name.name.clone(), r_map, false);
                }
            }
            StmtKind::TraitDecl { .. } | StmtKind::ExternFn { .. } | StmtKind::Import { .. } => {}
            StmtKind::If {
                condition,
                then_block,
                elif_branches,
                else_block,
            } => {
                self.compile_if(condition, then_block, elif_branches, else_block, None);
            }
            StmtKind::While { condition, body } => {
                self.compile_while(condition, body);
            }
            StmtKind::For {
                pattern,
                iter,
                body,
            } => {
                self.compile_for(pattern, iter, body);
            }
            StmtKind::Match { subject, arms } => {
                self.compile_match(subject, arms, None);
            }
            StmtKind::With { expr, alias, body } => {
                let is_arena = matches!(&expr.kind, ExprKind::Ident(id) if id.name == "arena");
                self.cur_mut().begin_scope();
                let r_ctx = self.cur_mut().alloc_reg();
                if is_arena {
                    self.cur_mut().emit(Instr::abc(OpCode::ArenaEnter, r_ctx, 0, 0));
                } else {
                    self.compile_expr(expr, r_ctx);
                }
                if let Some(id) = alias {
                    self.cur_mut().add_local(id.name.clone(), r_ctx, false);
                }
                self.compile_block_stmts(body, None);
                if is_arena {
                    self.cur_mut().emit(Instr::abc(OpCode::ArenaExit, 0, 0, 0));
                }
                self.cur_mut().end_scope();
            }
            StmtKind::Return(opt_expr) => {
                if let Some(expr) = opt_expr {
                    let r = self.compile_operand(expr);
                    self.cur_mut().emit(Instr::abc(OpCode::Return, r, 0, 0));
                } else {
                    self.cur_mut().emit(Instr::abc(OpCode::ReturnNil, 0, 0, 0));
                }
            }
            StmtKind::Break(_) => {
                if self.cur().loops.is_empty() {
                    self.error(
                        "E0202",
                        "`break` used outside of a loop",
                        stmt.span,
                        "not inside a `for` or `while` loop",
                    );
                } else {
                    let jmp = self.cur_mut().emit_jmp(OpCode::Jmp, 0);
                    self.cur_mut()
                        .loops
                        .last_mut()
                        .unwrap()
                        .break_jumps
                        .push(jmp);
                }
            }
            StmtKind::Continue => {
                if self.cur().loops.is_empty() {
                    self.error(
                        "E0203",
                        "`continue` used outside of a loop",
                        stmt.span,
                        "not inside a `for` or `while` loop",
                    );
                } else {
                    let target = self.cur().loops.last().unwrap().continue_target;
                    if let Some(pc) = target {
                        self.cur_mut().emit_jmp_back(pc);
                    } else {
                        let jmp = self.cur_mut().emit_jmp(OpCode::Jmp, 0);
                        self.cur_mut()
                            .loops
                            .last_mut()
                            .unwrap()
                            .continue_jumps
                            .push(jmp);
                    }
                }
            }
            StmtKind::Assign { target, op, value } => {
                self.compile_assign(target, *op, value, stmt.span);
            }
            StmtKind::ExprStmt(expr) => {
                let r = self.cur_mut().alloc_reg();
                self.compile_expr(expr, r);
            }
        }

        let local_top = self.cur().locals.last().map(|l| l.reg + 1).unwrap_or(0);
        self.cur_mut().next_reg = saved_reg.max(local_top);
    }

    fn bind_pattern(&mut self, pattern: &Pattern, val_reg: u8, is_mut: bool) {
        match &pattern.kind {
            PatternKind::Wildcard => {}
            PatternKind::Ident(ident) => {
                if self.is_global_scope() {
                    self.global_mutability.insert(ident.name.clone(), is_mut);
                    let slot = self.intern_global(&ident.name);
                    self.cur_mut()
                        .emit(Instr::abx(OpCode::SetGlobal, val_reg, slot));
                } else {
                    let loc_reg = self.cur_mut().alloc_reg();
                    if loc_reg != val_reg {
                        self.cur_mut()
                            .emit(Instr::abc(OpCode::Move, loc_reg, val_reg, 0));
                    }
                    self.cur_mut()
                        .add_local(ident.name.clone(), loc_reg, is_mut);
                }
            }
            PatternKind::Tuple(items) => {
                for (idx, sub_pat) in items.iter().enumerate() {
                    let r_idx = self.cur_mut().alloc_reg();
                    let r_elem = self.cur_mut().alloc_reg();
                    self.cur_mut()
                        .emit(Instr::asbx(OpCode::LoadInt, r_idx, idx as i16));
                    self.cur_mut()
                        .emit(Instr::abc(OpCode::GetIndex, r_elem, val_reg, r_idx));
                    self.bind_pattern(sub_pat, r_elem, is_mut);
                }
            }
            _ => {
                self.error(
                    "E0204",
                    "unsupported binding pattern",
                    pattern.span,
                    "expected an identifier, `_`, or tuple pattern",
                );
            }
        }
    }

    fn compile_function(&mut self, name: &str, params: &[Param], body: &FnBody) -> usize {
        let mut state = FnState::new(name, false);
        state.proto.arity = params.len() as u8;
        state.proto.min_arity = params.iter().take_while(|p| p.default.is_none()).count() as u8;
        state.proto.param_names = params.iter().map(|p| p.name.name.clone()).collect();
        state.begin_scope();

        for param in params {
            let reg = state.alloc_reg();
            state.add_local(param.name.name.clone(), reg, param.is_mut);
        }

        self.frames.push(state);

        for (idx, param) in params.iter().enumerate() {
            if let Some(default_expr) = &param.default {
                let param_reg = idx as u8;
                let skip = self.cur_mut().emit_jmp(OpCode::JmpIfNotNil, param_reg);
                self.compile_expr(default_expr, param_reg);
                self.cur_mut().patch_jmp(skip);
            }
        }

        match body {
            FnBody::Expr(expr) => {
                let r = self.compile_operand(expr);
                self.cur_mut().emit(Instr::abc(OpCode::Return, r, 0, 0));
            }
            FnBody::Block(block) => {
                let ret_reg = self.cur_mut().alloc_reg();
                let produced_value = self.compile_block_stmts(block, Some(ret_reg));
                if produced_value {
                    self.cur_mut()
                        .emit(Instr::abc(OpCode::Return, ret_reg, 0, 0));
                } else {
                    self.cur_mut().emit(Instr::abc(OpCode::ReturnNil, 0, 0, 0));
                }
            }
        }

        self.cur_mut().end_scope();
        let finished = self.frames.pop().unwrap();
        let idx = self.protos.len();
        self.protos.push(finished.proto);
        idx
    }

    fn compile_block_stmts(&mut self, block: &Block, tail_dst: Option<u8>) -> bool {
        let len = block.stmts.len();
        for (idx, stmt) in block.stmts.iter().enumerate() {
            let is_last = idx + 1 == len;
            if is_last {
                if let Some(dst) = tail_dst {
                    match &stmt.kind {
                        StmtKind::ExprStmt(expr) => {
                            self.compile_expr(expr, dst);
                            return true;
                        }
                        StmtKind::If {
                            condition,
                            then_block,
                            elif_branches,
                            else_block,
                        } => {
                            self.compile_if(
                                condition,
                                then_block,
                                elif_branches,
                                else_block,
                                Some(dst),
                            );
                            return true;
                        }
                        StmtKind::Match { subject, arms } => {
                            self.compile_match(subject, arms, Some(dst));
                            return true;
                        }
                        _ => {}
                    }
                }
            }
            self.compile_stmt(stmt);
        }
        false
    }

    fn compile_if(
        &mut self,
        condition: &Expr,
        then_block: &Block,
        elif_branches: &[(Expr, Block)],
        else_block: &Option<Block>,
        dst: Option<u8>,
    ) {
        let mut end_jumps = Vec::new();
        let has_else = !elif_branches.is_empty() || else_block.is_some() || dst.is_some();

        let r_cond = self.compile_operand(condition);
        let mut next_branch_jmp = self.cur_mut().emit_jmp(OpCode::JmpIfFalse, r_cond);

        self.cur_mut().begin_scope();
        let produced = self.compile_block_stmts(then_block, dst);
        if let Some(d) = dst {
            if !produced {
                self.cur_mut().emit(Instr::abc(OpCode::LoadNil, d, 0, 0));
            }
        }
        self.cur_mut().end_scope();
        if has_else {
            end_jumps.push(self.cur_mut().emit_jmp(OpCode::Jmp, 0));
        }

        for (elif_cond, elif_blk) in elif_branches {
            self.cur_mut().patch_jmp(next_branch_jmp);
            let r_ec = self.compile_operand(elif_cond);
            next_branch_jmp = self.cur_mut().emit_jmp(OpCode::JmpIfFalse, r_ec);

            self.cur_mut().begin_scope();
            let p = self.compile_block_stmts(elif_blk, dst);
            if let Some(d) = dst {
                if !p {
                    self.cur_mut().emit(Instr::abc(OpCode::LoadNil, d, 0, 0));
                }
            }
            self.cur_mut().end_scope();
            end_jumps.push(self.cur_mut().emit_jmp(OpCode::Jmp, 0));
        }

        self.cur_mut().patch_jmp(next_branch_jmp);
        if let Some(eb) = else_block {
            self.cur_mut().begin_scope();
            let p = self.compile_block_stmts(eb, dst);
            if let Some(d) = dst {
                if !p {
                    self.cur_mut().emit(Instr::abc(OpCode::LoadNil, d, 0, 0));
                }
            }
            self.cur_mut().end_scope();
        } else if let Some(d) = dst {
            self.cur_mut().emit(Instr::abc(OpCode::LoadNil, d, 0, 0));
        }

        for j in end_jumps {
            self.cur_mut().patch_jmp(j);
        }
    }

    fn compile_while(&mut self, condition: &Expr, body: &Block) {
        let loop_start = self.cur().current_pc();
        self.cur_mut().loops.push(LoopCtx {
            continue_target: Some(loop_start),
            continue_jumps: Vec::new(),
            break_jumps: Vec::new(),
        });

        let r_cond = self.compile_operand(condition);
        let exit_jmp = self.cur_mut().emit_jmp(OpCode::JmpIfFalse, r_cond);

        self.cur_mut().begin_scope();
        self.compile_block_stmts(body, None);
        self.cur_mut().end_scope();
        self.cur_mut().emit_jmp_back(loop_start);

        self.cur_mut().patch_jmp(exit_jmp);
        let ctx = self.cur_mut().loops.pop().unwrap();
        for b in ctx.break_jumps {
            self.cur_mut().patch_jmp(b);
        }
    }

    fn compile_for(&mut self, pattern: &Pattern, iter: &Expr, body: &Block) {
        self.cur_mut().begin_scope();
        let r_item = self.cur_mut().alloc_reg();
        let r_iter = self.cur_mut().alloc_reg();
        debug_assert_eq!(r_iter, r_item + 1);

        let r_src = self.compile_operand(iter);
        self.cur_mut()
            .emit(Instr::abc(OpCode::IterInit, r_iter, r_src, 0));
        self.cur_mut().next_reg = r_iter + 1;

        let loop_start = self.cur().current_pc();
        let exit_jmp = self.cur_mut().emit_jmp(OpCode::IterNext, r_item);

        self.cur_mut().loops.push(LoopCtx {
            continue_target: Some(loop_start),
            continue_jumps: Vec::new(),
            break_jumps: Vec::new(),
        });

        self.cur_mut().begin_scope();
        self.bind_pattern(pattern, r_item, false);
        self.compile_block_stmts(body, None);
        self.cur_mut().end_scope();

        self.cur_mut().emit_jmp_back(loop_start);
        self.cur_mut().patch_jmp(exit_jmp);

        let ctx = self.cur_mut().loops.pop().unwrap();
        for b in ctx.break_jumps {
            self.cur_mut().patch_jmp(b);
        }
        self.cur_mut().end_scope();
    }

    fn compile_match(&mut self, subject: &Expr, arms: &[MatchArm], dst: Option<u8>) {
        let r_subj = self.cur_mut().alloc_reg();
        self.compile_expr(subject, r_subj);

        let mut end_jumps = Vec::new();
        for arm in arms {
            self.cur_mut().begin_scope();
            let fail_jmps = self.compile_match_pattern(&arm.pattern, r_subj);

            let mut all_fails = fail_jmps;
            if let Some(guard) = &arm.guard {
                let r_guard = self.compile_operand(guard);
                all_fails.push(self.cur_mut().emit_jmp(OpCode::JmpIfFalse, r_guard));
            }

            match &arm.body {
                MatchArmBody::Expr(expr) => {
                    let target = dst.unwrap_or_else(|| self.cur_mut().alloc_reg());
                    self.compile_expr(expr, target);
                }
                MatchArmBody::Block(block) => {
                    let produced = self.compile_block_stmts(block, dst);
                    if let Some(d) = dst {
                        if !produced {
                            self.cur_mut().emit(Instr::abc(OpCode::LoadNil, d, 0, 0));
                        }
                    }
                }
            }
            self.cur_mut().end_scope();
            end_jumps.push(self.cur_mut().emit_jmp(OpCode::Jmp, 0));

            for fj in all_fails {
                self.cur_mut().patch_jmp(fj);
            }
        }

        if let Some(d) = dst {
            self.cur_mut().emit(Instr::abc(OpCode::LoadNil, d, 0, 0));
        }
        for ej in end_jumps {
            self.cur_mut().patch_jmp(ej);
        }
    }

    fn compile_match_pattern(&mut self, pattern: &Pattern, r_subj: u8) -> Vec<usize> {
        let mut fails = Vec::new();
        match &pattern.kind {
            PatternKind::Wildcard => {}
            PatternKind::Ident(ident) => {
                let r_loc = self.cur_mut().alloc_reg();
                self.cur_mut()
                    .emit(Instr::abc(OpCode::Move, r_loc, r_subj, 0));
                self.cur_mut().add_local(ident.name.clone(), r_loc, false);
            }
            PatternKind::Literal(lit) => {
                let r_lit = self.cur_mut().alloc_reg();
                self.compile_literal(lit, r_lit);
                let r_eq = self.cur_mut().alloc_reg();
                self.cur_mut()
                    .emit(Instr::abc(OpCode::Eq, r_eq, r_subj, r_lit));
                fails.push(self.cur_mut().emit_jmp(OpCode::JmpIfFalse, r_eq));
            }
            PatternKind::Variant { path, fields } => {
                let tag = path
                    .iter()
                    .map(|p| p.name.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                let r_ok = self.cur_mut().alloc_reg();
                self.emit_named_abc(
                    OpCode::MatchVariant,
                    OpCode::MatchVariantReg,
                    r_ok,
                    r_subj,
                    false,
                    tag,
                );
                fails.push(self.cur_mut().emit_jmp(OpCode::JmpIfFalse, r_ok));

                for (idx, sub_pat) in fields.iter().enumerate() {
                    let r_field = self.cur_mut().alloc_reg();
                    self.cur_mut().emit(Instr::abc(
                        OpCode::GetVariantField,
                        r_field,
                        r_subj,
                        idx as u8,
                    ));
                    fails.extend(self.compile_match_pattern(sub_pat, r_field));
                }
            }
            PatternKind::Or(alts) => {
                let mut hit_jmps = Vec::new();
                for (i, alt) in alts.iter().enumerate() {
                    let sub_fails = self.compile_match_pattern(alt, r_subj);
                    if i + 1 < alts.len() {
                        hit_jmps.push(self.cur_mut().emit_jmp(OpCode::Jmp, 0));
                        for fj in sub_fails {
                            self.cur_mut().patch_jmp(fj);
                        }
                    } else {
                        fails.extend(sub_fails);
                    }
                }
                for hj in hit_jmps {
                    self.cur_mut().patch_jmp(hj);
                }
            }
            PatternKind::Tuple(items) => {
                for (idx, sub) in items.iter().enumerate() {
                    let r_idx = self.cur_mut().alloc_reg();
                    let r_el = self.cur_mut().alloc_reg();
                    self.cur_mut()
                        .emit(Instr::asbx(OpCode::LoadInt, r_idx, idx as i16));
                    self.cur_mut()
                        .emit(Instr::abc(OpCode::GetIndex, r_el, r_subj, r_idx));
                    fails.extend(self.compile_match_pattern(sub, r_el));
                }
            }
            PatternKind::Range {
                start,
                end,
                inclusive,
            } => {
                let r_s = self.compile_operand(start);
                let r_e = self.compile_operand(end);
                let r_cmp = self.cur_mut().alloc_reg();
                self.cur_mut()
                    .emit(Instr::abc(OpCode::Ge, r_cmp, r_subj, r_s));
                fails.push(self.cur_mut().emit_jmp(OpCode::JmpIfFalse, r_cmp));
                let upper_op = if *inclusive { OpCode::Le } else { OpCode::Lt };
                self.cur_mut()
                    .emit(Instr::abc(upper_op, r_cmp, r_subj, r_e));
                fails.push(self.cur_mut().emit_jmp(OpCode::JmpIfFalse, r_cmp));
            }
        }
        fails
    }

    fn compile_assign(&mut self, target: &Expr, op: AssignOp, value: &Expr, span: Span) {
        let compound_op = match op {
            AssignOp::Assign => None,
            AssignOp::AddAssign => Some(OpCode::Add),
            AssignOp::SubAssign => Some(OpCode::Sub),
            AssignOp::MulAssign => Some(OpCode::Mul),
            AssignOp::DivAssign => Some(OpCode::Div),
            AssignOp::ModAssign => Some(OpCode::Mod),
        };

        match &target.kind {
            ExprKind::Ident(ident) => {
                let frame_idx = self.frames.len() - 1;
                let loc = self.resolve_var(frame_idx, &ident.name);
                match loc {
                    VarLoc::Local { reg, is_mut } => {
                        if !is_mut {
                            self.error(
                                "E0201",
                                format!("cannot reassign immutable variable `{}`", ident.name),
                                ident.span,
                                "declared without `mut`",
                            );
                        }
                        if op == AssignOp::AddAssign {
                            if let ExprKind::Literal(Literal::Int(k)) = value.kind {
                                if (i8::MIN as i64..=i8::MAX as i64).contains(&k) {
                                    self.cur_mut().emit(Instr::abc(
                                        OpCode::AddImm,
                                        reg,
                                        reg,
                                        k as i8 as u8,
                                    ));
                                    return;
                                }
                            }
                        }
                        if let Some(bin_op) = compound_op {
                            let r_rhs = self.compile_operand(value);
                            self.cur_mut()
                                .emit(Instr::abc(bin_op, reg, reg, r_rhs));
                        } else {
                            self.compile_expr(value, reg);
                        }
                    }
                    VarLoc::Upval { idx, is_mut } => {
                        if !is_mut {
                            self.error(
                                "E0201",
                                format!(
                                    "cannot reassign immutable captured variable `{}`",
                                    ident.name
                                ),
                                ident.span,
                                "declared without `mut`",
                            );
                        }
                        let r_val = self.cur_mut().alloc_reg();
                        if let Some(bin_op) = compound_op {
                            let r_old = self.cur_mut().alloc_reg();
                            self.cur_mut()
                                .emit(Instr::abc(OpCode::GetUpval, r_old, idx, 0));
                            let r_rhs = self.compile_operand(value);
                            self.cur_mut()
                                .emit(Instr::abc(bin_op, r_val, r_old, r_rhs));
                        } else {
                            self.compile_expr(value, r_val);
                        }
                        self.cur_mut()
                            .emit(Instr::abc(OpCode::SetUpval, r_val, idx, 0));
                    }
                    VarLoc::Global => {
                        if self.global_mutability.get(&ident.name) == Some(&false) {
                            self.error(
                                "E0201",
                                format!("cannot reassign immutable variable `{}`", ident.name),
                                ident.span,
                                "declared without `mut` (use `mut name := ...` to make it mutable)",
                            );
                        }
                        let slot = self.intern_global(&ident.name);
                        let r_val = self.cur_mut().alloc_reg();
                        if let Some(bin_op) = compound_op {
                            let r_old = self.cur_mut().alloc_reg();
                            self.cur_mut()
                                .emit(Instr::abx(OpCode::GetGlobal, r_old, slot));
                            let r_rhs = self.compile_operand(value);
                            self.cur_mut()
                                .emit(Instr::abc(bin_op, r_val, r_old, r_rhs));
                        } else {
                            self.compile_expr(value, r_val);
                        }
                        self.cur_mut()
                            .emit(Instr::abx(OpCode::SetGlobal, r_val, slot));
                    }
                }
            }
            ExprKind::Field { object, field } => {
                let r_obj = self.compile_operand(object);
                let r_val = self.cur_mut().alloc_reg();
                if let Some(bin_op) = compound_op {
                    let r_old = self.cur_mut().alloc_reg();
                    self.emit_named_abc(
                        OpCode::GetField,
                        OpCode::GetFieldReg,
                        r_old,
                        r_obj,
                        false,
                        field.name.clone(),
                    );
                    let r_rhs = self.compile_operand(value);
                    self.cur_mut()
                        .emit(Instr::abc(bin_op, r_val, r_old, r_rhs));
                } else {
                    self.compile_expr(value, r_val);
                }
                self.emit_named_abc(
                    OpCode::SetField,
                    OpCode::SetFieldReg,
                    r_obj,
                    r_val,
                    true,
                    field.name.clone(),
                );
            }
            ExprKind::Index { object, index } => {
                let r_obj = self.compile_operand(object);
                let r_idx = self.compile_operand(index);
                let r_val = self.cur_mut().alloc_reg();
                if let Some(bin_op) = compound_op {
                    let r_old = self.cur_mut().alloc_reg();
                    self.cur_mut()
                        .emit(Instr::abc(OpCode::GetIndex, r_old, r_obj, r_idx));
                    let r_rhs = self.compile_operand(value);
                    self.cur_mut()
                        .emit(Instr::abc(bin_op, r_val, r_old, r_rhs));
                } else {
                    self.compile_expr(value, r_val);
                }
                self.cur_mut()
                    .emit(Instr::abc(OpCode::SetIndex, r_obj, r_idx, r_val));
            }
            _ => {
                self.error(
                    "E0206",
                    "invalid assignment target",
                    span,
                    "cannot assign to this expression",
                );
            }
        }
    }

    fn emit_load_var(&mut self, name: &str, dst: u8) {
        let frame_idx = self.frames.len() - 1;
        match self.resolve_var(frame_idx, name) {
            VarLoc::Local { reg, .. } => {
                if reg != dst {
                    self.cur_mut().emit(Instr::abc(OpCode::Move, dst, reg, 0));
                }
            }
            VarLoc::Upval { idx, .. } => {
                self.cur_mut().emit(Instr::abc(OpCode::GetUpval, dst, idx, 0));
            }
            VarLoc::Global => {
                let slot = self.intern_global(name);
                self.cur_mut().emit(Instr::abx(OpCode::GetGlobal, dst, slot));
            }
        }
    }

    fn compile_literal(&mut self, lit: &Literal, dst: u8) {
        match lit {
            Literal::Int(v) => {
                if *v >= i16::MIN as i64 && *v <= i16::MAX as i64 {
                    self.cur_mut()
                        .emit(Instr::asbx(OpCode::LoadInt, dst, *v as i16));
                } else {
                    let k = self.cur_mut().add_const(Constant::Int(*v));
                    self.cur_mut().emit(Instr::abx(OpCode::LoadConst, dst, k));
                }
            }
            Literal::UInt(v) => {
                let k = self.cur_mut().add_const(Constant::UInt(*v));
                self.cur_mut().emit(Instr::abx(OpCode::LoadConst, dst, k));
            }
            Literal::Float(v) => {
                let k = self.cur_mut().add_const(Constant::Float(*v));
                self.cur_mut().emit(Instr::abx(OpCode::LoadConst, dst, k));
            }
            Literal::Bool(b) => {
                self.cur_mut()
                    .emit(Instr::abc(OpCode::LoadBool, dst, u8::from(*b), 0));
            }
            Literal::Nil => {
                self.cur_mut().emit(Instr::abc(OpCode::LoadNil, dst, 0, 0));
            }
            Literal::Str(s) => {
                let k = self.cur_mut().add_const(Constant::Str(s.clone()));
                self.cur_mut().emit(Instr::abx(OpCode::LoadConst, dst, k));
            }
            Literal::Char(c) => {
                let k = self.cur_mut().add_const(Constant::Char(*c));
                self.cur_mut().emit(Instr::abx(OpCode::LoadConst, dst, k));
            }
        }
    }

    fn compile_expr(&mut self, expr: &Expr, dst: u8) {
        let saved_reg = self.cur().next_reg;
        match &expr.kind {
            ExprKind::Literal(lit) => self.compile_literal(lit, dst),
            ExprKind::Ident(ident) => self.emit_load_var(&ident.name, dst),
            ExprKind::SelfRef => self.emit_load_var("self", dst),
            ExprKind::InterpString(parts) => {
                let base = self.cur().next_reg;
                let count = parts.len() as u8;
                self.cur_mut().reserve_up_to(base + count);
                for (i, part) in parts.iter().enumerate() {
                    let slot = base + i as u8;
                    match part {
                        StringPart::Text(text) => {
                            let k = self.cur_mut().add_const(Constant::Str(text.clone()));
                            self.cur_mut().emit(Instr::abx(OpCode::LoadConst, slot, k));
                        }
                        StringPart::Expr(sub) => {
                            self.compile_expr(sub, slot);
                        }
                    }
                }
                self.cur_mut()
                    .emit(Instr::abc(OpCode::Concat, dst, base, count));
            }
            ExprKind::Unary { op, operand } => {
                let r_op = self.compile_operand(operand);
                let opcode = match op {
                    UnaryOp::Neg => OpCode::Neg,
                    UnaryOp::Not => OpCode::Not,
                    UnaryOp::BitNot => OpCode::BitNot,
                };
                self.cur_mut().emit(Instr::abc(opcode, dst, r_op, 0));
            }
            ExprKind::Binary { left, op, right } => match op {
                BinaryOp::And => {
                    self.compile_expr(left, dst);
                    let jmp = self.cur_mut().emit_jmp(OpCode::JmpIfFalse, dst);
                    self.compile_expr(right, dst);
                    self.cur_mut().patch_jmp(jmp);
                }
                BinaryOp::Or => {
                    self.compile_expr(left, dst);
                    let jmp = self.cur_mut().emit_jmp(OpCode::JmpIfTrue, dst);
                    self.compile_expr(right, dst);
                    self.cur_mut().patch_jmp(jmp);
                }
                BinaryOp::Coalesce => {
                    self.compile_expr(left, dst);
                    let jmp = self.cur_mut().emit_jmp(OpCode::JmpIfNotNil, dst);
                    self.compile_expr(right, dst);
                    self.cur_mut().patch_jmp(jmp);
                }
                BinaryOp::Pipe => match &right.kind {
                    ExprKind::Call { callee, args } => {
                        let mut all_args: Vec<&Expr> = Vec::with_capacity(args.len() + 1);
                        all_args.push(left);
                        for a in args {
                            all_args.push(&a.value);
                        }
                        self.compile_call_raw(callee, &all_args, dst);
                    }
                    _ => {
                        self.compile_call_raw(right, &[left], dst);
                    }
                },
                _ => {
                    // Immediate integer fast path: `n - 1`, `n + 1`, `n < 10`, `n <= 1` -> single op!
                    if let ExprKind::Literal(Literal::Int(k)) = right.kind {
                        if (i8::MIN as i64..=i8::MAX as i64).contains(&k) {
                            let imm_op = match op {
                                BinaryOp::Add => Some(OpCode::AddImm),
                                BinaryOp::Sub => Some(OpCode::SubImm),
                                BinaryOp::Lt => Some(OpCode::LtImm),
                                BinaryOp::Le => Some(OpCode::LeImm),
                                _ => None,
                            };
                            if let Some(imm_code) = imm_op {
                                let r_lhs = self.compile_operand(left);
                                self.cur_mut().emit(Instr::abc(
                                    imm_code,
                                    dst,
                                    r_lhs,
                                    k as i8 as u8,
                                ));
                                self.cur_mut().next_reg = saved_reg;
                                return;
                            }
                        }
                    }

                    let r_lhs = self.compile_operand(left);
                    let r_rhs = self.compile_operand(right);
                    let opcode = match op {
                        BinaryOp::Add => OpCode::Add,
                        BinaryOp::Sub => OpCode::Sub,
                        BinaryOp::Mul => OpCode::Mul,
                        BinaryOp::Div => OpCode::Div,
                        BinaryOp::IntDiv => OpCode::IntDiv,
                        BinaryOp::Mod => OpCode::Mod,
                        BinaryOp::Pow => OpCode::Pow,
                        BinaryOp::Eq => OpCode::Eq,
                        BinaryOp::Ne => OpCode::Ne,
                        BinaryOp::Lt => OpCode::Lt,
                        BinaryOp::Le => OpCode::Le,
                        BinaryOp::Gt => OpCode::Gt,
                        BinaryOp::Ge => OpCode::Ge,
                        BinaryOp::BitAnd => OpCode::BitAnd,
                        BinaryOp::BitOr => OpCode::BitOr,
                        BinaryOp::BitXor => OpCode::BitXor,
                        BinaryOp::Shl => OpCode::Shl,
                        BinaryOp::Shr => OpCode::Shr,
                        BinaryOp::And | BinaryOp::Or | BinaryOp::Coalesce | BinaryOp::Pipe => {
                            unreachable!()
                        }
                    };
                    self.cur_mut()
                        .emit(Instr::abc(opcode, dst, r_lhs, r_rhs));
                }
            },
            ExprKind::Range {
                start,
                end,
                inclusive,
            } => {
                let r_s = if let Some(s) = start {
                    self.compile_operand(s)
                } else {
                    let r = self.cur_mut().alloc_reg();
                    self.cur_mut().emit(Instr::asbx(OpCode::LoadInt, r, 0));
                    r
                };
                let r_e = if let Some(e) = end {
                    self.compile_operand(e)
                } else {
                    let r = self.cur_mut().alloc_reg();
                    self.cur_mut().emit(Instr::abc(OpCode::LoadNil, r, 0, 0));
                    r
                };
                let op = if *inclusive {
                    OpCode::MakeRangeIncl
                } else {
                    OpCode::MakeRange
                };
                self.cur_mut().emit(Instr::abc(op, dst, r_s, r_e));
            }
            ExprKind::Try(inner) => {
                let r_in = self.compile_operand(inner);
                self.cur_mut()
                    .emit(Instr::abc(OpCode::UnwrapOrReturn, dst, r_in, 0));
            }
            ExprKind::Call { callee, args } => {
                let has_named = args.iter().any(|a| a.name.is_some());
                if has_named {
                    self.compile_call_named(callee, args, dst);
                } else {
                    let arg_exprs: Vec<&Expr> = args.iter().map(|a| &a.value).collect();
                    self.compile_call_raw(callee, &arg_exprs, dst);
                }
            }
            ExprKind::Field { object, field } => {
                let r_obj = self.compile_operand(object);
                self.emit_named_abc(
                    OpCode::GetField,
                    OpCode::GetFieldReg,
                    dst,
                    r_obj,
                    false,
                    field.name.clone(),
                );
            }
            ExprKind::OptionalField { object, field } => {
                let r_obj = self.compile_operand(object);
                self.emit_named_abc(
                    OpCode::GetOptField,
                    OpCode::GetOptFieldReg,
                    dst,
                    r_obj,
                    false,
                    field.name.clone(),
                );
            }
            ExprKind::Index { object, index } => {
                let r_obj = self.compile_operand(object);
                let r_idx = self.compile_operand(index);
                self.cur_mut()
                    .emit(Instr::abc(OpCode::GetIndex, dst, r_obj, r_idx));
            }
            ExprKind::List(items) => {
                let base = self.cur().next_reg;
                let count = items.len() as u8;
                self.cur_mut().reserve_up_to(base + count);
                for (i, item) in items.iter().enumerate() {
                    self.compile_expr(item, base + i as u8);
                }
                self.cur_mut()
                    .emit(Instr::abc(OpCode::MakeList, dst, base, count));
            }
            ExprKind::Tuple(items) => {
                let base = self.cur().next_reg;
                let count = items.len() as u8;
                self.cur_mut().reserve_up_to(base + count);
                for (i, item) in items.iter().enumerate() {
                    self.compile_expr(item, base + i as u8);
                }
                self.cur_mut()
                    .emit(Instr::abc(OpCode::MakeTuple, dst, base, count));
            }
            ExprKind::Map(entries) => {
                let base = self.cur().next_reg;
                let count = entries.len() as u8;
                self.cur_mut().reserve_up_to(base + count * 2);
                for (i, (k, v)) in entries.iter().enumerate() {
                    let slot = base + (i as u8) * 2;
                    self.compile_expr(k, slot);
                    self.compile_expr(v, slot + 1);
                }
                self.cur_mut()
                    .emit(Instr::abc(OpCode::MakeMap, dst, base, count));
            }
            ExprKind::Lambda { params, body } => {
                let fn_body = match body {
                    LambdaBody::Expr(e) => FnBody::Expr((**e).clone()),
                    LambdaBody::Block(b) => FnBody::Block(b.clone()),
                };
                let proto_idx = self.compile_function("<lambda>", params, &fn_body);
                let k_proto = self.cur_mut().add_const(Constant::Proto(proto_idx));
                self.cur_mut()
                    .emit(Instr::abx(OpCode::Closure, dst, k_proto));
            }
            ExprKind::Block(block) | ExprKind::Unsafe(block) => {
                self.cur_mut().begin_scope();
                let produced = self.compile_block_stmts(block, Some(dst));
                if !produced {
                    self.cur_mut().emit(Instr::abc(OpCode::LoadNil, dst, 0, 0));
                }
                self.cur_mut().end_scope();
            }
            ExprKind::If {
                condition,
                then_block,
                elif_branches,
                else_block,
            } => {
                self.compile_if(condition, then_block, elif_branches, else_block, Some(dst));
            }
        }
        self.cur_mut().next_reg = saved_reg;
    }

    fn compile_call_raw(&mut self, callee: &Expr, args: &[&Expr], dst: u8) {
        let base = self.cur().next_reg;
        let argc = args.len() as u8;
        self.cur_mut().reserve_up_to(base + 1 + argc);
        self.compile_expr(callee, base);
        for (i, arg) in args.iter().enumerate() {
            self.compile_expr(arg, base + 1 + i as u8);
        }
        self.cur_mut().emit(Instr::abc(OpCode::Call, base, argc, 0));
        if base != dst {
            self.cur_mut().emit(Instr::abc(OpCode::Move, dst, base, 0));
        }
    }

    fn compile_call_named(&mut self, callee: &Expr, args: &[CallArg], dst: u8) {
        let base = self.cur().next_reg;
        let count = args.len() as u8;
        self.cur_mut().reserve_up_to(base + 1 + count * 2);
        self.compile_expr(callee, base);
        for (i, arg) in args.iter().enumerate() {
            let k_reg = base + 1 + (i as u8) * 2;
            let v_reg = k_reg + 1;
            if let Some(name) = &arg.name {
                let k = self.cur_mut().add_const(Constant::Str(name.name.clone()));
                self.cur_mut().emit(Instr::abx(OpCode::LoadConst, k_reg, k));
            } else {
                self.cur_mut().emit(Instr::abc(OpCode::LoadNil, k_reg, 0, 0));
            }
            self.compile_expr(&arg.value, v_reg);
        }
        self.cur_mut()
            .emit(Instr::abc(OpCode::CallNamed, base, count, 0));
        if base != dst {
            self.cur_mut().emit(Instr::abc(OpCode::Move, dst, base, 0));
        }
    }
}
