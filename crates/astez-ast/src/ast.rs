use astez_diagnostics::Span;

#[derive(Debug, Clone, PartialEq)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

impl Ident {
    pub fn new(name: impl Into<String>, span: Span) -> Self {
        Self {
            name: name.into(),
            span,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub items: Vec<Stmt>,
    pub span: Span,
}

impl Program {
    /// Returns `true` when the module defines a zero-required-arg top-level `fn main(...)`
    /// and no top-level statement explicitly invokes `main(...)`.
    pub fn should_auto_call_main(&self) -> bool {
        let has_zero_arg_main = self.items.iter().any(|s| {
            matches!(
                &s.kind,
                StmtKind::FnDecl { name, params, .. }
                    if name.name == "main" && params.iter().all(|p| p.default.is_some())
            )
        });
        if !has_zero_arg_main {
            return false;
        }
        !self.items.iter().any(|stmt| match &stmt.kind {
            StmtKind::FnDecl { .. }
            | StmtKind::TypeDecl { .. }
            | StmtKind::EnumDecl { .. }
            | StmtKind::TraitDecl { .. }
            | StmtKind::OnDecl { .. }
            | StmtKind::ExternFn { .. }
            | StmtKind::Import { .. } => false,
            _ => stmt_calls_main(stmt),
        })
    }
}

fn stmt_calls_main(stmt: &Stmt) -> bool {
    match &stmt.kind {
        StmtKind::VarDecl { value, .. } | StmtKind::ExprStmt(value) => expr_calls_main(value),
        StmtKind::Assign { target, value, .. } => {
            expr_calls_main(target) || expr_calls_main(value)
        }
        StmtKind::Return(Some(e)) => expr_calls_main(e),
        StmtKind::If {
            condition,
            then_block,
            elif_branches,
            else_block,
        } => {
            expr_calls_main(condition)
                || then_block.stmts.iter().any(stmt_calls_main)
                || elif_branches
                    .iter()
                    .any(|(c, b)| expr_calls_main(c) || b.stmts.iter().any(stmt_calls_main))
                || else_block
                    .as_ref()
                    .is_some_and(|b| b.stmts.iter().any(stmt_calls_main))
        }
        StmtKind::While { condition, body } => {
            expr_calls_main(condition) || body.stmts.iter().any(stmt_calls_main)
        }
        StmtKind::For { iter, body, .. } | StmtKind::With { expr: iter, body, .. } => {
            expr_calls_main(iter) || body.stmts.iter().any(stmt_calls_main)
        }
        StmtKind::Match { subject, arms } => {
            expr_calls_main(subject)
                || arms.iter().any(|arm| {
                    arm.guard.as_ref().is_some_and(expr_calls_main)
                        || match &arm.body {
                            MatchArmBody::Expr(e) => expr_calls_main(e),
                            MatchArmBody::Block(b) => b.stmts.iter().any(stmt_calls_main),
                        }
                })
        }
        _ => false,
    }
}

fn expr_calls_main(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Call { callee, args } => {
            matches!(&callee.kind, ExprKind::Ident(id) if id.name == "main")
                || expr_calls_main(callee)
                || args.iter().any(|a| expr_calls_main(&a.value))
        }
        ExprKind::Unary { operand, .. } | ExprKind::Try(operand) => expr_calls_main(operand),
        ExprKind::Binary { left, right, .. } => {
            expr_calls_main(left) || expr_calls_main(right)
        }
        ExprKind::InterpString(parts) => parts.iter().any(|p| match p {
            StringPart::Text(_) => false,
            StringPart::Expr(e) => expr_calls_main(e),
        }),
        ExprKind::Field { object, .. } | ExprKind::OptionalField { object, .. } => {
            expr_calls_main(object)
        }
        ExprKind::Index { object, index } => {
            expr_calls_main(object) || expr_calls_main(index)
        }
        ExprKind::List(xs) | ExprKind::Tuple(xs) => xs.iter().any(expr_calls_main),
        ExprKind::Map(es) => es
            .iter()
            .any(|(k, v)| expr_calls_main(k) || expr_calls_main(v)),
        ExprKind::Range { start, end, .. } => {
            start.as_deref().is_some_and(expr_calls_main)
                || end.as_deref().is_some_and(expr_calls_main)
        }
        ExprKind::Block(b) | ExprKind::Unsafe(b) => b.stmts.iter().any(stmt_calls_main),
        ExprKind::If {
            condition,
            then_block,
            elif_branches,
            else_block,
        } => {
            expr_calls_main(condition)
                || then_block.stmts.iter().any(stmt_calls_main)
                || elif_branches
                    .iter()
                    .any(|(c, b)| expr_calls_main(c) || b.stmts.iter().any(stmt_calls_main))
                || else_block
                    .as_ref()
                    .is_some_and(|b| b.stmts.iter().any(stmt_calls_main))
        }
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub span: Span,
}

// ---------------------------------------------------------------------------
// Types (optional gradual type annotations)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct TypeExpr {
    pub kind: TypeKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeKind {
    Named {
        name: Ident,
        generics: Vec<TypeExpr>,
    },
    Slice(Box<TypeExpr>),
    Optional(Box<TypeExpr>),
    Result {
        ok: Box<TypeExpr>,
        err: Box<TypeExpr>,
    },
    Tuple(Vec<TypeExpr>),
    Fn {
        params: Vec<TypeExpr>,
        ret: Box<TypeExpr>,
    },
}

// ---------------------------------------------------------------------------
// Declarations & Statements
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    pub is_mut: bool,
    pub name: Ident,
    pub ty: Option<TypeExpr>,
    pub default: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FnBody {
    Block(Block),
    Expr(Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypeField {
    pub is_pub: bool,
    pub name: Ident,
    pub ty: TypeExpr,
    pub default: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumVariant {
    pub name: Ident,
    pub fields: Vec<TypeExpr>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TraitMethod {
    pub name: Ident,
    pub type_params: Vec<Ident>,
    pub params: Vec<Param>,
    pub return_ty: Option<TypeExpr>,
    pub default_body: Option<FnBody>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportItem {
    pub name: Ident,
    pub alias: Option<Ident>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: MatchArmBody,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MatchArmBody {
    Expr(Expr),
    Block(Block),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignOp {
    Assign,
    AddAssign,
    SubAssign,
    MulAssign,
    DivAssign,
    ModAssign,
}

impl AssignOp {
    pub fn as_str(self) -> &'static str {
        match self {
            AssignOp::Assign => "=",
            AssignOp::AddAssign => "+=",
            AssignOp::SubAssign => "-=",
            AssignOp::MulAssign => "*=",
            AssignOp::DivAssign => "/=",
            AssignOp::ModAssign => "%=",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StmtKind {
    VarDecl {
        is_mut: bool,
        pattern: Pattern,
        ty: Option<TypeExpr>,
        value: Expr,
    },
    FnDecl {
        is_pub: bool,
        name: Ident,
        type_params: Vec<Ident>,
        params: Vec<Param>,
        return_ty: Option<TypeExpr>,
        body: FnBody,
    },
    TypeDecl {
        is_pub: bool,
        name: Ident,
        type_params: Vec<Ident>,
        fields: Vec<TypeField>,
    },
    EnumDecl {
        is_pub: bool,
        name: Ident,
        type_params: Vec<Ident>,
        variants: Vec<EnumVariant>,
    },
    TraitDecl {
        is_pub: bool,
        name: Ident,
        type_params: Vec<Ident>,
        methods: Vec<TraitMethod>,
    },
    OnDecl {
        trait_ty: Option<TypeExpr>,
        target: TypeExpr,
        methods: Vec<Stmt>,
    },
    Import {
        path: Vec<Ident>,
        items: Option<Vec<ImportItem>>,
        alias: Option<Ident>,
    },
    ExternFn {
        abi: String,
        name: Ident,
        params: Vec<Param>,
        return_ty: Option<TypeExpr>,
    },
    If {
        condition: Expr,
        then_block: Block,
        elif_branches: Vec<(Expr, Block)>,
        else_block: Option<Block>,
    },
    While {
        condition: Expr,
        body: Block,
    },
    For {
        pattern: Pattern,
        iter: Expr,
        body: Block,
    },
    Match {
        subject: Expr,
        arms: Vec<MatchArm>,
    },
    With {
        expr: Expr,
        alias: Option<Ident>,
        body: Block,
    },
    Return(Option<Expr>),
    Break(Option<Expr>),
    Continue,
    Assign {
        target: Expr,
        op: AssignOp,
        value: Expr,
    },
    ExprStmt(Expr),
}

// ---------------------------------------------------------------------------
// Patterns
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Pattern {
    pub kind: PatternKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PatternKind {
    Wildcard,
    Ident(Ident),
    Literal(Literal),
    Tuple(Vec<Pattern>),
    Variant {
        path: Vec<Ident>,
        fields: Vec<Pattern>,
    },
    Range {
        start: Box<Expr>,
        end: Box<Expr>,
        inclusive: bool,
    },
    Or(Vec<Pattern>),
}

// ---------------------------------------------------------------------------
// Expressions
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum Literal {
    Int(i64),
    UInt(u64),
    Float(f64),
    Bool(bool),
    Nil,
    Str(String),
    Char(char),
}

#[derive(Debug, Clone, PartialEq)]
pub enum StringPart {
    Text(String),
    Expr(Expr),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
    BitNot,
}

impl UnaryOp {
    pub fn as_str(self) -> &'static str {
        match self {
            UnaryOp::Neg => "-",
            UnaryOp::Not => "not",
            UnaryOp::BitNot => "~",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    IntDiv,
    Mod,
    Pow,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Coalesce,
    Pipe,
}

impl BinaryOp {
    pub fn as_str(self) -> &'static str {
        match self {
            BinaryOp::Add => "+",
            BinaryOp::Sub => "-",
            BinaryOp::Mul => "*",
            BinaryOp::Div => "/",
            BinaryOp::IntDiv => "div",
            BinaryOp::Mod => "%",
            BinaryOp::Pow => "**",
            BinaryOp::Eq => "==",
            BinaryOp::Ne => "!=",
            BinaryOp::Lt => "<",
            BinaryOp::Le => "<=",
            BinaryOp::Gt => ">",
            BinaryOp::Ge => ">=",
            BinaryOp::And => "and",
            BinaryOp::Or => "or",
            BinaryOp::BitAnd => "&",
            BinaryOp::BitOr => "|",
            BinaryOp::BitXor => "^",
            BinaryOp::Shl => "<<",
            BinaryOp::Shr => ">>",
            BinaryOp::Coalesce => "??",
            BinaryOp::Pipe => "|>",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CallArg {
    pub name: Option<Ident>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LambdaBody {
    Expr(Box<Expr>),
    Block(Block),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Literal(Literal),
    InterpString(Vec<StringPart>),
    Ident(Ident),
    SelfRef,
    Unary {
        op: UnaryOp,
        operand: Box<Expr>,
    },
    Binary {
        left: Box<Expr>,
        op: BinaryOp,
        right: Box<Expr>,
    },
    Range {
        start: Option<Box<Expr>>,
        end: Option<Box<Expr>>,
        inclusive: bool,
    },
    Try(Box<Expr>),
    Call {
        callee: Box<Expr>,
        args: Vec<CallArg>,
    },
    Field {
        object: Box<Expr>,
        field: Ident,
    },
    OptionalField {
        object: Box<Expr>,
        field: Ident,
    },
    Index {
        object: Box<Expr>,
        index: Box<Expr>,
    },
    List(Vec<Expr>),
    Map(Vec<(Expr, Expr)>),
    Tuple(Vec<Expr>),
    Lambda {
        params: Vec<Param>,
        body: LambdaBody,
    },
    Block(Block),
    If {
        condition: Box<Expr>,
        then_block: Block,
        elif_branches: Vec<(Expr, Block)>,
        else_block: Option<Block>,
    },
    Unsafe(Block),
}
