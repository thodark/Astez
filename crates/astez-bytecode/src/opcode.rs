/// 8-bit opcode for Astez's 32-bit fixed-width register-based bytecode ISA.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpCode {
    // Loads & Moves
    Move = 0,       // ABC:  R[A] = R[B]
    LoadNil = 1,    // ABC:  R[A] = nil
    LoadBool = 2,   // ABC:  R[A] = (B != 0)
    LoadInt = 3,    // AsBx: R[A] = sBx as i64
    LoadConst = 4,  // ABx:  R[A] = K[Bx]

    // Indexed Globals, Upvalues & Closures
    GetGlobal = 5,   // ABx: R[A] = globals[slot Bx] (O(1) array load!)
    SetGlobal = 6,   // ABx: globals[slot Bx] = R[A]
    GetUpval = 7,    // ABC: R[A] = upvals[B]
    SetUpval = 8,    // ABC: upvals[B] = R[A]
    CloseUpvals = 9, // ABC: close all open upvalues >= R[A]
    Closure = 10,    // ABx: R[A] = new closure(protos[Bx])

    // Arithmetic & Bitwise
    Add = 11,    // ABC: R[A] = R[B] + R[C]
    Sub = 12,    // ABC: R[A] = R[B] - R[C]
    Mul = 13,    // ABC: R[A] = R[B] * R[C]
    Div = 14,    // ABC: R[A] = R[B] / R[C]
    IntDiv = 70, // ABC: R[A] = floor_div(R[B], R[C]) -> i64/u64
    Mod = 15,    // ABC: R[A] = R[B] % R[C]
    Pow = 16,    // ABC: R[A] = R[B] ** R[C]
    Neg = 17,    // ABC: R[A] = -R[B]
    Not = 18,    // ABC: R[A] = !truthy(R[B])
    BitNot = 19, // ABC: R[A] = ~R[B]
    BitAnd = 20, // ABC: R[A] = R[B] & R[C]
    BitOr = 21,  // ABC: R[A] = R[B] | R[C]
    BitXor = 22, // ABC: R[A] = R[B] ^ R[C]
    Shl = 23,    // ABC: R[A] = R[B] << R[C]
    Shr = 24,    // ABC: R[A] = R[B] >> R[C]

    // Fast Immediate Integer Ops (C is signed i8)
    AddImm = 56, // ABC: R[A] = R[B] + (C as i8)
    SubImm = 57, // ABC: R[A] = R[B] - (C as i8)
    LtImm = 58,  // ABC: R[A] = R[B] < (C as i8)
    LeImm = 59,  // ABC: R[A] = R[B] <= (C as i8)

    // Comparisons
    Eq = 25, // ABC: R[A] = R[B] == R[C]
    Ne = 26, // ABC: R[A] = R[B] != R[C]
    Lt = 27, // ABC: R[A] = R[B] < R[C]
    Le = 28, // ABC: R[A] = R[B] <= R[C]
    Gt = 29, // ABC: R[A] = R[B] > R[C]
    Ge = 30, // ABC: R[A] = R[B] >= R[C]

    // Control Flow
    Jmp = 31,         // sJ:   pc += sJ
    JmpIfFalse = 32,  // AsBx: if !truthy(R[A]) { pc += sBx }
    JmpIfTrue = 33,   // AsBx: if truthy(R[A])  { pc += sBx }
    JmpIfNotNil = 34, // AsBx: if R[A] != nil   { pc += sBx }

    // Calls & Returns
    Call = 35,           // ABC: R[A] = R[A](R[A+1..=A+B])
    CallNamed = 60,      // ABC: R[A] = call_named(R[A], pairs=B at R[A+1..])
    Return = 36,         // ABC: return R[A]
    ReturnNil = 37,      // ABC: return nil
    UnwrapOrReturn = 61, // ABC: unwrap Result R[B] into R[A], or early-return Err

    // Collections, Strings, Ranges & Iteration
    MakeList = 38,      // ABC: R[A] = [R[B..B+C]]
    MakeTuple = 39,     // ABC: R[A] = (R[B..B+C])
    MakeMap = 40,       // ABC: R[A] = { R[B + 2*i]: R[B + 2*i + 1] for i in 0..C }
    MakeRange = 41,     // ABC: R[A] = R[B]..R[C]
    MakeRangeIncl = 42, // ABC: R[A] = R[B]..=R[C]
    Concat = 43,        // ABC: R[A] = stringify_concat(R[B..B+C])
    GetIndex = 44,      // ABC: R[A] = R[B][R[C]]
    SetIndex = 45,      // ABC: R[A][R[B]] = R[C]
    GetField = 46,      // ABC: R[A] = R[B].(K[C])
    GetOptField = 47,   // ABC: R[A] = R[B]?.(K[C])
    SetField = 48,      // ABC: R[A].(K[B]) = R[C]
    IterInit = 49,      // ABC: R[A] = iter(R[B])
    IterNext = 50,      // AsBx: next(R[A+1]) -> R[A], or if done pc += sBx

    // Types, Methods, Enums, Match & Arena Regions
    DefType = 51,         // ABx: R[A] = define type from TypeDesc K[Bx]
    BindMethod = 52,      // ABC: bind method R[C] named K[B] onto type R[A]
    MakeEnum = 53,        // ABC: R[A] = enum_variant(K[B], R[A+1..=A+C])
    MatchVariant = 54,    // ABC: R[A] = is_variant(R[B], K[C])
    GetVariantField = 55, // ABC: R[A] = variant_field(R[B], C)
    ArenaEnter = 62,      // ABC: push deterministic arena region, R[A] = Arena handle
    ArenaExit = 63,       // ABC: pop arena region & bulk-reclaim all objects in O(1)

    // Register-keyed fallbacks when constant pool index exceeds u8 (>255)
    GetFieldReg = 64,     // ABC: R[A] = R[B].(str(R[C]))
    GetOptFieldReg = 65,  // ABC: R[A] = R[B]?.(str(R[C]))
    SetFieldReg = 66,     // ABC: R[A].(str(R[B])) = R[C]
    BindMethodReg = 67,   // ABC: bind method R[C] named str(R[B]) onto type R[A]
    MakeEnumReg = 68,     // ABC: R[A] = enum_variant(str(R[B]), R[A+1..=A+C])
    MatchVariantReg = 69, // ABC: R[A] = is_variant(R[B], str(R[C]))
}

