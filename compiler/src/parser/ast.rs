#![allow(dead_code)]

/// Abstract syntax tree nodes for aPHP.

#[derive(Debug, Clone)]
pub enum AstNode {
    /// A complete PHP file
    File {
        namespace: Option<String>,
        uses: Vec<UseStatement>,
        items: Vec<TopLevelItem>,
    },
}

#[derive(Debug, Clone)]
pub struct UseStatement {
    pub path: String,
    pub alias: Option<String>,
    pub kind: UseKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UseKind {
    Class,
    Function,
    Constant,
}

#[derive(Debug, Clone)]
pub enum TopLevelItem {
    Function(FunctionDef),
    Class(ClassDef),
    Interface(InterfaceDef),
    Trait(TraitDef),
    Enum(EnumDef),
    Constant(ConstantDef),
    Statement(Statement),
    ExternFunction(ExternFunctionDef),
}

/// A statically-linked C function declaration:
/// `#[Extern] function name(cint $a): cint {}`. The body is discarded — the
/// real implementation is resolved at link time. Types are drawn from the
/// fixed `CType` vocabulary, not PHP's own (boxed) type hints, since the two
/// are ABI-incompatible.
#[derive(Debug, Clone)]
pub struct ExternFunctionDef {
    /// The PHP-visible name (what call sites use).
    pub name: String,
    /// The actual C symbol to link against. Defaults to `name`, but can be
    /// overridden via `#[Extern(null, "real_name")]` when `name` would
    /// collide with a real PHP builtin (`time`, `pow`, `getenv`, ... are all
    /// real libc function names *and* real PHP builtins).
    pub symbol: String,
    pub params: Vec<(String, CType)>,
    pub return_type: CType,
    /// Optional `#[Extern("name")]` library to pass to the linker as `-lname`.
    /// Omitted when the symbol is already satisfied by libc/libm/pthread.
    pub library: Option<String>,
}

/// Raw C ABI types usable at an `extern function` boundary (x86-64 Linux LP64).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CType {
    CInt,
    CUInt,
    CLong,
    CSizeT,
    CDouble,
    CBool,
    /// `char*` — zero-copy in, copied into an rc-managed PHP string out.
    CStr,
    /// Opaque `void*` handle — never dereferenced or rc-tracked PHP-side.
    CPtr,
    CVoid,
}

#[derive(Debug, Clone)]
pub struct FunctionDef {
    pub name: String,
    pub params: Vec<Parameter>,
    pub return_type: Option<TypeAnnotation>,
    pub body: Vec<Statement>,
    pub is_static: bool,
    pub is_abstract: bool,
    pub visibility: Visibility,
    /// Whether the PHP 8.3 built-in `#[Override]` attribute was applied.
    pub has_override_attribute: bool,
    /// `#[Export]` — gives this function external linkage under its own PHP
    /// name with a raw C ABI, so non-aPHP code (a kernel boot shim, say) can
    /// call it directly. v1 restricts this to zero-arg, void-returning
    /// functions — enough to be a callable entry point, no value marshaling
    /// required in either direction.
    pub is_exported: bool,
}

#[derive(Debug, Clone)]
pub struct Parameter {
    pub name: String,
    pub ty: Option<TypeAnnotation>,
    pub default: Option<Expression>,
    pub by_ref: bool,
    pub variadic: bool,
}

#[derive(Debug, Clone)]
pub struct ClassDef {
    pub name: String,
    pub extends: Option<String>,
    pub implements: Vec<String>,
    pub is_abstract: bool,
    pub is_final: bool,
    pub is_readonly: bool,
    pub members: Vec<ClassMember>,
}

#[derive(Debug, Clone)]
pub struct InterfaceDef {
    pub name: String,
    pub extends: Vec<String>,
    pub members: Vec<ClassMember>,
}

#[derive(Debug, Clone)]
pub struct TraitDef {
    pub name: String,
    pub members: Vec<ClassMember>,
}

#[derive(Debug, Clone)]
pub struct EnumDef {
    pub name: String,
    pub backed_type: Option<String>,
    pub implements: Vec<String>,
    pub cases: Vec<EnumCase>,
    pub methods: Vec<FunctionDef>,
}

#[derive(Debug, Clone)]
pub struct EnumCase {
    pub name: String,
    pub value: Option<Expression>,
}

#[derive(Debug, Clone)]
pub struct ConstantDef {
    pub name: String,
    pub value: Expression,
}

#[derive(Debug, Clone)]
pub enum ClassMember {
    Property(PropertyDef),
    Method(FunctionDef),
    Constant(ConstantDef),
    TraitUse {
        traits: Vec<String>,
        adaptations: Vec<TraitAdaptation>,
    },
}

#[derive(Debug, Clone)]
pub enum TraitAdaptation {
    InsteadOf { trait_name: String, method: String, instead_of: Vec<String> },
    Alias { trait_name: Option<String>, method: String, visibility: Option<Visibility>, alias: Option<String> },
}

#[derive(Debug, Clone)]
pub struct PropertyDef {
    pub name: String,
    pub ty: Option<TypeAnnotation>,
    pub default: Option<Expression>,
    pub visibility: Visibility,
    pub is_static: bool,
    pub is_readonly: bool,
}

#[derive(Debug, Clone, Default)]
pub enum Visibility {
    Public,
    Protected,
    #[default]
    Private,
}

