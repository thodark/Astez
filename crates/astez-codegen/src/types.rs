use astez_ast::{TypeExpr, TypeKind};

/// Specialized native C11 type representation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CType {
    Void,
    Bool,
    I32,
    I64,
    U8,
    U32,
    U64,
    USize,
    F64,
    Str,
    Char,
    OptInt,
    Result(Box<CType>),
    List(Box<CType>),
    Map(Box<CType>, Box<CType>),
    Ptr(Box<CType>),
    Struct(String),
    StructPtr(String),
    Enum(String),
    Arena,
    Chan,
    Task,
    File,
}

impl CType {
    pub fn from_ast(ty: &TypeExpr, known_enums: &[String]) -> Self {
        match &ty.kind {
            TypeKind::Named { name, generics } => match name.name.as_str() {
                "void" | "nil" => CType::Void,
                "bool" => CType::Bool,
                "i32" => CType::I32,
                "u8" => CType::U8,
                "u32" => CType::U32,
                "u64" => CType::U64,
                "usize" => CType::USize,
                "int" | "i8" | "i16" | "i64" | "u16" | "isize" => CType::I64,
                "float" | "f32" | "f64" => CType::F64,
                "str" | "String" => CType::Str,
                "char" => CType::Char,
                "Arena" => CType::Arena,
                "Channel" => CType::Chan,
                "Task" => CType::Task,
                "File" => CType::File,
                "List" | "Vec" => {
                    let inner = generics
                        .first()
                        .map(|g| Self::from_ast(g, known_enums))
                        .unwrap_or(CType::I64);
                    CType::List(Box::new(inner))
                }
                "Map" | "Dict" => {
                    let k = generics
                        .first()
                        .map(|g| Self::from_ast(g, known_enums))
                        .unwrap_or(CType::I64);
                    let v = generics
                        .get(1)
                        .map(|g| Self::from_ast(g, known_enums))
                        .unwrap_or(CType::I64);
                    CType::Map(Box::new(k), Box::new(v))
                }
                "ptr" => {
                    let inner = generics
                        .first()
                        .map(|g| Self::from_ast(g, known_enums))
                        .unwrap_or(CType::U8);
                    CType::Ptr(Box::new(inner))
                }
                other => {
                    if known_enums.iter().any(|e| e == other) {
                        CType::Enum(other.to_string())
                    } else {
                        CType::Struct(other.to_string())
                    }
                }
            },
            TypeKind::Slice(inner) => CType::List(Box::new(Self::from_ast(inner, known_enums))),
            TypeKind::Optional(inner) => match Self::from_ast(inner, known_enums) {
                CType::I64 => CType::OptInt,
                other => other,
            },
            TypeKind::Result { ok, .. } => {
                CType::Result(Box::new(Self::from_ast(ok, known_enums)))
            }
            TypeKind::Tuple(_) | TypeKind::Fn { .. } => CType::I64,
        }
    }

    pub fn list_c_name(elem: &CType) -> String {
        match elem {
            CType::U8 => "AzList_u8".into(),
            CType::I32 => "AzList_i32".into(),
            CType::U64 | CType::USize => "AzList_u64".into(),
            CType::F64 => "AzList_f64".into(),
            CType::Str => "AzList_str".into(),
            CType::Struct(name) => format!("AzList_Az_{}", name),
            _ => "AzList_i64".into(),
        }
    }

    pub fn map_c_prefix(&self) -> &'static str {
        match self {
            CType::Map(k, _) if matches!(k.as_ref(), CType::Str) => "az_map_str_i64",
            _ => "az_map_i64_i64",
        }
    }

    pub fn to_c(&self) -> String {
        match self {
            CType::Void => "void".into(),
            CType::Bool => "bool".into(),
            CType::I32 => "int32_t".into(),
            CType::I64 => "int64_t".into(),
            CType::U8 => "uint8_t".into(),
            CType::U32 => "uint32_t".into(),
            CType::U64 => "uint64_t".into(),
            CType::USize => "size_t".into(),
            CType::F64 => "double".into(),
            CType::Str => "const char*".into(),
            CType::Char => "int32_t".into(),
            CType::OptInt => "AzOptInt".into(),
            CType::Result(_) => "AzResult".into(),
            CType::List(elem) => Self::list_c_name(elem),
            CType::Map(k, _) => {
                if matches!(k.as_ref(), CType::Str) {
                    "AzMap_str_i64".into()
                } else {
                    "AzMap_i64_i64".into()
                }
            }
            CType::Ptr(inner) => match inner.as_ref() {
                CType::U8 => "const char*".into(),
                other => format!("{}*", other.to_c()),
            },
            CType::Struct(name) => format!("Az_{}", name),
            CType::StructPtr(name) => format!("Az_{}*", name),
            CType::Enum(name) => format!("Az_{}", name),
            CType::Arena => "AzArena".into(),
            CType::Chan => "AzChan*".into(),
            CType::Task => "AzTask".into(),
            CType::File => "AzFile*".into(),
        }
    }

    pub fn printf_spec(&self) -> &'static str {
        match self {
            CType::I64 => "%lld",
            CType::U64 | CType::USize => "%llu",
            CType::U32 => "%u",
            CType::I32 | CType::U8 => "%d",
            CType::F64 => "%.6g",
            CType::Bool | CType::Str | CType::Ptr(_) => "%s",
            CType::Char => "%c",
            _ => "%p",
        }
    }

    pub fn is_float(&self) -> bool {
        matches!(self, CType::F64)
    }

    pub fn is_int(&self) -> bool {
        matches!(
            self,
            CType::I64 | CType::I32 | CType::U8 | CType::U32 | CType::U64 | CType::USize
        )
    }
}
