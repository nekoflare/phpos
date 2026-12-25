use crate::ir::{CType, IrConst, IrInstruction, IrModule, IrTerminator, IrType, IrValue, IrClassDef};
use inkwell::attributes::{Attribute, AttributeLoc};
use inkwell::builder::Builder;
use inkwell::context::Context;
use inkwell::module::Module;
use inkwell::targets::{
    CodeModel, FileType, InitializationConfig, RelocMode, Target, TargetMachine, TargetTriple,
};
use inkwell::types::{BasicMetadataTypeEnum, IntType};
use inkwell::values::{BasicMetadataValueEnum, FunctionValue, IntValue};
use inkwell::OptimizationLevel;
use std::collections::HashMap;
use std::path::Path;

pub struct CodegenContext<'ctx> {
    context: &'ctx Context,
    module: Module<'ctx>,
    builder: Builder<'ctx>,
    ssa: HashMap<String, inkwell::values::BasicValueEnum<'ctx>>,
    allocas: HashMap<String, inkwell::values::PointerValue<'ctx>>,
    fmt_global: Option<inkwell::values::GlobalValue<'ctx>>,
    fmt_str_global: Option<inkwell::values::GlobalValue<'ctx>>,
    str_globals: HashMap<usize, inkwell::values::PointerValue<'ctx>>,
    classes: HashMap<String, IrClassDef>,
    /// Maps function name → (min_required_args, max_args) for arity checking.
    fn_arities: HashMap<String, (usize, usize)>,
}

impl<'ctx> CodegenContext<'ctx> {
    pub fn new(context: &'ctx Context, module_name: &str) -> Self {
        let module = context.create_module(module_name);
        let builder = context.create_builder();
        Self {
            context,
            module,
            builder,
            ssa: HashMap::new(),
            allocas: HashMap::new(),
            fmt_global: None,
            fmt_str_global: None,
            str_globals: HashMap::new(),
            classes: HashMap::new(),
            fn_arities: HashMap::new(),
        }
    }

    pub fn compile_module(&mut self, ir: &IrModule) {
        for class in &ir.classes {
            self.classes.insert(class.name.clone(), class.clone());
        }
        // Minimal native throwable classes let PHP-valid `new Exception()`
        // expressions participate in allocation and catch matching even when
        // user code does not redeclare the built-in hierarchy.
        for (name, parent) in [
            ("Exception", Some("Throwable")),
            ("Error", Some("Throwable")),
            ("RuntimeException", Some("Exception")),
            ("LogicException", Some("Exception")),
            ("InvalidArgumentException", Some("LogicException")),
            ("DomainException", Some("LogicException")),
            ("OutOfRangeException", Some("LogicException")),
            ("RangeException", Some("RuntimeException")),
            ("OverflowException", Some("RuntimeException")),
            ("UnderflowException", Some("RuntimeException")),
            ("UnexpectedValueException", Some("RuntimeException")),
            ("LengthException", Some("LogicException")),
            ("TypeError", Some("Error")),
            ("ArgumentCountError", Some("TypeError")),
            ("ValueError", Some("Error")),
            ("ArithmeticError", Some("Error")),
            ("DivisionByZeroError", Some("ArithmeticError")),
            ("AssertionError", Some("Error")),
            ("CompileError", Some("Error")),
            ("ParseError", Some("CompileError")),
            ("UnhandledMatchError", Some("Error")),
            ("FiberError", Some("Error")),
        ] {
            self.classes.entry(name.to_string()).or_insert_with(|| crate::ir::IrClassDef {
                name: name.to_string(),
                parent: parent.map(str::to_string),
                implements: vec!["Throwable".to_string()],
                properties: Vec::new(),
                methods: Vec::new(),
                traits: Vec::new(),
                is_abstract: false,
            });
        }
        self.classes.entry("UnitEnum".into()).or_insert_with(|| crate::ir::IrClassDef {
            name: "UnitEnum".into(), parent: None, implements: Vec::new(),
            properties: vec![crate::ir::IrPropertyDef { name: "name".into(), ty: IrType::StringValue, is_static: false, static_default: None }],
            methods: Vec::new(), traits: Vec::new(), is_abstract: true,
        });
        self.classes.entry("BackedEnum".into()).or_insert_with(|| crate::ir::IrClassDef {
            name: "BackedEnum".into(), parent: None, implements: vec!["UnitEnum".into()],
            properties: vec![
                crate::ir::IrPropertyDef { name: "name".into(), ty: IrType::StringValue, is_static: false, static_default: None },
                crate::ir::IrPropertyDef { name: "value".into(), ty: IrType::PhpValue, is_static: false, static_default: None },
            ],
            methods: Vec::new(), traits: Vec::new(), is_abstract: true,
        });
        for ir_str in &ir.global_strings {
            self.emit_global_string(ir_str.id, &ir_str.value);
        }
        // Record arity info for every function for call-site validation.
        for ir_func in &ir.functions {
            self.fn_arities.insert(
                ir_func.name.clone(),
                (ir_func.required_args, ir_func.params.len()),
            );
        }
        // Declare every function's signature before compiling any body, so a
        // function calling another one defined later in the same file (a
        // forward reference — completely normal PHP, since top-level
        // function declarations are hoisted) resolves to the real
        // definition instead of an implicit stub. Without this, whichever
        // call site is compiled first would trigger Call's own
        // get-or-declare fallback, creating a bodiless "foo" declaration;
        // the real `compile_function` for foo would then collide on the
        // name and get silently renamed to "foo.1" by LLVM, leaving the
        // original "foo" undefined at link time.
        for ir_func in &ir.functions {
            self.declare_function(ir_func);
        }
        // Destruction callbacks need the PHP method declarations to be
        // present so they can call a user-defined or inherited __destruct.
        self.emit_object_destructor_functions();
        for ir_func in &ir.functions {
            self.compile_function(ir_func);
        }
    }

    fn function_signature(&self, ir_func: &crate::ir::IrFunction) -> (inkwell::types::FunctionType<'ctx>, Option<inkwell::module::Linkage>) {
        let ptr_ty = self.context.ptr_type(inkwell::AddressSpace::default());

        // #[Export] functions get a real C ABI symbol instead of aPHP's own
        // internal (always-tagged-i64) calling convention — v1 only supports
        // zero-arg/void (enforced at parse time), so there's no param/return
        // marshaling to do: it's just `void name(void)` with External linkage
        // under its exact PHP name, so outside code (e.g. a kernel's C boot
        // shim) can call it directly.
        if ir_func.is_exported {
            (self.context.void_type().fn_type(&[], false), Some(inkwell::module::Linkage::External))
        } else {
            let param_types: Vec<BasicMetadataTypeEnum> = ir_func
                .params
                .iter()
                .map(|p| match p.ty {
                    IrType::Ptr => BasicMetadataTypeEnum::PointerType(ptr_ty),
                    IrType::F64 => BasicMetadataTypeEnum::FloatType(self.context.f64_type()),
                    _ => BasicMetadataTypeEnum::IntType(self.int_type(&p.ty)),
                })
                .collect();
            let fn_type = match ir_func.return_type {
                // The generated process entry point always returns an exit
                // status even when PHP's `main` has a void return annotation.
                _ if ir_func.name == "main" => self.context.i64_type().fn_type(&param_types, false),
                IrType::Void => self.context.void_type().fn_type(&param_types, false),
                IrType::F64 => self.context.f64_type().fn_type(&param_types, false),
                _ => self.int_type(&ir_func.return_type).fn_type(&param_types, false),
            };
            let linkage = if ir_func.name == "main" {
                Some(inkwell::module::Linkage::External)
            } else {
                Some(inkwell::module::Linkage::Internal)
            };
            (fn_type, linkage)
        }
    }

    fn declare_function(&mut self, ir_func: &crate::ir::IrFunction) {
        if self.module.get_function(&ir_func.name).is_some() {
            return;
        }
        let (fn_type, linkage) = self.function_signature(ir_func);
        self.module.add_function(&ir_func.name, fn_type, linkage);
    }

    fn emit_global_string(&mut self, id: usize, value: &str) {
        let bytes = value.as_bytes();
        let len = bytes.len() + 1; // include null terminator
        let str_type = self.context.i8_type().array_type(len as u32);
        let mut content = bytes.to_vec();
        content.push(0); // null terminator
        let init = self.context.const_string(&content, false);
        let global = self.module.add_global(str_type, None, &format!(".str.{}", id));
        global.set_constant(true);
        global.set_unnamed_addr(true);
        global.set_linkage(inkwell::module::Linkage::Private);
        global.set_initializer(&init);
        // Tagging (see get_value's IrConst::String and the "Tag helpers" below)
        // ORs a 3-bit tag straight into this pointer with no masking, relying
        // on the address itself having zero low bits to begin with.
        global.set_alignment(8);
        self.str_globals.insert(id, global.as_pointer_value());
    }

    fn object_destructor_name(class: &str) -> String {
        format!("__php_object_dtor_{:016x}", Self::class_id(class))
    }

    fn emit_object_destructor_functions(&mut self) {
        let ptr_ty = self.context.ptr_type(inkwell::AddressSpace::default());
        let i64_ty = self.context.i64_type();
        let classes: Vec<IrClassDef> = self.classes.values().cloned().collect();
        let release_fn = self.declare_libc_fn(
            "php_value_release",
            self.context.void_type().fn_type(&[i64_ty.into()], false),
        );

        for class in classes {
            let name = Self::object_destructor_name(&class.name);
            if self.module.get_function(&name).is_some() {
                continue;
            }
            let fn_type = self.context.void_type().fn_type(&[ptr_ty.into()], false);
            let function = self.module.add_function(&name, fn_type, Some(inkwell::module::Linkage::Private));
            let entry = self.context.append_basic_block(function, "entry");
            self.builder.position_at_end(entry);
            let object_ptr = function.get_nth_param(0).unwrap().into_pointer_value();

            // PHP invokes __destruct when the final object reference is
            // released. Keep the object alive during the call so the method
            // can still read its properties; release property values only
            // after the user hook returns.
            let destructor_method = self.resolve_method(&class.name, "__destruct");
            if let Some(method_fn) = self.module.get_function(&destructor_method) {
                self.builder.build_call(method_fn, &[object_ptr.into()], "php_destruct").unwrap();
            }

            // Class property metadata contains inherited properties in the
            // same order as the object layout. Static properties live in
            // global storage and have no per-instance ownership.
            for (index, property) in class.properties.iter().enumerate() {
                if property.is_static {
                    continue;
                }
                let slot = unsafe {
                    self.builder.build_gep(
                        i64_ty,
                        object_ptr,
                        &[i64_ty.const_int((index + 1) as u64, false)],
                        "object_property_slot",
                    ).unwrap()
                };
                let value = self.builder.build_load(i64_ty, slot, "object_property_value").unwrap();
                self.builder.build_call(release_fn, &[value.into()], "release_object_property").unwrap();
            }
            self.builder.build_return(None).unwrap();
        }
    }

