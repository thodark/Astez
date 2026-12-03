use crate::opcode::Instr;

/// Metadata for a captured closure upvalue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpvalDesc {
    pub is_local: bool,
    pub index: u8,
}

/// Static blueprint for a user-defined `type` declaration, including optional literal defaults.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeDesc {
    pub name: String,
    pub field_names: Vec<String>,
    pub field_defaults: Vec<Option<Constant>>,
}

/// Compile-time constant stored inside a function's constant pool.
#[derive(Debug, Clone, PartialEq)]
pub enum Constant {
    Int(i64),
    UInt(u64),
    Float(f64),
    Bool(bool),
    Nil,
    Char(char),
    Str(String),
    Proto(usize),
    TypeDesc(TypeDesc),
}

/// Compiled bytecode prototype for a function, lambda, or top-level module chunk.
#[derive(Debug, Clone)]
pub struct FnProto {
    pub name: String,
    pub arity: u8,
    pub min_arity: u8,
    pub max_regs: u8,
    pub param_names: Vec<String>,
    pub code: Vec<Instr>,
    pub constants: Vec<Constant>,
    pub upvalues: Vec<UpvalDesc>,
}

impl FnProto {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            arity: 0,
            min_arity: 0,
            max_regs: 1,
            param_names: Vec::new(),
            code: Vec::new(),
            constants: Vec::new(),
            upvalues: Vec::new(),
        }
    }

    pub fn add_constant(&mut self, constant: Constant) -> u16 {
        if let Some(pos) = self.constants.iter().position(|c| c == &constant) {
            return pos as u16;
        }
        let idx = self.constants.len();
        assert!(idx <= u16::MAX as usize, "constant pool overflow");
        self.constants.push(constant);
        idx as u16
    }

    pub fn emit(&mut self, instr: Instr) -> usize {
        let idx = self.code.len();
        self.code.push(instr);
        idx
    }
}

/// Complete compiled Astez module with indexed global slots ready for O(1) VM execution.
#[derive(Debug, Clone)]
pub struct CompiledModule {
    pub protos: Vec<FnProto>,
    pub global_names: Vec<String>,
    pub main_proto: usize,
}
