pub mod builder;

use std::fmt;

pub use crate::parser::ast::CType;

#[derive(Debug, Clone, Default)]
pub struct IrModule {
    pub functions: Vec<IrFunction>,
    pub global_strings: Vec<IrString>,
    pub classes: Vec<IrClassDef>,
    pub interfaces: Vec<IrInterfaceDef>,
    /// Libraries named by `extern("lib")` declarations, to `-l`-link at the end.
    pub extern_libraries: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct IrClassDef {
    pub name: String,
    pub parent: Option<String>,
    pub implements: Vec<String>,
    pub properties: Vec<IrPropertyDef>,
    pub methods: Vec<String>,
    pub traits: Vec<String>,
    pub is_abstract: bool,
}

#[derive(Debug, Clone)]
pub struct IrPropertyDef {
    pub name: String,
    pub ty: IrType,
    pub is_static: bool,
    /// Compile-time default of a static property (`static int $x = 5;`),
    /// used as the backing global's initializer.
    pub static_default: Option<IrConst>,
}

#[derive(Debug, Clone)]
pub struct IrInterfaceDef {
    pub name: String,
    pub extends: Vec<String>,
    pub methods: Vec<IrInterfaceMethod>,
}

#[derive(Debug, Clone)]
pub struct IrInterfaceMethod {
    pub name: String,
    pub params: Vec<IrType>,
    pub return_type: IrType,
}

#[derive(Debug, Clone)]
pub struct IrString {
    pub id: usize,
    pub value: String,
}

#[derive(Debug, Clone)]
pub struct IrFunction {
    pub name: String,
    pub params: Vec<IrParam>,
    pub return_type: IrType,
    pub basic_blocks: Vec<IrBasicBlock>,
    pub is_exported: bool,
    pub required_args: usize,
}

#[derive(Debug, Clone)]
pub struct IrParam {
    pub name: String,
    pub ty: IrType,
}

#[derive(Debug, Clone)]
pub struct IrBasicBlock {
    pub label: String,
    pub instructions: Vec<IrInstruction>,
    pub terminator: Option<IrTerminator>,
}

#[derive(Debug, Clone)]
pub enum IrTerminator {
    Ret(IrValue),
    Branch {
        condition: IrValue,
        true_block: String,
        false_block: String,
    },
    Jump(String),
    Unreachable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IrType {
    I64,
    F64,
    I1,
    /// Tagged PHP string value, represented as an i64 at runtime.
    StringValue,
    Void,
    Ptr,
    PhpValue,
}

impl fmt::Display for IrType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IrType::I64 => write!(f, "i64"),
            IrType::F64 => write!(f, "f64"),
            IrType::I1 => write!(f, "i1"),
            IrType::StringValue => write!(f, "string-value"),
            IrType::Void => write!(f, "void"),
            IrType::Ptr => write!(f, "ptr"),
            IrType::PhpValue => write!(f, "PhpValue"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum IrInstruction {
    /// result = param N
    LoadParam {
        dest: IrVar,
        index: usize,
    },
    /// result = const
    Const {
        dest: IrVar,
        value: IrConst,
    },
    /// result = a + b
    Add {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a - b
    Sub {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a * b
    Mul {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a / b
    Div {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a % b
    Mod {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = -a
    Neg {
        dest: IrVar,
        a: IrValue,
    },
    /// result = a == b
    Eq {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a != b
    Neq {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a < b
    Lt {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a <= b
    Le {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a > b
    Gt {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a >= b
    Ge {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a & b (logical and)
    And {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a | b (logical or)
    Or {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = !a
    Not {
        dest: IrVar,
        a: IrValue,
    },
    /// result = ~a (bitwise not)
    BitNot {
        dest: IrVar,
        a: IrValue,
    },
    /// result = a & b (bitwise and — not to be confused with `And`, which is
    /// PHP's `&&`/`and` logical operator)
    BitAnd {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a | b (bitwise or)
    BitOr {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a ^ b (bitwise xor)
    BitXor {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a << b
    Shl {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a >> b (arithmetic/sign-extending, matching PHP int semantics)
    Shr {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a ** b (pow)
    Pow {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a === b (identical, strict)
    Identical {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a !== b
    NotIdentical {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a <=> b (spaceship: -1,0,1)
    Spaceship {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a xor b (logical xor)
    LogicalXor {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a ?? b (null coalesce)
    NullCoalesce {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
    },
    /// result = a . b (concat — placeholder for now)
    Concat {
        dest: IrVar,
        a: IrValue,
        b: IrValue,
        is_local: bool,
    },
    /// Call a known function
    Call {
        dest: Option<IrVar>,
        func: String,
        args: Vec<IrValue>,
    },
    /// dest = stack_alloc(N) — N raw, uninitialized bytes on the current
    /// function's stack frame (an LLVM `alloca`, not a heap allocation — no
    /// rc_alloc/malloc involved, so this works even in --freestanding mode
    /// with no heap). Tagged as an opaque cptr. Scoped to the enclosing
    /// function exactly like a C local array: the pointer is dangling the
    /// instant that function returns.
    StackAlloc {
        dest: IrVar,
        size_bytes: u64,
    },
    /// Call a statically-declared `extern function` — raw C ABI, not the tagged
    /// PhpValue convention regular Call uses. arg_types/ret_type drive the
    /// tag/untag marshaling at the boundary (see codegen::emit_instruction).
    ExternCall {
        dest: Option<IrVar>,
        name: String,
        args: Vec<IrValue>,
        arg_types: Vec<CType>,
        ret_type: CType,
    },
    /// result = (type) value
    Cast {
        dest: IrVar,
        cast_type: CastKind,
        value: IrValue,
    },
    /// Store value to a local slot
    Alloca {
        dest: IrVar,
        ty: IrType,
    },
    /// Load from local slot
    Load {
        dest: IrVar,
        ptr: IrVar,
    },
    /// Store to local slot
    Store {
        ptr: IrVar,
        value: IrValue,
    },
    /// Print value (echo)
    Print {
        values: Vec<IrValue>,
    },
    /// Print value using runtime type heuristic (for function results that may be strings)
    PrintStr {
        value: IrValue,
    },
    /// dest = create array from elements
    ArrayCreate {
        dest: IrVar,
        elements: Vec<IrValue>,
        /// None means append using the next PHP integer key.
        keys: Vec<Option<IrValue>>,
        is_local: bool,
    },
    /// dest = array[index]
    ArrayGet {
        dest: IrVar,
        array: IrValue,
        index: IrValue,
        /// Retain an array result while preparing a nested lvalue mutation.
        retain_array_value: bool,
    },
    /// array[index] = value, returns the updated tagged array value (the
    /// backing pointer may have moved during growth).
    ArraySet {
        dest: IrVar,
        array: IrValue,
        index: IrValue,
        value: IrValue,
        is_local: bool,
    },
    /// Pop the last value from a local array variable, writing back the
    /// possibly COW-cloned array through its stack slot.
    ArrayPop {
        dest: IrVar,
        array_slot: IrVar,
    },
    /// Append to a local array variable, writing back any COW clone and
    /// returning the resulting element count.
    ArrayPush {
        dest: IrVar,
        array_slot: IrVar,
        value: IrValue,
    },
    /// dest = len(array)
    ArrayLen {
        dest: IrVar,
        array: IrValue,
    },
    /// dest = new ClassName(args) — allocate object, init properties, call constructor
    ObjectNew {
        dest: IrVar,
        class: String,
        args: Vec<IrValue>,
        is_local: bool,
    },
    /// dest = object->property (property index resolved by class def)
    ObjectGet {
        dest: IrVar,
        object: IrValue,
        class: String,
        property: String,
    },
    /// object->property = value (property index resolved by class def)
    ObjectSet {
        object: IrValue,
        class: String,
        property: String,
        value: IrValue,
    },
    /// dest = object->method(args) — direct method call with self as first arg
    MethodCall {
        dest: Option<IrVar>,
        object: IrValue,
        class: String,
        method: String,
        args: Vec<IrValue>,
    },
    /// dest = ClassName::method(args) — static method call (no self)
    StaticCall {
        dest: Option<IrVar>,
        class: String,
        method: String,
        args: Vec<IrValue>,
    },
    /// dest = ClassName::$property — read static property
    StaticGet {
        dest: IrVar,
        class: String,
        property: String,
    },
    /// ClassName::$property = value — write static property
    StaticSet {
        class: String,
        property: String,
        value: IrValue,
    },
    /// Resolve an enum case to its process-wide singleton object.
    EnumCaseGet {
        dest: IrVar,
        class: String,
        case_index: u64,
        name: IrValue,
        backing_value: Option<IrValue>,
    },
    /// Resolve a backed enum input using strict backing-value equality.
    EnumFrom {
        dest: IrVar,
        class: String,
        expects_string: bool,
        value: IrValue,
        try_from: bool,
        cases: Vec<(u64, IrValue, IrValue)>, // index, name, backing value
    },
    /// rc++ for a heap-allocated value (string/array/object)
    RcRetain {
        value: IrValue,
    },
    /// rc--; if rc==0, free the underlying allocation
    RcRelease {
        value: IrValue,
    },
    /// Free an rc_alloc'd block directly (for non-escaping values — no RC needed)
    FreeAlloc {
        value: IrValue,
        is_local: bool,
    },
    /// Install a runtime exception frame for the current `try` block.
    ExceptionFrame { frame: IrVar, previous: IrVar },
    /// Call libc setjmp for an active exception frame; result is a tagged int.
    ExceptionSetjmp { dest: IrVar, frame: IrVar },
    /// Restore the previously active exception frame.
    ExceptionPop { previous: IrVar },
    /// Load the value most recently thrown by `throw`.
    ExceptionCurrent { dest: IrVar },
    /// Test whether a thrown object is an instance of any declared catch type.
    ExceptionMatches { dest: IrVar, exception: IrValue, types: Vec<String> },
    /// Throw a tagged PHP value, unwinding to the nearest active frame.
    ExceptionThrow { value: IrValue },
}

#[derive(Debug, Clone)]
pub enum CastKind {
    IntToFloat,
    FloatToInt,
    IntToPtr,
    PtrToInt,
    BitCast,
    PhpToInt,
    PhpToFloat,
    PhpToString,
    PhpToBool,
    PhpToArray,
}

#[derive(Debug, Clone)]
pub struct IrVar {
    pub name: String,
    pub ty: IrType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscapeStatus {
    /// Value never escapes the function — stack-managed, no RC needed
    StackLocal,
    /// Value escapes (returned, stored in property/global, passed to external fn) — needs RC
    Escapes,
}

impl IrVar {
    pub fn new(name: impl Into<String>, ty: IrType) -> Self {
        Self {
            name: name.into(),
            ty,
        }
    }
}

#[derive(Debug, Clone)]
pub enum IrValue {
    Var(IrVar),
    /// Address of an existing local stack slot, used for PHP by-reference params.
    Address(IrVar),
    Const(IrConst),
}

#[derive(Debug, Clone)]
pub enum IrConst {
    Int(i64),
    Float(f64),
    Bool(bool),
    Null,
    String(usize),
}

impl IrModule {
    pub fn new() -> Self {
        Self {
            functions: Vec::new(),
            global_strings: Vec::new(),
            classes: Vec::new(),
            interfaces: Vec::new(),
            extern_libraries: Vec::new(),
        }
    }
}

impl fmt::Display for IrModule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for s in &self.global_strings {
            writeln!(f, "@str_{} = private constant [{} x i8] c\"{}\0\"", s.id, s.value.len() + 1, escape_llvm_string(&s.value))?;
        }
        writeln!(f)?;
        for iface in &self.interfaces {
            writeln!(f, "interface {} {{", iface.name)?;
            for method in &iface.methods {
                let param_str: Vec<String> = method.params.iter().enumerate()
                    .map(|(i, t)| format!("{} arg{}", t, i))
                    .collect();
                writeln!(f, "  method {} {}({}) => {}", method.return_type, method.name, param_str.join(", "), method.return_type)?;
            }
            writeln!(f, "}}")?;
        }
        writeln!(f)?;
        for class in &self.classes {
            write!(f, "class {}", class.name)?;
            if let Some(ref parent) = class.parent {
                write!(f, " extends {}", parent)?;
            }
            if !class.implements.is_empty() {
                write!(f, " implements {}", class.implements.join(", "))?;
            }
            writeln!(f, " {{")?;
            for prop in &class.properties {
                writeln!(f, "  property {} ${}", prop.ty, prop.name)?;
            }
            for method in &class.methods {
                writeln!(f, "  method @{}", method)?;
            }
            writeln!(f, "}}")?;
        }
        writeln!(f)?;
        for func in &self.functions {
            writeln!(f, "{}", func)?;
        }
        Ok(())
    }
}

impl fmt::Display for IrFunction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let params: Vec<String> = self.params.iter().map(|p| format!("{} %{}", p.ty, p.name)).collect();
        write!(f, "define {} @{}({}) {{\n", self.return_type, self.name, params.join(", "))?;
        for bb in &self.basic_blocks {
            writeln!(f, "  {}:", bb.label)?;
            for inst in &bb.instructions {
                writeln!(f, "    {}", inst)?;
            }
            if let Some(ref term) = bb.terminator {
                writeln!(f, "    {}", term)?;
            }
        }
        writeln!(f, "}}")
    }
}

impl fmt::Display for IrTerminator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IrTerminator::Ret(val) => write!(f, "ret {} {}", ir_value_type(val), val),
            IrTerminator::Branch {
                condition,
                true_block,
                false_block,
            } => {
                write!(
                    f,
                    "br {} {}, label %{}, label %{}",
                    ir_value_type(condition),
                    condition,
                    true_block,
                    false_block
                )
            }
            IrTerminator::Jump(target) => write!(f, "br label %{}", target),
            IrTerminator::Unreachable => write!(f, "unreachable"),
        }
    }
}

impl fmt::Display for IrInstruction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IrInstruction::LoadParam { dest, index } => {
                write!(f, "%{} = load {}, {} %arg{}", dest.name, dest.ty, dest.ty, index)
            }
            IrInstruction::Const { dest, value } => {
                write!(f, "%{} = {}", dest.name, value)
            }
            IrInstruction::Add { dest, a, b } => {
                write!(f, "%{} = add {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::Sub { dest, a, b } => {
                write!(f, "%{} = sub {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::Mul { dest, a, b } => {
                write!(f, "%{} = mul {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::Div { dest, a, b } => {
                write!(f, "%{} = sdiv {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::Mod { dest, a, b } => {
                write!(f, "%{} = srem {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::Neg { dest, a } => {
                write!(f, "%{} = sub {} 0, {}", dest.name, dest.ty, a)
            }
            IrInstruction::Eq { dest, a, b } => {
                write!(f, "%{} = icmp eq {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::Neq { dest, a, b } => {
                write!(f, "%{} = icmp ne {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::Lt { dest, a, b } => {
                write!(f, "%{} = icmp slt {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::Le { dest, a, b } => {
                write!(f, "%{} = icmp sle {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::Gt { dest, a, b } => {
                write!(f, "%{} = icmp sgt {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::Ge { dest, a, b } => {
                write!(f, "%{} = icmp sge {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::And { dest, a, b } => {
                write!(f, "%{} = and {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::Or { dest, a, b } => {
                write!(f, "%{} = or {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::Not { dest, a } => {
                write!(f, "%{} = xor {} {}, true", dest.name, ir_value_type(a), a)
            }
            IrInstruction::BitNot { dest, a } => {
                write!(f, "%{} = bnot {} {}", dest.name, ir_value_type(a), a)
            }
            IrInstruction::BitAnd { dest, a, b } => {
                write!(f, "%{} = band {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::BitOr { dest, a, b } => {
                write!(f, "%{} = bor {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::BitXor { dest, a, b } => {
                write!(f, "%{} = bxor {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::Shl { dest, a, b } => {
                write!(f, "%{} = shl {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::Shr { dest, a, b } => {
                write!(f, "%{} = ashr {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::Concat { dest, a, b, is_local } => {
                let prefix = if *is_local { "concat_local" } else { "concat" };
                write!(f, "; {} %{} = {} {}", prefix, dest.name, a, b)
            }
            IrInstruction::Call { dest, func, args } => {
                let arg_str: Vec<String> = args.iter().map(|a| format!("{} {}", ir_value_type(a), a)).collect();
                match dest {
                    Some(d) => write!(f, "%{} = call {} @{}({})", d.name, d.ty, func, arg_str.join(", ")),
                    None => write!(f, "call void @{}({})", func, arg_str.join(", ")),
                }
            }
            IrInstruction::StackAlloc { dest, size_bytes } => {
                write!(f, "%{} = stack_alloc {}", dest.name, size_bytes)
            }
            IrInstruction::ExceptionFrame { frame, .. } => write!(f, "%{} = exception_frame", frame.name),
            IrInstruction::ExceptionSetjmp { dest, frame } => write!(f, "%{} = setjmp %{}", dest.name, frame.name),
            IrInstruction::ExceptionPop { .. } => write!(f, "exception_pop"),
            IrInstruction::ExceptionCurrent { dest } => write!(f, "%{} = exception_current", dest.name),
            IrInstruction::ExceptionMatches { dest, exception, types } => write!(f, "%{} = exception_matches {} {:?}", dest.name, exception, types),
            IrInstruction::ExceptionThrow { value } => write!(f, "exception_throw {}", value),
            IrInstruction::ExternCall { dest, name, args, arg_types, ret_type } => {
                let arg_str: Vec<String> = args.iter().zip(arg_types.iter()).map(|(a, t)| format!("{:?} {}", t, a)).collect();
                match dest {
                    Some(d) => write!(f, "%{} = extern_call {:?} @{}({})", d.name, ret_type, name, arg_str.join(", ")),
                    None => write!(f, "extern_call {:?} @{}({})", ret_type, name, arg_str.join(", ")),
                }
            }
            IrInstruction::Cast { dest, cast_type, value } => {
                write!(f, "%{} = {:?} {} {} to {}", dest.name, cast_type, ir_value_type(value), value, dest.ty)
            }
            IrInstruction::Alloca { dest, ty } => {
                write!(f, "%{} = alloca {}", dest.name, ty)
            }
            IrInstruction::Load { dest, ptr } => {
                write!(f, "%{} = load {}, {}* %{}", dest.name, dest.ty, dest.ty, ptr.name)
            }
            IrInstruction::Store { ptr, value } => {
                write!(f, "store {} {}, {}* %{}", ir_value_type(value), value, ir_value_type(value), ptr.name)
            }
            IrInstruction::Print { values } => {
                let arg_str: Vec<String> = values.iter().map(|v| format!("{} {}", ir_value_type(v), v)).collect();
                write!(f, "echo {}", arg_str.join(", "))
            }
            IrInstruction::PrintStr { value } => {
                write!(f, "echostr {} {}", ir_value_type(value), value)
            }
            IrInstruction::ArrayCreate { dest, elements, keys, is_local } => {
                let elem_str: Vec<String> = elements.iter().zip(keys).map(|(value, key)| match key {
                    Some(key) => format!("{} {} => {} {}", ir_value_type(key), key, ir_value_type(value), value),
                    None => format!("{} {}", ir_value_type(value), value),
                }).collect();
                let prefix = if *is_local { "array_create_local" } else { "array_create" };
                write!(f, "%{} = {} [{}]", dest.name, prefix, elem_str.join(", "))
            }
            IrInstruction::ArrayGet { dest, array, index, retain_array_value } => {
                write!(f, "%{} = array_get{} {} {} {}", dest.name, if *retain_array_value { "_retain" } else { "" }, ir_value_type(array), array, index)
            }
            IrInstruction::ArraySet { dest, array, index, value, is_local } => {
                let prefix = if *is_local { "array_set_local" } else { "array_set" };
                write!(f, "%{} = {} {} {} {} {}", dest.name, prefix, ir_value_type(array), array, index, value)
            }
            IrInstruction::ArrayPop { dest, array_slot } => {
                write!(f, "%{} = array_pop_ref %{}", dest.name, array_slot.name)
            }
            IrInstruction::ArrayPush { dest, array_slot, value } => {
                write!(f, "%{} = array_push_ref %{}, {} {}", dest.name, array_slot.name, ir_value_type(value), value)
            }
            IrInstruction::ArrayLen { dest, array } => {
                write!(f, "%{} = array_len {} {}", dest.name, ir_value_type(array), array)
            }
            IrInstruction::ObjectNew { dest, class, args, is_local } => {
                let arg_str: Vec<String> = args.iter().map(|a| format!("{} {}", ir_value_type(a), a)).collect();
                let prefix = if *is_local { "new_local" } else { "new" };
                write!(f, "%{} = {} {}({})", dest.name, prefix, class, arg_str.join(", "))
            }
            IrInstruction::ObjectGet { dest, object, class, property } => {
                write!(f, "%{} = obj_get {} {}::{}", dest.name, ir_value_type(object), class, property)
            }
            IrInstruction::ObjectSet { object, class, property, value } => {
                write!(f, "obj_set {} {}::{} = {}", ir_value_type(object), class, property, value)
            }
            IrInstruction::MethodCall { dest, object, class, method, args } => {
                let arg_str: Vec<String> = args.iter().map(|a| format!("{} {}", ir_value_type(a), a)).collect();
                match dest {
                    Some(d) => write!(f, "%{} = method_call {} {}::{}({})", d.name, ir_value_type(object), class, method, arg_str.join(", ")),
                    None => write!(f, "method_call {} {}::{}({})", ir_value_type(object), class, method, arg_str.join(", ")),
                }
            }
            IrInstruction::StaticCall { dest, class, method, args } => {
                let arg_str: Vec<String> = args.iter().map(|a| format!("{} {}", ir_value_type(a), a)).collect();
                match dest {
                    Some(d) => write!(f, "%{} = static_call {}::{}({})", d.name, class, method, arg_str.join(", ")),
                    None => write!(f, "static_call {}::{}({})", class, method, arg_str.join(", ")),
                }
            }
            IrInstruction::StaticGet { dest, class, property } => {
                write!(f, "%{} = static_get {}::{}", dest.name, class, property)
            }
            IrInstruction::StaticSet { class, property, value } => {
                write!(f, "static_set {}::{} = {}", class, property, value)
            }
            IrInstruction::EnumCaseGet { dest, class, case_index, .. } => {
                write!(f, "%{} = enum_case {}#{}", dest.name, class, case_index)
            }
            IrInstruction::EnumFrom { dest, class, try_from, .. } => {
                write!(f, "%{} = enum_{} {}(...) ", dest.name, if *try_from { "try_from" } else { "from" }, class)
            }
            IrInstruction::RcRetain { value } => {
                write!(f, "rc_retain {}", value)
            }
            IrInstruction::RcRelease { value } => {
                write!(f, "rc_release {}", value)
            }
            IrInstruction::FreeAlloc { value, is_local } => {
                let prefix = if *is_local { "free_malloc" } else { "free_alloc" };
                write!(f, "{} {}", prefix, value)
            }
            IrInstruction::Pow { dest, a, b } => {
                write!(f, "%{} = pow {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::Identical { dest, a, b } => {
                write!(f, "%{} = identical {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::NotIdentical { dest, a, b } => {
                write!(f, "%{} = not_identical {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::Spaceship { dest, a, b } => {
                write!(f, "%{} = spaceship {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::LogicalXor { dest, a, b } => {
                write!(f, "%{} = xor {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
            IrInstruction::NullCoalesce { dest, a, b } => {
                write!(f, "%{} = null_coalesce {} {}, {}", dest.name, ir_value_type(a), a, b)
            }
        }
    }
}

impl fmt::Display for IrConst {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IrConst::Int(n) => write!(f, "{}", n),
            IrConst::Float(v) => write!(f, "{}", v),
            IrConst::Bool(b) => write!(f, "{}", b),
            IrConst::Null => write!(f, "null"),
            IrConst::String(id) => write!(f, "@str_{}", id),
        }
    }
}

impl fmt::Display for IrValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IrValue::Var(v) => write!(f, "%{}", v.name),
            IrValue::Address(v) => write!(f, "&%{}", v.name),
            IrValue::Const(c) => write!(f, "{}", c),
        }
    }
}

fn ir_value_type(val: &IrValue) -> IrType {
    match val {
        IrValue::Var(v) => v.ty.clone(),
        IrValue::Address(_) => IrType::Ptr,
        IrValue::Const(c) => match c {
            IrConst::Int(_) => IrType::I64,
            IrConst::Float(_) => IrType::F64,
            IrConst::Bool(_) => IrType::PhpValue,
            IrConst::Null => IrType::PhpValue,
            IrConst::String(_) => IrType::StringValue,
        },
    }
}

fn escape_llvm_string(s: &str) -> String {
    let mut out = String::new();
    for c in s.bytes() {
        match c {
            b'\\' => out.push_str("\\5C"),
            b'\n' => out.push_str("\\0A"),
            b'\r' => out.push_str("\\0D"),
            b'\t' => out.push_str("\\09"),
            b'\0' => out.push_str("\\00"),
            0x20..=0x7E => out.push(c as char),
            _ => out.push_str(&format!("\\{:02X}", c)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ir_display() {
        let mut ir = IrModule::new();
        ir.functions.push(IrFunction {
            name: "add".to_string(),
            params: vec![
                IrParam { name: "a".to_string(), ty: IrType::I64 },
                IrParam { name: "b".to_string(), ty: IrType::I64 },
            ],
            return_type: IrType::I64,
            basic_blocks: vec![IrBasicBlock {
                label: "entry".to_string(),
                instructions: vec![
                    IrInstruction::LoadParam {
                        dest: IrVar::new("a", IrType::I64),
                        index: 0,
                    },
                    IrInstruction::LoadParam {
                        dest: IrVar::new("b", IrType::I64),
                        index: 1,
                    },
                    IrInstruction::Add {
                        dest: IrVar::new("result", IrType::I64),
                        a: IrValue::Var(IrVar::new("a", IrType::I64)),
                        b: IrValue::Var(IrVar::new("b", IrType::I64)),
                    },
                ],
                terminator: Some(IrTerminator::Ret(IrValue::Var(IrVar::new(
                    "result",
                    IrType::I64,
                )))),
            }],
            is_exported: false,
            required_args: 2,
        });

        let output = format!("{}", ir);
        assert!(output.contains("define i64 @add(i64 %a, i64 %b)"));
        assert!(output.contains("%a = load i64, i64 %arg0"));
        assert!(output.contains("%result = add i64 %a, %b"));
        assert!(output.contains("ret i64 %result"));
    }
}
