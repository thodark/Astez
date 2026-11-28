use std::fmt;

use astez_ast::{TypeExpr, TypeKind};

/// Internal gradual type representation for Astez.
/// `Ty::Any` represents dynamically-typed values and unifies permissively with any static type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ty {
    Any,
    Void,
    Nil,
    Bool,
    Int,
    Float,
    Str,
    Char,
    Range,
    Arena,
    List(Box<Ty>),
    Slice(Box<Ty>),
    Map(Box<Ty>, Box<Ty>),
    Tuple(Vec<Ty>),
    Optional(Box<Ty>),
    Result { ok: Box<Ty>, err: Box<Ty> },
    Fn { params: Vec<Ty>, min_arity: usize, ret: Box<Ty> },
    Named { name: String, generics: Vec<Ty> },
    Ptr(Box<Ty>),
}

impl Ty {
    pub fn from_ast(expr: &TypeExpr) -> Self {
        match &expr.kind {
            TypeKind::Named { name, generics } => {
                let g: Vec<Ty> = generics.iter().map(Self::from_ast).collect();
                match name.name.as_str() {
                    "any" => Ty::Any,
                    "void" => Ty::Void,
                    "nil" => Ty::Nil,
                    "bool" => Ty::Bool,
                    "int" | "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64"
                    | "isize" | "usize" => Ty::Int,
                    "float" | "f32" | "f64" => Ty::Float,
                    "str" | "String" => Ty::Str,
                    "char" => Ty::Char,
                    "Arena" => Ty::Arena,
                    "ptr" => {
                        let inner = g.into_iter().next().unwrap_or(Ty::Any);
                        Ty::Ptr(Box::new(inner))
                    }
                    "List" | "Vec" => {
                        let inner = g.into_iter().next().unwrap_or(Ty::Any);
                        Ty::List(Box::new(inner))
                    }
                    "Map" | "Dict" => {
                        let mut it = g.into_iter();
                        let k = it.next().unwrap_or(Ty::Any);
                        let v = it.next().unwrap_or(Ty::Any);
                        Ty::Map(Box::new(k), Box::new(v))
                    }
                    other => Ty::Named {
                        name: other.to_string(),
                        generics: g,
                    },
                }
            }
            TypeKind::Slice(inner) => Ty::Slice(Box::new(Self::from_ast(inner))),
            TypeKind::Optional(inner) => Ty::Optional(Box::new(Self::from_ast(inner))),
            TypeKind::Result { ok, err } => Ty::Result {
                ok: Box::new(Self::from_ast(ok)),
                err: Box::new(Self::from_ast(err)),
            },
            TypeKind::Tuple(items) => Ty::Tuple(items.iter().map(Self::from_ast).collect()),
            TypeKind::Fn { params, ret } => {
                let ps: Vec<Ty> = params.iter().map(Self::from_ast).collect();
                let min_arity = ps.len();
                Ty::Fn {
                    params: ps,
                    min_arity,
                    ret: Box::new(Self::from_ast(ret)),
                }
            }
        }
    }

    pub fn is_numeric(&self) -> bool {
        matches!(self, Ty::Int | Ty::Float | Ty::Any)
    }

    pub fn is_fully_static(&self) -> bool {
        match self {
            Ty::Any => false,
            Ty::List(t) | Ty::Slice(t) | Ty::Optional(t) | Ty::Ptr(t) => t.is_fully_static(),
            Ty::Map(k, v) => k.is_fully_static() && v.is_fully_static(),
            Ty::Tuple(ts) => ts.iter().all(Ty::is_fully_static),
            Ty::Result { ok, err } => ok.is_fully_static() && err.is_fully_static(),
            Ty::Fn { params, ret, .. } => {
                params.iter().all(Ty::is_fully_static) && ret.is_fully_static()
            }
            Ty::Named { generics, .. } => generics.iter().all(Ty::is_fully_static),
            _ => true,
        }
    }