impl OpCode {
    #[inline(always)]
    pub fn from_u8(byte: u8) -> Option<Self> {
        Some(match byte {
            0 => Self::Move,
            1 => Self::LoadNil,
            2 => Self::LoadBool,
            3 => Self::LoadInt,
            4 => Self::LoadConst,
            5 => Self::GetGlobal,
            6 => Self::SetGlobal,
            7 => Self::GetUpval,
            8 => Self::SetUpval,
            9 => Self::CloseUpvals,
            10 => Self::Closure,
            11 => Self::Add,
            12 => Self::Sub,
            13 => Self::Mul,
            14 => Self::Div,
            15 => Self::Mod,
            16 => Self::Pow,
            17 => Self::Neg,
            18 => Self::Not,
            19 => Self::BitNot,
            20 => Self::BitAnd,
            21 => Self::BitOr,
            22 => Self::BitXor,
            23 => Self::Shl,
            24 => Self::Shr,
            25 => Self::Eq,
            26 => Self::Ne,
            27 => Self::Lt,
            28 => Self::Le,
            29 => Self::Gt,
            30 => Self::Ge,
            31 => Self::Jmp,
            32 => Self::JmpIfFalse,
            33 => Self::JmpIfTrue,
            34 => Self::JmpIfNotNil,
            35 => Self::Call,
            36 => Self::Return,
            37 => Self::ReturnNil,
            38 => Self::MakeList,
            39 => Self::MakeTuple,
            40 => Self::MakeMap,
            41 => Self::MakeRange,
            42 => Self::MakeRangeIncl,
            43 => Self::Concat,
            44 => Self::GetIndex,
            45 => Self::SetIndex,
            46 => Self::GetField,
            47 => Self::GetOptField,
            48 => Self::SetField,
            49 => Self::IterInit,
            50 => Self::IterNext,
            51 => Self::DefType,
            52 => Self::BindMethod,
            53 => Self::MakeEnum,
            54 => Self::MatchVariant,
            55 => Self::GetVariantField,
            56 => Self::AddImm,
            57 => Self::SubImm,
            58 => Self::LtImm,
            59 => Self::LeImm,
            60 => Self::CallNamed,
            61 => Self::UnwrapOrReturn,
            62 => Self::ArenaEnter,
            63 => Self::ArenaExit,
            64 => Self::GetFieldReg,
            65 => Self::GetOptFieldReg,
            66 => Self::SetFieldReg,
            67 => Self::BindMethodReg,
            68 => Self::MakeEnumReg,
            69 => Self::MatchVariantReg,
            70 => Self::IntDiv,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Move => "MOVE",
            Self::LoadNil => "LOAD_NIL",
            Self::LoadBool => "LOAD_BOOL",
            Self::LoadInt => "LOAD_INT",
            Self::LoadConst => "LOAD_CONST",
            Self::GetGlobal => "GET_GLOBAL",
            Self::SetGlobal => "SET_GLOBAL",
            Self::GetUpval => "GET_UPVAL",
            Self::SetUpval => "SET_UPVAL",
            Self::CloseUpvals => "CLOSE_UPVALS",
            Self::Closure => "CLOSURE",
            Self::Add => "ADD",
            Self::Sub => "SUB",
            Self::Mul => "MUL",
            Self::Div => "DIV",
            Self::Mod => "MOD",
            Self::Pow => "POW",
            Self::Neg => "NEG",
            Self::Not => "NOT",
            Self::BitNot => "BIT_NOT",
            Self::BitAnd => "BIT_AND",
            Self::BitOr => "BIT_OR",
            Self::BitXor => "BIT_XOR",
            Self::Shl => "SHL",
            Self::Shr => "SHR",
            Self::AddImm => "ADD_IMM",
            Self::SubImm => "SUB_IMM",
            Self::LtImm => "LT_IMM",
            Self::LeImm => "LE_IMM",
            Self::Eq => "EQ",
            Self::Ne => "NE",
            Self::Lt => "LT",
            Self::Le => "LE",
            Self::Gt => "GT",
            Self::Ge => "GE",
            Self::Jmp => "JMP",
            Self::JmpIfFalse => "JMP_IF_FALSE",
            Self::JmpIfTrue => "JMP_IF_TRUE",
            Self::JmpIfNotNil => "JMP_IF_NOT_NIL",
            Self::Call => "CALL",
            Self::CallNamed => "CALL_NAMED",
            Self::Return => "RETURN",
            Self::ReturnNil => "RETURN_NIL",
            Self::UnwrapOrReturn => "UNWRAP_OR_RET",
            Self::MakeList => "MAKE_LIST",
            Self::MakeTuple => "MAKE_TUPLE",
            Self::MakeMap => "MAKE_MAP",
            Self::MakeRange => "MAKE_RANGE",
            Self::MakeRangeIncl => "MAKE_RANGE_INCL",
            Self::Concat => "CONCAT",
            Self::GetIndex => "GET_INDEX",
            Self::SetIndex => "SET_INDEX",
            Self::GetField => "GET_FIELD",
            Self::GetOptField => "GET_OPT_FIELD",
            Self::SetField => "SET_FIELD",
            Self::IterInit => "ITER_INIT",
            Self::IterNext => "ITER_NEXT",
            Self::DefType => "DEF_TYPE",
            Self::BindMethod => "BIND_METHOD",
            Self::MakeEnum => "MAKE_ENUM",
            Self::MatchVariant => "MATCH_VARIANT",
            Self::GetVariantField => "GET_VARIANT_FIELD",
            Self::ArenaEnter => "ARENA_ENTER",
            Self::ArenaExit => "ARENA_EXIT",
            Self::GetFieldReg => "GET_FIELD_REG",
            Self::GetOptFieldReg => "GET_OPT_FIELD_REG",
            Self::SetFieldReg => "SET_FIELD_REG",
            Self::BindMethodReg => "BIND_METHOD_REG",
            Self::MakeEnumReg => "MAKE_ENUM_REG",
            Self::MatchVariantReg => "MATCH_VARIANT_REG",
            Self::IntDiv => "INT_DIV",
        }
    }
}

/// Packed 32-bit register VM instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Instr(pub u32);

impl Instr {
    pub const fn abc(op: OpCode, a: u8, b: u8, c: u8) -> Self {
        Self(
            (op as u32)
                | ((a as u32) << 8)
                | ((b as u32) << 16)
                | ((c as u32) << 24),
        )
    }

