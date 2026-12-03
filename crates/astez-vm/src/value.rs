use std::fmt;

/// Generational handle referencing a heap-allocated object inside [`crate::Heap`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ObjId {
    pub index: u32,
    pub generation: u16,
}

impl ObjId {
    pub const fn new(index: u32, generation: u16) -> Self {
        Self { index, generation }
    }
}

/// Compact 64-bit NaN-boxed runtime value (`size_of::<Value>() == 8`, zero `unsafe`).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Value(u64);

const CANONICAL_NAN: u64 = 0x7ff8_0000_0000_0000;
const TAG_PREFIX: u64 = 0xfff8_0000_0000_0000;
const TAG_MASK: u64 = 0xffff_0000_0000_0000;
const PAYLOAD_MASK: u64 = 0x0000_ffff_ffff_ffff;

const TAG_NIL: u64 = 0xfff8_0000_0000_0000;
const TAG_BOOL: u64 = 0xfff9_0000_0000_0000;
const TAG_INT: u64 = 0xfffa_0000_0000_0000;
const TAG_OBJ: u64 = 0xfffb_0000_0000_0000;
const TAG_CHAR: u64 = 0xfffc_0000_0000_0000;
const TAG_UNINIT: u64 = 0xfffd_0000_0000_0000;

pub const I48_MIN: i64 = -(1i64 << 47);
pub const I48_MAX: i64 = (1i64 << 47) - 1;

impl Value {
    pub const NIL: Value = Value(TAG_NIL);
    pub const FALSE: Value = Value(TAG_BOOL);
    pub const TRUE: Value = Value(TAG_BOOL | 1);
    pub const UNINIT: Value = Value(TAG_UNINIT);

    #[inline(always)]
    pub const fn bool(b: bool) -> Self {
        if b {
            Self::TRUE
        } else {
            Self::FALSE
        }
    }

    #[inline(always)]
    pub fn float(f: f64) -> Self {
        if f.is_nan() {
            Self(CANONICAL_NAN)
        } else {
            Self(f.to_bits())
        }
    }

    #[inline(always)]
    pub const fn try_int(n: i64) -> Option<Self> {
        if n >= I48_MIN && n <= I48_MAX {
            Some(Self(TAG_INT | ((n as u64) & PAYLOAD_MASK)))
        } else {
            None
        }
    }

    #[inline(always)]
    pub const fn obj(id: ObjId) -> Self {
        Self(TAG_OBJ | ((id.generation as u64) << 32) | (id.index as u64))
    }

    #[inline(always)]
    pub const fn char(c: char) -> Self {
        Self(TAG_CHAR | (c as u32 as u64))
    }

    #[inline(always)]
    pub const fn is_uninit(self) -> bool {
        self.0 == TAG_UNINIT
    }

    #[inline(always)]
    pub const fn is_float(self) -> bool {
        (self.0 & TAG_PREFIX) != TAG_PREFIX
    }

    #[inline(always)]
    pub const fn is_nil(self) -> bool {
        self.0 == TAG_NIL
    }

    #[inline(always)]
    pub const fn is_bool(self) -> bool {
        (self.0 & TAG_MASK) == TAG_BOOL
    }

    #[inline(always)]
    pub const fn is_int(self) -> bool {
        (self.0 & TAG_MASK) == TAG_INT
    }

    #[inline(always)]
    pub const fn is_obj(self) -> bool {
        (self.0 & TAG_MASK) == TAG_OBJ
    }

    #[inline(always)]
    pub const fn is_char(self) -> bool {
        (self.0 & TAG_MASK) == TAG_CHAR
    }

    #[inline(always)]
    pub const fn as_bool(self) -> Option<bool> {
        if self.is_bool() {
            Some((self.0 & 1) != 0)
        } else {
            None
        }
    }

    #[inline(always)]
    pub const fn as_int(self) -> Option<i64> {
        if self.is_int() {
            let raw = (self.0 & PAYLOAD_MASK) as i64;
            Some((raw << 16) >> 16)
        } else {
            None
        }
    }

    #[inline(always)]
    pub fn as_float(self) -> Option<f64> {
        if self.is_float() {
            Some(f64::from_bits(self.0))
        } else {
            None
        }
    }

    #[inline(always)]
    pub const fn as_obj(self) -> Option<ObjId> {
        if self.is_obj() {
            Some(ObjId {
                index: (self.0 & 0xffff_ffff) as u32,
                generation: ((self.0 >> 32) & 0xffff) as u16,
            })
        } else {
            None
        }
    }

    #[inline(always)]
    pub fn as_char(self) -> Option<char> {
        if self.is_char() {
            char::from_u32((self.0 & PAYLOAD_MASK) as u32)
        } else {
            None
        }
    }

    #[inline(always)]
    pub const fn is_truthy(self) -> bool {
        self.0 != TAG_NIL && self.0 != TAG_BOOL && self.0 != TAG_UNINIT
    }

    #[inline(always)]
    pub const fn raw_bits(self) -> u64 {
        self.0
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_uninit() {
            write!(f, "<uninit>")
        } else if self.is_nil() {
            write!(f, "nil")
        } else if let Some(b) = self.as_bool() {
            write!(f, "{}", b)
        } else if let Some(i) = self.as_int() {
            write!(f, "{}", i)
        } else if let Some(fl) = self.as_float() {
            write!(f, "{}", fl)
        } else if let Some(c) = self.as_char() {
            write!(f, "{:?}", c)
        } else if let Some(id) = self.as_obj() {
            write!(f, "Obj({}#{})", id.index, id.generation)
        } else {
            write!(f, "Value(0x{:016x})", self.0)
        }
    }
}