    /// Gradual type compatibility: `actual` is assignable to `expected`.
    pub fn is_compatible_with(&self, expected: &Ty) -> bool {
        if matches!(self, Ty::Any) || matches!(expected, Ty::Any) {
            return true;
        }
        match (self, expected) {
            (a, b) if a == b => true,
            // Widening int -> float is permitted in gradual numeric expressions
            (Ty::Int, Ty::Float) => true,
            // UTF-8 strings pass directly as C `const char*` / `ptr<u8>` in FFI calls
            (Ty::Str, Ty::Ptr(_)) => true,
            // `nil` or `T` is assignable to `T?`
            (Ty::Nil, Ty::Optional(_)) => true,
            (actual, Ty::Optional(inner)) => actual.is_compatible_with(inner),
            // Plain `T` or `Result<T, E>` compatibility
            (
                Ty::Result { ok: ok1, err: e1 },
                Ty::Result { ok: ok2, err: e2 },
            ) => ok1.is_compatible_with(ok2) && e1.is_compatible_with(e2),
            (actual, Ty::Result { ok, .. }) => actual.is_compatible_with(ok),
            (Ty::List(a), Ty::List(b))
            | (Ty::List(a), Ty::Slice(b))
            | (Ty::Slice(a), Ty::Slice(b)) => a.is_compatible_with(b),
            (Ty::Map(k1, v1), Ty::Map(k2, v2)) => {
                k1.is_compatible_with(k2) && v1.is_compatible_with(v2)
            }
            (Ty::Tuple(a), Ty::Tuple(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .zip(b.iter())
                        .all(|(x, y)| x.is_compatible_with(y))
            }
            (
                Ty::Named {
                    name: n1,
                    generics: g1,
                },
                Ty::Named {
                    name: n2,
                    generics: g2,
                },
            ) => {
                n1 == n2
                    && (g1.is_empty()
                        || g2.is_empty()
                        || (g1.len() == g2.len()
                            && g1
                                .iter()
                                .zip(g2.iter())
                                .all(|(x, y)| x.is_compatible_with(y))))
            }
            (
                Ty::Fn {
                    params: p1,
                    ret: r1,
                    ..
                },
                Ty::Fn {
                    params: p2,
                    ret: r2,
                    ..
                },
            ) => {
                p1.len() == p2.len()
                    && p1
                        .iter()
                        .zip(p2.iter())
                        .all(|(a, b)| b.is_compatible_with(a))
                    && r1.is_compatible_with(r2)
            }
            _ => false,
        }
    }
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ty::Any => write!(f, "any"),
            Ty::Void => write!(f, "void"),
            Ty::Nil => write!(f, "nil"),
            Ty::Bool => write!(f, "bool"),
            Ty::Int => write!(f, "i64"),
            Ty::Float => write!(f, "f64"),
            Ty::Str => write!(f, "str"),
            Ty::Char => write!(f, "char"),
            Ty::Range => write!(f, "Range"),
            Ty::Arena => write!(f, "Arena"),
            Ty::List(t) => write!(f, "List<{}>", t),
            Ty::Slice(t) => write!(f, "[{}] ", t),
            Ty::Map(k, v) => write!(f, "Map<{}, {}>", k, v),
            Ty::Tuple(ts) => {
                let s = ts
                    .iter()
                    .map(|t| t.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                write!(f, "({})", s)
            }
            Ty::Optional(t) => write!(f, "{}?", t),
            Ty::Result { ok, err } => write!(f, "{} ! {}", ok, err),
            Ty::Fn { params, ret, .. } => {
                let ps = params
                    .iter()
                    .map(|t| t.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                write!(f, "fn({}) -> {}", ps, ret)
            }
            Ty::Named { name, generics } => {
                if generics.is_empty() {
                    write!(f, "{}", name)
                } else {
                    let gs = generics
                        .iter()
                        .map(|t| t.to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    write!(f, "{}<{}>", name, gs)
                }
            }
            Ty::Ptr(t) => write!(f, "ptr<{}>", t),
        }
    }
}