    pub const fn abx(op: OpCode, a: u8, bx: u16) -> Self {
        Self((op as u32) | ((a as u32) << 8) | ((bx as u32) << 16))
    }

    pub const fn asbx(op: OpCode, a: u8, sbx: i16) -> Self {
        Self((op as u32) | ((a as u32) << 8) | (((sbx as u16) as u32) << 16))
    }

    pub const fn sj(op: OpCode, sj: i32) -> Self {
        let masked = (sj as u32) & 0x00ff_ffff;
        Self((op as u32) | (masked << 8))
    }

    #[inline(always)]
    pub const fn opcode_byte(self) -> u8 {
        (self.0 & 0xff) as u8
    }

    #[inline(always)]
    pub fn opcode(self) -> OpCode {
        OpCode::from_u8(self.opcode_byte()).expect("invalid bytecode opcode")
    }

    #[inline(always)]
    pub const fn a(self) -> u8 {
        ((self.0 >> 8) & 0xff) as u8
    }

    #[inline(always)]
    pub const fn b(self) -> u8 {
        ((self.0 >> 16) & 0xff) as u8
    }

    #[inline(always)]
    pub const fn c(self) -> u8 {
        ((self.0 >> 24) & 0xff) as u8
    }

    #[inline(always)]
    pub const fn bx(self) -> u16 {
        ((self.0 >> 16) & 0xffff) as u16
    }

    #[inline(always)]
    pub const fn sbx(self) -> i16 {
        ((self.0 >> 16) & 0xffff) as u16 as i16
    }

    #[inline(always)]
    pub const fn sj_val(self) -> i32 {
        (self.0 as i32) >> 8
    }
}