#[derive(Debug, Clone)]
pub enum TypeAnnotation {
    Named(String),
    Nullable(Box<TypeAnnotation>),
    Union(Vec<TypeAnnotation>),
    Intersection(Vec<TypeAnnotation>),
    Void,
    Never,
    Mixed,
    Self_,
    Parent,
    Static,
}

#[derive(Debug, Clone)]
pub enum Statement {
    Expression(Expression),
    Block(Vec<Statement>),
    Return(Option<Expression>),
    If {
        condition: Expression,
        then_body: Vec<Statement>,
        else_body: Option<Vec<Statement>>,
    },
    While {
        condition: Expression,
        body: Vec<Statement>,
    },
    DoWhile {
        body: Vec<Statement>,
        condition: Expression,
    },
    For {
        init: Option<Expression>,
        condition: Option<Expression>,
        step: Option<Expression>,
        body: Vec<Statement>,
    },
    Foreach {
        iterable: Expression,
        value: Expression,
        key: Option<Expression>,
        body: Vec<Statement>,
    },
    Switch {
        scrutinee: Expression,
        cases: Vec<SwitchCase>,
    },
    Break(Option<u32>),
    Continue(Option<u32>),
    Label(String),
    Goto(String),
    Throw(Expression),
    Try {
        body: Vec<Statement>,
        catches: Vec<CatchClause>,
        finally_body: Option<Vec<Statement>>,
    },
    Print(Vec<Expression>),
}

#[derive(Debug, Clone)]
pub struct CatchClause {
    pub types: Vec<String>,
    pub variable: Option<String>,
    pub body: Vec<Statement>,
}

#[derive(Debug, Clone)]
pub struct SwitchCase {
    pub condition: Option<Expression>,
    pub body: Vec<Statement>,
}

#[derive(Debug, Clone)]
pub enum Expression {
    // Literals
    IntLiteral(i64),
    FloatLiteral(f64),
    StringLiteral(String),
    BoolLiteral(bool),
    NullLiteral,
    ArrayLiteral(Vec<ArrayElement>),

    // Variables
    Variable(String),

    // Binary operations
    BinaryOp {
        op: BinaryOperator,
        left: Box<Expression>,
        right: Box<Expression>,
    },

    // Unary operations
    UnaryOp {
        op: UnaryOperator,
        expr: Box<Expression>,
    },

    // Function call
    FunctionCall {
        name: Box<Expression>,
        args: Vec<Expression>,
    },

    /// A PHP named argument such as `name: $value`, valid only in a call's
    /// argument list.
    NamedArgument {
        name: String,
        value: Box<Expression>,
    },

    /// Positional/named argument unpacking: `...$values`.
    UnpackArgument { value: Box<Expression> },

    /// First-class callable syntax such as `strlen(...)`.
    FirstClassCallable { target: Box<Expression> },

    // Method call
    MethodCall {
        object: Box<Expression>,
        method: String,
        args: Vec<Expression>,
    },

    // Property access
    PropertyAccess {
        object: Box<Expression>,
        property: String,
    },

    // New expression
    New {
        class: String,
        args: Vec<Expression>,
    },

    // Assignment
    Assign {
        target: Box<Expression>,
        value: Box<Expression>,
    },

    // Ternary
    Ternary {
        condition: Box<Expression>,
        then_expr: Box<Expression>,
        else_expr: Box<Expression>,
    },

    // Match
    Match {
        scrutinee: Box<Expression>,
        arms: Vec<MatchArm>,
    },

    // Type cast
    Cast {
        ty: CastType,
        expr: Box<Expression>,
    },

    // Closure
    Closure {
        params: Vec<Parameter>,
        return_type: Option<TypeAnnotation>,
        body: Vec<Statement>,
        uses: Vec<ClosureUse>,
        is_static: bool,
    },

    // Arrow function
    ArrowFunction {
        params: Vec<Parameter>,
        return_type: Option<TypeAnnotation>,
        body: Box<Expression>,
        is_static: bool,
    },

    // Reference
    Reference(Box<Expression>),

    // Instanceof
    InstanceOf {
        expr: Box<Expression>,
        class: String,
    },

    // Array access
    ArrayAccess {
        array: Box<Expression>,
        index: Box<Expression>,
    },
}

#[derive(Debug, Clone)]
pub struct ArrayElement {
    pub key: Option<Expression>,
    pub value: Expression,
}

#[derive(Debug, Clone)]
pub struct MatchArm {
    pub conditions: Vec<Expression>,
    pub body: Expression,
}

#[derive(Debug, Clone)]
pub struct ClosureUse {
    pub name: String,
    pub by_ref: bool,
}

#[derive(Debug, Clone)]
pub enum BinaryOperator {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    BitAnd,
    BitOr,
    BitXor,
    ShiftLeft,
    ShiftRight,
    Eq,
    NotEq,
    Identical,
    NotIdentical,
    Lt,
    Gt,
    Le,
    Ge,
    Spaceship,
    And,
    Or,
    Xor,
    Concat,
    NullCoalesce,
}

#[derive(Debug, Clone)]
pub enum UnaryOperator {
    Neg,
    BitNot,
    Not,
    PreInc,
    PreDec,
    PostInc,
    PostDec,
}

#[derive(Debug, Clone)]
pub enum CastType {
    Int,
    Float,
    String,
    Bool,
    Array,
    Object,
}
