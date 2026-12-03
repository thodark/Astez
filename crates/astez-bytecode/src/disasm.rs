use std::fmt::Write;

use crate::chunk::{CompiledModule, Constant, FnProto};
use crate::opcode::OpCode;

/// Produces a human-readable register bytecode disassembly of an entire compiled module.
pub fn disassemble_module(module: &CompiledModule) -> String {
    let mut out = String::new();
    for (idx, proto) in module.protos.iter().enumerate() {
        let tag = if idx == module.main_proto {
            " [entry]"
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "=== fn #{} `{}`{} (arity: {}..={}, regs: {}, upvals: {}) ===",
            idx,
            proto.name,
            tag,
            proto.min_arity,
            proto.arity,
            proto.max_regs,
            proto.upvalues.len()
        );
        disassemble_proto(proto, &module.global_names, &mut out);
        out.push('\n');
    }
    out
}

fn fmt_const(c: &Constant) -> String {
    match c {
        Constant::Int(v) => v.to_string(),
        Constant::UInt(v) => format!("{}u", v),
        Constant::Float(v) => v.to_string(),
        Constant::Bool(v) => v.to_string(),
        Constant::Nil => "nil".to_string(),
        Constant::Char(c) => format!("{:?}", c),
        Constant::Str(s) => format!("{:?}", s),
        Constant::Proto(idx) => format!("fn#{}", idx),
        Constant::TypeDesc(td) => format!("type {}({})", td.name, td.field_names.join(", ")),
    }
}

fn disassemble_proto(proto: &FnProto, globals: &[String], out: &mut String) {
    for (pc, instr) in proto.code.iter().enumerate() {
        let op = instr.opcode();
        let _ = write!(out, "  {:04}  {:<16} ", pc, op.name());
        match op {
            OpCode::LoadNil | OpCode::Return | OpCode::CloseUpvals | OpCode::ArenaEnter => {
                let _ = writeln!(out, "r{}", instr.a());
            }
            OpCode::ReturnNil | OpCode::ArenaExit => {
                let _ = writeln!(out);
            }
            OpCode::Move
            | OpCode::Neg
            | OpCode::Not
            | OpCode::BitNot
            | OpCode::IterInit
            | OpCode::UnwrapOrReturn => {
                let _ = writeln!(out, "r{}, r{}", instr.a(), instr.b());
            }
            OpCode::LoadBool => {
                let _ = writeln!(out, "r{}, {}", instr.a(), instr.b() != 0);
            }
            OpCode::LoadInt => {
                let _ = writeln!(out, "r{}, {}", instr.a(), instr.sbx());
            }
            OpCode::AddImm | OpCode::SubImm | OpCode::LtImm | OpCode::LeImm => {
                let _ = writeln!(out, "r{}, r{}, #{}", instr.a(), instr.b(), instr.c() as i8);
            }
            OpCode::GetGlobal | OpCode::SetGlobal => {
                let slot = instr.bx() as usize;
                let gname = globals
                    .get(slot)
                    .map(|s| s.as_str())
                    .unwrap_or("<?>");
                let _ = writeln!(out, "r{}, slot[{}] ; \"{}\"", instr.a(), slot, gname);
            }
            OpCode::LoadConst | OpCode::Closure | OpCode::DefType => {
                let bx = instr.bx() as usize;
                let k = proto
                    .constants
                    .get(bx)
                    .map(fmt_const)
                    .unwrap_or_else(|| "<?>".into());
                let _ = writeln!(out, "r{}, K[{}] ; {}", instr.a(), bx, k);
            }
            OpCode::GetUpval | OpCode::SetUpval => {
                let _ = writeln!(out, "r{}, up[{}]", instr.a(), instr.b());
            }
            OpCode::Jmp => {
                let offset = instr.sj_val();
                let target = (pc as isize + 1 + offset as isize) as usize;
                let _ = writeln!(out, "{:+} -> {:04}", offset, target);
            }
            OpCode::JmpIfFalse | OpCode::JmpIfTrue | OpCode::JmpIfNotNil | OpCode::IterNext => {
                let offset = instr.sbx();
                let target = (pc as isize + 1 + offset as isize) as usize;
                let _ = writeln!(out, "r{}, {:+} -> {:04}", instr.a(), offset, target);
            }
            OpCode::Call => {
                let _ = writeln!(out, "r{}, argc={}", instr.a(), instr.b());
            }
            OpCode::CallNamed => {
                let _ = writeln!(out, "r{}, named_pairs={}", instr.a(), instr.b());
            }
            OpCode::MakeList | OpCode::MakeTuple | OpCode::MakeMap | OpCode::Concat => {
                let _ = writeln!(out, "r{}, start=r{}, count={}", instr.a(), instr.b(), instr.c());
            }
            OpCode::GetField | OpCode::GetOptField | OpCode::MatchVariant => {
                let k = proto
                    .constants
                    .get(instr.c() as usize)
                    .map(fmt_const)
                    .unwrap_or_else(|| "<?>".into());
                let _ = writeln!(out, "r{}, r{}, K[{}] ; {}", instr.a(), instr.b(), instr.c(), k);
            }
            OpCode::SetField | OpCode::BindMethod => {
                let k = proto
                    .constants
                    .get(instr.b() as usize)
                    .map(fmt_const)
                    .unwrap_or_else(|| "<?>".into());
                let _ = writeln!(out, "r{}, K[{}], r{} ; {}", instr.a(), instr.b(), instr.c(), k);
            }
            OpCode::MakeEnum => {
                let k = proto
                    .constants
                    .get(instr.b() as usize)
                    .map(fmt_const)
                    .unwrap_or_else(|| "<?>".into());
                let _ = writeln!(out, "r{}, K[{}], argc={} ; {}", instr.a(), instr.b(), instr.c(), k);
            }
            OpCode::MakeEnumReg => {
                let _ = writeln!(out, "r{}, r{}, argc={}", instr.a(), instr.b(), instr.c());
            }
            OpCode::GetVariantField => {
                let _ = writeln!(out, "r{}, r{}, field#{}", instr.a(), instr.b(), instr.c());
            }
            _ => {
                let _ = writeln!(out, "r{}, r{}, r{}", instr.a(), instr.b(), instr.c());
            }
        }
    }
}