    // Used exclusively for building aPHP's own internal calling-convention
    // function signatures (function_signature() below) -- every PHP value
    // crossing a function boundary is the tagged i64 representation,
    // regardless of its PHP-level type (int, bool, string, ...), the same
    // way a local variable's alloca is always i64 (see basic_type() and
    // the Expression::Variable load path in ir/builder.rs for the same
    // invariant on the storage side). Always i64 here, deliberately no
    // IrType::I1 -> bool_type() special case: a `bool`-returning function
    // used to get a genuine LLVM `i1` return type, so its raw 0/1 result
    // landed in a caller's i64-typed local via a 1-byte `store i1`,
    // leaving the other 7 bytes of that slot as uninitialized stack
    // garbage -- the untag-and-branch logic then read that garbage as
    // "always true" almost every time. Found via a real ACPI table
    // signature check that matched every table, not just the MADT.
    fn int_type(&self, _ty: &IrType) -> IntType<'ctx> {
        self.context.i64_type()
    }

    fn basic_type(&self, ty: &IrType) -> inkwell::types::BasicTypeEnum<'ctx> {
        match ty {
            IrType::F64 => self.context.f64_type().into(),
            // PHP booleans are tagged values at locals and call boundaries;
            // I1 is only a semantic hint on the IR value.
            IrType::I1 => self.context.i64_type().into(),
            IrType::StringValue => self.context.i64_type().into(),
            IrType::Ptr => self.context.ptr_type(inkwell::AddressSpace::default()).into(),
            _ => self.context.i64_type().into(),
        }
    }

    fn compile_function(&mut self, ir_func: &crate::ir::IrFunction) {
        let function = self.module.get_function(&ir_func.name).unwrap_or_else(|| {
            let (fn_type, linkage) = self.function_signature(ir_func);
            self.module.add_function(&ir_func.name, fn_type, linkage)
        });

        let mut bb_map: HashMap<String, inkwell::basic_block::BasicBlock> = HashMap::new();
        for bb in &ir_func.basic_blocks {
            let llvm_bb = self.context.append_basic_block(function, &bb.label);
            bb_map.insert(bb.label.clone(), llvm_bb);
        }

        self.ssa.clear();
        self.allocas.clear();

        for bb in &ir_func.basic_blocks {
            let llvm_bb = bb_map[&bb.label];
            self.builder.position_at_end(llvm_bb);

            for inst in &bb.instructions {
                match inst {
                    IrInstruction::LoadParam { dest, index } => {
                        let param = function.get_nth_param(*index as u32).unwrap();
                        self.ssa.insert(dest.name.clone(), param);
                    }
                    _ => {
                        self.emit_instruction(inst);
                    }
                }
            }

            if let Some(ref term) = bb.terminator {
                self.emit_terminator(term, function);
            } else {
                self.builder.build_unreachable().unwrap();
            }
        }
    }

    fn get_value(&self, val: &IrValue) -> inkwell::values::BasicValueEnum<'ctx> {
        match val {
            IrValue::Var(v) => {
                if let Some(bv) = self.ssa.get(&v.name) {
                    *bv
                } else {
                    unreachable!("undefined variable: {}", v.name)
                }
            }
            IrValue::Address(ptr) => self.get_storage_pointer(ptr).into(),
            IrValue::Const(c) => {
                let i64_ty = self.context.i64_type();
                match c {
                    IrConst::Int(n) => {
                        let raw = i64_ty.const_int(*n as u64, true);
                        let shifted = self.builder.build_left_shift(raw, i64_ty.const_int(3, false), "").unwrap();
                        self.builder.build_or(shifted, i64_ty.const_int(Self::TAG_INT, false), "").unwrap().into()
                    }
                    IrConst::Float(v) => self.context.f64_type().const_float(*v).into(),
                    IrConst::Bool(b) => {
                        let raw = i64_ty.const_int(*b as u64, false);
                        let shifted = self.builder.build_left_shift(raw, i64_ty.const_int(3, false), "").unwrap();
                        self.builder.build_or(shifted, i64_ty.const_int(Self::TAG_BOOL, false), "").unwrap().into()
                    }
                    IrConst::Null => i64_ty.const_int(0, false).into(),
                    IrConst::String(id) => {
                        if let Some(ptr) = self.str_globals.get(id) {
                            // No masking: the tag lives in the low 3 bits, which
                            // are guaranteed zero by this global's alignment (see
                            // emit_global_string) — the address itself is never
                            // touched, so it survives untruncated no matter how
                            // high it lives (kernel/high-half addresses included).
                            let ptr_int = self.builder.build_ptr_to_int(*ptr, i64_ty, "str_ptr_int").unwrap();
                            self.builder.build_or(ptr_int, i64_ty.const_int(Self::TAG_STRING, false), "").unwrap().into()
                        } else {
                            unreachable!("undefined string constant: str_{}", id)
                        }
                    }
                }
            }
        }
    }

    fn get_storage_pointer(&self, ptr: &crate::ir::IrVar) -> inkwell::values::PointerValue<'ctx> {
        if let Some(slot) = self.allocas.get(&ptr.name) {
            *slot
        } else if let Some(value) = self.ssa.get(&ptr.name) {
            value.into_pointer_value()
        } else {
            unreachable!("load/store through missing local slot: {}", ptr.name)
        }
    }

    fn get_int(&self, val: &IrValue) -> IntValue<'ctx> {
        match self.get_value(val) {
            inkwell::values::BasicValueEnum::IntValue(i) => i,
            inkwell::values::BasicValueEnum::PointerValue(p) => {
                self.builder.build_ptr_to_int(p, self.context.i64_type(), "ptr_int").unwrap()
            }
            other => panic!("expected int or pointer, got {:?}", other),
        }
    }

    /// Convert a PHP array key to the tagged i64 expected by runtime helpers.
    /// Floats are truncated to integers before they reach runtime normalization.
    fn get_array_key(&self, val: &IrValue) -> IntValue<'ctx> {
        match self.get_value(val) {
            inkwell::values::BasicValueEnum::FloatValue(float) => {
                let integer = self.builder.build_float_to_signed_int(
                    float,
                    self.context.i64_type(),
                    "array_key_float_to_int",
                ).unwrap();
                self.tag_int(integer)
            }
            _ => self.get_int(val),
        }
    }

    fn get_float(&self, val: &IrValue) -> inkwell::values::FloatValue<'ctx> {
        match self.get_value(val) {
            inkwell::values::BasicValueEnum::FloatValue(f) => f,
            inkwell::values::BasicValueEnum::IntValue(i) => {
                let raw = self.untag_int(i);
                self.builder
                    .build_signed_int_to_float(raw, self.context.f64_type(), "int_to_float")
                    .unwrap()
            }
            other => panic!("expected numeric value, got {:?}", other),
        }
    }

    fn is_float_value(val: &IrValue) -> bool {
        match val {
            IrValue::Var(v) => v.ty == IrType::F64,
            IrValue::Const(IrConst::Float(_)) => true,
            _ => false,
        }
    }

    fn store_result(&mut self, dest: &crate::ir::IrVar, val: inkwell::values::BasicValueEnum<'ctx>) {
        self.ssa.insert(dest.name.clone(), val);
    }

    fn emit_instruction(&mut self, inst: &IrInstruction) {
        match inst {
            IrInstruction::LoadParam { .. } => unreachable!(),
            IrInstruction::Const { dest, value } => {
                let val = self.get_value(&IrValue::Const(value.clone()));
                self.store_result(dest, val);
            }
            IrInstruction::Add { dest, a, b } => {
                if dest.ty == IrType::F64 {
                    let l = self.get_float(a);
                    let r = self.get_float(b);
                    let result = self.builder.build_float_add(l, r, "float_add").unwrap();
                    self.store_result(dest, result.into());
                    return;
                }
                let l = self.untag_int(self.get_int(a));
                let r = self.untag_int(self.get_int(b));
                let result = self.builder.build_int_add(l, r, "raw_add").unwrap();
                self.store_result(dest, self.tag_int(result).into());
            }
            IrInstruction::Sub { dest, a, b } => {
                if dest.ty == IrType::F64 {
                    let l = self.get_float(a);
                    let r = self.get_float(b);
                    let result = self.builder.build_float_sub(l, r, "float_sub").unwrap();
                    self.store_result(dest, result.into());
                    return;
                }
                let l = self.untag_int(self.get_int(a));
                let r = self.untag_int(self.get_int(b));
                let result = self.builder.build_int_sub(l, r, "raw_sub").unwrap();
                self.store_result(dest, self.tag_int(result).into());
            }
            IrInstruction::Mul { dest, a, b } => {
                if dest.ty == IrType::F64 {
                    let l = self.get_float(a);
                    let r = self.get_float(b);
                    let result = self.builder.build_float_mul(l, r, "float_mul").unwrap();
                    self.store_result(dest, result.into());
                    return;
                }
                let l = self.untag_int(self.get_int(a));
                let r = self.untag_int(self.get_int(b));
                let result = self.builder.build_int_mul(l, r, "raw_mul").unwrap();
                self.store_result(dest, self.tag_int(result).into());
            }
            IrInstruction::Div { dest, a, b } => {
                if dest.ty == IrType::F64 {
                    let l = self.get_float(a);
                    let r = self.get_float(b);
                    let result = self.builder.build_float_div(l, r, "float_div").unwrap();
                    self.store_result(dest, result.into());
                    return;
                }
                let l = self.untag_int(self.get_int(a));
                let r = self.untag_int(self.get_int(b));
                let result = self.builder.build_int_signed_div(l, r, "raw_div").unwrap();
                self.store_result(dest, self.tag_int(result).into());
            }
            IrInstruction::Mod { dest, a, b } => {
                let l = self.untag_int(self.get_int(a));
                let r = self.untag_int(self.get_int(b));
                let result = self.builder.build_int_signed_rem(l, r, "raw_mod").unwrap();
                self.store_result(dest, self.tag_int(result).into());
            }
            IrInstruction::Neg { dest, a } => {
                if dest.ty == IrType::F64 {
                    let result = self.builder.build_float_neg(self.get_float(a), "float_neg").unwrap();
                    self.store_result(dest, result.into());
                    return;
                }
                let l = self.untag_int(self.get_int(a));
                let zero = self.context.i64_type().const_int(0, true);
                let result = self.builder.build_int_sub(zero, l, "raw_neg").unwrap();
                self.store_result(dest, self.tag_int(result).into());
            }
            IrInstruction::BitNot { dest, a } => {
                let l = self.untag_int(self.get_int(a));
                let result = self.builder.build_not(l, "raw_bnot").unwrap();
                self.store_result(dest, self.tag_int(result).into());
            }
            IrInstruction::BitAnd { dest, a, b } => {
                let l = self.untag_int(self.get_int(a));
                let r = self.untag_int(self.get_int(b));
                let result = self.builder.build_and(l, r, "raw_band").unwrap();
                self.store_result(dest, self.tag_int(result).into());
            }
            IrInstruction::BitOr { dest, a, b } => {
                let l = self.untag_int(self.get_int(a));
                let r = self.untag_int(self.get_int(b));
                let result = self.builder.build_or(l, r, "raw_bor").unwrap();
                self.store_result(dest, self.tag_int(result).into());
            }
            IrInstruction::BitXor { dest, a, b } => {
                let l = self.untag_int(self.get_int(a));
                let r = self.untag_int(self.get_int(b));
                let result = self.builder.build_xor(l, r, "raw_bxor").unwrap();
                self.store_result(dest, self.tag_int(result).into());
            }
            IrInstruction::Shl { dest, a, b } => {
                let l = self.untag_int(self.get_int(a));
                let r = self.untag_int(self.get_int(b));
                let result = self.builder.build_left_shift(l, r, "raw_shl").unwrap();
                self.store_result(dest, self.tag_int(result).into());
            }
            IrInstruction::Shr { dest, a, b } => {
                let l = self.untag_int(self.get_int(a));
                let r = self.untag_int(self.get_int(b));
                // Arithmetic (sign-extending) shift, matching PHP int semantics.
                let result = self.builder.build_right_shift(l, r, true, "raw_shr").unwrap();
                self.store_result(dest, self.tag_int(result).into());
            }
            IrInstruction::Eq { dest, a, b } => {
                if self.is_string_value(a) && self.is_string_value(b) {
                    self.emit_strcmp_eq(dest, a, b);
                } else if Self::is_float_value(a) || Self::is_float_value(b) {
                    let result = self.builder.build_float_compare(
                        inkwell::FloatPredicate::OEQ,
                        self.get_float(a),
                        self.get_float(b),
                        &dest.name,
                    ).unwrap();
                    self.store_result(dest, self.tag_bool_from_int(result).into());
                } else {
                    let l = self.get_int(a);
                    let r = self.get_int(b);
                    let result = self.builder.build_int_compare(inkwell::IntPredicate::EQ, l, r, &dest.name).unwrap();
                    self.store_result(dest, self.tag_bool_from_int(result).into());
                }
            }
            IrInstruction::Neq { dest, a, b } => {
                if self.is_string_value(a) && self.is_string_value(b) {
                    self.emit_strcmp_neq(dest, a, b);
                } else if Self::is_float_value(a) || Self::is_float_value(b) {
                    let result = self.builder.build_float_compare(
                        inkwell::FloatPredicate::ONE,
                        self.get_float(a),
                        self.get_float(b),
                        &dest.name,
                    ).unwrap();
                    self.store_result(dest, self.tag_bool_from_int(result).into());
                } else {
                    let l = self.get_int(a);
                    let r = self.get_int(b);
                    let result = self.builder.build_int_compare(inkwell::IntPredicate::NE, l, r, &dest.name).unwrap();
                    self.store_result(dest, self.tag_bool_from_int(result).into());
                }
            }
            IrInstruction::Lt { dest, a, b } => {
                if Self::is_float_value(a) || Self::is_float_value(b) {
                    let result = self.builder.build_float_compare(inkwell::FloatPredicate::OLT, self.get_float(a), self.get_float(b), &dest.name).unwrap();
                    self.store_result(dest, self.tag_bool_from_int(result).into());
                    return;
                }
                let l = self.untag_int(self.get_int(a));
                let r = self.untag_int(self.get_int(b));
                let result = self.builder.build_int_compare(inkwell::IntPredicate::SLT, l, r, &dest.name).unwrap();
                self.store_result(dest, self.tag_bool_from_int(result).into());
            }
            IrInstruction::Le { dest, a, b } => {
                if Self::is_float_value(a) || Self::is_float_value(b) {
                    let result = self.builder.build_float_compare(inkwell::FloatPredicate::OLE, self.get_float(a), self.get_float(b), &dest.name).unwrap();
                    self.store_result(dest, self.tag_bool_from_int(result).into());
                    return;
                }
                let l = self.untag_int(self.get_int(a));
                let r = self.untag_int(self.get_int(b));
                let result = self.builder.build_int_compare(inkwell::IntPredicate::SLE, l, r, &dest.name).unwrap();
                self.store_result(dest, self.tag_bool_from_int(result).into());
            }
            IrInstruction::Gt { dest, a, b } => {
                if Self::is_float_value(a) || Self::is_float_value(b) {
                    let result = self.builder.build_float_compare(inkwell::FloatPredicate::OGT, self.get_float(a), self.get_float(b), &dest.name).unwrap();
                    self.store_result(dest, self.tag_bool_from_int(result).into());
                    return;
                }
                let l = self.untag_int(self.get_int(a));
                let r = self.untag_int(self.get_int(b));
                let result = self.builder.build_int_compare(inkwell::IntPredicate::SGT, l, r, &dest.name).unwrap();
                self.store_result(dest, self.tag_bool_from_int(result).into());
            }
            IrInstruction::Ge { dest, a, b } => {
                if Self::is_float_value(a) || Self::is_float_value(b) {
                    let result = self.builder.build_float_compare(inkwell::FloatPredicate::OGE, self.get_float(a), self.get_float(b), &dest.name).unwrap();
                    self.store_result(dest, self.tag_bool_from_int(result).into());
                    return;
                }
                let l = self.untag_int(self.get_int(a));
                let r = self.untag_int(self.get_int(b));
                let result = self.builder.build_int_compare(inkwell::IntPredicate::SGE, l, r, &dest.name).unwrap();
                self.store_result(dest, self.tag_bool_from_int(result).into());
            }
            IrInstruction::And { dest, a, b } => {
                let l = self.untag_int(self.get_int(a));
                let r = self.untag_int(self.get_int(b));
                let l_bool = self.builder.build_int_compare(inkwell::IntPredicate::NE, l, self.context.i64_type().const_int(0, true), "l_bool").unwrap();
                let r_bool = self.builder.build_int_compare(inkwell::IntPredicate::NE, r, self.context.i64_type().const_int(0, true), "r_bool").unwrap();
                let result = self.builder.build_and(l_bool, r_bool, "and").unwrap();
                let i1_as_i64 = self.builder.build_int_cast(result, self.context.i64_type(), "and_i64").unwrap();
                self.store_result(dest, self.tag_bool_from_int(i1_as_i64).into());
            }
            IrInstruction::Or { dest, a, b } => {
                let l = self.untag_int(self.get_int(a));
                let r = self.untag_int(self.get_int(b));
                let l_bool = self.builder.build_int_compare(inkwell::IntPredicate::NE, l, self.context.i64_type().const_int(0, true), "l_bool").unwrap();
                let r_bool = self.builder.build_int_compare(inkwell::IntPredicate::NE, r, self.context.i64_type().const_int(0, true), "r_bool").unwrap();
                let result = self.builder.build_or(l_bool, r_bool, "or").unwrap();
                let i1_as_i64 = self.builder.build_int_cast(result, self.context.i64_type(), "or_i64").unwrap();
                self.store_result(dest, self.tag_bool_from_int(i1_as_i64).into());
            }
            IrInstruction::Not { dest, a } => {
                let l = self.untag_int(self.get_int(a));
                let l_bool = self.builder.build_int_compare(inkwell::IntPredicate::EQ, l, self.context.i64_type().const_int(0, true), "not_input").unwrap();
                let i1_as_i64 = self.builder.build_int_cast(l_bool, self.context.i64_type(), "not_i64").unwrap();
                self.store_result(dest, self.tag_bool_from_int(i1_as_i64).into());
            }
            IrInstruction::Call { dest, func, args } => {
                let c_name = Self::map_stdlib_name(func);
                let _is_stdlib = Self::is_stdlib_fn(func);

                // Arity check: if the function is already defined in this
                // module, verify the call matches its parameter count.
                if let Some(&(min_args, max_args)) = self.fn_arities.get(c_name) {
                    if args.len() < min_args || args.len() > max_args {
                        panic!(
                            "function `{}` expects {}-{} argument(s), got {}",
                            func, min_args, max_args, args.len()
                        );
                    }
                }

                let expected_args = Self::stdlib_expected_args(func).unwrap_or(args.len());
                let padded_args: Vec<IrValue> = {
                    let mut a: Vec<IrValue> = args.iter().cloned().collect();
                    while a.len() < expected_args {
                        if func == "substr" {
                            a.push(IrValue::Const(IrConst::Null));
                        } else {
                            a.push(IrValue::Const(IrConst::Int(-1)));
                        }
                    }
                    a
                };

                let fn_value = self.module.get_function(c_name).unwrap_or_else(|| {
                    let i64_ty = self.context.i64_type();
                    let param_types: Vec<BasicMetadataTypeEnum> = (0..expected_args)
                        .map(|_| BasicMetadataTypeEnum::IntType(i64_ty))
                        .collect();
                    let fn_type = i64_ty.fn_type(&param_types, false);
                    self.module.add_function(
                        c_name,
                        fn_type,
                        Some(inkwell::module::Linkage::External),
                    )
                });

                let arg_values: Vec<BasicMetadataValueEnum> = padded_args
                    .iter()
                    .map(|a| self.get_value(a).into())
                    .collect();

                let call = self.builder.build_call(fn_value, &arg_values, "calltmp").unwrap();

                if let Some(d) = dest {
                    if let inkwell::values::ValueKind::Basic(result) = call.try_as_basic_value() {
                        self.store_result(d, result);
                    }
                }
            }
            IrInstruction::Print { values } => {
                for val in values {
                    self.emit_print(val);
                }
            }
            IrInstruction::PrintStr { value } => {
                let i64_val = self.get_int(value);
                let php_echo_fn = self.declare_libc_fn("php_echo", self.context.i64_type().fn_type(
                    &[BasicMetadataTypeEnum::IntType(self.context.i64_type())], false,
                ));
                self.builder.build_call(
                    php_echo_fn,
                    &[BasicMetadataValueEnum::IntValue(i64_val)],
                    "echo_call",
                ).unwrap();
            }
            IrInstruction::Alloca { dest, ty } => {
                let alloca = self.builder.build_alloca(self.basic_type(ty), &dest.name).unwrap();
                self.allocas.insert(dest.name.clone(), alloca);
            }
            IrInstruction::Store { ptr, value } => {
                let alloca = self.get_storage_pointer(ptr);
                let val = self.get_value(value);
                self.builder.build_store(alloca, val).unwrap();
            }
            IrInstruction::Load { dest, ptr } => {
                let alloca = self.get_storage_pointer(ptr);
                let ty = self.basic_type(&dest.ty);
                let val = self.builder.build_load(ty, alloca, &dest.name).unwrap();
                self.ssa.insert(dest.name.clone(), val);
            }
            IrInstruction::Concat { dest, a, b, is_local } => {
                let ptr_ty = self.context.ptr_type(inkwell::AddressSpace::default());
                let i64_ty = self.context.i64_type();

                // PHP's dot operator stringifies scalars. StringValue operands
                // are already tagged strings; all other tagged values go
                // through the runtime conversion helper. F64 is untagged in
                // the IR and therefore uses its dedicated formatter.
                let stringify_value = self.declare_libc_fn(
                    "php_stringify_value",
                    i64_ty.fn_type(&[i64_ty.into()], false),
                );
                let stringify_float = self.declare_libc_fn(
                    "php_float_to_string",
                    i64_ty.fn_type(&[self.context.f64_type().into()], false),
                );
                let (a_ptr, release_a) = self.concat_operand_string(a, stringify_value, stringify_float);
                let (b_ptr, release_b) = self.concat_operand_string(b, stringify_value, stringify_float);

                let libc_strlen_fn = self.declare_libc_fn("strlen", i64_ty.fn_type(
                    &[BasicMetadataTypeEnum::PointerType(ptr_ty)], false,
                ));
                let alloc_fn = self.declare_libc_fn(if *is_local { "malloc" } else { "rc_alloc" }, ptr_ty.fn_type(
                    &[BasicMetadataTypeEnum::IntType(i64_ty)], false,
                ));
                let memcpy_fn = self.declare_libc_fn("memcpy", ptr_ty.fn_type(
                    &[
                        BasicMetadataTypeEnum::PointerType(ptr_ty),
                        BasicMetadataTypeEnum::PointerType(ptr_ty),
                        BasicMetadataTypeEnum::IntType(i64_ty),
                    ], false,
                ));

                let a_len = self.call_libc_i64(libc_strlen_fn, &[BasicMetadataValueEnum::PointerValue(a_ptr)]);
                let b_len = self.call_libc_i64(libc_strlen_fn, &[BasicMetadataValueEnum::PointerValue(b_ptr)]);
                let total = self.builder.build_int_add(a_len, b_len, "concat_len").unwrap();
                let one = i64_ty.const_int(1, false);
                let alloc_size = self.builder.build_int_add(total, one, "alloc_size").unwrap();
                let buf = self.call_libc_ptr(alloc_fn, &[alloc_size.into()]);
                self.builder.build_call(memcpy_fn, &[
                    BasicMetadataValueEnum::PointerValue(buf),
                    BasicMetadataValueEnum::PointerValue(a_ptr),
                    BasicMetadataValueEnum::IntValue(a_len),
                ], "cp_a").unwrap();
                let offset = unsafe { self.builder.build_gep(self.context.i8_type(), buf, &[a_len], "concat_offset") }.unwrap();
                let b_plus_null = self.builder.build_int_add(b_len, one, "b_plus_null").unwrap();
                self.builder.build_call(memcpy_fn, &[
                    BasicMetadataValueEnum::PointerValue(offset),
                    BasicMetadataValueEnum::PointerValue(b_ptr),
                    BasicMetadataValueEnum::IntValue(b_plus_null),
                ], "cp_b").unwrap();

                if release_a || release_b {
                    let release = self.declare_libc_fn("rc_release_if_managed", self.context.void_type().fn_type(
                        &[BasicMetadataTypeEnum::PointerType(ptr_ty)], false,
                    ));
                    if release_a {
                        self.builder.build_call(release, &[BasicMetadataValueEnum::PointerValue(a_ptr)], "release_concat_a").unwrap();
                    }
                    if release_b {
                        self.builder.build_call(release, &[BasicMetadataValueEnum::PointerValue(b_ptr)], "release_concat_b").unwrap();
                    }
                }

                let tagged_result = self.tag_string(buf);
                self.store_result(dest, tagged_result.into());
            }
            IrInstruction::ArrayCreate { dest, elements, keys, .. } => {
                let i64_ty = self.context.i64_type();
                let new_fn = self.declare_libc_fn("php_array_new", i64_ty.fn_type(&[], false));
                let mut array = self.builder.build_call(new_fn, &[], "array_new").unwrap()
                    .try_as_basic_value().basic().unwrap().into_int_value();
                let set_fn = self.declare_libc_fn("php_array_set", i64_ty.fn_type(
                    &[i64_ty.into(), i64_ty.into(), i64_ty.into()], false,
                ));
                let append_fn = self.declare_libc_fn("php_array_append", i64_ty.fn_type(
                    &[i64_ty.into(), i64_ty.into()], false,
                ));
                for (index, value) in elements.iter().enumerate() {
                    let val = self.get_int(value);
                    let call = if let Some(Some(key)) = keys.get(index) {
                        self.builder.build_call(set_fn, &[array.into(), self.get_array_key(key).into(), val.into()], "array_set").unwrap()
                    } else {
                        self.builder.build_call(append_fn, &[array.into(), val.into()], "array_append").unwrap()
                    };
                    array = call.try_as_basic_value().basic().unwrap().into_int_value();
                }
                self.store_result(dest, array.into());
            }
            IrInstruction::ArrayGet { dest, array, index, retain_array_value: _ } => {
                let i64_ty = self.context.i64_type();
                let get_fn = self.declare_libc_fn("php_array_get", i64_ty.fn_type(
                    &[i64_ty.into(), i64_ty.into()], false,
                ));
                let result = self.builder.build_call(get_fn, &[self.get_int(array).into(), self.get_array_key(index).into()], &dest.name).unwrap();
                let result = result.try_as_basic_value().basic().unwrap().into_int_value();
                // An element read produces an owned PHP value. The container
                // may be mutated or released before the result is used.
                let retain_fn = self.declare_libc_fn("php_array_retain_value", i64_ty.fn_type(&[i64_ty.into()], false));
                let retained = self.builder.build_call(retain_fn, &[result.into()], "retain_array_value").unwrap();
                self.store_result(dest, retained.try_as_basic_value().basic().unwrap());
            }
            IrInstruction::ArraySet { dest, array, index, value, .. } => {
                let i64_ty = self.context.i64_type();
                let set_fn = self.declare_libc_fn("php_array_set", i64_ty.fn_type(
                    &[i64_ty.into(), i64_ty.into(), i64_ty.into()], false,
                ));
                let result = self.builder.build_call(set_fn, &[
                    self.get_int(array).into(), self.get_array_key(index).into(), self.get_int(value).into(),
                ], "array_set_result").unwrap();
                self.store_result(dest, result.try_as_basic_value().basic().unwrap());
            }
            IrInstruction::ArrayPop { dest, array_slot } => {
                let i64_ty = self.context.i64_type();
                let ptr_ty = self.context.ptr_type(inkwell::AddressSpace::default());
                let pop_fn = self.declare_libc_fn("php_array_pop_ref", i64_ty.fn_type(&[ptr_ty.into()], false));
                let slot = *self.allocas.get(&array_slot.name)
                    .unwrap_or_else(|| panic!("array_pop on unknown variable slot: {}", array_slot.name));
                let result = self.builder.build_call(pop_fn, &[slot.into()], "array_pop_value").unwrap();
                self.store_result(dest, result.try_as_basic_value().basic().unwrap());
            }
            IrInstruction::ArrayPush { dest, array_slot, value } => {
                let i64_ty = self.context.i64_type();
                let ptr_ty = self.context.ptr_type(inkwell::AddressSpace::default());
                let push_fn = self.declare_libc_fn("php_array_push_ref", i64_ty.fn_type(&[ptr_ty.into(), i64_ty.into()], false));
                let slot = *self.allocas.get(&array_slot.name)
                    .unwrap_or_else(|| panic!("array_push on unknown variable slot: {}", array_slot.name));
                let result = self.builder.build_call(push_fn, &[slot.into(), self.get_int(value).into()], "array_push_count").unwrap();
                self.store_result(dest, result.try_as_basic_value().basic().unwrap());
            }
            IrInstruction::ArrayLen { dest, array } => {
                let i64_ty = self.context.i64_type();
                let raw_ptr = self.ir_val_to_ptr(array);
                let zero = i64_ty.const_int(0, false);
                let count_slot = unsafe {
                    self.builder.build_gep(i64_ty, raw_ptr, &[zero], "count_slot").unwrap()
                };
                let count = self.builder.build_load(i64_ty, count_slot, "raw_count").unwrap().into_int_value();
                self.store_result(dest, self.tag_int(count).into());
            }
            IrInstruction::ObjectNew { dest, class, args, is_local: _ } => {
                let i64_ty = self.context.i64_type();
                let ptr_ty = self.context.ptr_type(inkwell::AddressSpace::default());
                let class_def = self.classes.get(class)
                    .unwrap_or_else(|| panic!("undefined class: {}", class))
                    .clone();
                let num_props = class_def.properties.len() as u64;
                let total_slots = 1 + num_props;
                let alloc_size = i64_ty.const_int(total_slots * 8, false);

                let alloc_fn = self.declare_libc_fn("rc_alloc_with_destructor", ptr_ty.fn_type(
                    &[BasicMetadataTypeEnum::IntType(i64_ty), BasicMetadataTypeEnum::PointerType(ptr_ty)], false,
                ));
                let destructor = self.module.get_function(&Self::object_destructor_name(class))
                    .unwrap_or_else(|| panic!("missing object destructor for class `{class}`"));
                let destructor_ptr = destructor.as_global_value().as_pointer_value();
                let raw_ptr = self.call_libc_ptr(alloc_fn, &[
                    alloc_size.into(),
                    destructor_ptr.into(),
                ]);

                // Store class_id at offset 0 (for future instanceof)
                let class_id = Self::class_id(class);
                let class_id_slot = unsafe {
                    self.builder.build_gep(i64_ty, raw_ptr, &[i64_ty.const_int(0, false)], "class_id_slot").unwrap()
                };
                self.builder.build_store(class_id_slot, i64_ty.const_int(class_id, false)).unwrap();

                // Initialize property slots to 0
                for i in 0..num_props {
                    let slot = unsafe {
                        self.builder.build_gep(i64_ty, raw_ptr, &[i64_ty.const_int(i + 1, false)], "prop_init").unwrap()
                    };
                    self.builder.build_store(slot, i64_ty.const_int(0, false)).unwrap();
                }

                // Call constructor if it exists
                // Constructors are inherited in PHP. Resolve the constructor
                // through the same class hierarchy as an ordinary method so
                // `new Child(...)` invokes Base::__construct when Child does
                // not declare one itself.
                let ctor_name = self.resolve_method(class, "__construct");
                if let Some(ctor_fn) = self.module.get_function(&ctor_name) {
                    let mut call_args: Vec<BasicMetadataValueEnum> = vec![raw_ptr.into()];
                    for arg in args {
                        call_args.push(self.get_value(arg).into());
                    }
                    self.builder.build_call(ctor_fn, &call_args, "ctor").unwrap();
                }

                let tagged_result = self.tag_object(raw_ptr);
                self.store_result(dest, tagged_result.into());
            }
            IrInstruction::ObjectGet { dest, object, class, property } => {
                let i64_ty = self.context.i64_type();
                let raw_ptr = self.ir_val_to_ptr(object);
                let prop_offset = self.property_offset(class, property);
                let slot = unsafe {
                    self.builder.build_gep(i64_ty, raw_ptr, &[i64_ty.const_int(prop_offset, false)], "prop_slot").unwrap()
                };
                let val = self.builder.build_load(i64_ty, slot, &dest.name).unwrap();
                let retain_fn = self.declare_libc_fn("php_array_retain_value", i64_ty.fn_type(&[i64_ty.into()], false));
                let retained = self.builder.build_call(retain_fn, &[val.into()], "retain_object_property").unwrap();
                self.store_result(dest, retained.try_as_basic_value().basic().unwrap());
            }
            IrInstruction::ObjectSet { object, class, property, value } => {
                let i64_ty = self.context.i64_type();
                let ptr_ty = self.context.ptr_type(inkwell::AddressSpace::default());
                let raw_ptr = self.ir_val_to_ptr(object);
                let val = self.get_int(value);
                let prop_offset = self.property_offset(class, property);
                let slot = unsafe {
                    self.builder.build_gep(i64_ty, raw_ptr, &[i64_ty.const_int(prop_offset, false)], "prop_slot").unwrap()
                };
                let store_fn = self.declare_libc_fn("php_value_store_slot", self.context.void_type().fn_type(
                    &[ptr_ty.into(), i64_ty.into()], false,
                ));
                self.builder.build_call(store_fn, &[slot.into(), val.into()], "store_object_property").unwrap();
            }
            IrInstruction::MethodCall { dest, object, class, method, args } => {
                let ptr_ty = self.context.ptr_type(inkwell::AddressSpace::default());
                let i64_ty = self.context.i64_type();
                let raw_ptr = self.ir_val_to_ptr(object);

                // Resolve method: check this class, then walk up parent chain
                let resolved_name = self.resolve_method(class, method);

                let fn_value = self.module.get_function(&resolved_name).unwrap_or_else(|| {
                    let mut param_types: Vec<BasicMetadataTypeEnum> = vec![
                        BasicMetadataTypeEnum::PointerType(ptr_ty)
                    ];
                    for _ in 0..args.len() {
                        param_types.push(BasicMetadataTypeEnum::IntType(i64_ty));
                    }
                    let fn_type = i64_ty.fn_type(&param_types, false);
                    self.module.add_function(&resolved_name, fn_type, Some(inkwell::module::Linkage::External))
                });

                let mut call_args: Vec<BasicMetadataValueEnum> = vec![raw_ptr.into()];
                for arg in args {
                    call_args.push(self.get_value(arg).into());
                }

                let call = self.builder.build_call(fn_value, &call_args, "methodtmp").unwrap();

                if let Some(d) = dest {
                    if let inkwell::values::ValueKind::Basic(result) = call.try_as_basic_value() {
                        self.store_result(d, result);
                    }
                }
            }
            IrInstruction::StaticCall { dest, class, method, args } => {
                let i64_ty = self.context.i64_type();
                let method_name = format!("{}_{}", class, method);

                let fn_value = self.module.get_function(&method_name).unwrap_or_else(|| {
                    let param_types: Vec<BasicMetadataTypeEnum> = args
                        .iter()
                        .map(|_| BasicMetadataTypeEnum::IntType(i64_ty))
                        .collect();
                    let fn_type = i64_ty.fn_type(&param_types, false);
                    self.module.add_function(&method_name, fn_type, Some(inkwell::module::Linkage::External))
                });

                let call_args: Vec<BasicMetadataValueEnum> = args
                    .iter()
                    .map(|a| self.get_value(a).into())
                    .collect();

                let call = self.builder.build_call(fn_value, &call_args, "statictmp").unwrap();

                if let Some(d) = dest {
                    if let inkwell::values::ValueKind::Basic(result) = call.try_as_basic_value() {
                        self.store_result(d, result);
                    }
                }
            }
            IrInstruction::StaticGet { dest, class, property } => {
                let i64_ty = self.context.i64_type();
                let prop_name = property.trim_start_matches('$');
                let global_name = format!("{}_{}", class, prop_name);
                let global = self.module.get_global(&global_name).unwrap_or_else(|| {
                    let g = self.module.add_global(i64_ty, None, &global_name);
                    g.set_initializer(&i64_ty.const_int(self.static_default_bits(class, prop_name), false));
                    g
                });
                let val = self.builder.build_load(i64_ty, global.as_pointer_value(), &dest.name).unwrap();
                self.store_result(dest, val);
            }
            IrInstruction::StaticSet { class, property, value } => {
                let i64_ty = self.context.i64_type();
                let prop_name = property.trim_start_matches('$');
                let global_name = format!("{}_{}", class, prop_name);
                let global = self.module.get_global(&global_name).unwrap_or_else(|| {
                    let g = self.module.add_global(i64_ty, None, &global_name);
                    g.set_initializer(&i64_ty.const_int(self.static_default_bits(class, prop_name), false));
                    g
                });
                let val = self.get_int(value);
                self.builder.build_store(global.as_pointer_value(), val).unwrap();
            }
            IrInstruction::EnumCaseGet { dest, class, case_index, name, backing_value } => {
                let i64_ty = self.context.i64_type();
                let get_fn = self.declare_libc_fn("php_enum_case_get", i64_ty.fn_type(&[
                    i64_ty.into(), i64_ty.into(), i64_ty.into(), i64_ty.into(), i64_ty.into(),
                ], false));
                let has_value = i64_ty.const_int(u64::from(backing_value.is_some()), false);
                let backing = backing_value.as_ref().map(|v| self.get_int(v)).unwrap_or(i64_ty.const_int(0, false));
                let result = self.builder.build_call(get_fn, &[
                    i64_ty.const_int(Self::class_id(class), false).into(),
                    i64_ty.const_int(*case_index, false).into(),
                    self.get_int(name).into(),
                    has_value.into(),
                    backing.into(),
                ], "enum_case").unwrap();
                self.store_result(dest, result.try_as_basic_value().basic().unwrap());
            }
            IrInstruction::EnumFrom { dest, class, expects_string, value, try_from, cases } => {
                let i64_ty = self.context.i64_type();
                let get_fn = self.declare_libc_fn("php_enum_case_get", i64_ty.fn_type(&[
                    i64_ty.into(), i64_ty.into(), i64_ty.into(), i64_ty.into(), i64_ty.into(),
                ], false));
                let mut call_args: Vec<BasicMetadataValueEnum> = vec![
                    i64_ty.const_int(Self::class_id(class), false).into(),
                    self.get_int(value).into(),
                    i64_ty.const_int(if *expects_string { 2 } else { 1 }, false).into(),
                    i64_ty.const_int(u64::from(*try_from), false).into(),
                    i64_ty.const_int(cases.len() as u64, false).into(),
                ];
                for (case_index, name, backing) in cases {
                    let case_obj = self.builder.build_call(get_fn, &[
                        i64_ty.const_int(Self::class_id(class), false).into(),
                        i64_ty.const_int(*case_index, false).into(),
                        self.get_int(name).into(),
                        i64_ty.const_int(1, false).into(),
                        self.get_int(backing).into(),
                    ], "enum_from_case").unwrap().try_as_basic_value().basic().unwrap().into_int_value();
                    call_args.push(self.get_int(backing).into());
                    call_args.push(case_obj.into());
                }
                let from_fn = self.declare_libc_fn("php_enum_from", i64_ty.fn_type(&[
                    i64_ty.into(), i64_ty.into(), i64_ty.into(), i64_ty.into(), i64_ty.into(),
                ], true));
                let result = self.builder.build_call(from_fn, &call_args, "enum_from").unwrap();
                self.store_result(dest, result.try_as_basic_value().basic().unwrap());
            }
            IrInstruction::RcRetain { value } => {
                let ptr_ty = self.context.ptr_type(inkwell::AddressSpace::default());
                let rc_fn = self.declare_libc_fn("rc_retain", ptr_ty.fn_type(&[ptr_ty.into()], false));
                let raw_ptr = self.ir_val_to_ptr(value);
                self.builder.build_call(rc_fn, &[raw_ptr.into()], "rc_retain_tmp").unwrap();
            }
            IrInstruction::RcRelease { value } => {
                let ptr_ty = self.context.ptr_type(inkwell::AddressSpace::default());
                let rc_fn = self.declare_libc_fn("rc_release", ptr_ty.fn_type(&[ptr_ty.into()], false));
                let raw_ptr = self.ir_val_to_ptr(value);
                self.builder.build_call(rc_fn, &[raw_ptr.into()], "rc_release_tmp").unwrap();
            }
            IrInstruction::FreeAlloc { value, is_local } => {
                let ptr_ty = self.context.ptr_type(inkwell::AddressSpace::default());
                let free_fn = self.declare_libc_fn("free", self.context.void_type().fn_type(&[ptr_ty.into()], false));
                let raw_ptr = self.ir_val_to_ptr(value);
                if *is_local {
                    // malloc-based allocation: free ptr directly
                    self.builder.build_call(free_fn, &[raw_ptr.into()], "free_tmp").unwrap();
                } else {
                    // rc_alloc stores [destructor|rc|data], so free ptr-16.
                    let i64_ty = self.context.i64_type();
                    let rc_ptr = self.builder.build_int_to_ptr(
                        self.builder.build_int_sub(
                            self.builder.build_ptr_to_int(raw_ptr, i64_ty, "ptr_int").unwrap(),
                            i64_ty.const_int(16, false),
                            "sub_8",
                        ).unwrap(),
                        ptr_ty,
                        "rc_ptr",
                    ).unwrap();
                    self.builder.build_call(free_fn, &[rc_ptr.into()], "free_tmp").unwrap();
                }
            }
            IrInstruction::Pow { dest, a, b } => {
                // Integer exponentiation: call php_pow for correctness (handles tagged values)
                // php_pow is defined in runtime/php_stdlib.c; we provide a fallback for freestanding
                // by also defining it in rc_freestanding.c; for now emit a call to it.
                let i64_ty = self.context.i64_type();
                let pow_fn = self.declare_libc_fn("php_pow", i64_ty.fn_type(&[i64_ty.into(), i64_ty.into()], false));
                let a_val = self.get_int(a);
                let b_val = self.get_int(b);
                let call = self.builder.build_call(pow_fn, &[a_val.into(), b_val.into()], "pow_call").unwrap();
                if let inkwell::values::ValueKind::Basic(v) = call.try_as_basic_value() {
                    self.store_result(dest, v);
                }
            }
            IrInstruction::Identical { dest, a, b } => {
                // Strict: same tag and same payload. For strings, compare content via strcmp.
                if self.is_string_value(a) && self.is_string_value(b) {
                    self.emit_strcmp_eq(dest, a, b);
                } else if Self::is_float_value(a) || Self::is_float_value(b) {
                    // Floats are represented as raw LLVM doubles while ints and
                    // bools are tagged words. `===` must reject cross-type
                    // comparisons without trying to reinterpret an integer as
                    // a double (or vice versa).
                    let result = if Self::is_float_value(a) && Self::is_float_value(b) {
                        self.builder.build_float_compare(
                            inkwell::FloatPredicate::OEQ,
                            self.get_float(a),
                            self.get_float(b),
                            &dest.name,
                        ).unwrap()
                    } else {
                        self.context.bool_type().const_zero()
                    };
                    self.store_result(dest, self.tag_bool_from_int(result).into());
                } else {
                    let l = self.get_int(a);
                    let r = self.get_int(b);
                    let result = self.builder.build_int_compare(inkwell::IntPredicate::EQ, l, r, &dest.name).unwrap();
                    self.store_result(dest, self.tag_bool_from_int(result).into());
                }
            }
            IrInstruction::NotIdentical { dest, a, b } => {
                if self.is_string_value(a) && self.is_string_value(b) {
                    self.emit_strcmp_neq(dest, a, b);
                } else {
                    let l = self.get_int(a);
                    let r = self.get_int(b);
                    let result = self.builder.build_int_compare(inkwell::IntPredicate::NE, l, r, &dest.name).unwrap();
                    self.store_result(dest, self.tag_bool_from_int(result).into());
                }
            }
            IrInstruction::Spaceship { dest, a, b } => {
                let i64_ty = self.context.i64_type();
                // If both strings, use strcmp and map to -1/0/1
                // We handle string case via call to php_strcmp which returns tagged int; untag and map
                let is_str_a = self.is_string_value(a);
                let is_str_b = self.is_string_value(b);
                if is_str_a && is_str_b {
                    let strcmp_fn = self.declare_libc_fn("php_strcmp", i64_ty.fn_type(&[i64_ty.into(), i64_ty.into()], false));
                    let av = self.get_int(a);
                    let bv = self.get_int(b);
                    let call = self.builder.build_call(strcmp_fn, &[av.into(), bv.into()], "strcmp_call").unwrap();
                    let cmp_tagged = match call.try_as_basic_value() { inkwell::values::ValueKind::Basic(v) => v.into_int_value(), _ => i64_ty.const_int(0, false) };
                    let cmp = self.untag_int(cmp_tagged);
                    // Map signed cmp to -1,0,1
                    let is_lt = self.builder.build_int_compare(inkwell::IntPredicate::SLT, cmp, i64_ty.const_int(0, true), "spaceship_lt").unwrap();
                    let is_gt = self.builder.build_int_compare(inkwell::IntPredicate::SGT, cmp, i64_ty.const_int(0, true), "spaceship_gt").unwrap();
                    let neg_one = i64_ty.const_int((-1i64) as u64, true);
                    let one = i64_ty.const_int(1, true);
                    let zero = i64_ty.const_int(0, true);
                    let sel_gt = self.builder.build_select(is_gt, one, zero, "sel_gt").unwrap().into_int_value();
                    let result = self.builder.build_select(is_lt, neg_one, sel_gt, "spaceship").unwrap().into_int_value();
                    self.store_result(dest, self.tag_int(result).into());
                } else {
                    let l = self.untag_int(self.get_int(a));
                    let r = self.untag_int(self.get_int(b));
                    let is_lt = self.builder.build_int_compare(inkwell::IntPredicate::SLT, l, r, "spaceship_lt").unwrap();
                    let is_gt = self.builder.build_int_compare(inkwell::IntPredicate::SGT, l, r, "spaceship_gt").unwrap();
                    let neg_one = i64_ty.const_int((-1i64) as u64, true);
                    let one = i64_ty.const_int(1, true);
                    let zero = i64_ty.const_int(0, true);
                    let sel_gt = self.builder.build_select(is_gt, one, zero, "sel_gt").unwrap().into_int_value();
                    let result = self.builder.build_select(is_lt, neg_one, sel_gt, "spaceship").unwrap().into_int_value();
                    self.store_result(dest, self.tag_int(result).into());
                }
            }
            IrInstruction::LogicalXor { dest, a, b } => {
                let l = self.untag_int(self.get_int(a));
                let r = self.untag_int(self.get_int(b));
                let l_bool = self.builder.build_int_compare(inkwell::IntPredicate::NE, l, self.context.i64_type().const_int(0, true), "l_bool").unwrap();
                let r_bool = self.builder.build_int_compare(inkwell::IntPredicate::NE, r, self.context.i64_type().const_int(0, true), "r_bool").unwrap();
                let result = self.builder.build_xor(l_bool, r_bool, "xor").unwrap();
                let i1_as_i64 = self.builder.build_int_cast(result, self.context.i64_type(), "xor_i64").unwrap();
                self.store_result(dest, self.tag_bool_from_int(i1_as_i64).into());
            }
            IrInstruction::NullCoalesce { dest, a, b } => {
                // PHP $a ?? $b  =>  (a is not null) ? a : b
                // We evaluate both `a` and `b` before this (non-short-circuit for now),
                // then select based on whether `a`'s tag is TAG_NULL (0).
                let a_val = self.get_int(a);
                let b_val = self.get_int(b);
                let tag = self.get_tag(a_val);
                let is_null = self.builder.build_int_compare(inkwell::IntPredicate::EQ, tag, self.context.i64_type().const_int(Self::TAG_NULL, false), "is_null").unwrap();
                let result = self.builder.build_select(is_null, b_val, a_val, "coalesce").unwrap();
                self.store_result(dest, result);
            }
            IrInstruction::Cast { dest, cast_type, value } => {
                let i64_ty = self.context.i64_type();
                let val = self.get_int(value);
                match cast_type {
                    crate::ir::CastKind::PhpToInt => {
                        let f = self.declare_libc_fn("php_intval", i64_ty.fn_type(&[i64_ty.into()], false));
                        let call = self.builder.build_call(f, &[val.into()], "cast_int").unwrap();
                        if let inkwell::values::ValueKind::Basic(v) = call.try_as_basic_value() {
                            self.store_result(dest, v);
                        }
                    }
                    crate::ir::CastKind::PhpToFloat => {
                        let f = self.declare_libc_fn("php_floatval", i64_ty.fn_type(&[i64_ty.into()], false));
                        let call = self.builder.build_call(f, &[val.into()], "cast_float").unwrap();
                        if let inkwell::values::ValueKind::Basic(v) = call.try_as_basic_value() {
                            self.store_result(dest, v);
                        }
                    }
                    crate::ir::CastKind::PhpToString => {
                        let f = self.declare_libc_fn("php_strval", i64_ty.fn_type(&[i64_ty.into()], false));
                        let call = self.builder.build_call(f, &[val.into()], "cast_str").unwrap();
                        if let inkwell::values::ValueKind::Basic(v) = call.try_as_basic_value() {
                            self.store_result(dest, v);
                        }
                    }
                    crate::ir::CastKind::PhpToBool => {
                        let f = self.declare_libc_fn("php_boolval", i64_ty.fn_type(&[i64_ty.into()], false));
                        let call = self.builder.build_call(f, &[val.into()], "cast_bool").unwrap();
                        if let inkwell::values::ValueKind::Basic(v) = call.try_as_basic_value() {
                            self.store_result(dest, v);
                        }
                    }
                    crate::ir::CastKind::PhpToArray => {
                        // (array) scalar => [scalar]; not heavily used; produce single-element array via helper
                        let f = self.declare_libc_fn("php_cast_array", i64_ty.fn_type(&[i64_ty.into()], false));
                        let call = self.builder.build_call(f, &[val.into()], "cast_arr").unwrap();
                        if let inkwell::values::ValueKind::Basic(v) = call.try_as_basic_value() {
                            self.store_result(dest, v);
                        } else {
                            self.store_result(dest, val.into());
                        }
                    }
                    crate::ir::CastKind::IntToFloat => {
                        let raw = self.untag_int(val);
                        let f64_val = self.builder.build_signed_int_to_float(raw, self.context.f64_type(), "int2float").unwrap();
                        self.store_result(dest, f64_val.into());
                    }
                    crate::ir::CastKind::FloatToInt => {
                        if let inkwell::values::BasicValueEnum::FloatValue(f) = self.get_value(value) {
                            let i = self.builder.build_float_to_signed_int(f, i64_ty, "float2int").unwrap();
                            self.store_result(dest, self.tag_int(i).into());
                        } else {
                            self.store_result(dest, val.into());
                        }
                    }
                    crate::ir::CastKind::IntToPtr => {
                        let raw = self.untag_int(val);
                        let ptr = self.builder.build_int_to_ptr(raw, self.context.ptr_type(inkwell::AddressSpace::default()), "int2ptr").unwrap();
                        self.store_result(dest, self.tag_object(ptr).into());
                    }
                    crate::ir::CastKind::PtrToInt => {
                        let ptr = self.untag_ptr(val);
                        let i = self.builder.build_ptr_to_int(ptr, i64_ty, "ptr2int").unwrap();
                        self.store_result(dest, self.tag_int(i).into());
                    }
                    crate::ir::CastKind::BitCast => {
                        self.store_result(dest, val.into());
                    }
                }
            }
            IrInstruction::ExternCall { dest, name, args, arg_types, ret_type } => {
                self.emit_extern_call(dest.as_ref(), name, args, arg_types, *ret_type);
            }
            IrInstruction::StackAlloc { dest, size_bytes } => {
                // A plain LLVM alloca — lives on this function's frame, no
                // allocator involved. Tagged the same OR-based way as any
                // other pointer (see the Tag helpers section) so it plugs
                // straight into cptr extern-call marshaling.
                let arr_ty = self.context.i8_type().array_type(*size_bytes as u32);
                let alloca = self.builder.build_alloca(arr_ty, &dest.name).unwrap();
                let tagged = self.tag_object(alloca);
                self.store_result(dest, tagged.into());
            }
            IrInstruction::ExceptionFrame { frame, previous } => {
                let i64_ty = self.context.i64_type();
                let ptr_ty = self.context.ptr_type(inkwell::AddressSpace::default());
                let size_fn = self.declare_libc_fn(
                    "php_exception_frame_size",
                    i64_ty.fn_type(&[], false),
                );
                let size = self.builder.build_call(size_fn, &[], "exception_frame_size")
                    .unwrap().try_as_basic_value().basic().unwrap().into_int_value();
                let frame_ptr = self.builder.build_array_alloca(self.context.i8_type(), size, &frame.name).unwrap();
                let push_fn = self.declare_libc_fn(
                    "php_exception_push",
                    ptr_ty.fn_type(&[ptr_ty.into()], false),
                );
                let old_frame = self.builder.build_call(push_fn, &[frame_ptr.into()], "exception_previous")
                    .unwrap().try_as_basic_value().basic().unwrap().into_pointer_value();
                self.ssa.insert(frame.name.clone(), frame_ptr.into());
                self.ssa.insert(previous.name.clone(), old_frame.into());
            }
            IrInstruction::ExceptionSetjmp { dest, frame } => {
                let i32_ty = self.context.i32_type();
                let ptr_ty = self.context.ptr_type(inkwell::AddressSpace::default());
                let setjmp = self.module.get_function("_setjmp").unwrap_or_else(|| {
                    self.module.add_function("_setjmp", i32_ty.fn_type(&[ptr_ty.into()], false), None)
                });
                let returns_twice = Attribute::get_named_enum_kind_id("returns_twice");
                if returns_twice != 0 {
                    setjmp.add_attribute(AttributeLoc::Function, self.context.create_enum_attribute(returns_twice, 0));
                }
                let frame_ptr = self.ssa.get(&frame.name).expect("exception frame missing").into_pointer_value();
                let result = self.builder.build_call(setjmp, &[frame_ptr.into()], "setjmp_result")
                    .unwrap().try_as_basic_value().basic().unwrap().into_int_value();
                let tagged = self.tag_int(self.builder.build_int_s_extend(result, self.context.i64_type(), "setjmp_i64").unwrap());
                self.store_result(dest, tagged.into());
            }
            IrInstruction::ExceptionPop { previous } => {
                let ptr_ty = self.context.ptr_type(inkwell::AddressSpace::default());
                let pop_fn = self.declare_libc_fn("php_exception_pop", self.context.void_type().fn_type(&[ptr_ty.into()], false));
                let prev = self.ssa.get(&previous.name).expect("previous exception frame missing").into_pointer_value();
                self.builder.build_call(pop_fn, &[prev.into()], "exception_pop").unwrap();
            }
            IrInstruction::ExceptionCurrent { dest } => {
                let i64_ty = self.context.i64_type();
                let current_fn = self.declare_libc_fn("php_exception_current", i64_ty.fn_type(&[], false));
                let current = self.builder.build_call(current_fn, &[], &dest.name)
                    .unwrap().try_as_basic_value().basic().unwrap();
                self.store_result(dest, current);
            }
            IrInstruction::ExceptionMatches { dest, exception, types } => {
                let i64_ty = self.context.i64_type();
                let class_id_fn = self.declare_libc_fn(
                    "php_exception_class_id",
                    i64_ty.fn_type(&[i64_ty.into()], false),
                );
                let thrown_class_id = self.builder.build_call(
                    class_id_fn,
                    &[self.get_int(exception).into()],
                    "thrown_class_id",
                ).unwrap().try_as_basic_value().basic().unwrap().into_int_value();
                let catch_all_object = types.iter().any(|t| t == "Throwable");
                let allowed_ids: Vec<u64> = if catch_all_object {
                    self.classes.keys().map(|name| Self::class_id(name)).collect()
                } else {
                    self.classes.iter().filter_map(|(class_name, _class_def)| {
                        let mut current = Some(class_name.as_str());
                        let mut seen = std::collections::HashSet::new();
                        while let Some(name) = current {
                            if !seen.insert(name.to_string()) { break; }
                            if types.iter().any(|t| t == name) {
                                return Some(Self::class_id(class_name));
                            }
                            current = self.classes.get(name).and_then(|d| d.parent.as_deref());
                        }
                        None
                    }).collect()
                };
                let mut matched = self.context.bool_type().const_zero();
                for id in allowed_ids {
                    let is_type = self.builder.build_int_compare(
                        inkwell::IntPredicate::EQ,
                        thrown_class_id,
                        i64_ty.const_int(id, false),
                        "exception_type_match",
                    ).unwrap();
                    matched = self.builder.build_or(matched, is_type, "exception_any_type_match").unwrap();
                }
                let tagged = self.tag_bool_from_int(self.builder.build_int_z_extend(matched, i64_ty, "exception_match_i64").unwrap());
                self.store_result(dest, tagged.into());
            }
            IrInstruction::ExceptionThrow { value } => {
                let i64_ty = self.context.i64_type();
                let throw_fn = self.declare_libc_fn("php_exception_throw", self.context.void_type().fn_type(&[i64_ty.into()], false));
                self.builder.build_call(throw_fn, &[self.get_int(value).into()], "exception_throw").unwrap();
                self.builder.build_unreachable().unwrap();
            }
        }
    }

    /// Marshal PhpValue args to raw C ABI types, call the declared extern
    /// function, and (if it returns something) marshal the result back into
    /// PhpValue. This is the FFI boundary — the ctype vocabulary maps straight
    /// onto x86-64 Linux LP64: cint/cuint = i32, clong/csize_t = i64, cdouble =
    /// f64 (PHP floats are already raw f64 here, not tagged), cbool = i8, cstr/
    /// cptr = ptr.
    fn emit_extern_call(
        &mut self,
        dest: Option<&crate::ir::IrVar>,
        name: &str,
        args: &[IrValue],
        arg_types: &[CType],
        ret_type: CType,
    ) {
        let ptr_ty = self.context.ptr_type(inkwell::AddressSpace::default());
        let i64_ty = self.context.i64_type();
        let i32_ty = self.context.i32_type();
        let i8_ty = self.context.i8_type();
        let f64_ty = self.context.f64_type();

        let llvm_param_types: Vec<BasicMetadataTypeEnum> = arg_types
            .iter()
            .map(|ct| match ct {
                CType::CInt | CType::CUInt => i32_ty.into(),
                CType::CLong | CType::CSizeT => i64_ty.into(),
                CType::CDouble => f64_ty.into(),
                CType::CBool => i8_ty.into(),
                CType::CStr | CType::CPtr => ptr_ty.into(),
                CType::CVoid => unreachable!("void is not a valid extern parameter type"),
            })
            .collect();

        let fn_type = match ret_type {
            CType::CVoid => self.context.void_type().fn_type(&llvm_param_types, false),
            CType::CInt | CType::CUInt => i32_ty.fn_type(&llvm_param_types, false),
            CType::CLong | CType::CSizeT => i64_ty.fn_type(&llvm_param_types, false),
            CType::CDouble => f64_ty.fn_type(&llvm_param_types, false),
            CType::CBool => i8_ty.fn_type(&llvm_param_types, false),
            CType::CStr | CType::CPtr => ptr_ty.fn_type(&llvm_param_types, false),
        };
        let fn_value = self.declare_libc_fn(name, fn_type);

        let arg_values: Vec<BasicMetadataValueEnum> = args
            .iter()
            .zip(arg_types.iter())
            .map(|(v, ct)| match ct {
                CType::CInt | CType::CUInt => {
                    let raw = self.untag_int(self.get_int(v));
                    self.builder.build_int_truncate(raw, i32_ty, "c_arg32").unwrap().into()
                }
                CType::CLong | CType::CSizeT => self.untag_int(self.get_int(v)).into(),
                CType::CBool => {
                    let raw = self.untag_int(self.get_int(v));
                    self.builder.build_int_truncate(raw, i8_ty, "c_arg_bool").unwrap().into()
                }
                CType::CDouble => match self.get_value(v) {
                    inkwell::values::BasicValueEnum::FloatValue(fl) => fl.into(),
                    // PHP freely passes an int where a float is expected (e.g.
                    // pow(2.0, $intVar)) — widen it the same way PHP itself would.
                    inkwell::values::BasicValueEnum::IntValue(iv) => {
                        let raw = self.untag_int(iv);
                        self.builder.build_signed_int_to_float(raw, f64_ty, "c_arg_i2f").unwrap().into()
                    }
                    other => panic!("expected float or int value for cdouble arg, got {:?}", other),
                },
                CType::CStr | CType::CPtr => {
                    // A string literal's address goes straight through, no
                    // tag/untag round trip: get_value() boxes it as a tagged
                    // PhpValue by masking to the low 48 bits (see value.h —
                    // the tagged scheme assumes every real pointer already
                    // has zeroes up there, true for userspace ASLR/mmap
                    // addresses but false for e.g. a kernel's high-half
                    // .rodata, where those bits are 0xFFFF and load-bearing).
                    // Masking and later unmasking a literal's address would
                    // silently truncate it; reading the raw global pointer
                    // avoids the round trip entirely.
                    match v {
                        IrValue::Const(IrConst::String(id)) => (*self.str_globals.get(id)
                            .unwrap_or_else(|| panic!("undefined string constant: str_{}", id))).into(),
                        _ => self.ir_val_to_ptr(v).into(),
                    }
                }
                CType::CVoid => unreachable!(),
            })
            .collect();

        let call = self.builder.build_call(fn_value, &arg_values, "extern_call").unwrap();

        let Some(d) = dest else { return };
        let ret_bv = match call.try_as_basic_value() {
            inkwell::values::ValueKind::Basic(v) => v,
            _ => panic!("extern function must return a value when its result is used"),
        };

        let tagged: inkwell::values::BasicValueEnum = match ret_type {
            CType::CInt | CType::CUInt => {
                let sext = self.builder.build_int_s_extend(ret_bv.into_int_value(), i64_ty, "extret_sext").unwrap();
                self.tag_int(sext).into()
            }
            CType::CLong | CType::CSizeT => self.tag_int(ret_bv.into_int_value()).into(),
            CType::CBool => {
                let zext = self.builder.build_int_z_extend(ret_bv.into_int_value(), i64_ty, "extret_zext").unwrap();
                self.tag_bool_from_int(zext).into()
            }
            // PHP floats are unboxed raw f64 already — no tagging needed.
            CType::CDouble => ret_bv,
            CType::CPtr => {
                // Must match how a cptr argument gets unboxed: ir_val_to_ptr
                // (used for every CStr/CPtr arg) calls untag_ptr, which just
                // masks off the low 3 bits — the same OR-based tagging
                // tag_string/tag_array/tag_object use. tag_int uses a
                // different (shift-based) encoding that untag_ptr can't
                // reverse — an opaque handle returned from one extern call
                // and passed into another would come out corrupted.
                self.tag_object(ret_bv.into_pointer_value()).into()
            }
            CType::CStr => {
                // Not rc-managed yet — copy into a fresh rc block first.
                let strdup_fn = self.declare_libc_fn("rc_string_from_cstr", ptr_ty.fn_type(&[ptr_ty.into()], false));
                let call_result = self.builder.build_call(strdup_fn, &[ret_bv.into()], "cstr_copy").unwrap();
                let copied = match call_result.try_as_basic_value() {
                    inkwell::values::ValueKind::Basic(v) => v.into_pointer_value(),
                    _ => unreachable!("rc_string_from_cstr always returns a pointer"),
                };
                self.tag_string(copied).into()
            }
            CType::CVoid => unreachable!(),
        };
        self.store_result(d, tagged);
    }

    fn emit_terminator(&mut self, term: &IrTerminator, function: FunctionValue<'ctx>) {
        match term {
            IrTerminator::Ret(val) => {
                if function.get_type().get_return_type().is_none() {
                    // Void-typed (currently only #[Export] functions) — there's
                    // nothing to return even if the IR synthesized a dummy value.
                    self.builder.build_return(None).unwrap();
                } else if function.get_name().to_str() == Ok("main") {
                    // The process exit code is this function's return value
                    // truncated to its low byte — that must be the plain
                    // integer, not the tagged representation (whose low bits
                    // are the type tag, not payload; returning it raw would
                    // make a successful `return 0` exit with the tag's value
                    // instead of 0).
                    let raw = self.untag_int(self.get_int(val));
                    self.builder.build_return(Some(&raw)).unwrap();
                } else {
                    let ret_val = self.get_value(val);
                    self.builder.build_return(Some(&ret_val)).unwrap();
                }
            }
            IrTerminator::Branch {
                condition,
                true_block,
                false_block,
            } => {
                let cond_i1 = if Self::is_float_value(condition) {
                    self.builder.build_float_compare(
                        inkwell::FloatPredicate::ONE,
                        self.get_float(condition),
                        self.context.f64_type().const_float(0.0),
                        "branch_float_cond",
                    ).unwrap()
                } else {
                    let raw_cond = self.untag_int(self.get_int(condition));
                    self.builder.build_int_compare(
                        inkwell::IntPredicate::NE,
                        raw_cond,
                        self.context.i64_type().const_int(0, true),
                        "branch_cond",
                    ).unwrap()
                };
                let blocks = function.get_basic_blocks();
                let tb = blocks.iter().find(|bb| {
                    bb.get_name().to_str().unwrap_or("") == true_block.as_str()
                }).unwrap();
                let fb = blocks.iter().find(|bb| {
                    bb.get_name().to_str().unwrap_or("") == false_block.as_str()
                }).unwrap();
                self.builder.build_conditional_branch(cond_i1, *tb, *fb).unwrap();
            }
            IrTerminator::Jump(target) => {
                let blocks = function.get_basic_blocks();
                let target_bb = blocks.iter().find(|bb| {
                    bb.get_name().to_str().unwrap_or("") == target.as_str()
                }).unwrap();
                self.builder.build_unconditional_branch(*target_bb).unwrap();
            }
            IrTerminator::Unreachable => {
                self.builder.build_unreachable().unwrap();
            }
        }
    }

    fn get_printf(&mut self) -> FunctionValue<'ctx> {
        self.module.get_function("printf").unwrap_or_else(|| {
            let i8_ptr = self.context.ptr_type(inkwell::AddressSpace::default());
            let fn_type = self.context.i64_type().fn_type(
                &[BasicMetadataTypeEnum::PointerType(i8_ptr)],
                true,
            );
            self.module.add_function("printf", fn_type, Some(inkwell::module::Linkage::External))
        })
    }

    fn declare_libc_fn(&mut self, name: &str, fn_type: inkwell::types::FunctionType<'ctx>) -> FunctionValue<'ctx> {
        match self.module.get_function(name) {
            Some(f) => f,
            None => self.module.add_function(name, fn_type, Some(inkwell::module::Linkage::External)),
        }
    }

    fn call_libc_i64(&mut self, f: FunctionValue<'ctx>, args: &[BasicMetadataValueEnum<'ctx>]) -> IntValue<'ctx> {
        let call = self.builder.build_call(f, args, "libc_call").unwrap();
        if let inkwell::values::ValueKind::Basic(val) = call.try_as_basic_value() {
            val.into_int_value()
        } else {
            unreachable!("libc call returned void")
        }
    }

    fn call_libc_ptr(&mut self, f: FunctionValue<'ctx>, args: &[BasicMetadataValueEnum<'ctx>]) -> inkwell::values::PointerValue<'ctx> {
        let call = self.builder.build_call(f, args, "libc_call").unwrap();
        if let inkwell::values::ValueKind::Basic(val) = call.try_as_basic_value() {
            val.into_pointer_value()
        } else {
            unreachable!("libc call returned void")
        }
    }

    fn is_string_value(&self, val: &IrValue) -> bool {
        match val {
            IrValue::Var(v) => v.ty == IrType::StringValue,
            IrValue::Const(IrConst::String(_)) => true,
            _ => false,
        }
    }

    fn concat_operand_string(
        &mut self,
        value: &IrValue,
        stringify_value: FunctionValue<'ctx>,
        stringify_float: FunctionValue<'ctx>,
    ) -> (inkwell::values::PointerValue<'ctx>, bool) {
        if self.is_string_value(value) {
            return (self.untag_ptr(self.get_int(value)), false);
        }

        let tagged = if Self::is_float_value(value) {
            self.builder.build_call(
                stringify_float,
                &[BasicMetadataValueEnum::FloatValue(self.get_float(value))],
                "concat_float_to_string",
            ).unwrap().try_as_basic_value().basic().unwrap().into_int_value()
        } else {
            self.builder.build_call(
                stringify_value,
                &[BasicMetadataValueEnum::IntValue(self.get_int(value))],
                "concat_value_to_string",
            ).unwrap().try_as_basic_value().basic().unwrap().into_int_value()
        };
        (self.untag_ptr(tagged), true)
    }

    fn map_stdlib_name(name: &str) -> &str {
        match name {
            "strlen" => "php_strlen",
            "strpos" => "php_strpos",
            "strtolower" => "php_strtolower",
            "strtoupper" => "php_strtoupper",
            "strrev" => "php_strrev",
            "str_repeat" => "php_str_repeat",
            "trim" => "php_trim",
            "str_contains" => "php_str_contains",
            "str_starts_with" => "php_str_starts_with",
            "str_ends_with" => "php_str_ends_with",
            "substr" => "php_substr",
            "str_replace" => "php_str_replace",
            "intval" => "php_intval",
            "floatval" => "php_floatval",
            "strval" => "php_strval",
            "boolval" => "php_boolval",
            "is_int" => "php_is_int",
            "is_string" => "php_is_string",
            "is_array" => "php_is_array",
            "is_bool" => "php_is_bool",
            "is_null" => "php_is_null",
            "is_object" => "php_is_object",
            "is_numeric" => "php_is_numeric",
            "count" => "php_count",
            "array_push" => "php_array_push",
            "array_pop" => "php_array_pop",
            "array_keys" => "php_array_keys",
            "array_key_first" => "php_array_key_first",
            "array_key_last" => "php_array_key_last",
            "array_values" => "php_array_values",
            "in_array" => "php_in_array",
            "array_search" => "php_array_search",
            "array_reverse" => "php_array_reverse",
            "array_merge" => "php_array_merge",
            "array_slice" => "php_array_slice",
            "array_key_exists" => "php_array_key_exists",
            "array_unique" => "php_array_unique",
            "array_sum" => "php_array_sum",
            "array_fill" => "php_array_fill",
            "array_product" => "php_array_product",
            "sort" => "php_sort",
            "range" => "php_range",
            "abs" => "php_abs",
            "min" => "php_min",
            "max" => "php_max",
            "intdiv" => "php_intdiv",
            "clamp" => "php_clamp",
            "implode" => "php_implode",
            "explode" => "php_explode",
            "strcmp" => "php_strcmp",
            _ => name,
        }
    }

    fn is_stdlib_fn(name: &str) -> bool {
        Self::map_stdlib_name(name) != name
    }

    fn stdlib_expected_args(name: &str) -> Option<usize> {
        match name {
            "strlen" | "strpos" | "strtolower" | "strtoupper" | "strrev" | "trim"
            | "intval" | "floatval" | "strval" | "boolval"
            | "is_int" | "is_string" | "is_array" | "is_bool"
            | "is_null" | "is_object" | "is_numeric"
            | "count" | "array_pop" | "array_keys" | "array_key_first" | "array_key_last" | "array_values"
            | "array_reverse" | "array_unique" | "array_sum" | "array_product"
            | "sort" | "abs" => Some(1),

            "str_repeat" | "min" | "max" | "intdiv" | "clamp"
            | "array_push" | "in_array" | "array_search" | "array_key_exists"
            | "range" | "array_fill" | "str_contains" | "str_starts_with" | "str_ends_with"
            | "strcmp" => Some(2),

            "str_replace" | "substr" | "implode" | "explode" | "array_merge" | "array_slice" => Some(3),

            _ => None,
        }
    }

    fn ir_val_to_ptr(&mut self, val: &IrValue) -> inkwell::values::PointerValue<'ctx> {
        let i = self.get_int(val);
        self.untag_ptr(i)
    }

    fn ir_val_to_i64(&mut self, val: &IrValue) -> IntValue<'ctx> {
        self.get_int(val)
    }

    // ─── Tag helpers ───────────────────────────────────────
    // Tag encoding: low 3 bits = type, rest = payload. See runtime/value.h
    // for the full rationale — the short version is that OR-ing a tag into a
    // pointer's low bits (guaranteed zero by 8-byte alignment) never touches
    // the address itself, unlike the old high-bit scheme this replaced,
    // which masked every pointer down to 48 bits and silently corrupted
    // anything living above that (every kernel/high-half address).
    // TAG_NULL=0, TAG_INT=1, TAG_STRING=2, TAG_ARRAY=3, TAG_OBJECT=4, TAG_BOOL=5

    const TAG_MASK: u64 = 0x7;
    const TAG_NULL: u64 = 0;
    const TAG_INT: u64 = 1;
    const TAG_STRING: u64 = 2;
    const TAG_ARRAY: u64 = 3;
    const TAG_OBJECT: u64 = 4;
    const TAG_BOOL: u64 = 5;

    fn tag_int(&self, val: IntValue<'ctx>) -> IntValue<'ctx> {
        let i64_ty = self.context.i64_type();
        let shifted = self.builder.build_left_shift(val, i64_ty.const_int(3, false), "shifted").unwrap();
        self.builder.build_or(shifted, i64_ty.const_int(Self::TAG_INT, false), "tagged").unwrap()
    }

    fn tag_string(&self, ptr: inkwell::values::PointerValue<'ctx>) -> IntValue<'ctx> {
        let i64_ty = self.context.i64_type();
        let ptr_int = self.builder.build_ptr_to_int(ptr, i64_ty, "ptr_int").unwrap();
        self.builder.build_or(ptr_int, i64_ty.const_int(Self::TAG_STRING, false), "tagged").unwrap()
    }

    fn tag_array(&self, ptr: inkwell::values::PointerValue<'ctx>) -> IntValue<'ctx> {
        let i64_ty = self.context.i64_type();
        let ptr_int = self.builder.build_ptr_to_int(ptr, i64_ty, "ptr_int").unwrap();
        self.builder.build_or(ptr_int, i64_ty.const_int(Self::TAG_ARRAY, false), "tagged").unwrap()
    }

    fn tag_object(&self, ptr: inkwell::values::PointerValue<'ctx>) -> IntValue<'ctx> {
        let i64_ty = self.context.i64_type();
        let ptr_int = self.builder.build_ptr_to_int(ptr, i64_ty, "ptr_int").unwrap();
        self.builder.build_or(ptr_int, i64_ty.const_int(Self::TAG_OBJECT, false), "tagged").unwrap()
    }

    fn tag_bool_from_int(&self, val: IntValue<'ctx>) -> IntValue<'ctx> {
        let i64_ty = self.context.i64_type();
        let b = self.builder.build_int_cast(val, i64_ty, "bool_val").unwrap();
        let shifted = self.builder.build_left_shift(b, i64_ty.const_int(3, false), "shifted").unwrap();
        self.builder.build_or(shifted, i64_ty.const_int(Self::TAG_BOOL, false), "tagged").unwrap()
    }

    fn untag_int(&self, val: IntValue<'ctx>) -> IntValue<'ctx> {
        let i64_ty = self.context.i64_type();
        // Arithmetic (sign-extending) shift — works for both int- and
        // bool-tagged values, same as the old mask-based version did.
        self.builder.build_right_shift(val, i64_ty.const_int(3, false), true, "untagged").unwrap()
    }

    fn untag_ptr(&self, val: IntValue<'ctx>) -> inkwell::values::PointerValue<'ctx> {
        let i64_ty = self.context.i64_type();
        let masked = self.builder.build_and(val, i64_ty.const_int(!Self::TAG_MASK, false), "payload").unwrap();
        let ptr_ty = self.context.ptr_type(inkwell::AddressSpace::default());
        self.builder.build_int_to_ptr(masked, ptr_ty, "ptr").unwrap()
    }

    fn get_tag(&self, val: IntValue<'ctx>) -> IntValue<'ctx> {
        let i64_ty = self.context.i64_type();
        self.builder.build_and(val, i64_ty.const_int(Self::TAG_MASK, false), "tag").unwrap()
    }

    /// The bit pattern an uninitialized static property's global should
    /// start with — must be the *tagged* representation of that type's
    /// zero value, not raw 0. Getting this wrong is exactly how
    /// `Foo::$counter == 0` came back false the very first time it was
    /// ever read: the global held untagged 0 (which decodes as TAG_NULL),
    /// while the literal `0` on the other side of `==` is tagged as
    /// `(0<<3)|TAG_INT` — different bit patterns, so a same-value
    /// comparison silently failed before the first assignment ever ran.
    /// (0 << 3) is 0, so the tagged-zero bit pattern for any tag is just
    /// the tag value itself.
    fn static_default_bits(&self, class: &str, property: &str) -> u64 {
        if let Some(class_def) = self.classes.get(class) {
            if let Some(p) = class_def.properties.iter().find(|p| p.name == property) {
                // Declared constant default, tagged like the runtime value.
                match &p.static_default {
                    Some(crate::ir::IrConst::Int(v)) => return ((*v as u64) << 3) | Self::TAG_INT,
                    Some(crate::ir::IrConst::Bool(b)) => return ((*b as u64) << 3) | Self::TAG_BOOL,
                    Some(crate::ir::IrConst::Null) => return Self::TAG_NULL,
                    _ => {}
                }
                return match p.ty {
                    IrType::I1 => Self::TAG_BOOL,
                    IrType::I64 => Self::TAG_INT,
                    // Ptr/PhpValue/Void/F64: PHP null is already raw 0 under
                    // this tagging scheme, so untagged 0 is correct as-is.
                    _ => 0,
                };
            }
        }
        // No declared-type info available — most static properties in
        // practice are plain ints, so default to that rather than to a
        // value (raw 0) that's wrong for the common case.
        Self::TAG_INT
    }

    fn property_offset(&self, class: &str, property: &str) -> u64 {
        let class_def = self.classes.get(class)
            .unwrap_or_else(|| panic!("undefined class: {}", class));
        for (i, prop) in class_def.properties.iter().enumerate() {
            if prop.name == property {
                return (i + 1) as u64; // +1 for class_id header
            }
        }
        panic!("undefined property {}::{}", class, property);
    }

    fn resolve_method(&self, class: &str, method: &str) -> String {
        let method_name = format!("{}_{}", class, method);
        if self.module.get_function(&method_name).is_some() {
            return method_name;
        }
        // Walk up parent chain
        if let Some(class_def) = self.classes.get(class) {
            if let Some(ref parent) = class_def.parent {
                return self.resolve_method(parent, method);
            }
        }
        method_name
    }

    fn class_id(class: &str) -> u64 {
        // Stable across HashMap iteration and shared by allocation and catch
        // dispatch. Zero is reserved for non-object values.
        let mut hash = 2166136261u32;
        for byte in class.as_bytes() {
            hash = (hash ^ (*byte as u32)).wrapping_mul(16777619);
        }
        (hash | 1) as u64
    }

    fn emit_strcmp_eq(&mut self, dest: &crate::ir::IrVar, a: &IrValue, b: &IrValue) {
        let i64_ty = self.context.i64_type();
        let strcmp_fn = self.declare_libc_fn("php_strcmp", i64_ty.fn_type(
            &[BasicMetadataTypeEnum::IntType(i64_ty), BasicMetadataTypeEnum::IntType(i64_ty)], false,
        ));
        let a_val = self.get_int(a);
        let b_val = self.get_int(b);
        let call = self.builder.build_call(strcmp_fn, &[a_val.into(), b_val.into()], "strcmp_call").unwrap();
        if let inkwell::values::ValueKind::Basic(result) = call.try_as_basic_value() {
            let cmp_i64 = self.untag_int(result.into_int_value());
            let zero = i64_ty.const_int(0, false);
            let eq = self.builder.build_int_compare(inkwell::IntPredicate::EQ, cmp_i64, zero, &dest.name).unwrap();
            let i1_as_i64 = self.builder.build_int_cast(eq, i64_ty, "cmp_i64").unwrap();
            self.store_result(dest, self.tag_bool_from_int(i1_as_i64).into());
        }
    }

    fn emit_strcmp_neq(&mut self, dest: &crate::ir::IrVar, a: &IrValue, b: &IrValue) {
        let i64_ty = self.context.i64_type();
        let strcmp_fn = self.declare_libc_fn("php_strcmp", i64_ty.fn_type(
            &[BasicMetadataTypeEnum::IntType(i64_ty), BasicMetadataTypeEnum::IntType(i64_ty)], false,
        ));
        let a_val = self.get_int(a);
        let b_val = self.get_int(b);
        let call = self.builder.build_call(strcmp_fn, &[a_val.into(), b_val.into()], "strcmp_call").unwrap();
        if let inkwell::values::ValueKind::Basic(result) = call.try_as_basic_value() {
            let cmp_i64 = self.untag_int(result.into_int_value());
            let zero = i64_ty.const_int(0, false);
            let neq = self.builder.build_int_compare(inkwell::IntPredicate::NE, cmp_i64, zero, &dest.name).unwrap();
            let i1_as_i64 = self.builder.build_int_cast(neq, i64_ty, "cmp_i64").unwrap();
            self.store_result(dest, self.tag_bool_from_int(i1_as_i64).into());
        }
    }

    fn get_fmt_ptr(&mut self) -> inkwell::values::PointerValue<'ctx> {
        if let Some(g) = self.fmt_global {
            return g.as_pointer_value();
        }
        let fmt_type = self.context.i8_type().array_type(5);
        let fmt_str = self.context.const_string(b"%ld\0", false);
        let global = self.module.add_global(fmt_type, None, ".fmt");
        global.set_constant(true);
        global.set_unnamed_addr(true);
        global.set_linkage(inkwell::module::Linkage::Private);
        global.set_initializer(&fmt_str);
        self.fmt_global = Some(global);
        global.as_pointer_value()
    }

    fn get_fmt_str_ptr(&mut self) -> inkwell::values::PointerValue<'ctx> {
        if let Some(g) = self.fmt_str_global {
            return g.as_pointer_value();
        }
        let fmt_type = self.context.i8_type().array_type(3);
        let fmt_str = self.context.const_string(b"%s\0", false);
        let global = self.module.add_global(fmt_type, None, ".fmt.str");
        global.set_constant(true);
        global.set_unnamed_addr(true);
        global.set_linkage(inkwell::module::Linkage::Private);
        global.set_initializer(&fmt_str);
        self.fmt_str_global = Some(global);
        global.as_pointer_value()
    }

    fn emit_print(&mut self, val: &IrValue) {
        if let inkwell::values::BasicValueEnum::FloatValue(float_val) = self.get_value(val) {
            let print_float = self.declare_libc_fn(
                "php_echo_float",
                self.context.f64_type().fn_type(
                    &[BasicMetadataTypeEnum::FloatType(self.context.f64_type())],
                    false,
                ),
            );
            self.builder
                .build_call(print_float, &[float_val.into()], "echo_float")
                .unwrap();
            return;
        }
        let i64_val = self.get_int(val);
        let php_echo_fn = self.declare_libc_fn("php_echo", self.context.i64_type().fn_type(
            &[BasicMetadataTypeEnum::IntType(self.context.i64_type())], false,
        ));
        self.builder.build_call(
            php_echo_fn,
            &[BasicMetadataValueEnum::IntValue(i64_val)],
            "echo_call",
        ).unwrap();
    }

    /// Merges a bitcode module (compiled from the C runtime) directly into this
    /// LLVM module, ahead of the optimization passes. This is what actually lets
    /// the optimizer inline runtime helpers (rc_retain, rc_release, ...) into
    /// their call sites — linking pre-built native objects at the very end, as
    /// this codebase used to, cannot achieve that because the generated code is
    /// emitted straight to machine code and the linker has no IR left to inline.
    pub fn link_bitcode(&self, path: &Path) -> Result<(), String> {
        let runtime_module = Module::parse_bitcode_from_path(path, self.context).map_err(|e| e.to_string())?;
        self.module.link_in_module(runtime_module).map_err(|e| e.to_string())
    }

    pub fn emit_object_file(&self, path: &Path, opt_level: OptimizationLevel, danger: bool, freestanding: bool) -> Result<(), String> {
        Target::initialize_x86(&InitializationConfig::default());

        let target_triple = TargetTriple::create("x86_64-unknown-linux-gnu");
        let target = Target::from_triple(&target_triple).map_err(|e| e.to_string())?;

        let host_cpu_owned;
        let host_features_owned;
        let (cpu, features, reloc_mode, code_model) = if freestanding {
            // Kernel code: never assume host CPU features. The CPU boots with
            // SSE/SSE2/MMX/x87 usable in principle, but the kernel hasn't set
            // CR0/CR4 to enable them yet, and LLVM's O3 pipeline (loop/SLP
            // vectorization) will happily reach for SSE2 registers on generic
            // "x86-64" baseline otherwise, since SSE2 is nominally part of
            // that baseline ISA — the first such instruction would #UD.
            // Matches the C side's -mno-sse -mno-sse2 -mno-mmx -mno-80387.
            // Static + CodeModel::Kernel mirrors -mcmodel=kernel: no PIC/PIE
            // in a kernel, and code lives in the top 2GiB (Limine's mandate).
            (
                "x86-64",
                "-sse,-sse2,-sse3,-ssse3,-sse4.1,-sse4.2,-avx,-avx2,-mmx",
                RelocMode::Static,
                CodeModel::Kernel,
            )
        } else {
            // Match the -march=native used for the C runtime: without this,
            // LLVM codegen falls back to the generic "x86-64" baseline (no
            // AVX/BMI/etc.) even though opt_level says Aggressive.
            host_cpu_owned = TargetMachine::get_host_cpu_name();
            host_features_owned = TargetMachine::get_host_cpu_features();
            // `danger` trades ASLR for tighter codegen: Static skips PIC's
            // GOT/PLT indirection for globals/calls, at the cost of a fixed
            // load address. Must be paired with `-no-pie` at the final link
            // (see compile_to_native).
            let reloc_mode = if danger { RelocMode::Static } else { RelocMode::PIC };
            (
                host_cpu_owned.to_str().unwrap_or("x86-64"),
                host_features_owned.to_str().unwrap_or(""),
                reloc_mode,
                CodeModel::Default,
            )
        };

        let target_machine = target
            .create_target_machine(&target_triple, cpu, features, opt_level, reloc_mode, code_model)
            .ok_or("Failed to create target machine")?;

        if freestanding {
            // Matches the C side's -mno-red-zone. Without this, a leaf
            // function's locals below RSP live in the 128-byte System V red
            // zone; an interrupt firing mid-function pushes its frame right
            // on top of them (the CPU doesn't know or care about the ABI
            // convention that zone relies on), corrupting anything the
            // interrupted function had stashed there. Harmless as long as
            // nothing enables interrupts — becomes load-bearing the moment
            // an IDT and `sti` show up.
            let kind_id = Attribute::get_named_enum_kind_id("noredzone");
            let noredzone = self.context.create_enum_attribute(kind_id, 0);
            for function in self.module.get_functions() {
                function.add_attribute(AttributeLoc::Function, noredzone);
            }
        }

        if opt_level != inkwell::OptimizationLevel::None {
            let pass_pipeline = match opt_level {
                inkwell::OptimizationLevel::Less => "default<O1>",
                inkwell::OptimizationLevel::Default => "default<O2>",
                inkwell::OptimizationLevel::Aggressive => "default<O3>",
                _ => unreachable!(),
            };
            let pass_builder = inkwell::passes::PassBuilderOptions::create();
            // Dedup identical function bodies. Cheap, and the merged module now
            // includes the whole PHP stdlib, which has plenty of near-identical
            // small wrapper functions.
            pass_builder.set_merge_functions(true);
            self.module.run_passes(pass_pipeline, &target_machine, pass_builder).map_err(|e| e.to_string())?;
        }

        target_machine
            .write_to_file(&self.module, FileType::Object, path)
            .map_err(|e| e.to_string())?;

        Ok(())
    }

    pub fn dump_ir(&self) -> String {
        self.module.print_to_string().to_string()
    }
}

pub fn compile_to_native(ir: &IrModule, output_path: &Path, opt_level: OptimizationLevel, dump_llvm: Option<&Path>, danger: bool, freestanding: bool) -> Result<(), String> {
    let context = Context::create();
    let mut codegen = CodegenContext::new(&context, "aphp_main");
    codegen.compile_module(ir);

    let opt_flag = match opt_level {
        inkwell::OptimizationLevel::None => "-O0",
        inkwell::OptimizationLevel::Less => "-O1",
        inkwell::OptimizationLevel::Default => "-O2",
        inkwell::OptimizationLevel::Aggressive => "-O3",
    };

    let runtime_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime");
    let cc = "clang";
    let host_target = "x86_64-unknown-linux-gnu";

    // Freestanding (kernel) targets skip the userspace runtime entirely: no
    // libc means rc_alloc's malloc()/free() and php_echo's printf() have
    // nothing to call. Kernel-mode PHP code is expected to stick to extern
    // calls, int/string literals, and #[Export] entry points — no rc-managed
    // heap values, no echo.
    if !freestanding {
        // Build the C runtime as LLVM bitcode (not a native .o) and link it
        // straight into the generated module, *before* running the optimizer.
        // rc_retain/rc_release/php_echo/etc. are called extremely often (every
        // refcounted value touch), and are tiny — but they used to be compiled
        // to a separate native object and joined at the very end with `clang
        // -flto`. That -flto was a no-op for the generated code:
        // `emit_object_file` already writes real machine code, not bitcode, so
        // there was no IR left for the linker to inline across that boundary.
        // Linking bitcode in here means the same O3 pass pipeline that
        // optimizes the generated code also gets to inline these helpers
        // directly into their call sites.
        for (src_name, bc_name) in [("rc.c", "rc.bc"), ("php_stdlib.c", "php_stdlib.bc")] {
            let src = runtime_dir.join(src_name);
            let bc = runtime_dir.join(bc_name);
            if !bc.exists() || std::fs::metadata(&src).unwrap().modified().unwrap() > std::fs::metadata(&bc).unwrap().modified().unwrap() {
                let status = std::process::Command::new(cc)
                    .args(["-emit-llvm", "-c", src.to_str().unwrap(), "-o", bc.to_str().unwrap(), opt_flag, "-march=native", "-target", host_target])
                    .status()
                    .map_err(|e| format!("Failed to compile {} to bitcode: {}", src_name, e))?;
                if !status.success() {
                    return Err(format!("{} bitcode compilation failed with status: {}", src_name, status));
                }
            }
            codegen.link_bitcode(&bc)?;
        }
    }

    if let Some(llvm_path) = dump_llvm {
        let ir_str = codegen.dump_ir();
        std::fs::write(llvm_path, &ir_str)
            .map_err(|e| format!("Failed to write LLVM IR to {:?}: {}", llvm_path, e))?;
    }

    let obj_path = output_path.with_extension("o");
    codegen.emit_object_file(&obj_path, opt_level, danger, freestanding)?;

    if freestanding {
        // No linking here — a kernel needs its own linker script, entry
        // point, and section layout, which is the host kernel build's job.
        // Just hand back the raw object at the requested path.
        if obj_path != output_path {
            std::fs::rename(&obj_path, output_path)
                .map_err(|e| format!("Failed to move object to {:?}: {}", output_path, e))?;
        }
        return Ok(());
    }

    let output_str = output_path.to_str().ok_or("Invalid output path")?;
    let obj_str = obj_path.to_str().ok_or("Invalid obj path")?;

    // The runtime is now compiled into obj_str itself, so the final link only
    // needs to pull in libc/libm/libpthread (+ anything named by extern("lib")
    // declarations). -s strips the symbol table.
    // -no-pie matches the RelocMode::Static object emitted above when `danger`
    // is set: without it the linker still produces a PIE (and the loader pays
    // the relocation/indirection cost the static codegen was meant to avoid).
    let mut link_args = vec![obj_str, "-o", output_str, "-march=native", opt_flag];
    if danger {
        link_args.push("-no-pie");
    }
    link_args.extend(["-s", "-lpthread", "-lm"]);
    let extra_lib_flags: Vec<String> = ir.extern_libraries.iter().map(|lib| format!("-l{}", lib)).collect();
    link_args.extend(extra_lib_flags.iter().map(|s| s.as_str()));
    let status = std::process::Command::new(cc)
        .args(&link_args)
        .status()
        .map_err(|e| format!("Failed to run linker: {}", e))?;

    if !status.success() {
        return Err(format!("Linker failed with status: {}", status));
    }

    let _ = std::fs::remove_file(&obj_path);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::builder::generate_ir;
    use crate::lexer::Lexer;
    use crate::parser::Parser;

    fn compile_source(source: &str) -> String {
        let mut lexer = Lexer::new(source);
        let tokens = lexer.lex_all().unwrap();
        let mut parser = Parser::new(tokens);
        let ast = parser.parse_file().unwrap();
        let ir = generate_ir(&ast);

        let context = Context::create();
        let mut codegen = CodegenContext::new(&context, "test");
        codegen.compile_module(&ir);
        codegen.dump_ir()
    }

    #[test]
    fn test_codegen_simple_function() {
        let llvm_ir = compile_source("<?php fn add(int $a, int $b): int { return $a + $b; }");
        assert!(llvm_ir.contains("@add("));
        assert!(llvm_ir.contains("ret i64"));
    }

    #[test]
    fn test_codegen_return_constant() {
        let llvm_ir = compile_source("<?php fn main(): int { return 42; }");
        assert!(llvm_ir.contains("define i64 @main()"));
        assert!(llvm_ir.contains("ret i64"));
    }

    #[test]
    fn test_codegen_if() {
        let source = "<?php fn clamp_neg(int $x): int { if ($x < 0) { return 0; } return $x; }";
        let mut lexer = Lexer::new(source);
        let tokens = lexer.lex_all().unwrap();
        let mut parser = Parser::new(tokens);
        let ast = parser.parse_file().unwrap();
        let ir = generate_ir(&ast);

        let context = Context::create();
        let mut codegen = CodegenContext::new(&context, "test");
        codegen.compile_module(&ir);
        let llvm_ir = codegen.dump_ir();
        assert!(llvm_ir.contains("icmp slt"));
    }

    #[test]
    fn test_compile_to_native() {
        let source = "<?php fn add(int $a, int $b): int { return $a + $b; }";
        let mut lexer = Lexer::new(source);
        let tokens = lexer.lex_all().unwrap();
        let mut parser = Parser::new(tokens);
        let ast = parser.parse_file().unwrap();
        let ir = generate_ir(&ast);

        let tmp_dir = std::env::temp_dir().join("aphp_test");
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let obj_path = tmp_dir.join("test_add.o");

        let context = Context::create();
        let mut codegen = CodegenContext::new(&context, "test");
        codegen.compile_module(&ir);
        codegen.emit_object_file(&obj_path, OptimizationLevel::None, false, false).unwrap();
        assert!(obj_path.exists());
        let _ = std::fs::remove_file(&obj_path);
    }

    #[test]
    fn test_codegen_string_literal() {
        let llvm_ir = compile_source("<?php echo \"hello\";");
        assert!(llvm_ir.contains(".str."));
        assert!(llvm_ir.contains("hello\\00"));
    }

    #[test]
    fn test_codegen_string_concat() {
        let llvm_ir = compile_source("<?php $a = \"hi\"; $b = \" there\"; echo $a . $b;");
        assert!(llvm_ir.contains("call i64 @strlen"));
        assert!(llvm_ir.contains("call ptr @rc_alloc"));
        assert!(llvm_ir.contains("call ptr @memcpy"));
    }

    #[test]
    fn test_codegen_strlen() {
        let llvm_ir = compile_source("<?php echo strlen(\"hello\");");
        assert!(llvm_ir.contains("call i64 @php_strlen"));
    }

    #[test]
    fn test_codegen_strcmp() {
        let llvm_ir = compile_source("<?php fn f(): int { if (\"abc\" == \"def\") { echo 1; } return 0; }");
        assert!(llvm_ir.contains("call i64 @php_strcmp"));
    }

    #[test]
    fn test_codegen_string_variable_print() {
        let llvm_ir = compile_source("<?php $s = \"hi\"; echo $s;");
        assert!(llvm_ir.contains("php_echo"));
    }

    #[test]
    fn test_codegen_inheritance() {
        let llvm_ir = compile_source(r#"<?php
class Animal { public int $age; public function __construct(int $a) { $this->age = $a; } public function getAge(): int { return $this->age; } }
class Dog extends Animal { public function __construct(int $a) { parent::__construct($a); } }
$d = new Dog(5); echo $d->getAge();
"#);
        assert!(llvm_ir.contains("Dog___construct"));
        assert!(llvm_ir.contains("Animal___construct"));
        assert!(llvm_ir.contains("Animal_getAge"));
    }

    #[test]
    fn test_codegen_interface() {
        let llvm_ir = compile_source(r#"<?php
interface Printable { public function toString(): int; }
class Item implements Printable { public int $id; public function __construct(int $id) { $this->id = $id; } public function toString(): int { return $this->id; } }
$i = new Item(42); echo $i->toString();
"#);
        assert!(llvm_ir.contains("Item___construct"));
        assert!(llvm_ir.contains("Item_toString"));
    }

    #[test]
    fn test_codegen_trait() {
        let llvm_ir = compile_source(r#"<?php
trait Loggable { public function log(): int { return $this->id; } }
class Entity { public int $id; public function __construct(int $id) { $this->id = $id; } }
class AuditLog extends Entity { use Loggable; public function __construct(int $id) { parent::__construct($id); } }
$a = new AuditLog(99); echo $a->log();
"#);
        assert!(llvm_ir.contains("AuditLog_log"));
        assert!(llvm_ir.contains("Entity___construct"));
    }

    #[test]
    fn test_codegen_abstract_class() {
        let llvm_ir = compile_source(r#"<?php
abstract class Shape {
    public int $sides;
    abstract public function area(): int;
    public function describe(): int { return $this->sides; }
}
class Circle extends Shape {
    public int $radius;
    public function __construct(int $r) { $this->radius = $r; $this->sides = 0; }
    public function area(): int { return $this->radius * $this->radius; }
}
$c = new Circle(5);
echo $c->area();
echo $c->describe();
"#);
        assert!(llvm_ir.contains("Shape_describe"));
        assert!(llvm_ir.contains("Circle_area"));
        assert!(llvm_ir.contains("Circle___construct"));
    }

    #[test]
    fn test_codegen_static_method() {
        let llvm_ir = compile_source(r#"<?php
class Math {
    public static int $pi = 3;
    public static function square(int $x): int { return $x * $x; }
}
echo Math::square(7);
echo Math::$pi;
"#);
        assert!(llvm_ir.contains("Math_square"));
        assert!(llvm_ir.contains("Math_pi"));
    }

    #[test]
    fn test_codegen_static_self() {
        let llvm_ir = compile_source(r#"<?php
class Counter {
    public static int $count = 0;
    public static function increment(): int { self::$count = self::$count + 1; return self::$count; }
}
echo Counter::increment();
echo Counter::increment();
"#);
        assert!(llvm_ir.contains("Counter_increment"));
        assert!(llvm_ir.contains("Counter_count"));
    }
}
