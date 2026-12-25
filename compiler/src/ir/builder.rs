use crate::ir::*;
use crate::parser::ast::*;
use crate::types::AphpType;
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
struct LoopContext {
    end_label: String,
    continue_label: String,
}

#[derive(Clone)]
struct FinallyContext {
    previous_frame: Option<IrVar>,
    body: Vec<Statement>,
}

enum IncDecTarget {
    Local(IrVar),
    StaticProperty { class: String, property: String },
    ObjectProperty { object: IrValue, class: String, property: String },
    ArrayElement { array: IrValue, index: IrValue, writebacks: Vec<ArrayWriteback> },
}

enum ArrayWriteback {
    Local(IrVar),
    StaticProperty { class: String, property: String },
    ObjectProperty { object: IrValue, class: String, property: String },
    ArrayElement { array: IrValue, index: IrValue },
}

pub struct IrBuilder {
    module: IrModule,
    var_counter: usize,
    label_counter: usize,
    current_func: Option<IrFunction>,
    current_bb: Option<IrBasicBlock>,
    #[allow(dead_code)]
    type_map: HashMap<String, IrType>,
    allocas: HashMap<String, IrVar>,
    param_names: HashSet<String>,
    loop_stack: Vec<LoopContext>,
    finally_stack: Vec<FinallyContext>,
    class_vars: HashMap<String, String>,
    current_class: Option<String>,
    current_extends: Option<String>,
    trait_defs: HashMap<String, TraitDef>,
    /// Variables that hold heap-allocated pointers (need RC on scope exit)
    heap_vars: HashSet<String>,
    /// User variable names that don't escape (set by pre-analyzed escape analysis)
    local_heap_vars: HashSet<String>,
    /// Mapping from user variable name → fresh variable name that allocated it
    heap_var_source: HashMap<String, String>,
    /// `extern function` declarations, keyed by name, so calls can be routed
    /// to ExternCall (raw C ABI) instead of the regular tagged-PhpValue Call.
    extern_fns: HashMap<String, ExternFunctionDef>,
    constant_defs: HashMap<String, Expression>,
    call_defs: HashMap<String, FunctionDef>,
    class_defs: HashMap<String, ClassDef>,
    enum_defs: HashMap<String, EnumDef>,
    callable_vars: HashMap<String, CallableBinding>,
    /// `--freestanding`: kernel builds have no usable FPU (SSE/x87 are
    /// disabled), so any float arithmetic is a compile error there rather
    /// than code that would #UD at runtime. `/` keeps PHP semantics
    /// (always float); integer division is `intdiv()`.
    freestanding: bool,
    /// Diagnostics collected during lowering, reported by `generate_ir_with_options`.
    errors: Vec<String>,
}

#[derive(Clone)]
struct CallableBinding {
    function: String,
    captures: Vec<String>,
    capture_refs: Vec<bool>,
}

impl IrBuilder {
    pub fn new() -> Self {
        Self {
            module: IrModule::new(),
            var_counter: 0,
            label_counter: 0,
            current_func: None,
            current_bb: None,
            type_map: HashMap::new(),
            allocas: HashMap::new(),
            param_names: HashSet::new(),
            loop_stack: Vec::new(),
            finally_stack: Vec::new(),
            class_vars: HashMap::new(),
            current_class: None,
            current_extends: None,
            trait_defs: HashMap::new(),
            heap_vars: HashSet::new(),
            local_heap_vars: HashSet::new(),
            heap_var_source: HashMap::new(),
            extern_fns: HashMap::new(),
            constant_defs: HashMap::new(),
            call_defs: HashMap::new(),
            class_defs: HashMap::new(),
            enum_defs: HashMap::new(),
            callable_vars: HashMap::new(),
            freestanding: false,
            errors: Vec::new(),
        }
    }

    pub fn build(&mut self, ast: &AstNode) -> IrModule {
        match ast {
            AstNode::File { items, .. } => {
                // Resolve parameter names/defaults before emitting bodies so
                // calls may precede their declarations in PHP source.
                for item in items {
                    match item {
                        TopLevelItem::Function(f) => { self.call_defs.insert(f.name.to_ascii_lowercase(), f.clone()); }
                        TopLevelItem::Class(c) => {
                            self.class_defs.insert(c.name.clone(), c.clone());
                            for member in &c.members {
                                if let ClassMember::Method(m) = member {
                                    self.call_defs.insert(format!("{}::{}", c.name, m.name).to_ascii_lowercase(), m.clone());
                                }
                            }
                        }
                        TopLevelItem::Enum(e) => {
                            self.enum_defs.insert(e.name.to_ascii_lowercase(), e.clone());
                            for method in &e.methods {
                                self.call_defs.insert(format!("{}::{}", e.name, method.name).to_ascii_lowercase(), method.clone());
                            }
                        }
                        _ => {}
                    }
                }
                for item in items {
                    if let TopLevelItem::Constant(constant) = item {
                        self.constant_defs.insert(constant.name.clone(), constant.value.clone());
                    }
                }
                // Register extern declarations up front (like PHP's own function
                // hoisting) so call sites work regardless of declaration order.
                for item in items {
                    if let TopLevelItem::ExternFunction(ext) = item {
                        if let Some(lib) = &ext.library {
                            if !self.module.extern_libraries.contains(lib) {
                                self.module.extern_libraries.push(lib.clone());
                            }
                        }
                        self.extern_fns.insert(ext.name.clone(), ext.clone());
                    }
                }

                let toplevel_stmts: Vec<Statement> = items.iter().filter_map(|item| match item {
                    TopLevelItem::Statement(statement) => Some(statement.clone()),
                    _ => None,
                }).collect();
                let mut has_main = false;
                for item in items {
                    match item {
                        TopLevelItem::Function(f) => {
                            if f.name == "main" {
                                has_main = true;
                                if !toplevel_stmts.is_empty() {
                                    self.build_toplevel_inner("_aphp_toplevel", &toplevel_stmts);
                                    let mut main = f.clone();
                                    main.body.insert(0, Statement::Expression(Expression::FunctionCall {
                                        name: Box::new(Expression::Variable("_aphp_toplevel".into())),
                                        args: Vec::new(),
                                    }));
                                    self.build_function(&main);
                                    continue;
                                }
                            }
                            self.build_function(f);
                        }
                        TopLevelItem::Class(class_def) => {
                            self.build_class(class_def);
                        }
                        TopLevelItem::Interface(iface_def) => {
                            self.build_interface(iface_def);
                        }
                        TopLevelItem::Trait(trait_def) => {
                            self.trait_defs.insert(trait_def.name.clone(), trait_def.clone());
                        }
                        TopLevelItem::Constant(_) => {}
                        TopLevelItem::Enum(enum_def) => {
                            self.build_enum(enum_def);
                        }
                        TopLevelItem::Statement(_) => {}
                        TopLevelItem::ExternFunction(_) => {
                            // Already registered in the hoisting pre-pass above.
                        }
                    }
                }
                if !toplevel_stmts.is_empty() && !has_main {
                    self.build_toplevel_as_main(&toplevel_stmts);
                }
            }
        }
        std::mem::take(&mut self.module)
    }

    fn stdlib_returns_ptr(name: &str) -> bool {
        matches!(name, "strtolower" | "strtoupper" | "strrev" | "trim" | "str_repeat"
            | "strval" | "substr" | "implode" | "explode"
            | "str_replace" | "array_keys" | "array_values" | "array_reverse"
            | "array_merge" | "array_slice" | "array_unique" | "array_fill"
            | "range" | "array_search")
    }

    fn stdlib_returns_ptr_expr(expr: &Expression) -> bool {
        match expr {
            Expression::FunctionCall { name, .. } => {
                if let Expression::Variable(n) = name.as_ref() {
                    Self::stdlib_returns_ptr(n)
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    fn fresh_var(&mut self, prefix: &str, ty: IrType) -> IrVar {
        let name = format!("{}_{}", prefix, self.var_counter);
        self.var_counter += 1;
        IrVar::new(name, ty)
    }

    fn fresh_label(&mut self, prefix: &str) -> String {
        let label = format!("{}_{}", prefix, self.label_counter);
        self.label_counter += 1;
        label
    }

    fn type_to_ir(&self, ty: &TypeAnnotation) -> IrType {
        match ty {
            TypeAnnotation::Named(name) => match name.as_str() {
                "int" => IrType::I64,
                "float" => IrType::F64,
                "bool" => IrType::PhpValue,
                "string" => IrType::StringValue,
                "array" | "object" => IrType::PhpValue,
                "void" => IrType::Void,
                _ => IrType::PhpValue,
            },
            TypeAnnotation::Void => IrType::Void,
            TypeAnnotation::Never => IrType::Void,
            TypeAnnotation::Nullable(_) => IrType::PhpValue,
            _ => IrType::PhpValue,
        }
    }

    fn normalize_call_args(&self, args: &[Expression], params: &[Parameter]) -> Vec<Expression> {
        let mut expanded = Vec::new();
        for arg in args {
            match arg {
                Expression::UnpackArgument { value } => match value.as_ref() {
                    Expression::ArrayLiteral(elements) => {
                        for element in elements {
                            match &element.key {
                                None | Some(Expression::IntLiteral(_)) => expanded.push(element.value.clone()),
                                Some(Expression::StringLiteral(name)) => expanded.push(Expression::NamedArgument {
                                    name: name.clone(), value: Box::new(element.value.clone()),
                                }),
                                Some(_) => panic!("argument unpack keys must be integer or literal string"),
                            }
                        }
                    }
                    _ => panic!("argument unpack requires a statically known array literal"),
                },
                other => expanded.push(other.clone()),
            }
        }
        let variadic_index = params.iter().position(|p| p.variadic);
        let mut slots: Vec<Option<Expression>> = vec![None; params.len()];
        let mut extras = Vec::new();
        let mut positional_index = 0usize;
        let mut saw_named = false;

        for arg in &expanded {
            if let Expression::NamedArgument { name, value } = arg {
                saw_named = true;
                let idx = params.iter().position(|p| p.name.trim_start_matches('$') == name)
                    .unwrap_or_else(|| panic!("unknown named argument `{name}`"));
                if slots[idx].replace((**value).clone()).is_some() {
                    panic!("argument `{name}` was supplied more than once");
                }
            } else {
                if saw_named {
                    panic!("positional argument cannot follow a named argument");
                }
                while positional_index < params.len() && slots[positional_index].is_some() {
                    positional_index += 1;
                }
                if let Some(variadic) = variadic_index {
                    if positional_index >= variadic {
                        extras.push(arg.clone());
                        continue;
                    }
                }
                if positional_index >= params.len() {
                    panic!("too many positional arguments");
                }
                slots[positional_index] = Some(arg.clone());
                positional_index += 1;
            }
        }

        if let Some(variadic) = variadic_index {
            if slots[variadic].is_none() {
                slots[variadic] = Some(Expression::ArrayLiteral(
                    extras.into_iter().map(|value| ArrayElement { key: None, value }).collect(),
                ));
            } else if !extras.is_empty() {
                panic!("variadic parameter cannot be supplied both by name and position");
            }
        }

        for (idx, param) in params.iter().enumerate() {
            if slots[idx].is_none() {
                slots[idx] = param.default.clone();
            }
            if slots[idx].is_none() && !param.variadic {
                panic!("missing required argument `${}`", param.name.trim_start_matches('$'));
            }
        }
        slots.into_iter().map(|slot| slot.unwrap_or(Expression::ArrayLiteral(Vec::new()))).collect()
    }

    fn build_normalized_call_args(&mut self, args: &[Expression], params: &[Parameter]) -> Vec<IrValue> {
        let normalized = self.normalize_call_args(args, params);
        let mut values = Vec::with_capacity(normalized.len());
        for (arg, param) in normalized.iter().zip(params) {
            if param.by_ref {
                if param.variadic {
                    panic!("by-reference variadic parameters are not supported");
                }
                let slot = if let Expression::Variable(name) = arg {
                    self.allocas.get(name).cloned().unwrap_or_else(|| {
                        panic!("by-reference argument `{name}` has no local variable slot")
                    })
                } else if param.default.is_some() {
                    // An omitted optional reference parameter aliases a temporary
                    // initialized from its default; no caller variable exists.
                    let value = self.build_expression(arg).unwrap_or_else(|| panic!("unable to evaluate default for by-reference parameter `{}`", param.name));
                    let slot = self.fresh_var("byref_default_ptr", IrType::Ptr);
                    self.emit(IrInstruction::Alloca { dest: slot.clone(), ty: IrType::I64 });
                    self.emit(IrInstruction::Store { ptr: slot.clone(), value });
                    slot
                } else {
                    panic!("by-reference argument `${}` must be a local variable", param.name.trim_start_matches('$'));
                };
                values.push(IrValue::Address(slot));
            } else if let Some(value) = self.build_expression(arg) {
                values.push(value);
            }
        }
        values
    }

    fn method_def(&self, class: &str, method: &str) -> Option<FunctionDef> {
        let key = format!("{}::{}", class, method).to_ascii_lowercase();
        if let Some(def) = self.call_defs.get(&key) {
            return Some(def.clone());
        }
        let parent = self.class_defs.get(class)?.extends.as_deref()?;
        self.method_def(parent, method)
    }

    fn build_method_call_args(&mut self, class: &str, method: &str, args: &[Expression]) -> Vec<IrValue> {
        if let Some(def) = self.method_def(class, method) {
            self.build_normalized_call_args(args, &def.params)
        } else {
            args.iter().filter_map(|arg| self.build_expression(arg)).collect()
        }
    }

    fn method_return_ir_type(&self, class: &str, method: &str) -> IrType {
        self.method_def(class, method)
            .and_then(|def| def.return_type.as_ref().map(|ty| self.type_to_ir(ty)))
            .unwrap_or(IrType::PhpValue)
    }

    fn type_to_aphtype(&self, ty: &TypeAnnotation) -> AphpType {
        match ty {
            TypeAnnotation::Named(name) => match name.as_str() {
                "int" => AphpType::Int,
                "float" => AphpType::Float,
                "bool" => AphpType::Bool,
                "string" => AphpType::String,
                "void" => AphpType::Void,
                _ => AphpType::Named(name.clone()),
            },
            TypeAnnotation::Void => AphpType::Void,
            TypeAnnotation::Never => AphpType::Never,
            TypeAnnotation::Nullable(inner) => AphpType::Nullable(Box::new(self.type_to_aphtype(inner))),
            TypeAnnotation::Union(types) => {
                AphpType::Union(types.iter().map(|t| self.type_to_aphtype(t)).collect())
            }
            TypeAnnotation::Intersection(types) => {
                AphpType::Intersection(types.iter().map(|t| self.type_to_aphtype(t)).collect())
            }
            _ => AphpType::Mixed,
        }
    }

    fn start_function(&mut self, name: &str, params: Vec<IrParam>, return_type: IrType, is_exported: bool, required_args: usize) {
        self.current_func = Some(IrFunction {
            name: name.to_string(),
            params,
            return_type,
            basic_blocks: Vec::new(),
            is_exported,
            required_args,
        });
        self.current_bb = Some(IrBasicBlock {
            label: "entry".to_string(),
            instructions: Vec::new(),
            terminator: None,
        });
    }

    fn finish_function(&mut self) {
        if let Some(bb) = self.current_bb.take() {
            if let Some(ref mut func) = self.current_func {
                func.basic_blocks.push(bb);
            }
        }
        if let Some(func) = self.current_func.take() {
            self.module.functions.push(func);
        }
    }

    /// Escape analysis: for each heap-tracking variable, determine if it escapes.
    /// Returns (escaping, local) — two disjoint sets of variable names.
    fn analyze_escapes(&self, stmts: &[Statement]) -> (HashSet<String>, HashSet<String>) {
        let mut escaping = HashSet::new();
        // Heap values now use reference-counted runtime allocations. The old
        // local malloc shortcut made values incompatible with COW arrays and
        // with the common rc_release cleanup path, so keep them rc-managed
        // until lifetime analysis can distinguish ownership precisely.
        let mut local_candidates: HashSet<String> = HashSet::new();
        self.find_escaping_vars(stmts, &mut escaping, &mut local_candidates);
        let local = local_candidates.difference(&escaping).cloned().collect();
        (escaping, local)
    }

    fn find_escaping_vars(&self, stmts: &[Statement], escaping: &mut HashSet<String>, candidates: &mut HashSet<String>) {
        for stmt in stmts {
            match stmt {
                Statement::Return(Some(expr)) => {
                    // The returned value escapes — mark any variable in it as escaping
                    self.mark_returned_as_escaping(expr, escaping);
                }
                Statement::Expression(expr) => {
                    self.find_escaping_in_expr(expr, escaping, candidates);
                }
                Statement::If { condition, then_body, else_body } => {
                    self.find_escaping_in_expr(condition, escaping, candidates);
                    self.find_escaping_vars(then_body, escaping, candidates);
                    if let Some(else_stmts) = else_body {
                        self.find_escaping_vars(else_stmts, escaping, candidates);
                    }
                }
                Statement::While { condition, body } => {
                    self.find_escaping_in_expr(condition, escaping, candidates);
                    self.find_escaping_vars(body, escaping, candidates);
                }
                Statement::DoWhile { condition, body } => {
                    self.find_escaping_vars(body, escaping, candidates);
                    self.find_escaping_in_expr(condition, escaping, candidates);
                }
                Statement::For { init, condition, step, body } => {
                    if let Some(e) = init { self.find_escaping_in_expr(e, escaping, candidates); }
                    if let Some(e) = condition { self.find_escaping_in_expr(e, escaping, candidates); }
                    if let Some(e) = step { self.find_escaping_in_expr(e, escaping, candidates); }
                    self.find_escaping_vars(body, escaping, candidates);
                }
                Statement::Foreach { value: _, body, .. } => {
                    self.find_escaping_vars(body, escaping, candidates);
                }
                Statement::Block(stmts) => {
                    self.find_escaping_vars(stmts, escaping, candidates);
                }
                Statement::Switch { scrutinee, cases } => {
                    self.find_escaping_in_expr(scrutinee, escaping, candidates);
                    for case in cases {
                        self.find_escaping_vars(&case.body, escaping, candidates);
                    }
                }
                _ => {}
            }
        }
    }

    fn find_escaping_in_expr(&self, expr: &Expression, escaping: &mut HashSet<String>, _candidates: &mut HashSet<String>) {
        match expr {
            Expression::Assign { target, value } => {
                // If storing into an object property, the value escapes
                if matches!(target.as_ref(), Expression::PropertyAccess { .. }) {
                    self.find_escaping_in_value(value, escaping);
                }
                self.find_escaping_in_expr(value, escaping, _candidates);
            }
            Expression::MethodCall { object, args, .. } => {
                // Object being called on may escape through the call
                self.find_escaping_in_expr(object, escaping, _candidates);
                for arg in args {
                    self.find_escaping_in_expr(arg, escaping, _candidates);
                }
            }
            Expression::New { args, .. } => {
                for arg in args {
                    self.find_escaping_in_expr(arg, escaping, _candidates);
                }
            }
            Expression::BinaryOp { left, right, .. } => {
                self.find_escaping_in_expr(left, escaping, _candidates);
                self.find_escaping_in_expr(right, escaping, _candidates);
            }
            Expression::Ternary { condition, then_expr, else_expr } => {
                self.find_escaping_in_expr(condition, escaping, _candidates);
                self.find_escaping_in_expr(then_expr, escaping, _candidates);
                self.find_escaping_in_expr(else_expr, escaping, _candidates);
            }
            Expression::UnaryOp { expr, .. } => {
                self.find_escaping_in_expr(expr, escaping, _candidates);
            }
            _ => {}
        }
    }

    fn find_escaping_in_value(&self, expr: &Expression, escaping: &mut HashSet<String>) {
        if let Expression::Variable(name) = expr {
            escaping.insert(name.clone());
        }
    }

    /// When a value is returned, all heap variables reachable from it escape.
    fn mark_returned_as_escaping(&self, expr: &Expression, escaping: &mut HashSet<String>) {
        match expr {
            Expression::Variable(name) => {
                escaping.insert(name.clone());
            }
            Expression::BinaryOp { left, right, .. } => {
                self.mark_returned_as_escaping(left, escaping);
                self.mark_returned_as_escaping(right, escaping);
            }
            Expression::Ternary { condition, then_expr, else_expr } => {
                self.mark_returned_as_escaping(condition, escaping);
                self.mark_returned_as_escaping(then_expr, escaping);
                self.mark_returned_as_escaping(else_expr, escaping);
            }
            Expression::UnaryOp { expr, .. } => {
                self.mark_returned_as_escaping(expr, escaping);
            }
            Expression::ArrayAccess { array, index } => {
                self.mark_returned_as_escaping(array, escaping);
                self.mark_returned_as_escaping(index, escaping);
            }
            Expression::PropertyAccess { object, property: _ } => {
                self.mark_returned_as_escaping(object, escaping);
            }
            _ => {}
        }
    }

    fn emit(&mut self, inst: IrInstruction) {
        if let Some(ref mut bb) = self.current_bb {
            bb.instructions.push(inst);
        }
    }

    fn track_owned_read(&mut self, dest: &IrVar) {
        self.heap_vars.insert(dest.name.clone());
        // These values already carry the retain performed by ArrayGet or
        // ObjectGet. Assignment transfers that owned reference into the local
        // variable instead of retaining a second time.
        self.heap_var_source.insert(dest.name.clone(), "$owned_read".into());
    }

    fn release_owned_read_after_use(&mut self, value: &IrValue) {
        let IrValue::Var(var) = value else { return };
        if self.heap_var_source.get(&var.name).map(String::as_str) == Some("$owned_read") {
            self.heap_vars.remove(&var.name);
            self.heap_var_source.remove(&var.name);
            self.emit(IrInstruction::RcRelease { value: value.clone() });
        }
    }

    fn call_may_return_parameter(&self, name: &str) -> bool {
        fn expression_is_parameter(expr: &Expression, names: &HashSet<String>) -> bool {
            match expr {
                Expression::Variable(name) => names.contains(name),
                _ => false,
            }
        }
        fn statements_return_parameter(stmts: &[Statement], names: &HashSet<String>) -> bool {
            stmts.iter().any(|stmt| match stmt {
                Statement::Return(Some(expr)) => expression_is_parameter(expr, names),
                Statement::If { then_body, else_body, .. } => {
                    statements_return_parameter(then_body, names)
                        || else_body.as_ref().is_some_and(|body| statements_return_parameter(body, names))
                }
                Statement::Block(body)
                | Statement::While { body, .. }
                | Statement::DoWhile { body, .. }
                | Statement::For { body, .. }
                | Statement::Foreach { body, .. } => statements_return_parameter(body, names),
                Statement::Try { body, catches, finally_body } => {
                    statements_return_parameter(body, names)
                        || catches.iter().any(|catch| statements_return_parameter(&catch.body, names))
                        || finally_body.as_ref().is_some_and(|body| statements_return_parameter(body, names))
                }
                Statement::Switch { cases, .. } => cases.iter().any(|case| statements_return_parameter(&case.body, names)),
                _ => false,
            })
        }

        self.call_defs.get(&name.to_ascii_lowercase()).is_some_and(|def| {
            let params = def.params.iter().map(|param| param.name.clone()).collect();
            statements_return_parameter(&def.body, &params)
        })
    }

/// Post-process: mark allocation instructions whose dest is a local (non-escaping) variable.
fn post_process_local_allocs(
    func: &mut IrFunction,
    local: &HashSet<String>,
    heap_var_source: &HashMap<String, String>,
    _local_heap_vars: &HashSet<String>,
) {
    // Build reverse mapping: fresh_var_name → user_var_name
    let mut fresh_to_user: HashMap<String, String> = HashMap::new();
    for (user_var, fresh_var) in heap_var_source {
        fresh_to_user.insert(fresh_var.clone(), user_var.clone());
    }

    // Build set of fresh var names that are local
    let mut local_fresh: HashSet<String> = HashSet::new();
    for (fresh_var, user_var) in &fresh_to_user {
        if local.contains(user_var) {
            local_fresh.insert(fresh_var.clone());
        }
    }

    // Multi-pass: propagate local status through Store/Load/ArraySet
    for _ in 0..3 {
        for bb in &mut func.basic_blocks {
            for inst in &mut bb.instructions {
                match inst {
                    IrInstruction::ArrayCreate { dest, is_local, .. }
                    | IrInstruction::ObjectNew { dest, is_local, .. }
                    | IrInstruction::Concat { dest, is_local, .. } => {
                        if local_fresh.contains(&dest.name) {
                            *is_local = true;
                        }
                    }
                    IrInstruction::ArraySet { dest, array, is_local, .. } => {
                        let array_local = match array {
                            IrValue::Var(v) => local_fresh.contains(&v.name),
                            _ => false,
                        };
                        if array_local {
                            *is_local = true;
                            local_fresh.insert(dest.name.clone());
                        }
                    }
                    IrInstruction::Store { ptr, value } => {
                        if let IrValue::Var(v) = value {
                            if local_fresh.contains(&v.name) {
                                local_fresh.insert(ptr.name.clone());
                            }
                        }
                    }
                    IrInstruction::Load { dest, ptr } => {
                        if local_fresh.contains(&ptr.name) {
                            local_fresh.insert(dest.name.clone());
                        }
                    }
                    IrInstruction::FreeAlloc { value, is_local } => {
                        if let IrValue::Var(v) = value {
                            let base = v.name.strip_suffix("_rc").unwrap_or(&v.name);
                            if local.contains(base) || local_fresh.contains(base) {
                                *is_local = true;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

    fn terminate(&mut self, term: IrTerminator) {
        if let Some(ref mut bb) = self.current_bb {
            bb.terminator = Some(term);
        }
    }

    fn emit_return_with_finally(&mut self, value: IrValue) {
        let contexts = self.finally_stack.clone();
        for index in (0..contexts.len()).rev() {
            self.finally_stack = contexts[..index].to_vec();
            if let Some(previous) = contexts[index].previous_frame.clone() {
                self.emit(IrInstruction::ExceptionPop { previous });
            }
            self.build_block(&contexts[index].body);
            if self.current_bb.as_ref().is_some_and(|bb| bb.terminator.is_some()) {
                break;
            }
        }
        self.finally_stack = contexts;
        if !self.current_bb.as_ref().is_some_and(|bb| bb.terminator.is_some()) {
            self.terminate(IrTerminator::Ret(value));
        }
    }

    fn emit_throw_with_finally(&mut self, value: IrValue) {
        let contexts = self.finally_stack.clone();
        for index in (0..contexts.len()).rev() {
            // While a try body is active its own handler must receive the
            // throw first. A catch body has already popped that frame, so its
            // finally blocks must run before propagation to an outer handler.
            if contexts[index].previous_frame.is_some() {
                continue;
            }
            self.finally_stack = contexts[..index].to_vec();
            self.build_block(&contexts[index].body);
            if self.current_bb.as_ref().is_some_and(|bb| bb.terminator.is_some()) {
                break;
            }
        }
        self.finally_stack = contexts;
        if !self.current_bb.as_ref().is_some_and(|bb| bb.terminator.is_some()) {
            self.emit(IrInstruction::ExceptionThrow { value });
            self.terminate(IrTerminator::Unreachable);
        }
    }

    fn push_bb(&mut self, bb: IrBasicBlock) {
        if let Some(ref mut func) = self.current_func {
            func.basic_blocks.push(bb);
        }
    }

    fn build_toplevel(&mut self, stmts: &[Statement]) {
        self.build_toplevel_inner("_toplevel", stmts);
    }

    fn build_toplevel_as_main(&mut self, stmts: &[Statement]) {
        self.build_toplevel_inner("main", stmts);
    }

    fn build_toplevel_inner(&mut self, name: &str, stmts: &[Statement]) {
        let func = IrFunction {
            name: name.to_string(),
            params: Vec::new(),
            return_type: IrType::I64,
            basic_blocks: Vec::new(),
            is_exported: false,
            required_args: 0,
        };
        self.current_func = Some(func);
        self.current_bb = Some(IrBasicBlock {
            label: "entry".to_string(),
            instructions: Vec::new(),
            terminator: None,
        });

        self.allocas.clear();
        self.param_names.clear();
        self.type_map.clear();
        self.class_vars.clear();
        self.callable_vars.clear();
        self.heap_vars.clear();
        self.local_heap_vars.clear();
        self.heap_var_source.clear();
        // Pre-analyze: determine which heap variables are local BEFORE building the body
        let (_, pre_local) = self.analyze_escapes(stmts);
        self.local_heap_vars = pre_local;
        let mut assigned = HashSet::new();
        self.collect_assigned_vars(stmts, &mut assigned);
        let mut unset_targets = HashSet::new();
        self.collect_unset_target_vars(stmts, &mut unset_targets);
        for name in &assigned {
            let ptr = IrVar::new(&format!("{}_ptr", name), IrType::Ptr);
            self.emit(IrInstruction::Alloca { dest: ptr.clone(), ty: IrType::I64 });
            if unset_targets.contains(name) {
                self.emit(IrInstruction::Store { ptr: ptr.clone(), value: IrValue::Const(IrConst::Null) });
            }
            self.allocas.insert(name.clone(), ptr);
        }

        self.build_block(stmts);

        let has_term = self
            .current_bb
            .as_ref()
            .map_or(false, |bb| bb.terminator.is_some());
        let (escaping, local) = self.analyze_escapes(stmts);
        if !has_term {
            let all_heap: Vec<String> = self.heap_vars.iter().cloned().collect();
            for var_name in &all_heap {
                if let Some(alloca) = self.allocas.get(var_name) {
                    let loaded_var = IrVar::new(&format!("{}_rc", var_name), IrType::Ptr);
                    self.emit(IrInstruction::Load {
                        dest: loaded_var.clone(),
                        ptr: alloca.clone(),
                    });
                    if escaping.contains(var_name) {
                        self.emit(IrInstruction::RcRelease { value: IrValue::Var(loaded_var) });
                    } else if local.contains(var_name) {
                        self.emit(IrInstruction::FreeAlloc { value: IrValue::Var(loaded_var), is_local: true });
                    } else {
                        self.emit(IrInstruction::RcRelease { value: IrValue::Var(loaded_var) });
                    }
                }
            }
            self.terminate(IrTerminator::Ret(IrValue::Const(IrConst::Int(0))));
        }

        // Post-process: mark allocation instructions whose dest is a local variable
        // First flush current_bb into the function so post_process can walk all blocks
        if let Some(bb) = self.current_bb.take() {
            if let Some(ref mut func) = self.current_func {
                func.basic_blocks.push(bb);
            }
        }
        if let Some(ref mut func) = self.current_func {
            let local_set = &local;
            let heap_var_source = &self.heap_var_source;
            Self::post_process_local_allocs(func, local_set, heap_var_source, &self.local_heap_vars);
        }
        // Re-create current_bb so push_bb can work
        self.current_bb = Some(IrBasicBlock {
            label: "exit".to_string(),
            instructions: Vec::new(),
            terminator: None,
        });

        let bb = self.current_bb.take().unwrap();
        self.push_bb(bb);

        let func = self.current_func.take().unwrap();
        self.module.functions.push(func);
    }

    fn build_function(&mut self, func: &FunctionDef) {
        let params: Vec<IrParam> = func
            .params
            .iter()
            .enumerate()
            .map(|(_i, p)| {
                let ir_type = if p.by_ref {
                    IrType::Ptr
                } else if p.variadic {
                    IrType::I64
                } else {
                    p.ty.as_ref().map(|t| self.type_to_ir(t)).unwrap_or(IrType::PhpValue)
                };
                IrParam {
                    name: p.name.clone(),
                    ty: ir_type,
                }
            })
            .collect();

        let return_type = func
            .return_type
            .as_ref()
            .map(|t| self.type_to_ir(t))
            .unwrap_or(IrType::PhpValue);

        self.start_function(&func.name, params, return_type.clone(), func.is_exported,
            func.params.iter().filter(|p| p.default.is_none() && !p.variadic).count());

        // Reset per-function state
        self.allocas.clear();
        self.param_names.clear();
        self.type_map.clear();
        self.callable_vars.clear();
        self.heap_vars.clear();
        self.local_heap_vars.clear();
        self.heap_var_source.clear();
        for p in &func.params {
            self.param_names.insert(p.name.clone());
            if let Some(TypeAnnotation::Named(class)) = &p.ty {
                self.class_vars.insert(p.name.clone(), class.clone());
            }
        }

        // Pre-analyze: determine which heap variables are local BEFORE building the body
        let (_, pre_local) = self.analyze_escapes(&func.body);
        self.local_heap_vars = pre_local;

        // Emit param loads
        for (i, param) in func.params.iter().enumerate() {
            let ir_type = if param.by_ref {
                IrType::Ptr
            } else if param.variadic {
                IrType::I64
            } else {
                param.ty.as_ref().map(|t| self.type_to_ir(t)).unwrap_or(IrType::PhpValue)
            };
            self.type_map.insert(param.name.clone(), if param.by_ref { IrType::I64 } else { ir_type.clone() });
            self.emit(IrInstruction::LoadParam {
                dest: IrVar::new(&param.name, ir_type),
                index: i,
            });
        }

        // Pre-scan: find all variables that get assigned, emit allocas upfront
        let mut assigned = HashSet::new();
        self.collect_assigned_vars(&func.body, &mut assigned);
        let mut unset_targets = HashSet::new();
        self.collect_unset_target_vars(&func.body, &mut unset_targets);
        let mut foreach_values = HashSet::new();
        self.collect_foreach_value_vars(&func.body, &mut foreach_values);
        for name in &assigned {
            if func.params.iter().any(|p| p.by_ref && p.name == *name) {
                continue;
            }
            let ptr = IrVar::new(&format!("{}_ptr", name), IrType::Ptr);
            let ty = self.type_map.get(name).cloned().unwrap_or(IrType::PhpValue);
            self.emit(IrInstruction::Alloca { dest: ptr.clone(), ty });
            if foreach_values.contains(name) || unset_targets.contains(name) {
                // foreach's value variable is not assigned for an empty
                // iterable. Give its stack slot a deterministic null value so
                // function cleanup never reads uninitialized memory; source
                // assignments and parameter stores below still take effect.
                let initial = match self.type_map.get(name) {
                    Some(IrType::F64) => IrConst::Float(0.0),
                    _ => IrConst::Null,
                };
                self.emit(IrInstruction::Store {
                    ptr: ptr.clone(),
                    value: IrValue::Const(initial),
                });
            }
            self.allocas.insert(name.clone(), ptr);
        }
        // Ensure every param has its own alloca so ++/-- and re-assignments work correctly.
        for p in &func.params {
            if p.by_ref {
                self.allocas.insert(p.name.clone(), IrVar::new(&p.name, IrType::Ptr));
                continue;
            }
            if !self.allocas.contains_key(&p.name) {
                let ptr = IrVar::new(&format!("{}_ptr", p.name), IrType::Ptr);
                let ty = self.type_map.get(&p.name).cloned().unwrap_or(IrType::PhpValue);
                self.emit(IrInstruction::Alloca { dest: ptr.clone(), ty });
                self.allocas.insert(p.name.clone(), ptr);
            }
        }
        // Store initial param values into their allocas
        for p in &func.params {
            if p.by_ref { continue; }
            if let Some(ptr) = self.allocas.get(&p.name).cloned() {
                let param_type = self.type_map.get(&p.name).cloned().unwrap_or(IrType::I64);
                let param_val = IrValue::Var(IrVar::new(&p.name, param_type));
                self.emit(IrInstruction::Store { ptr, value: param_val });
            }
        }

        // Emit body
        let return_val = self.build_block(&func.body);

        // Escape analysis: determine which heap vars escape vs stay local
        let (escaping, local) = self.analyze_escapes(&func.body);
        let all_heap: Vec<String> = self.heap_vars.iter().cloned().collect();
        for var_name in &all_heap {
            if let Some(alloca) = self.allocas.get(var_name) {
                let loaded_var = IrVar::new(&format!("{}_rc", var_name), IrType::Ptr);
                self.emit(IrInstruction::Load {
                    dest: loaded_var.clone(),
                    ptr: alloca.clone(),
                });
                if escaping.contains(var_name) {
                    self.emit(IrInstruction::RcRelease { value: IrValue::Var(loaded_var) });
                } else if local.contains(var_name) {
                    self.emit(IrInstruction::FreeAlloc { value: IrValue::Var(loaded_var), is_local: true });
                } else {
                    // Conservative: release
                    self.emit(IrInstruction::RcRelease { value: IrValue::Var(loaded_var) });
                }
            }
        }

        // Add return terminator if the block doesn't have one yet
        let has_terminator = self
            .current_bb
            .as_ref()
            .map_or(false, |bb| bb.terminator.is_some());
        if !has_terminator {
            match return_val {
                Some(val) => self.terminate(IrTerminator::Ret(val)),
                None => {
                    if matches!(return_type, IrType::Void | IrType::PhpValue) {
                        self.terminate(IrTerminator::Ret(IrValue::Const(IrConst::Int(0))));
                    }
                }
            }
        }

        // Post-process: mark allocation instructions whose dest is a local variable
        // First flush current_bb into the function so post_process can walk all blocks
        if let Some(bb) = self.current_bb.take() {
            if let Some(ref mut func) = self.current_func {
                func.basic_blocks.push(bb);
            }
        }
        if let Some(ref mut func) = self.current_func {
            let local_set = &local;
            let heap_var_source = &self.heap_var_source;
            let local_heap = &self.local_heap_vars;
            Self::post_process_local_allocs(func, local_set, heap_var_source, local_heap);
        }
        self.finish_function();
    }

    fn compile_closure(
        &mut self,
        params: &[Parameter],
        return_type: &Option<TypeAnnotation>,
        body: &[Statement],
        captures: &[String],
        capture_refs: &[bool],
    ) -> String {
        let name = format!("__php_closure_{}", self.var_counter);
        self.var_counter += 1;
        let mut all_params = Vec::new();
        for (index, capture) in captures.iter().enumerate() {
            all_params.push(Parameter {
                name: capture.clone(), ty: None, default: None,
                by_ref: capture_refs.get(index).copied().unwrap_or(false), variadic: false,
            });
        }
        all_params.extend_from_slice(params);
        let inferred_return = return_type.clone().or_else(|| {
            body.iter().find_map(|stmt| match stmt {
                Statement::Return(Some(expr)) => Some(self.closure_expr_type(expr)),
                _ => None,
            })
        });
        let def = FunctionDef {
            name: name.clone(), params: all_params, return_type: inferred_return,
            body: body.to_vec(), is_static: true, is_abstract: false,
            visibility: Visibility::Public, has_override_attribute: false, is_exported: false,
        };
        self.call_defs.insert(name.to_ascii_lowercase(), def.clone());

        // Emit the generated function in its own builder context, then resume
        // the enclosing function exactly where closure creation was lowered.
        let saved = (
            self.current_func.take(), self.current_bb.take(), self.allocas.clone(),
            self.param_names.clone(), self.type_map.clone(), self.callable_vars.clone(),
            self.loop_stack.clone(), self.finally_stack.clone(), self.heap_vars.clone(),
            self.local_heap_vars.clone(), self.heap_var_source.clone(), self.class_vars.clone(),
            self.current_class.clone(), self.current_extends.clone(),
        );
        self.build_function(&def);
        self.current_func = saved.0;
        self.current_bb = saved.1;
        self.allocas = saved.2;
        self.param_names = saved.3;
        self.type_map = saved.4;
        self.callable_vars = saved.5;
        self.loop_stack = saved.6;
        self.finally_stack = saved.7;
        self.heap_vars = saved.8;
        self.local_heap_vars = saved.9;
        self.heap_var_source = saved.10;
        self.class_vars = saved.11;
        self.current_class = saved.12;
        self.current_extends = saved.13;
        name
    }

    fn closure_expr_type(&self, expr: &Expression) -> TypeAnnotation {
        match expr {
            Expression::IntLiteral(_) | Expression::BoolLiteral(_) => TypeAnnotation::Named("int".into()),
            Expression::FloatLiteral(_) => TypeAnnotation::Named("float".into()),
            Expression::StringLiteral(_) => TypeAnnotation::Named("string".into()),
            Expression::Variable(name) => match self.type_map.get(name) {
                Some(IrType::F64) => TypeAnnotation::Named("float".into()),
                Some(IrType::Ptr) => TypeAnnotation::Named("string".into()),
                _ => TypeAnnotation::Named("int".into()),
            },
            Expression::BinaryOp { left, .. } => self.closure_expr_type(left),
            Expression::FunctionCall { name, .. } => match name.as_ref() {
                Expression::Variable(function) => self.call_defs.get(&function.to_ascii_lowercase())
                    .and_then(|def| def.return_type.clone()).unwrap_or(TypeAnnotation::Named("int".into())),
                _ => TypeAnnotation::Named("int".into()),
            },
            _ => TypeAnnotation::Named("int".into()),
        }
    }

    fn build_class(&mut self, class_def: &ClassDef) {
        let mut properties = Vec::new();
        let mut method_names = Vec::new();

        // Resolve parent: inherit properties and methods
        if let Some(ref parent_name) = class_def.extends {
            if let Some(parent_class) = self.module.classes.iter().find(|c| c.name == *parent_name) {
                for prop in &parent_class.properties {
                    properties.push(prop.clone());
                }
                for method in &parent_class.methods {
                    method_names.push(method.clone());
                }
            }
        }

        // Process trait use first (before class members)
        for member in &class_def.members {
            if let ClassMember::TraitUse { traits: trait_names, .. } = member {
                for trait_name in trait_names {
                    if let Some(trait_def) = self.trait_defs.get(trait_name).cloned() {
                        for trait_member in &trait_def.members {
                            if let ClassMember::Property(prop) = trait_member {
                                let ty = prop.ty.as_ref()
                                    .map(|t| self.type_to_ir(t))
                                    .unwrap_or(IrType::I64);
                                let prop_name = prop.name.trim_start_matches('$').to_string();
                                if !properties.iter().any(|p| p.name == prop_name) {
                                    properties.push(IrPropertyDef { name: prop_name, ty, is_static: false, static_default: None });
                                }
                            }
                        }
                    }
                }
            }
        }

        // Process this class's members
        for member in &class_def.members {
            match member {
                ClassMember::Property(prop) => {
                    let ty = prop.ty.as_ref()
                        .map(|t| self.type_to_ir(t))
                        .unwrap_or(IrType::I64);
                    let prop_name = prop.name.trim_start_matches('$').to_string();
                    let static_default = if prop.is_static {
                        prop.default.as_ref().and_then(|d| self.constant_ir_value_expr(d, &mut HashSet::new()))
                    } else { None };
                    let def = IrPropertyDef { name: prop_name.clone(), ty, is_static: prop.is_static, static_default };
                    // Override parent property if same name
                    if let Some(existing) = properties.iter_mut().find(|p| p.name == prop_name) {
                        *existing = def;
                    } else {
                        properties.push(def);
                    }
                }
                ClassMember::Method(method) => {
                    let method_name = format!("{}_{}", class_def.name, method.name);
                    // Remove parent method with same name (override)
                    method_names.retain(|m| !m.ends_with(&format!("_{}", method.name)));
                    method_names.push(method_name.clone());

                    // Abstract methods have no body — just register the name
                    if method.is_abstract {
                        continue;
                    }

                    let mut params: Vec<IrParam> = Vec::new();
                    let mut param_offset = 0;
                    if !method.is_static {
                        params.push(IrParam { name: "$this".to_string(), ty: IrType::Ptr });
                    }
                    for p in &method.params {
                        let ir_type = if p.by_ref { IrType::Ptr } else if p.variadic { IrType::I64 } else { p.ty.as_ref()
                            .map(|t| self.type_to_ir(t))
                            .unwrap_or(IrType::I64) };
                        params.push(IrParam { name: p.name.clone(), ty: ir_type });
                    }

                    let return_type = method.return_type.as_ref()
                        .map(|t| self.type_to_ir(t))
                        .unwrap_or(IrType::PhpValue);

                    self.start_function(&method_name, params, return_type.clone(), false,
                        method.params.iter().filter(|p| p.default.is_none() && !p.variadic).count());
                    self.allocas.clear();
                    self.param_names.clear();
                    self.type_map.clear();
                    self.callable_vars.clear();
                    self.class_vars.clear();
                    self.heap_vars.clear();
                    self.current_class = Some(class_def.name.clone());
                    self.current_extends = class_def.extends.clone();

                    if !method.is_static {
                        self.param_names.insert("$this".to_string());
                        self.class_vars.insert("$this".to_string(), class_def.name.clone());
                        self.type_map.insert("$this".to_string(), IrType::Ptr);
                        self.emit(IrInstruction::LoadParam {
                            dest: IrVar::new("$this", IrType::Ptr),
                            index: 0,
                        });
                        param_offset = 1;
                    }

                    for p in &method.params {
                        self.param_names.insert(p.name.clone());
                    }

                    for (i, param) in method.params.iter().enumerate() {
                        let ir_type = if param.by_ref { IrType::Ptr } else { param.ty.as_ref()
                            .map(|t| self.type_to_ir(t))
                            .unwrap_or(IrType::I64) };
                        self.type_map.insert(param.name.clone(), if param.by_ref { IrType::I64 } else { ir_type.clone() });
                        self.emit(IrInstruction::LoadParam {
                            dest: IrVar::new(&param.name, ir_type),
                            index: i + param_offset,
                        });
                    }

                    let mut assigned = HashSet::new();
                    self.collect_assigned_vars(&method.body, &mut assigned);
                    let mut unset_targets = HashSet::new();
                    self.collect_unset_target_vars(&method.body, &mut unset_targets);
                    for name in &assigned {
                        if method.params.iter().any(|p| p.by_ref && p.name == *name) { continue; }
                        let ptr = IrVar::new(&format!("{}_ptr", name), IrType::Ptr);
                        self.emit(IrInstruction::Alloca { dest: ptr.clone(), ty: IrType::I64 });
                        if unset_targets.contains(name) {
                            self.emit(IrInstruction::Store { ptr: ptr.clone(), value: IrValue::Const(IrConst::Null) });
                        }
                        self.allocas.insert(name.clone(), ptr);
                    }
                    for p in &method.params {
                        if p.by_ref {
                            self.allocas.insert(p.name.clone(), IrVar::new(&p.name, IrType::Ptr));
                            continue;
                        }
                        if !self.allocas.contains_key(&p.name) {
                            let ptr = IrVar::new(&format!("{}_ptr", p.name), IrType::Ptr);
                            self.emit(IrInstruction::Alloca { dest: ptr.clone(), ty: IrType::I64 });
                            self.allocas.insert(p.name.clone(), ptr);
                        }
                    }
                    for p in &method.params {
                        if p.by_ref { continue; }
                        if let Some(ptr) = self.allocas.get(&p.name).cloned() {
                            let param_val = IrValue::Var(IrVar::new(&p.name, IrType::I64));
                            self.emit(IrInstruction::Store { ptr, value: param_val });
                        }
                    }

                    let return_val = self.build_block(&method.body);
                    let has_terminator = self.current_bb.as_ref()
                        .map_or(false, |bb| bb.terminator.is_some());
                    if !has_terminator {
                        // Escape analysis: determine which heap vars escape vs stay local
                        let (escaping, local) = self.analyze_escapes(&method.body);
                        let all_heap: Vec<String> = self.heap_vars.iter().cloned().collect();
                        for var_name in &all_heap {
                            if let Some(alloca) = self.allocas.get(var_name) {
                                let loaded_var = IrVar::new(&format!("{}_rc", var_name), IrType::Ptr);
                                self.emit(IrInstruction::Load {
                                    dest: loaded_var.clone(),
                                    ptr: alloca.clone(),
                                });
                                if escaping.contains(var_name) {
                                    self.emit(IrInstruction::RcRelease { value: IrValue::Var(loaded_var) });
                                } else if local.contains(var_name) {
                                    self.emit(IrInstruction::FreeAlloc { value: IrValue::Var(loaded_var), is_local: true });
                                } else {
                                    self.emit(IrInstruction::RcRelease { value: IrValue::Var(loaded_var) });
                                }
                            }
                        }
                        match return_val {
                            Some(val) => self.terminate(IrTerminator::Ret(val)),
                            None => {
                                if matches!(return_type, IrType::Void | IrType::PhpValue) {
                                    self.terminate(IrTerminator::Ret(IrValue::Const(IrConst::Int(0))));
                                }
                            }
                        }
                    }
                    self.finish_function();
                }
                ClassMember::Constant(_) => {}
                ClassMember::TraitUse { traits: trait_names, adaptations } => {
                    for trait_name in trait_names {
                        if let Some(trait_def) = self.trait_defs.get(trait_name).cloned() {
                            for trait_member in &trait_def.members {
                                if let ClassMember::Method(method) = trait_member {
                                    let aliases: Vec<String> = adaptations.iter().filter_map(|adaptation| match adaptation {
                                        TraitAdaptation::Alias { trait_name: Some(source_trait), method: source_method, alias: Some(alias), .. }
                                            if source_trait.eq_ignore_ascii_case(trait_name)
                                                && source_method.eq_ignore_ascii_case(&method.name) => Some(alias.clone()),
                                        TraitAdaptation::Alias { trait_name: None, method: source_method, alias: Some(alias), .. }
                                            if source_method.eq_ignore_ascii_case(&method.name) => Some(alias.clone()),
                                        _ => None,
                                    }).collect();
                                    let excluded = adaptations.iter().any(|adaptation| match adaptation {
                                        TraitAdaptation::InsteadOf { method: name, instead_of, .. } => {
                                            name.eq_ignore_ascii_case(&method.name)
                                                && instead_of.iter().any(|excluded| excluded.eq_ignore_ascii_case(trait_name))
                                        }
                                        _ => false,
                                    });
                                    if excluded && aliases.is_empty() { continue; }
                                    let emitted_name = if excluded { aliases[0].as_str() } else { method.name.as_str() };
                                    let method_name = format!("{}_{}", class_def.name, emitted_name);
                                    if method_names.iter().any(|m| m.ends_with(&format!("_{}", emitted_name))) {
                                        continue;
                                    }
                                    method_names.push(method_name.clone());

                                    let mut params: Vec<IrParam> = vec![
                                        IrParam { name: "$this".to_string(), ty: IrType::Ptr },
                                    ];
                                    for p in &method.params {
                                        let ir_type = if p.by_ref { IrType::Ptr } else if p.variadic { IrType::I64 } else { p.ty.as_ref()
                                            .map(|t| self.type_to_ir(t))
                                            .unwrap_or(IrType::I64) };
                                        params.push(IrParam { name: p.name.clone(), ty: ir_type });
                                    }
                                    let return_type = method.return_type.as_ref()
                                        .map(|t| self.type_to_ir(t))
                                        .unwrap_or(IrType::PhpValue);

                    self.start_function(&method_name, params, return_type.clone(), false,
                        method.params.iter().filter(|p| p.default.is_none() && !p.variadic).count());
                                    self.allocas.clear();
                                    self.param_names.clear();
                                    self.type_map.clear();
                                    self.callable_vars.clear();
                                    self.class_vars.clear();
                                    self.heap_vars.clear();
                                    self.current_class = Some(class_def.name.clone());
                                    self.current_extends = class_def.extends.clone();

                                    self.param_names.insert("$this".to_string());
                                    self.class_vars.insert("$this".to_string(), class_def.name.clone());
                                    self.type_map.insert("$this".to_string(), IrType::Ptr);
                                    for p in &method.params {
                                        self.param_names.insert(p.name.clone());
                                    }

                                    self.emit(IrInstruction::LoadParam {
                                        dest: IrVar::new("$this", IrType::Ptr),
                                        index: 0,
                                    });
                                    for (i, param) in method.params.iter().enumerate() {
                                        let ir_type = if param.by_ref { IrType::Ptr } else { param.ty.as_ref()
                                            .map(|t| self.type_to_ir(t))
                                            .unwrap_or(IrType::I64) };
                                        self.type_map.insert(param.name.clone(), if param.by_ref { IrType::I64 } else { ir_type.clone() });
                                        self.emit(IrInstruction::LoadParam {
                                            dest: IrVar::new(&param.name, ir_type),
                                            index: i + 1,
                                        });
                                    }

                                    let mut assigned = HashSet::new();
                                    self.collect_assigned_vars(&method.body, &mut assigned);
                                    let mut unset_targets = HashSet::new();
                                    self.collect_unset_target_vars(&method.body, &mut unset_targets);
                                    for name in &assigned {
                                        if method.params.iter().any(|p| p.by_ref && p.name == *name) { continue; }
                                        let ptr = IrVar::new(&format!("{}_ptr", name), IrType::Ptr);
                                        self.emit(IrInstruction::Alloca { dest: ptr.clone(), ty: IrType::I64 });
                                        if unset_targets.contains(name) {
                                            self.emit(IrInstruction::Store { ptr: ptr.clone(), value: IrValue::Const(IrConst::Null) });
                                        }
                                        self.allocas.insert(name.clone(), ptr);
                                    }
                                    for p in &method.params {
                                        if p.by_ref {
                                            self.allocas.insert(p.name.clone(), IrVar::new(&p.name, IrType::Ptr));
                                            continue;
                                        }
                                        if let Some(ptr) = self.allocas.get(&p.name).cloned() {
                                            let param_val = IrValue::Var(IrVar::new(&p.name, IrType::I64));
                                            self.emit(IrInstruction::Store { ptr, value: param_val });
                                        }
                                    }

                                    let return_val = self.build_block(&method.body);
                                    let has_terminator = self.current_bb.as_ref()
                                        .map_or(false, |bb| bb.terminator.is_some());
                                    if !has_terminator {
                                        match return_val {
                                            Some(val) => self.terminate(IrTerminator::Ret(val)),
                                            None => {
                                                if matches!(return_type, IrType::Void | IrType::PhpValue) {
                                                    self.terminate(IrTerminator::Ret(IrValue::Const(IrConst::Int(0))));
                                                }
                                            }
                                        }
                                    }
                                    self.finish_function();

                                    // Trait `as` creates an additional method
                                    // forwarding to the same copied body. The
                                    // visibility-only form keeps the original
                                    // name; visibility enforcement is handled
                                    // by semantic validation separately.
                                    for alias in aliases.into_iter().filter(|_| !excluded) {
                                        let alias_fn_name = format!("{}_{}", class_def.name, alias);
                                        if let Some(mut alias_fn) = self.module.functions.iter().find(|f| f.name == method_name).cloned() {
                                            alias_fn.name = alias_fn_name.clone();
                                            self.module.functions.push(alias_fn);
                                            method_names.push(alias_fn_name);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        self.module.classes.push(IrClassDef {
            name: class_def.name.clone(),
            parent: class_def.extends.clone(),
            implements: class_def.implements.clone(),
            properties,
            methods: method_names,
            traits: Vec::new(),
            is_abstract: class_def.is_abstract,
        });
    }

    fn enum_case_backing_value(&mut self, value: &Expression) -> Option<IrValue> {
        match self.constant_ir_value_expr(value, &mut HashSet::new())? {
            IrConst::Int(value) => Some(IrValue::Const(IrConst::Int(value))),
            IrConst::String(id) => Some(IrValue::Const(IrConst::String(id))),
            _ => None,
        }
    }

    fn enum_case_value(&mut self, class: &str, case_index: usize) -> Option<IrValue> {
        let definition = self.enum_defs.get(&class.to_ascii_lowercase())?.clone();
        let case = definition.cases.get(case_index)?.clone();
        let name_id = self.module.global_strings.len();
        self.module.global_strings.push(IrString { id: name_id, value: case.name.clone() });
        let name = IrValue::Const(IrConst::String(name_id));
        let backing_value = match case.value {
            Some(value) => Some(self.enum_case_backing_value(&value)?),
            None => None,
        };
        let dest = self.fresh_var("enum_case", IrType::PhpValue);
        self.emit(IrInstruction::EnumCaseGet {
            dest: dest.clone(), class: definition.name.clone(), case_index: case_index as u64,
            name, backing_value,
        });
        self.class_vars.insert(dest.name.clone(), definition.name);
        Some(IrValue::Var(dest))
    }

    fn build_enum(&mut self, enum_def: &EnumDef) {
        let mut properties = vec![IrPropertyDef {
            name: "name".into(),
            ty: IrType::StringValue,
            is_static: false,
            static_default: None,
        }];
        if enum_def.backed_type.is_some() {
            properties.push(IrPropertyDef {
                name: "value".into(),
                ty: if enum_def.backed_type.as_deref() == Some("string") { IrType::StringValue } else { IrType::I64 },
                is_static: false,
                static_default: None,
            });
        }
        let methods = enum_def.methods.iter().map(|method| format!("{}_{}", enum_def.name, method.name)).collect();
        self.module.classes.push(IrClassDef {
            name: enum_def.name.clone(), parent: None,
            implements: {
                let mut interfaces = enum_def.implements.clone();
                interfaces.push(if enum_def.backed_type.is_some() { "BackedEnum" } else { "UnitEnum" }.into());
                interfaces
            }, properties,
            methods, traits: Vec::new(), is_abstract: false,
        });

        for method in &enum_def.methods {
            let method_name = format!("{}_{}", enum_def.name, method.name);

            let mut params: Vec<IrParam> = Vec::new();
            if !method.is_static {
                params.push(IrParam { name: "$this".into(), ty: IrType::Ptr });
            }
            params.extend(method.params.iter().map(|p| {
                let ir_type = if p.by_ref { IrType::Ptr } else if p.variadic { IrType::I64 } else { p.ty.as_ref()
                    .map(|t| self.type_to_ir(t))
                    .unwrap_or(IrType::I64) };
                IrParam { name: p.name.clone(), ty: ir_type }
            }));

            let return_type = method.return_type.as_ref()
                .map(|t| self.type_to_ir(t))
                .unwrap_or(IrType::PhpValue);

            self.start_function(&method_name, params, return_type.clone(), false,
                method.params.iter().filter(|p| p.default.is_none() && !p.variadic).count());
            self.allocas.clear();
            self.param_names.clear();
            self.type_map.clear();
            self.callable_vars.clear();
            self.heap_vars.clear();
            self.class_vars.clear();
            self.current_class = Some(enum_def.name.clone());
            self.current_extends = None;
            if !method.is_static {
                self.param_names.insert("$this".into());
                self.class_vars.insert("$this".into(), enum_def.name.clone());
                self.type_map.insert("$this".into(), IrType::Ptr);
                self.emit(IrInstruction::LoadParam { dest: IrVar::new("$this", IrType::Ptr), index: 0 });
            }
            for p in &method.params {
                self.param_names.insert(p.name.clone());
            }

            for (i, param) in method.params.iter().enumerate() {
                let ir_type = if param.by_ref { IrType::Ptr } else { param.ty.as_ref()
                    .map(|t| self.type_to_ir(t))
                    .unwrap_or(IrType::I64) };
                self.type_map.insert(param.name.clone(), if param.by_ref { IrType::I64 } else { ir_type.clone() });
                self.emit(IrInstruction::LoadParam {
                    dest: IrVar::new(&param.name, ir_type),
                    index: i + usize::from(!method.is_static),
                });
            }

            let mut assigned = HashSet::new();
            self.collect_assigned_vars(&method.body, &mut assigned);
            let mut unset_targets = HashSet::new();
            self.collect_unset_target_vars(&method.body, &mut unset_targets);
            for name in &assigned {
                if method.params.iter().any(|p| p.by_ref && p.name == *name) { continue; }
                let ptr = IrVar::new(&format!("{}_ptr", name), IrType::Ptr);
                self.emit(IrInstruction::Alloca { dest: ptr.clone(), ty: IrType::I64 });
                if unset_targets.contains(name) {
                    self.emit(IrInstruction::Store { ptr: ptr.clone(), value: IrValue::Const(IrConst::Null) });
                }
                self.allocas.insert(name.clone(), ptr);
            }
            for p in &method.params {
                if p.by_ref {
                    self.allocas.insert(p.name.clone(), IrVar::new(&p.name, IrType::Ptr));
                    continue;
                }
                if let Some(ptr) = self.allocas.get(&p.name).cloned() {
                    let param_val = IrValue::Var(IrVar::new(&p.name, IrType::I64));
                    self.emit(IrInstruction::Store { ptr, value: param_val });
                }
            }

            let return_val = self.build_block(&method.body);
            let has_terminator = self.current_bb.as_ref()
                .map_or(false, |bb| bb.terminator.is_some());
            if !has_terminator {
                let (escaping, local) = self.analyze_escapes(&method.body);
                let all_heap: Vec<String> = self.heap_vars.iter().cloned().collect();
                for var_name in &all_heap {
                    if let Some(alloca) = self.allocas.get(var_name) {
                        let loaded_var = IrVar::new(&format!("{}_rc", var_name), IrType::Ptr);
                        self.emit(IrInstruction::Load {
                            dest: loaded_var.clone(),
                            ptr: alloca.clone(),
                        });
                        if escaping.contains(var_name) {
                            self.emit(IrInstruction::RcRelease { value: IrValue::Var(loaded_var) });
                        } else if local.contains(var_name) {
                            self.emit(IrInstruction::FreeAlloc { value: IrValue::Var(loaded_var), is_local: true });
                        } else {
                            self.emit(IrInstruction::RcRelease { value: IrValue::Var(loaded_var) });
                        }
                    }
                }
                match return_val {
                    Some(val) => self.terminate(IrTerminator::Ret(val)),
                    None => {
                        if matches!(return_type, IrType::Void | IrType::PhpValue) {
                            self.terminate(IrTerminator::Ret(IrValue::Const(IrConst::Int(0))));
                        }
                    }
                }
            }
            self.finish_function();
        }
    }

    fn build_interface(&mut self, iface_def: &InterfaceDef) {
        let mut methods = Vec::new();
        for member in &iface_def.members {
            if let ClassMember::Method(method) = member {
                let params: Vec<IrType> = method.params.iter().map(|p| {
                    p.ty.as_ref().map(|t| self.type_to_ir(t)).unwrap_or(IrType::I64)
                }).collect();
                let return_type = method.return_type.as_ref()
                    .map(|t| self.type_to_ir(t))
                    .unwrap_or(IrType::PhpValue);
                methods.push(IrInterfaceMethod {
                    name: method.name.clone(),
                    params,
                    return_type,
                });
            }
        }
        self.module.interfaces.push(IrInterfaceDef {
            name: iface_def.name.clone(),
            extends: iface_def.extends.clone(),
            methods,
        });
    }

    fn collect_assigned_vars(&self, stmts: &[Statement], out: &mut HashSet<String>) {
        for stmt in stmts {
            match stmt {
                Statement::Expression(expr)
                | Statement::Return(Some(expr))
                | Statement::Throw(expr) => self.collect_expr_assigned_vars(expr, out),
                Statement::Print(exprs) => {
                    for expr in exprs {
                        self.collect_expr_assigned_vars(expr, out);
                    }
                }
                Statement::If { condition, then_body, else_body } => {
                    self.collect_expr_assigned_vars(condition, out);
                    self.collect_assigned_vars(then_body, out);
                    if let Some(else_stmts) = else_body {
                        self.collect_assigned_vars(else_stmts, out);
                    }
                }
                Statement::While { condition, body } => {
                    self.collect_expr_assigned_vars(condition, out);
                    self.collect_assigned_vars(body, out);
                }
                Statement::DoWhile { condition, body } => {
                    self.collect_assigned_vars(body, out);
                    self.collect_expr_assigned_vars(condition, out);
                }
                Statement::For { body, init, condition, step } => {
                    self.collect_assigned_vars(body, out);
                    for expr in [init, condition, step].into_iter().flatten() {
                        self.collect_expr_assigned_vars(expr, out);
                    }
                }
                Statement::Foreach { iterable, value, key, body } => {
                    self.collect_expr_assigned_vars(iterable, out);
                    self.collect_lvalue_vars(value, out);
                    if let Some(key) = key {
                        self.collect_lvalue_vars(key, out);
                    }
                    self.collect_assigned_vars(body, out);
                }
                Statement::Switch { scrutinee, cases } => {
                    self.collect_expr_assigned_vars(scrutinee, out);
                    for case in cases {
                        if let Some(condition) = &case.condition {
                            self.collect_expr_assigned_vars(condition, out);
                        }
                        self.collect_assigned_vars(&case.body, out);
                    }
                }
                Statement::Try { body, catches, finally_body } => {
                    self.collect_assigned_vars(body, out);
                    for catch in catches {
                        if let Some(variable) = &catch.variable {
                            out.insert(variable.clone());
                        }
                        self.collect_assigned_vars(&catch.body, out);
                    }
                    if let Some(finally_body) = finally_body {
                        self.collect_assigned_vars(finally_body, out);
                    }
                }
                Statement::Block(stmts) => self.collect_assigned_vars(stmts, out),
                Statement::Return(None) | Statement::Break(_) | Statement::Continue(_) => {}
                Statement::Label(_) | Statement::Goto(_) => {}
            }
        }
    }

    fn collect_foreach_value_vars(&self, stmts: &[Statement], out: &mut HashSet<String>) {
        for stmt in stmts {
            match stmt {
                Statement::Foreach { value: Expression::Variable(name), body, .. } => {
                    out.insert(name.clone());
                    self.collect_foreach_value_vars(body, out);
                }
                Statement::Foreach { body, .. }
                | Statement::While { body, .. }
                | Statement::DoWhile { body, .. }
                | Statement::Block(body) => self.collect_foreach_value_vars(body, out),
                Statement::For { body, .. } => self.collect_foreach_value_vars(body, out),
                Statement::If { then_body, else_body, .. } => {
                    self.collect_foreach_value_vars(then_body, out);
                    if let Some(else_body) = else_body {
                        self.collect_foreach_value_vars(else_body, out);
                    }
                }
                Statement::Switch { cases, .. } => {
                    for case in cases {
                        self.collect_foreach_value_vars(&case.body, out);
                    }
                }
                Statement::Try { body, catches, finally_body } => {
                    self.collect_foreach_value_vars(body, out);
                    for catch in catches {
                        self.collect_foreach_value_vars(&catch.body, out);
                    }
                    if let Some(finally_body) = finally_body {
                        self.collect_foreach_value_vars(finally_body, out);
                    }
                }
                _ => {}
            }
        }
    }

    fn collect_unset_target_vars(&self, stmts: &[Statement], out: &mut HashSet<String>) {
        for stmt in stmts {
            match stmt {
                Statement::Expression(Expression::FunctionCall { name, args })
                    if matches!(name.as_ref(), Expression::Variable(callee) if callee.trim_start_matches('\\').eq_ignore_ascii_case("unset")) =>
                {
                    for arg in args {
                        if let Expression::Variable(name) = arg { out.insert(name.clone()); }
                    }
                }
                Statement::If { then_body, else_body, .. } => {
                    self.collect_unset_target_vars(then_body, out);
                    if let Some(body) = else_body { self.collect_unset_target_vars(body, out); }
                }
                Statement::While { body, .. }
                | Statement::DoWhile { body, .. }
                | Statement::For { body, .. }
                | Statement::Foreach { body, .. }
                | Statement::Block(body) => self.collect_unset_target_vars(body, out),
                Statement::Switch { cases, .. } => {
                    for case in cases { self.collect_unset_target_vars(&case.body, out); }
                }
                Statement::Try { body, catches, finally_body } => {
                    self.collect_unset_target_vars(body, out);
                    for catch in catches { self.collect_unset_target_vars(&catch.body, out); }
                    if let Some(body) = finally_body { self.collect_unset_target_vars(body, out); }
                }
                _ => {}
            }
        }
    }

    fn collect_lvalue_vars(&self, expr: &Expression, out: &mut HashSet<String>) {
        match expr {
            Expression::Variable(name) => {
                out.insert(name.clone());
            }
            // Array writes can relocate their backing storage, so keep the
            // root array variable in a slot that can be updated afterward.
            Expression::ArrayAccess { array, .. } => self.collect_lvalue_vars(array, out),
            _ => {}
        }
    }

    fn collect_expr_assigned_vars(&self, expr: &Expression, out: &mut HashSet<String>) {
        match expr {
            Expression::Assign { target, value } => {
                self.collect_lvalue_vars(target, out);
                self.collect_expr_assigned_vars(target, out);
                self.collect_expr_assigned_vars(value, out);
            }
            Expression::BinaryOp { left, right, .. } => {
                self.collect_expr_assigned_vars(left, out);
                self.collect_expr_assigned_vars(right, out);
            }
            Expression::UnaryOp { op, expr } => {
                if matches!(op, UnaryOperator::PreInc | UnaryOperator::PreDec | UnaryOperator::PostInc | UnaryOperator::PostDec) {
                    self.collect_lvalue_vars(expr, out);
                }
                self.collect_expr_assigned_vars(expr, out);
            }
            Expression::FunctionCall { name, args } => {
                self.collect_expr_assigned_vars(name, out);
                if matches!(name.as_ref(), Expression::Variable(callee) if callee.trim_start_matches('\\').eq_ignore_ascii_case("unset")) {
                    for arg in args {
                        if let Expression::Variable(name) = arg { out.insert(name.clone()); }
                    }
                }
                for arg in args {
                    self.collect_expr_assigned_vars(arg, out);
                }
            }
            Expression::MethodCall { object, args, .. } => {
                self.collect_expr_assigned_vars(object, out);
                for arg in args {
                    self.collect_expr_assigned_vars(arg, out);
                }
            }
            Expression::PropertyAccess { object, .. } => self.collect_expr_assigned_vars(object, out),
            Expression::New { args, .. } => {
                for arg in args {
                    self.collect_expr_assigned_vars(arg, out);
                }
            }
            Expression::Ternary { condition, then_expr, else_expr } => {
                self.collect_expr_assigned_vars(condition, out);
                self.collect_expr_assigned_vars(then_expr, out);
                self.collect_expr_assigned_vars(else_expr, out);
            }
            Expression::Match { scrutinee, arms } => {
                self.collect_expr_assigned_vars(scrutinee, out);
                for arm in arms {
                    for condition in &arm.conditions {
                        self.collect_expr_assigned_vars(condition, out);
                    }
                    self.collect_expr_assigned_vars(&arm.body, out);
                }
            }
            Expression::Cast { expr, .. }
            | Expression::Reference(expr)
            | Expression::InstanceOf { expr, .. }
            | Expression::NamedArgument { value: expr, .. }
            | Expression::UnpackArgument { value: expr }
            | Expression::FirstClassCallable { target: expr } => self.collect_expr_assigned_vars(expr, out),
            Expression::ArrayAccess { array, index } => {
                self.collect_expr_assigned_vars(array, out);
                self.collect_expr_assigned_vars(index, out);
            }
            Expression::ArrayLiteral(elements) => {
                for element in elements {
                    if let Some(key) = &element.key {
                        self.collect_expr_assigned_vars(key, out);
                    }
                    self.collect_expr_assigned_vars(&element.value, out);
                }
            }
            // Closures have their own local scope and are compiled separately.
            Expression::Closure { .. } | Expression::ArrowFunction { .. }
            | Expression::Variable(_) | Expression::IntLiteral(_)
            | Expression::FloatLiteral(_) | Expression::StringLiteral(_)
            | Expression::BoolLiteral(_) | Expression::NullLiteral => {}
        }
    }

    fn collect_expr_variables(&self, expr: &Expression, out: &mut HashSet<String>) {
        match expr {
            Expression::Variable(name) => { out.insert(name.clone()); }
            Expression::Assign { target, value } => {
                self.collect_expr_variables(target, out);
                self.collect_expr_variables(value, out);
            }
            Expression::BinaryOp { left, right, .. } => {
                self.collect_expr_variables(left, out);
                self.collect_expr_variables(right, out);
            }
            Expression::UnaryOp { expr, .. } | Expression::Cast { expr, .. } | Expression::Reference(expr)
            | Expression::InstanceOf { expr, .. } | Expression::NamedArgument { value: expr, .. }
            | Expression::UnpackArgument { value: expr } | Expression::FirstClassCallable { target: expr } => self.collect_expr_variables(expr, out),
            Expression::FunctionCall { name, args } => {
                self.collect_expr_variables(name, out);
                for arg in args { self.collect_expr_variables(arg, out); }
            }
            Expression::MethodCall { object, args, .. } => {
                self.collect_expr_variables(object, out);
                for arg in args { self.collect_expr_variables(arg, out); }
            }
            Expression::PropertyAccess { object, .. } => self.collect_expr_variables(object, out),
            Expression::New { args, .. } => for arg in args { self.collect_expr_variables(arg, out); },
            Expression::Ternary { condition, then_expr, else_expr } => {
                self.collect_expr_variables(condition, out);
                self.collect_expr_variables(then_expr, out);
                self.collect_expr_variables(else_expr, out);
            }
            Expression::Match { scrutinee, arms } => {
                self.collect_expr_variables(scrutinee, out);
                for arm in arms {
                    for condition in &arm.conditions { self.collect_expr_variables(condition, out); }
                    self.collect_expr_variables(&arm.body, out);
                }
            }
            Expression::ArrayAccess { array, index } => {
                self.collect_expr_variables(array, out);
                self.collect_expr_variables(index, out);
            }
            Expression::ArrayLiteral(elements) => for element in elements {
                if let Some(key) = &element.key { self.collect_expr_variables(key, out); }
                self.collect_expr_variables(&element.value, out);
            },
            Expression::ArrowFunction { .. } | Expression::Closure { .. } | Expression::IntLiteral(_)
            | Expression::FloatLiteral(_) | Expression::StringLiteral(_) | Expression::BoolLiteral(_)
            | Expression::NullLiteral => {}
        }
    }

    fn build_block(&mut self, stmts: &[Statement]) -> Option<IrValue> {
        let mut last_val = None;
        for stmt in stmts {
            let previous_terminated = self.current_bb.as_ref().is_some_and(|bb| bb.terminator.is_some());
            if previous_terminated && !matches!(stmt, Statement::Label(_)) {
                continue;
            }
            last_val = self.build_statement(stmt);
        }
        last_val
    }

    fn build_statement(&mut self, stmt: &Statement) -> Option<IrValue> {
        match stmt {
            Statement::Expression(expr) => {
                self.build_expression(expr);
                None
            }
            Statement::Return(Some(expr)) => {
                let val = self.build_expression(expr);
                let has_terminator = self
                    .current_bb
                    .as_ref()
                    .map_or(false, |bb| bb.terminator.is_some());
                if !has_terminator {
                    if let Some(v) = val {
                        self.emit_return_with_finally(v);
                    }
                }
                None
            }
            Statement::Return(None) => {
                let has_terminator = self
                    .current_bb
                    .as_ref()
                    .map_or(false, |bb| bb.terminator.is_some());
                if !has_terminator {
                    self.emit_return_with_finally(IrValue::Const(IrConst::Int(0)));
                }
                None
            }
            Statement::If {
                condition,
                then_body,
                else_body,
            } => {
                let cond_val = self.build_expression(condition);
                let cond = cond_val?;

                let then_label = self.fresh_label("if_then");
                let merge_label = self.fresh_label("if_merge");

                let false_label = if else_body.is_some() {
                    self.fresh_label("if_else")
                } else {
                    merge_label.clone()
                };

                self.terminate(IrTerminator::Branch {
                    condition: cond,
                    true_block: then_label.clone(),
                    false_block: false_label.clone(),
                });

                // Save the condition block
                let cond_bb = self.current_bb.take().unwrap();
                self.push_bb(cond_bb);

                // Then block
                self.current_bb = Some(IrBasicBlock {
                    label: then_label,
                    instructions: Vec::new(),
                    terminator: None,
                });
                self.build_block(then_body);
                let has_term_then = self
                    .current_bb
                    .as_ref()
                    .map_or(false, |bb| bb.terminator.is_some());
                if !has_term_then {
                    self.terminate(IrTerminator::Jump(merge_label.clone()));
                }
                let then_bb = self.current_bb.take().unwrap();
                self.push_bb(then_bb);

                // Else block (only if there is one)
                if let Some(else_stmts) = else_body {
                    self.current_bb = Some(IrBasicBlock {
                        label: false_label,
                        instructions: Vec::new(),
                        terminator: None,
                    });
                    self.build_block(else_stmts);
                    let has_term_else = self
                        .current_bb
                        .as_ref()
                        .map_or(false, |bb| bb.terminator.is_some());
                    if !has_term_else {
                        self.terminate(IrTerminator::Jump(merge_label.clone()));
                    }
                    let else_bb = self.current_bb.take().unwrap();
                    self.push_bb(else_bb);
                }

                // Merge block
                self.current_bb = Some(IrBasicBlock {
                    label: merge_label,
                    instructions: Vec::new(),
                    terminator: None,
                });

                None
            }
            Statement::While { condition, body } => {
        let loop_label = self.fresh_label("while_loop");
        let body_label = self.fresh_label("while_body");
        let end_label = self.fresh_label("while_end");

        self.loop_stack.push(LoopContext {
            end_label: end_label.clone(),
            continue_label: loop_label.clone(),
        });

        // Jump to condition check
        self.terminate(IrTerminator::Jump(loop_label.clone()));
                let cond_bb = self.current_bb.take().unwrap();
                self.push_bb(cond_bb);

                // Condition block
                self.current_bb = Some(IrBasicBlock {
                    label: loop_label.clone(),
                    instructions: Vec::new(),
                    terminator: None,
                });
                let cond_val = self.build_expression(condition);
                if let Some(cond) = cond_val {
                    self.terminate(IrTerminator::Branch {
                        condition: cond,
                        true_block: body_label.clone(),
                        false_block: end_label.clone(),
                    });
                }
                let cond_bb = self.current_bb.take().unwrap();
                self.push_bb(cond_bb);

                // Body block
                self.current_bb = Some(IrBasicBlock {
                    label: body_label.clone(),
                    instructions: Vec::new(),
                    terminator: None,
                });
                self.build_block(body);
                let has_term = self
                    .current_bb
                    .as_ref()
                    .map_or(false, |bb| bb.terminator.is_some());
                if !has_term {
                    self.terminate(IrTerminator::Jump(loop_label));
                }
                let body_bb = self.current_bb.take().unwrap();
                self.push_bb(body_bb);

                self.loop_stack.pop();

                // End block
                self.current_bb = Some(IrBasicBlock {
                    label: end_label,
                    instructions: Vec::new(),
                    terminator: None,
                });

                None
            }
            Statement::DoWhile { body, condition } => {
                let body_label = self.fresh_label("do_while_body");
                let condition_label = self.fresh_label("do_while_condition");
                let end_label = self.fresh_label("do_while_end");

                self.loop_stack.push(LoopContext {
                    end_label: end_label.clone(),
                    continue_label: condition_label.clone(),
                });
                self.terminate(IrTerminator::Jump(body_label.clone()));
                let entry_bb = self.current_bb.take().unwrap();
                self.push_bb(entry_bb);

                self.current_bb = Some(IrBasicBlock {
                    label: body_label.clone(),
                    instructions: Vec::new(),
                    terminator: None,
                });
                self.build_block(body);
                let has_term = self.current_bb.as_ref().is_some_and(|bb| bb.terminator.is_some());
                if !has_term {
                    self.terminate(IrTerminator::Jump(condition_label.clone()));
                }
                let body_bb = self.current_bb.take().unwrap();
                self.push_bb(body_bb);

                self.current_bb = Some(IrBasicBlock {
                    label: condition_label,
                    instructions: Vec::new(),
                    terminator: None,
                });
                let cond = self.build_expression(condition);
                if let Some(cond) = cond {
                    self.terminate(IrTerminator::Branch {
                        condition: cond,
                        true_block: body_label,
                        false_block: end_label.clone(),
                    });
                }
                let cond_bb = self.current_bb.take().unwrap();
                self.push_bb(cond_bb);
                self.loop_stack.pop();

                self.current_bb = Some(IrBasicBlock {
                    label: end_label,
                    instructions: Vec::new(),
                    terminator: None,
                });
                None
            }
            Statement::For { init, condition, step, body } => {
                let loop_label = self.fresh_label("for_loop");
                let body_label = self.fresh_label("for_body");
                let step_label = self.fresh_label("for_step");
                let end_label = self.fresh_label("for_end");

                if let Some(init_expr) = init {
                    self.build_expression(init_expr);
                }

                self.loop_stack.push(LoopContext {
                    end_label: end_label.clone(),
                    continue_label: step_label.clone(),
                });

                self.terminate(IrTerminator::Jump(loop_label.clone()));
                let init_bb = self.current_bb.take().unwrap();
                self.push_bb(init_bb);

                self.current_bb = Some(IrBasicBlock {
                    label: loop_label.clone(),
                    instructions: Vec::new(),
                    terminator: None,
                });
                if let Some(cond_expr) = condition {
                    let cond_val = self.build_expression(cond_expr);
                    if let Some(cond) = cond_val {
                        self.terminate(IrTerminator::Branch {
                            condition: cond,
                            true_block: body_label.clone(),
                            false_block: end_label.clone(),
                        });
                    } else {
                        self.terminate(IrTerminator::Jump(body_label.clone()));
                    }
                } else {
                    self.terminate(IrTerminator::Jump(body_label.clone()));
                }
                let cond_bb = self.current_bb.take().unwrap();
                self.push_bb(cond_bb);

                self.current_bb = Some(IrBasicBlock {
                    label: body_label,
                    instructions: Vec::new(),
                    terminator: None,
                });
                self.build_block(body);
                let has_term = self
                    .current_bb
                    .as_ref()
                    .map_or(false, |bb| bb.terminator.is_some());
                if !has_term {
                    self.terminate(IrTerminator::Jump(step_label.clone()));
                }
                let body_bb = self.current_bb.take().unwrap();
                self.push_bb(body_bb);

                self.loop_stack.pop();

                if let Some(step_expr) = step {
                    self.current_bb = Some(IrBasicBlock {
                        label: step_label,
                        instructions: Vec::new(),
                        terminator: None,
                    });
                    self.build_expression(step_expr);
                    self.terminate(IrTerminator::Jump(loop_label));
                    let step_bb = self.current_bb.take().unwrap();
                    self.push_bb(step_bb);
                }

                self.current_bb = Some(IrBasicBlock {
                    label: end_label,
                    instructions: Vec::new(),
                    terminator: None,
                });

                None
            }
            Statement::Block(stmts) => self.build_block(stmts),
            Statement::Throw(expr) => {
                if let Some(value) = self.build_expression(expr) {
                    self.emit_throw_with_finally(value);
                }
                None
            }
            Statement::Try { body, catches, finally_body } => {
                let frame = self.fresh_var("exception_frame", IrType::Ptr);
                let previous = self.fresh_var("previous_exception_frame", IrType::Ptr);
                self.emit(IrInstruction::ExceptionFrame { frame: frame.clone(), previous: previous.clone() });
                let jump_result = self.fresh_var("setjmp_result", IrType::I64);
                self.emit(IrInstruction::ExceptionSetjmp { dest: jump_result.clone(), frame });

                let try_label = self.fresh_label("try_body");
                let catch_dispatch = self.fresh_label("try_catch_dispatch");
                let unmatched_label = self.fresh_label("try_unmatched");
                let end_label = self.fresh_label("try_end");
                self.terminate(IrTerminator::Branch {
                    condition: IrValue::Var(jump_result),
                    true_block: catch_dispatch.clone(),
                    false_block: try_label.clone(),
                });
                let dispatch = self.current_bb.take().unwrap();
                self.push_bb(dispatch);

                self.current_bb = Some(IrBasicBlock { label: try_label, instructions: Vec::new(), terminator: None });
                if let Some(finally) = finally_body {
                    self.finally_stack.push(FinallyContext { previous_frame: Some(previous.clone()), body: finally.clone() });
                }
                self.build_block(body);
                if finally_body.is_some() { self.finally_stack.pop(); }
                if !self.current_bb.as_ref().map_or(false, |bb| bb.terminator.is_some()) {
                    self.emit(IrInstruction::ExceptionPop { previous: previous.clone() });
                    if let Some(finally) = finally_body {
                        self.build_block(finally);
                    }
                    if !self.current_bb.as_ref().map_or(false, |bb| bb.terminator.is_some()) {
                        self.terminate(IrTerminator::Jump(end_label.clone()));
                    }
                }
                let try_bb = self.current_bb.take().unwrap();
                self.push_bb(try_bb);

                self.current_bb = Some(IrBasicBlock { label: catch_dispatch, instructions: Vec::new(), terminator: None });
                self.emit(IrInstruction::ExceptionPop { previous: previous.clone() });
                let exception = self.fresh_var("caught_exception", IrType::I64);
                self.emit(IrInstruction::ExceptionCurrent { dest: exception.clone() });
                for (index, catch) in catches.iter().enumerate() {
                    let catch_body_label = self.fresh_label("catch_body");
                    let next_label = if index + 1 == catches.len() { unmatched_label.clone() } else { self.fresh_label("catch_next") };
                    let matched = self.fresh_var("exception_matches", IrType::I64);
                    self.emit(IrInstruction::ExceptionMatches {
                        dest: matched.clone(),
                        exception: IrValue::Var(exception.clone()),
                        types: catch.types.clone(),
                    });
                    self.terminate(IrTerminator::Branch {
                        condition: IrValue::Var(matched),
                        true_block: catch_body_label.clone(),
                        false_block: next_label.clone(),
                    });
                    let check_bb = self.current_bb.take().unwrap();
                    self.push_bb(check_bb);

                    self.current_bb = Some(IrBasicBlock { label: catch_body_label, instructions: Vec::new(), terminator: None });
                    if let Some(variable) = &catch.variable {
                        if let Some(slot) = self.allocas.get(variable).cloned() {
                            self.emit(IrInstruction::Store { ptr: slot, value: IrValue::Var(exception.clone()) });
                        }
                    }
                    if let Some(finally) = finally_body {
                        self.finally_stack.push(FinallyContext { previous_frame: None, body: finally.clone() });
                    }
                    self.build_block(&catch.body);
                    if finally_body.is_some() { self.finally_stack.pop(); }
                    if !self.current_bb.as_ref().map_or(false, |bb| bb.terminator.is_some()) {
                        if let Some(finally) = finally_body {
                            self.build_block(finally);
                        }
                        if !self.current_bb.as_ref().map_or(false, |bb| bb.terminator.is_some()) {
                            self.terminate(IrTerminator::Jump(end_label.clone()));
                        }
                    }
                    let body_bb = self.current_bb.take().unwrap();
                    self.push_bb(body_bb);
                    self.current_bb = Some(IrBasicBlock { label: next_label, instructions: Vec::new(), terminator: None });
                }
                if let Some(finally) = finally_body {
                    self.build_block(finally);
                }
                if !self.current_bb.as_ref().map_or(false, |bb| bb.terminator.is_some()) {
                    self.emit(IrInstruction::ExceptionThrow { value: IrValue::Var(exception) });
                    self.terminate(IrTerminator::Unreachable);
                }
                let unmatched_bb = self.current_bb.take().unwrap();
                self.push_bb(unmatched_bb);
                self.current_bb = Some(IrBasicBlock { label: end_label, instructions: Vec::new(), terminator: None });
                None
            }
            Statement::Break(level) => {
                let level = level.unwrap_or(1) as usize;
                if let Some(ctx) = self.loop_stack.iter().rev().nth(level.saturating_sub(1)) {
                    let target = ctx.end_label.clone();
                    self.terminate(IrTerminator::Jump(target));
                }
                None
            }
            Statement::Continue(level) => {
                let level = level.unwrap_or(1) as usize;
                if let Some(ctx) = self.loop_stack.iter().rev().nth(level.saturating_sub(1)) {
                    let target = ctx.continue_label.clone();
                    self.terminate(IrTerminator::Jump(target));
                }
                None
            }
            Statement::Goto(label) => {
                self.terminate(IrTerminator::Jump(format!("php_label_{label}")));
                None
            }
            Statement::Label(label) => {
                let target = format!("php_label_{label}");
                if !self.current_bb.as_ref().is_some_and(|bb| bb.terminator.is_some()) {
                    self.terminate(IrTerminator::Jump(target.clone()));
                }
                let previous = self.current_bb.take().unwrap();
                self.push_bb(previous);
                self.current_bb = Some(IrBasicBlock {
                    label: target,
                    instructions: Vec::new(),
                    terminator: None,
                });
                None
            }
            Statement::Print(args) => {
                for arg in args {
                    if let Some(val) = self.build_expression(arg) {
                        if Self::stdlib_returns_ptr_expr(arg) {
                            self.emit(IrInstruction::PrintStr { value: val.clone() });
                        } else {
                            self.emit(IrInstruction::Print { values: vec![val.clone()] });
                        }
                        self.release_owned_read_after_use(&val);
                    }
                }
                None
            }
                                                                        Statement::Switch { scrutinee, cases } => {
                let scrut_val = self.build_expression(scrutinee)?;
                let end_label = self.fresh_label("switch_end");

                // Push loop context so break jumps to switch_end
                self.loop_stack.push(LoopContext {
                    end_label: end_label.clone(),
                    continue_label: end_label.clone(),
                });

                let case_conditions: Vec<Option<Expression>> = cases.iter()
                    .map(|c| c.condition.clone())
                    .collect();
                let case_bodies: Vec<Vec<Statement>> = cases.iter()
                    .map(|c| c.body.clone())
                    .collect();
                let default_idx = case_conditions.iter().position(|c| c.is_none());

                // Pre-compute all labels
                let body_labels: Vec<String> = (0..cases.len())
                    .map(|i| self.fresh_label(&format!("sw_body{}", i)))
                    .collect();
                let check_labels: Vec<String> = (0..cases.len())
                    .map(|i| self.fresh_label(&format!("sw_chk{}", i)))
                    .collect();
                let default_body_label = default_idx.map(|_| self.fresh_label("sw_defbody"));

                // Entry terminates with jump to first check
                self.terminate(IrTerminator::Jump(check_labels[0].clone()));
                let entry_bb = self.current_bb.take().unwrap();
                self.push_bb(entry_bb);

                // Emit check + body for each non-default case
                for i in 0..cases.len() {
                    if default_idx == Some(i) { continue; }

                    // Find next check (for condition miss) or default body or end
                    let next_check = {
                        let mut found = None;
                        for j in (i + 1)..cases.len() {
                            if default_idx != Some(j) {
                                found = Some(check_labels[j].clone());
                                break;
                            }
                        }
                        if let Some(lbl) = found {
                            lbl
                        } else if let Some(ref dl) = default_body_label {
                            dl.clone()
                        } else {
                            end_label.clone()
                        }
                    };

                    self.current_bb = Some(IrBasicBlock {
                        label: check_labels[i].clone(),
                        instructions: Vec::new(), terminator: None,
                    });
                    let case_val = self.build_expression(case_conditions[i].as_ref().unwrap());
                    if let (Some(s), Some(cv)) = (Some(scrut_val.clone()), case_val) {
                        let cmp = self.fresh_var("sw_cmp", IrType::I1);
                        self.emit(IrInstruction::Eq {
                            dest: cmp.clone(), a: s, b: cv,
                        });
                        self.terminate(IrTerminator::Branch {
                            condition: IrValue::Var(cmp),
                            true_block: body_labels[i].clone(),
                            false_block: next_check,
                        });
                    }
                    let bb = self.current_bb.take().unwrap();
                    self.push_bb(bb);

                    // Body block: fallthrough to next body (not end)
                    self.current_bb = Some(IrBasicBlock {
                        label: body_labels[i].clone(),
                        instructions: Vec::new(), terminator: None,
                    });
                    self.build_block(&case_bodies[i]);
                    if !self.current_bb.as_ref().map_or(false, |bb| bb.terminator.is_some()) {
                        // Fallthrough: jump to next body, default body, or end
                        let next_body = {
                            let mut found = None;
                            for j in (i + 1)..cases.len() {
                                if default_idx == Some(j) {
                                    // Next case is default — jump to default body
                                    if let Some(ref dl) = default_body_label {
                                        found = Some(dl.clone());
                                    } else {
                                        found = Some(end_label.clone());
                                    }
                                } else {
                                    found = Some(body_labels[j].clone());
                                }
                                break;
                            }
                            if let Some(lbl) = found {
                                lbl
                            } else if let Some(ref dl) = default_body_label {
                                dl.clone()
                            } else {
                                end_label.clone()
                            }
                        };
                        self.terminate(IrTerminator::Jump(next_body));
                    }
                    let bb = self.current_bb.take().unwrap();
                    self.push_bb(bb);
                }

                // Emit default body (after all non-default bodies for fallthrough chain)
                if let Some(di) = default_idx {
                    self.current_bb = Some(IrBasicBlock {
                        label: default_body_label.clone().unwrap(),
                        instructions: Vec::new(), terminator: None,
                    });
                    self.build_block(&case_bodies[di]);
                    if !self.current_bb.as_ref().map_or(false, |bb| bb.terminator.is_some()) {
                        // Default body falls through to next case after it, or end
                        let next_after_default = {
                            let mut found = None;
                            for j in (di + 1)..cases.len() {
                                found = Some(body_labels[j].clone());
                                break;
                            }
                            if let Some(lbl) = found {
                                lbl
                            } else {
                                end_label.clone()
                            }
                        };
                        self.terminate(IrTerminator::Jump(next_after_default));
                    }
                    let bb = self.current_bb.take().unwrap();
                    self.push_bb(bb);
                }

                self.loop_stack.pop();

                self.current_bb = Some(IrBasicBlock {
                    label: end_label, instructions: Vec::new(), terminator: None,
                });
                None
            }
            Statement::Foreach { iterable, value, key, body } => {
                let arr_val = self.build_expression(iterable)?;

                // Get length (arr_val is already in SSA from the expression builder)
                let len_dest = self.fresh_var("len", IrType::I64);
                self.emit(IrInstruction::ArrayLen { dest: len_dest.clone(), array: arr_val.clone() });

                // Init index = 0
                let idx_ptr = self.fresh_var("idx_ptr", IrType::I64);
                self.emit(IrInstruction::Alloca { dest: idx_ptr.clone(), ty: IrType::I64 });
                self.emit(IrInstruction::Store { ptr: idx_ptr.clone(), value: IrValue::Const(IrConst::Int(0)) });

                let loop_label = self.fresh_label("foreach_loop");
                let body_label = self.fresh_label("foreach_body");
                let step_label = self.fresh_label("foreach_step");
                let end_label = self.fresh_label("foreach_end");

                self.loop_stack.push(LoopContext {
                    end_label: end_label.clone(),
                    continue_label: step_label.clone(),
                });

                // Jump to condition
                self.terminate(IrTerminator::Jump(loop_label.clone()));
                let prev_bb = self.current_bb.take().unwrap();
                self.push_bb(prev_bb);

                // Condition: $idx < $len
                self.current_bb = Some(IrBasicBlock {
                    label: loop_label.clone(),
                    instructions: Vec::new(), terminator: None,
                });
                let idx_load = self.fresh_var("idx_ld", IrType::I64);
                self.emit(IrInstruction::Load { dest: idx_load.clone(), ptr: idx_ptr.clone() });
                let idx_val = IrValue::Var(idx_load);
                let len_val = IrValue::Var(len_dest);
                let cmp_dest = self.fresh_var("cmp", IrType::I1);
                self.emit(IrInstruction::Lt { dest: cmp_dest.clone(), a: idx_val.clone(), b: len_val });
                self.terminate(IrTerminator::Branch {
                    condition: IrValue::Var(cmp_dest),
                    true_block: body_label.clone(),
                    false_block: end_label.clone(),
                });
                let cond_bb = self.current_bb.take().unwrap();
                self.push_bb(cond_bb);

                // Body block
                self.current_bb = Some(IrBasicBlock {
                    label: body_label.clone(),
                    instructions: Vec::new(), terminator: None,
                });

                // Load current index for body use
                let idx_body = self.fresh_var("idx_bd", IrType::I64);
                self.emit(IrInstruction::Load { dest: idx_body.clone(), ptr: idx_ptr.clone() });

                // $value = array_get(arr, $idx) — arr_val is in SSA, works across blocks
                let elem_dest = self.fresh_var("elem", IrType::I64);
                self.emit(IrInstruction::ArrayGet { dest: elem_dest.clone(), array: arr_val.clone(), index: IrValue::Var(idx_body.clone()), retain_array_value: false });

                // Assign to value variable
                if let Expression::Variable(val_name) = value {
                    if let Some(ptr) = self.allocas.get(val_name).cloned() {
                        // The first pass through the loop has no previous
                        // foreach value. On later passes, release the value
                        // currently held by the loop variable before replacing
                        // its owned reference with this iteration's read.
                        let zero = IrValue::Const(IrConst::Int(0));
                        let has_previous = self.fresh_var("foreach_has_previous", IrType::I1);
                        self.emit(IrInstruction::Lt {
                            dest: has_previous.clone(),
                            a: zero,
                            b: IrValue::Var(idx_body.clone()),
                        });
                        let release_label = self.fresh_label("foreach_release_previous");
                        let store_label = self.fresh_label("foreach_store_value");
                        self.terminate(IrTerminator::Branch {
                            condition: IrValue::Var(has_previous),
                            true_block: release_label.clone(),
                            false_block: store_label.clone(),
                        });
                        let previous_block = self.current_bb.take().unwrap();
                        self.push_bb(previous_block);

                        self.current_bb = Some(IrBasicBlock {
                            label: release_label,
                            instructions: Vec::new(),
                            terminator: None,
                        });
                        let previous = self.fresh_var("foreach_previous_value", IrType::I64);
                        self.emit(IrInstruction::Load { dest: previous.clone(), ptr: ptr.clone() });
                        self.emit(IrInstruction::RcRelease { value: IrValue::Var(previous) });
                        self.terminate(IrTerminator::Jump(store_label.clone()));
                        let release_block = self.current_bb.take().unwrap();
                        self.push_bb(release_block);

                        self.current_bb = Some(IrBasicBlock {
                            label: store_label,
                            instructions: Vec::new(),
                            terminator: None,
                        });
                        self.emit(IrInstruction::Store { ptr, value: IrValue::Var(elem_dest) });
                        // The foreach variable owns the retained read result
                        // and needs release at function exit.
                        self.heap_vars.insert(val_name.clone());
                    }
                }

                // Assign key if present
                if let Some(key_expr) = key {
                    if let Expression::Variable(key_name) = key_expr {
                        if let Some(ptr) = self.allocas.get(key_name).cloned() {
                            self.emit(IrInstruction::Store { ptr, value: IrValue::Var(idx_body) });
                        }
                    }
                }

                // Build body
                self.build_block(body);
                if !self.current_bb.as_ref().map_or(false, |bb| bb.terminator.is_some()) {
                    self.terminate(IrTerminator::Jump(step_label.clone()));
                }
                let body_bb = self.current_bb.take().unwrap();
                self.push_bb(body_bb);

                self.loop_stack.pop();

                // Step block: $idx = $idx + 1
                self.current_bb = Some(IrBasicBlock {
                    label: step_label,
                    instructions: Vec::new(), terminator: None,
                });
                let idx_step = self.fresh_var("idx_st", IrType::I64);
                self.emit(IrInstruction::Load { dest: idx_step.clone(), ptr: idx_ptr.clone() });
                let one = self.fresh_var("one", IrType::I64);
                self.emit(IrInstruction::Const { dest: one.clone(), value: IrConst::Int(1) });
                let new_idx = self.fresh_var("idx_next", IrType::I64);
                self.emit(IrInstruction::Add { dest: new_idx.clone(), a: IrValue::Var(idx_step), b: IrValue::Var(one) });
                self.emit(IrInstruction::Store { ptr: idx_ptr, value: IrValue::Var(new_idx) });
                self.terminate(IrTerminator::Jump(loop_label.clone()));
                let step_bb = self.current_bb.take().unwrap();
                self.push_bb(step_bb);

                // End block
                self.current_bb = Some(IrBasicBlock {
                    label: end_label,
                    instructions: Vec::new(), terminator: None,
                });

                None
            }
            _ => None,
        }
    }

    fn emit_inc_dec_value(&mut self, old: &IrValue, is_inc: bool) -> IrValue {
        let dest = self.fresh_var(if is_inc { "inc" } else { "dec" }, ir_value_type(old));
        let one = IrValue::Const(IrConst::Int(1));
        if is_inc {
            self.emit(IrInstruction::Add { dest: dest.clone(), a: old.clone(), b: one });
        } else {
            self.emit(IrInstruction::Sub { dest: dest.clone(), a: old.clone(), b: one });
        }
        IrValue::Var(dest)
    }

    fn static_property_class(&self, object: &Expression) -> Option<String> {
        match object {
            Expression::Variable(name) if !name.starts_with('$') => Some(if name == "self" || name == "$self" {
                self.current_class.clone().unwrap_or_else(|| name.clone())
            } else {
                name.clone()
            }),
            _ => None,
        }
    }

    fn build_array_container(&mut self, expr: &Expression) -> Option<(IrValue, Vec<ArrayWriteback>)> {
        match expr {
            Expression::Variable(name) => {
                let value = self.build_expression(expr)?;
                let writebacks = self.allocas.get(name).cloned()
                    .map(ArrayWriteback::Local)
                    .into_iter()
                    .collect();
                Some((value, writebacks))
            }
            Expression::PropertyAccess { object, property } => {
                if let Some(class) = self.static_property_class(object) {
                    let value = self.build_expression(expr)?;
                    Some((value, vec![ArrayWriteback::StaticProperty {
                        class,
                        property: property.clone(),
                    }]))
                } else {
                    let object_value = self.build_expression(object)?;
                    let class = self.infer_class_name(object);
                    let value = self.fresh_var("incdec_array_prop", IrType::I64);
                    self.emit(IrInstruction::ObjectGet {
                        dest: value.clone(),
                        object: object_value.clone(),
                        class: class.clone(),
                        property: property.clone(),
                    });
                    self.track_owned_read(&value);
                    Some((IrValue::Var(value), vec![ArrayWriteback::ObjectProperty {
                        object: object_value,
                        class,
                        property: property.clone(),
                    }]))
                }
            }
            Expression::ArrayAccess { array, index } => {
                let (parent_array, mut writebacks) = self.build_array_container(array)?;
                let index_value = self.build_expression(index)?;
                let value = self.fresh_var("incdec_nested_array", IrType::I64);
                self.emit(IrInstruction::ArrayGet {
                    dest: value.clone(),
                    array: parent_array.clone(),
                    index: index_value.clone(),
                    retain_array_value: true,
                });
                self.track_owned_read(&value);
                writebacks.push(ArrayWriteback::ArrayElement {
                    array: parent_array,
                    index: index_value,
                });
                Some((IrValue::Var(value), writebacks))
            }
            _ => Some((self.build_expression(expr)?, Vec::new())),
        }
    }

    fn build_inc_dec(&mut self, op: &UnaryOperator, target: &Expression) -> Option<IrValue> {
        let is_inc = matches!(op, UnaryOperator::PreInc | UnaryOperator::PostInc);
        let is_pre = matches!(op, UnaryOperator::PreInc | UnaryOperator::PreDec);

        // Evaluate the lvalue address components once, then use those values
        // for both the read and the write. This matters for expressions such
        // as `make_object()->count++` and `$items[next_index()]++`.
        let (old, destination) = match target {
            Expression::Variable(name) => {
                let ptr = self.allocas.get(name).cloned().unwrap_or_else(|| {
                    panic!("{:?} on '{}' has no local storage", op, name)
                });
                let old = self.build_expression(target)?;
                (old, IncDecTarget::Local(ptr))
            }
            Expression::PropertyAccess { object, property } => {
                if let Some(class) = self.static_property_class(object) {
                    let old = self.build_expression(target)?;
                    (old, IncDecTarget::StaticProperty { class, property: property.clone() })
                } else {
                    let object_value = self.build_expression(object)?;
                    let class = self.infer_class_name(object);
                    let old_var = self.fresh_var("incdec_prop", IrType::I64);
                    self.emit(IrInstruction::ObjectGet {
                        dest: old_var.clone(),
                        object: object_value.clone(),
                        class: class.clone(),
                        property: property.clone(),
                    });
                    self.track_owned_read(&old_var);
                    (
                        IrValue::Var(old_var),
                        IncDecTarget::ObjectProperty {
                            object: object_value,
                            class,
                            property: property.clone(),
                        },
                    )
                }
            }
            Expression::ArrayAccess { array, index } => {
                let (array_value, writebacks) = self.build_array_container(array)?;
                let index_value = self.build_expression(index)?;
                let old_var = self.fresh_var("incdec_elem", IrType::I64);
                self.emit(IrInstruction::ArrayGet {
                    dest: old_var.clone(),
                    array: array_value.clone(),
                    index: index_value.clone(),
                    retain_array_value: false,
                });
                self.track_owned_read(&old_var);
                (
                    IrValue::Var(old_var),
                    IncDecTarget::ArrayElement { array: array_value, index: index_value, writebacks },
                )
            }
            other => panic!(
                "{:?} requires a variable, property, or array element; got {:?}",
                op, other
            ),
        };

        let new = self.emit_inc_dec_value(&old, is_inc);
        match destination {
            IncDecTarget::Local(ptr) => {
                self.emit(IrInstruction::Store { ptr, value: new.clone() });
            }
            IncDecTarget::StaticProperty { class, property } => {
                self.emit(IrInstruction::StaticSet { class, property, value: new.clone() });
            }
            IncDecTarget::ObjectProperty { object, class, property } => {
                self.emit(IrInstruction::ObjectSet { object, class, property, value: new.clone() });
            }
            IncDecTarget::ArrayElement { array, index, writebacks } => {
                // ArraySet returns the possibly-relocated backing pointer as
                // a tagged PHP array value so it can be stored in a normal
                // local slot and used by later array expressions.
                let updated_array = self.fresh_var("arr_set_inc", IrType::I64);
                self.emit(IrInstruction::ArraySet {
                    dest: updated_array.clone(),
                    array,
                    index,
                    value: new.clone(),
                    is_local: false,
                });
                let mut updated_value = IrValue::Var(updated_array);
                for writeback in writebacks.into_iter().rev() {
                    match writeback {
                        ArrayWriteback::Local(ptr) => {
                            self.emit(IrInstruction::Store { ptr, value: updated_value.clone() });
                        }
                        ArrayWriteback::StaticProperty { class, property } => {
                            self.emit(IrInstruction::StaticSet { class, property, value: updated_value.clone() });
                        }
                        ArrayWriteback::ObjectProperty { object, class, property } => {
                            self.emit(IrInstruction::ObjectSet { object, class, property, value: updated_value.clone() });
                        }
                        ArrayWriteback::ArrayElement { array, index } => {
                            let parent_array = self.fresh_var("arr_set_parent", IrType::I64);
                            self.emit(IrInstruction::ArraySet {
                                dest: parent_array.clone(),
                                array,
                                index,
                                value: updated_value.clone(),
                                is_local: false,
                            });
                            updated_value = IrValue::Var(parent_array);
                        }
                    }
                }
            }
        }

        Some(if is_pre { new } else { old })
    }

    fn build_expression(&mut self, expr: &Expression) -> Option<IrValue> {
        match expr {
            Expression::IntLiteral(n) => {
                Some(IrValue::Const(IrConst::Int(*n)))
            }
            Expression::FloatLiteral(f) => {
                Some(IrValue::Const(IrConst::Float(*f)))
            }
            Expression::BoolLiteral(b) => {
                Some(IrValue::Const(IrConst::Bool(*b)))
            }
            Expression::NullLiteral => {
                Some(IrValue::Const(IrConst::Null))
            }
            Expression::StringLiteral(s) => {
                let id = self.module.global_strings.len();
                self.module.global_strings.push(IrString {
                    id,
                    value: s.clone(),
                });
                Some(IrValue::Const(IrConst::String(id)))
            }
            Expression::Variable(name) => {
                if let Some(ptr) = self.allocas.get(name).cloned() {
                    // Every local variable's alloca is created as IrType::I64
                    // (every `IrInstruction::Alloca` emission in this file
                    // hardcodes I64) -- every PHP value, whatever its "natural"
                    // type, is stored there as a single tagged i64 word. The
                    // load must match that storage type exactly, regardless of
                    // what type_map says the variable's PHP-level type is.
                    // type_map exists for separate bookkeeping (heap/class
                    // tracking) and can legitimately hold e.g. I1 for a
                    // variable assigned a comparison result (`$a = 1 == 2`) --
                    // using THAT to pick the load's LLVM type used to build a
                    // literal `load i1` against the i64 alloca, silently
                    // truncating to the lowest bit of the tagged word (which
                    // is part of the *tag*, not the boolean's actual value) --
                    // so `$a` read back as truthy unconditionally, regardless
                    // of whether the comparison was true or false. Found via a
                    // real ACPI table signature check (`$r0 == $b0 && ...`)
                    // that always evaluated true.
                    let ty = self.type_map.get(name).cloned().unwrap_or(IrType::I64);
                    let dest = self.fresh_var("load", ty);
                    self.emit(IrInstruction::Load { dest: dest.clone(), ptr });
                    Some(IrValue::Var(dest))
                } else if self.param_names.contains(name) {
                    let ty = self.type_map.get(name).cloned().unwrap_or(IrType::I64);
                    Some(IrValue::Var(IrVar::new(name, ty)))
                } else {
                    self.constant_ir_value(name, &mut HashSet::new()).map(IrValue::Const)
                }
            }
            Expression::BinaryOp { op, left, right }
                if matches!(op, BinaryOperator::And | BinaryOperator::Or) =>
            {
                // PHP's && and || short-circuit: the right operand only runs
                // when the left one doesn't already decide the result.
                let is_and = matches!(op, BinaryOperator::And);
                let l = self.build_expression(left)?;
                let rhs_label = self.fresh_label(if is_and { "and_rhs" } else { "or_rhs" });
                let short_label = self.fresh_label(if is_and { "and_short" } else { "or_short" });
                let merge_label = self.fresh_label(if is_and { "and_merge" } else { "or_merge" });
                let result_ptr = self.fresh_var("sc_res_ptr", IrType::Ptr);
                self.emit(IrInstruction::Alloca { dest: result_ptr.clone(), ty: IrType::I64 });
                let (t, f) = if is_and {
                    (rhs_label.clone(), short_label.clone())
                } else {
                    (short_label.clone(), rhs_label.clone())
                };
                self.terminate(IrTerminator::Branch { condition: l, true_block: t, false_block: f });
                let cond_bb = self.current_bb.take().unwrap();
                self.push_bb(cond_bb);

                // Decided by the left operand alone.
                self.current_bb = Some(IrBasicBlock {
                    label: short_label,
                    instructions: Vec::new(),
                    terminator: None,
                });
                self.emit(IrInstruction::Store {
                    ptr: result_ptr.clone(),
                    value: IrValue::Const(IrConst::Bool(!is_and)),
                });
                self.terminate(IrTerminator::Jump(merge_label.clone()));
                let short_bb = self.current_bb.take().unwrap();
                self.push_bb(short_bb);

                // The right operand decides: coerce it to bool.
                self.current_bb = Some(IrBasicBlock {
                    label: rhs_label,
                    instructions: Vec::new(),
                    terminator: None,
                });
                if let Some(r) = self.build_expression(right) {
                    let d = self.fresh_var(if is_and { "and" } else { "or" }, IrType::I1);
                    let one = IrValue::Const(IrConst::Bool(true));
                    if is_and {
                        self.emit(IrInstruction::And { dest: d.clone(), a: one, b: r });
                    } else {
                        let zero = IrValue::Const(IrConst::Bool(false));
                        let _ = one;
                        self.emit(IrInstruction::Or { dest: d.clone(), a: zero, b: r });
                    }
                    self.emit(IrInstruction::Store { ptr: result_ptr.clone(), value: IrValue::Var(d) });
                }
                let has_term = self.current_bb.as_ref().map_or(false, |bb| bb.terminator.is_some());
                if !has_term {
                    self.terminate(IrTerminator::Jump(merge_label.clone()));
                }
                let rhs_bb = self.current_bb.take().unwrap();
                self.push_bb(rhs_bb);

                self.current_bb = Some(IrBasicBlock {
                    label: merge_label,
                    instructions: Vec::new(),
                    terminator: None,
                });
                let result_var = self.fresh_var(if is_and { "and_res" } else { "or_res" }, IrType::I1);
                self.emit(IrInstruction::Load { dest: result_var.clone(), ptr: result_ptr });
                Some(IrValue::Var(result_var))
            }
            Expression::BinaryOp { op, left, right } => {
                let l = self.build_expression(left)?;
                let r = self.build_expression(right)?;
                let l_ty = ir_value_type(&l);
                let r_ty = ir_value_type(&r);
                let ty = if matches!(op, BinaryOperator::Concat) {
                    IrType::StringValue
                } else if matches!(op, BinaryOperator::Div) || l_ty == IrType::F64 || r_ty == IrType::F64 {
                    IrType::F64
                } else {
                    l_ty
                };
                if self.freestanding && ty == IrType::F64 {
                    let func = self.current_func.as_ref().map(|f| f.name.clone()).unwrap_or_else(|| "<top-level>".into());
                    self.errors.push(if matches!(op, BinaryOperator::Div) {
                        format!("in '{}': `/` produces a float, and float arithmetic is unavailable in --freestanding mode; use intdiv() for integer division", func)
                    } else {
                        format!("in '{}': float arithmetic is unavailable in --freestanding mode", func)
                    });
                }
                let dest = self.fresh_var("binop", ty.clone());

                match op {
                    BinaryOperator::Add => self.emit(IrInstruction::Add {
                        dest: dest.clone(),
                        a: l,
                        b: r,
                    }),
                    BinaryOperator::Sub => self.emit(IrInstruction::Sub {
                        dest: dest.clone(),
                        a: l,
                        b: r,
                    }),
                    BinaryOperator::Mul => self.emit(IrInstruction::Mul {
                        dest: dest.clone(),
                        a: l,
                        b: r,
                    }),
                    BinaryOperator::Div => self.emit(IrInstruction::Div {
                        dest: dest.clone(),
                        a: l,
                        b: r,
                    }),
                    BinaryOperator::Mod => self.emit(IrInstruction::Mod {
                        dest: dest.clone(),
                        a: l,
                        b: r,
                    }),
                    BinaryOperator::BitAnd => self.emit(IrInstruction::BitAnd {
                        dest: dest.clone(),
                        a: l,
                        b: r,
                    }),
                    BinaryOperator::BitOr => self.emit(IrInstruction::BitOr {
                        dest: dest.clone(),
                        a: l,
                        b: r,
                    }),
                    BinaryOperator::BitXor => self.emit(IrInstruction::BitXor {
                        dest: dest.clone(),
                        a: l,
                        b: r,
                    }),
                    BinaryOperator::ShiftLeft => self.emit(IrInstruction::Shl {
                        dest: dest.clone(),
                        a: l,
                        b: r,
                    }),
                    BinaryOperator::ShiftRight => self.emit(IrInstruction::Shr {
                        dest: dest.clone(),
                        a: l,
                        b: r,
                    }),
                    BinaryOperator::Eq => {
                        let d = self.fresh_var("cmp", IrType::I1);
                        self.emit(IrInstruction::Eq {
                            dest: d.clone(),
                            a: l,
                            b: r,
                        });
                        return Some(IrValue::Var(d));
                    }
                    BinaryOperator::NotEq => {
                        let d = self.fresh_var("cmp", IrType::I1);
                        self.emit(IrInstruction::Neq {
                            dest: d.clone(),
                            a: l,
                            b: r,
                        });
                        return Some(IrValue::Var(d));
                    }
                    BinaryOperator::Lt => {
                        let d = self.fresh_var("cmp", IrType::I1);
                        self.emit(IrInstruction::Lt {
                            dest: d.clone(),
                            a: l,
                            b: r,
                        });
                        return Some(IrValue::Var(d));
                    }
                    BinaryOperator::Le => {
                        let d = self.fresh_var("cmp", IrType::I1);
                        self.emit(IrInstruction::Le {
                            dest: d.clone(),
                            a: l,
                            b: r,
                        });
                        return Some(IrValue::Var(d));
                    }
                    BinaryOperator::Gt => {
                        let d = self.fresh_var("cmp", IrType::I1);
                        self.emit(IrInstruction::Gt {
                            dest: d.clone(),
                            a: l,
                            b: r,
                        });
                        return Some(IrValue::Var(d));
                    }
                    BinaryOperator::Ge => {
                        let d = self.fresh_var("cmp", IrType::I1);
                        self.emit(IrInstruction::Ge {
                            dest: d.clone(),
                            a: l,
                            b: r,
                        });
                        return Some(IrValue::Var(d));
                    }
                    BinaryOperator::And => {
                        let d = self.fresh_var("and", IrType::I1);
                        self.emit(IrInstruction::And {
                            dest: d.clone(),
                            a: l,
                            b: r,
                        });
                        return Some(IrValue::Var(d));
                    }
                    BinaryOperator::Or => {
                        let d = self.fresh_var("or", IrType::I1);
                        self.emit(IrInstruction::Or {
                            dest: d.clone(),
                            a: l,
                            b: r,
                        });
                        return Some(IrValue::Var(d));
                    }
                    BinaryOperator::Concat => {
                        self.emit(IrInstruction::Concat {
                            dest: dest.clone(),
                            a: l.clone(),
                            b: r.clone(),
                            is_local: false,
                        });
                        self.release_owned_read_after_use(&l);
                        self.release_owned_read_after_use(&r);
                        self.heap_vars.insert(dest.name.clone());
                    }
                    BinaryOperator::Pow => {
                        self.emit(IrInstruction::Pow { dest: dest.clone(), a: l, b: r });
                    }
                    BinaryOperator::Identical => {
                        let d = self.fresh_var("identical", IrType::I1);
                        self.emit(IrInstruction::Identical { dest: d.clone(), a: l, b: r });
                        return Some(IrValue::Var(d));
                    }
                    BinaryOperator::NotIdentical => {
                        let d = self.fresh_var("notidentical", IrType::I1);
                        self.emit(IrInstruction::NotIdentical { dest: d.clone(), a: l, b: r });
                        return Some(IrValue::Var(d));
                    }
                    BinaryOperator::Spaceship => {
                        let d = self.fresh_var("spaceship", IrType::I64);
                        self.emit(IrInstruction::Spaceship { dest: d.clone(), a: l, b: r });
                        return Some(IrValue::Var(d));
                    }
                    BinaryOperator::Xor => {
                        let d = self.fresh_var("xor", IrType::I1);
                        self.emit(IrInstruction::LogicalXor { dest: d.clone(), a: l, b: r });
                        return Some(IrValue::Var(d));
                    }
                    BinaryOperator::NullCoalesce => {
                        // Lower as coalesce instruction; codegen will check tag null.
                        self.emit(IrInstruction::NullCoalesce { dest: dest.clone(), a: l, b: r });
                    }
                }

                Some(IrValue::Var(dest))
            }
            Expression::UnaryOp { op, expr } => {
                match op {
                    UnaryOperator::PreInc | UnaryOperator::PostInc | UnaryOperator::PreDec | UnaryOperator::PostDec => {
                        self.build_inc_dec(op, expr)
                    }
                    UnaryOperator::Neg | UnaryOperator::Not | UnaryOperator::BitNot => {
                        let val = self.build_expression(expr)?;
                        match op {
                            UnaryOperator::Neg => {
                                let dest = self.fresh_var("neg", ir_value_type(&val));
                                self.emit(IrInstruction::Neg { dest: dest.clone(), a: val });
                                Some(IrValue::Var(dest))
                            }
                            UnaryOperator::Not => {
                                let dest = self.fresh_var("not", IrType::I1);
                                self.emit(IrInstruction::Not { dest: dest.clone(), a: val });
                                Some(IrValue::Var(dest))
                            }
                            UnaryOperator::BitNot => {
                                let dest = self.fresh_var("bnot", ir_value_type(&val));
                                self.emit(IrInstruction::BitNot { dest: dest.clone(), a: val });
                                Some(IrValue::Var(dest))
                            }
                            _ => unreachable!("increment/decrement handled above"),
                        }
                    }
                }
            }
            Expression::Assign { target, value } => {
                if let (Expression::Variable(variable), Expression::FirstClassCallable { target: callable }) = (target.as_ref(), value.as_ref()) {
                    if let Expression::Variable(name) = callable.as_ref() {
                        if name.starts_with('$') || !self.call_defs.contains_key(&name.to_ascii_lowercase()) {
                            panic!("first-class callable target must be a statically declared function: `{name}`");
                        }
                        self.callable_vars.insert(variable.clone(), CallableBinding { function: name.clone(), captures: Vec::new(), capture_refs: Vec::new() });
                        self.type_map.insert(variable.clone(), IrType::I64);
                        return Some(IrValue::Const(IrConst::Null));
                    }
                    if let Expression::MethodCall { object, method, .. } = callable.as_ref() {
                        let is_static = matches!(object.as_ref(), Expression::Variable(name) if !name.starts_with('$'));
                        let class = if is_static {
                            match object.as_ref() {
                                Expression::Variable(name) if name == "self" || name == "$self" => self.current_class.clone().unwrap_or_default(),
                                Expression::Variable(name) if name == "parent" || name == "$parent" => self.current_extends.clone().unwrap_or_default(),
                                Expression::Variable(name) => name.clone(),
                                _ => String::new(),
                            }
                        } else {
                            self.static_property_class(object).or_else(|| match object.as_ref() {
                                Expression::Variable(name) => self.class_vars.get(name).cloned(),
                                _ => None,
                            }).unwrap_or_default()
                        };
                        let def = self.method_def(&class, method)
                            .unwrap_or_else(|| panic!("first-class callable target `{class}::{method}` is not a declared method"));
                        if def.is_static != is_static {
                            panic!("first-class callable target `{class}::{method}` uses {} syntax for a {} method",
                                if is_static { "static" } else { "instance" }, if def.is_static { "static" } else { "non-static" });
                        }
                        let generated_target = format!("$__bound_receiver_{}", self.var_counter);
                        let (captures, wrapper_object) = if is_static {
                            (Vec::new(), Expression::Variable(class.clone()))
                        } else {
                            (vec![generated_target.clone()], Expression::Variable(generated_target.clone()))
                        };
                        if !is_static { self.class_vars.insert(generated_target.clone(), class.clone()); }
                        let forwarded: Vec<Expression> = def.params.iter().map(|p| Expression::Variable(p.name.clone())).collect();
                        let method_call = Expression::MethodCall { object: Box::new(wrapper_object), method: method.clone(), args: forwarded };
                        let body = if def.return_type.as_ref().map(|t| matches!(t, TypeAnnotation::Void)).unwrap_or(false)
                            || method == "__construct" || method == "__destruct" {
                            vec![Statement::Expression(method_call), Statement::Return(None)]
                        } else {
                            vec![Statement::Return(Some(method_call))]
                        };
                        let capture_refs = vec![false; captures.len()];
                        let name = self.compile_closure(&def.params, &def.return_type, &body, &captures, &capture_refs);
                        let mut slots = Vec::new();
                        if !is_static {
                            let receiver = self.build_expression(object).unwrap_or_else(|| panic!("unable to evaluate first-class method receiver"));
                            let slot = format!("__closure_capture_{}_0", self.var_counter);
                            self.var_counter += 1;
                            let ptr = IrVar::new(format!("{slot}_ptr"), IrType::Ptr);
                            self.emit(IrInstruction::Alloca { dest: ptr.clone(), ty: IrType::I64 });
                            self.allocas.insert(slot.clone(), ptr.clone());
                            self.emit(IrInstruction::Store { ptr, value: receiver });
                            slots.push(slot);
                            self.class_vars.remove(&generated_target);
                        }
                        let capture_refs = vec![false; slots.len()];
                        self.callable_vars.insert(variable.clone(), CallableBinding { function: name, captures: slots, capture_refs });
                        self.type_map.insert(variable.clone(), IrType::I64);
                        return Some(IrValue::Const(IrConst::Null));
                    }
                    panic!("only statically declared function references are supported as first-class callables");
                }
                if let (Expression::Variable(variable), Expression::Closure { params, return_type, body, uses, is_static }) = (target.as_ref(), value.as_ref()) {
                    if *is_static && uses.iter().any(|u| u.name == "$this") {
                        panic!("static closures cannot capture `$this`");
                    }
                    let captures: Vec<String> = uses.iter().map(|u| u.name.clone()).collect();
                    let capture_refs: Vec<bool> = uses.iter().map(|u| u.by_ref).collect();
                    let name = self.compile_closure(params, return_type, body, &captures, &capture_refs);
                    let mut slots = Vec::new();
                    let mut binding_refs = Vec::new();
                    for usage in uses {
                        let capture = &usage.name;
                        if usage.by_ref {
                            if !self.allocas.contains_key(capture) {
                                panic!("by-reference closure capture `{capture}` must be an existing local variable");
                            }
                            slots.push(capture.clone());
                            binding_refs.push(true);
                            continue;
                        }
                        let captured = self.build_expression(&Expression::Variable(capture.clone()))
                            .unwrap_or_else(|| panic!("undefined closure capture `{capture}`"));
                        let slot = format!("__closure_capture_{}_{}", self.var_counter, slots.len());
                        self.var_counter += 1;
                        let ptr = IrVar::new(format!("{slot}_ptr"), IrType::Ptr);
                        self.emit(IrInstruction::Alloca { dest: ptr.clone(), ty: IrType::I64 });
                        self.allocas.insert(slot.clone(), ptr.clone());
                        self.emit(IrInstruction::Store { ptr, value: captured });
                        slots.push(slot);
                        binding_refs.push(false);
                    }
                    self.callable_vars.insert(variable.clone(), CallableBinding { function: name, captures: slots, capture_refs: binding_refs });
                    self.type_map.insert(variable.clone(), IrType::I64);
                    return Some(IrValue::Const(IrConst::Null));
                }
                if let (Expression::Variable(variable), Expression::ArrowFunction { params, return_type, body, is_static }) = (target.as_ref(), value.as_ref()) {
                    let parameter_names: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
                    let mut referenced = HashSet::new();
                    self.collect_expr_variables(body, &mut referenced);
                    if *is_static && referenced.contains("$this") {
                        panic!("static arrow functions cannot use `$this`");
                    }
                    let available: HashSet<String> = self.allocas.keys().chain(self.param_names.iter()).cloned().collect();
                    let mut captures: Vec<String> = referenced.into_iter()
                        .filter(|name| available.contains(name) && name != variable && !parameter_names.contains(name))
                        .collect();
                    captures.sort();
                    let block = vec![Statement::Return(Some((**body).clone()))];
                    let capture_refs = vec![false; captures.len()];
                    let name = self.compile_closure(params, return_type, &block, &captures, &capture_refs);
                    let mut slots = Vec::new();
                    for capture in &captures {
                        if let Some(captured) = self.build_expression(&Expression::Variable(capture.clone())) {
                            let slot = format!("__closure_capture_{}_{}", self.var_counter, slots.len());
                            self.var_counter += 1;
                            let ptr = IrVar::new(format!("{slot}_ptr"), IrType::Ptr);
                            self.emit(IrInstruction::Alloca { dest: ptr.clone(), ty: IrType::I64 });
                            self.allocas.insert(slot.clone(), ptr.clone());
                            self.emit(IrInstruction::Store { ptr, value: captured });
                            slots.push(slot);
                        }
                    }
                    let binding_refs = vec![false; slots.len()];
                    self.callable_vars.insert(variable.clone(), CallableBinding { function: name, captures: slots, capture_refs: binding_refs });
                    self.type_map.insert(variable.clone(), IrType::I64);
                    return Some(IrValue::Const(IrConst::Null));
                }
                let val = self.build_expression(value)?;
                if let Expression::Variable(name) = target.as_ref() {
                    let val_ty = ir_value_type(&val);
                    self.type_map.insert(name.clone(), val_ty);
                    if let Expression::Variable(source) = value.as_ref() {
                        if self.heap_vars.contains(source) {
                            let already_owned = self.heap_var_source.get(source).map(String::as_str) == Some("$owned_read");
                            if !already_owned {
                            self.emit(IrInstruction::RcRetain { value: val.clone() });
                            }
                            self.heap_var_source.insert(name.clone(), source.clone());
                            self.heap_vars.insert(name.clone());
                        }
                    }
                    if let Some(ptr) = self.allocas.get(name).cloned() {
                        self.emit(IrInstruction::Store { ptr, value: val.clone() });
                    }
                    if let IrValue::Var(v) = &val {
                        if let Some(cls) = self.class_vars.get(&v.name).cloned() {
                            self.class_vars.insert(name.clone(), cls);
                        }
                        // Propagate heap tracking from fresh var to user variable
                        if self.heap_vars.contains(&v.name) {
                            self.heap_var_source.insert(name.clone(), v.name.clone());
                            self.heap_vars.remove(&v.name);
                            self.heap_vars.insert(name.clone());
                        }
                    }
                    if let Expression::New { class, .. } = value.as_ref() {
                        self.class_vars.insert(name.clone(), class.clone());
                    }
                    // Also mark as heap if the expression is a heap-creating form
                    match value.as_ref() {
                        Expression::New { .. } | Expression::ArrayLiteral(_) => {
                            self.heap_vars.insert(name.clone());
                        }
                        Expression::BinaryOp { .. } => {
                            // Concat is handled via the fresh_var propagation above
                        }
                        _ => {}
                    }
                } else if let Expression::ArrayAccess { array, index } = target.as_ref() {
                    let (arr_val, writebacks) = self.build_array_container(array)?;
                    let idx_val = self.build_expression(index)?;
                    let dest = self.fresh_var("arr_set", IrType::I64);
                    self.emit(IrInstruction::ArraySet { dest: dest.clone(), array: arr_val, index: idx_val, value: val.clone(), is_local: false });
                    let mut updated_value = IrValue::Var(dest);
                    for writeback in writebacks.into_iter().rev() {
                        match writeback {
                            ArrayWriteback::Local(ptr) => {
                                self.emit(IrInstruction::Store { ptr, value: updated_value.clone() });
                            }
                            ArrayWriteback::StaticProperty { class, property } => {
                                self.emit(IrInstruction::StaticSet { class, property, value: updated_value.clone() });
                            }
                            ArrayWriteback::ObjectProperty { object, class, property } => {
                                self.emit(IrInstruction::ObjectSet { object, class, property, value: updated_value.clone() });
                            }
                            ArrayWriteback::ArrayElement { array, index } => {
                                let parent_array = self.fresh_var("arr_set_parent", IrType::I64);
                                self.emit(IrInstruction::ArraySet {
                                    dest: parent_array.clone(),
                                    array,
                                    index,
                                    value: updated_value,
                                    is_local: false,
                                });
                                updated_value = IrValue::Var(parent_array);
                            }
                        }
                    }
                    // Update type_map
                    if let Expression::Variable(name) = array.as_ref() {
                        self.type_map.insert(name.clone(), IrType::I64);
                    }
                } else if let Expression::PropertyAccess { object, property } = target.as_ref() {
                    // Handle self::$prop / ClassName::$prop — static property set
                    if let Expression::Variable(name) = object.as_ref() {
                        if !name.starts_with('$') {
                            let class = if name == "self" || name == "$self" {
                                self.current_class.clone().unwrap_or_default()
                            } else {
                                name.clone()
                            };
                            self.emit(IrInstruction::StaticSet {
                                class,
                                property: property.clone(),
                                value: val.clone(),
                            });
                            return Some(val);
                        }
                    }

                    let obj_val = self.build_expression(object)?;
                    let class = self.infer_class_name(object);
                    self.emit(IrInstruction::ObjectSet {
                        object: obj_val,
                        class,
                        property: property.clone(),
                        value: val.clone(),
                    });
                }
                Some(val)
            }
            Expression::Ternary {
                condition,
                then_expr,
                else_expr,
            } => {
                let cond = self.build_expression(condition)?;
                let then_label = self.fresh_label("tern_then");
                let else_label = self.fresh_label("tern_else");
                let merge_label = self.fresh_label("tern_merge");

                // Allocate slot for result before branching (in current block)
                let result_ptr = self.fresh_var("tern_res_ptr", IrType::Ptr);
                self.emit(IrInstruction::Alloca { dest: result_ptr.clone(), ty: IrType::I64 });

                self.terminate(IrTerminator::Branch {
                    condition: cond,
                    true_block: then_label.clone(),
                    false_block: else_label.clone(),
                });
                let cond_bb = self.current_bb.take().unwrap();
                self.push_bb(cond_bb);

                // Then
                self.current_bb = Some(IrBasicBlock {
                    label: then_label.clone(),
                    instructions: Vec::new(),
                    terminator: None,
                });
                if let Some(v) = self.build_expression(then_expr) {
                    self.emit(IrInstruction::Store { ptr: result_ptr.clone(), value: v });
                }
                let has_term = self.current_bb.as_ref().map_or(false, |bb| bb.terminator.is_some());
                if !has_term {
                    self.terminate(IrTerminator::Jump(merge_label.clone()));
                }
                let then_bb = self.current_bb.take().unwrap();
                self.push_bb(then_bb);

                // Else
                self.current_bb = Some(IrBasicBlock {
                    label: else_label.clone(),
                    instructions: Vec::new(),
                    terminator: None,
                });
                if let Some(v) = self.build_expression(else_expr) {
                    self.emit(IrInstruction::Store { ptr: result_ptr.clone(), value: v });
                }
                let has_term_else = self.current_bb.as_ref().map_or(false, |bb| bb.terminator.is_some());
                if !has_term_else {
                    self.terminate(IrTerminator::Jump(merge_label.clone()));
                }
                let else_bb = self.current_bb.take().unwrap();
                self.push_bb(else_bb);

                // Merge
                self.current_bb = Some(IrBasicBlock {
                    label: merge_label,
                    instructions: Vec::new(),
                    terminator: None,
                });
                let result_var = self.fresh_var("tern_res", IrType::I64);
                self.emit(IrInstruction::Load { dest: result_var.clone(), ptr: result_ptr });
                Some(IrValue::Var(result_var))
            }
            Expression::FunctionCall { name, args } => {
                let binding = match name.as_ref() {
                    Expression::Variable(n) => self.callable_vars.get(n).cloned(),
                    _ => None,
                };
                let func_name = match name.as_ref() {
                    Expression::Variable(n) => binding.as_ref().map(|b| b.function.clone()).unwrap_or_else(|| n.clone()),
                    _ => return None,
                };

                if func_name.trim_start_matches('\\').eq_ignore_ascii_case("unset") {
                    for arg in args {
                        let Expression::Variable(local_name) = arg else { continue };
                        if let Some(slot) = self.allocas.get(local_name).cloned() {
                            let old = self.fresh_var("unset_value", IrType::I64);
                            self.emit(IrInstruction::Load { dest: old.clone(), ptr: slot.clone() });
                            self.emit(IrInstruction::RcRelease { value: IrValue::Var(old) });
                            self.emit(IrInstruction::Store { ptr: slot, value: IrValue::Const(IrConst::Null) });
                            // Keep the slot in end-of-scope cleanup: `unset`
                            // may execute only on one CFG branch, and the
                            // other path can still own the old value. Since
                            // the runtime slot is now null on the unset path,
                            // releasing it again at scope exit is safe.
                            self.heap_var_source.remove(local_name);
                            self.class_vars.remove(local_name);
                            self.callable_vars.remove(local_name);
                        }
                    }
                    return Some(IrValue::Const(IrConst::Null));
                }

                if func_name.trim_start_matches('\\').eq_ignore_ascii_case("array_pop") {
                    let [Expression::Variable(array_name)] = args.as_slice() else {
                        panic!("array_pop() requires exactly one array variable argument");
                    };
                    let array_slot = self.allocas.get(array_name).cloned().unwrap_or_else(|| {
                        panic!("array_pop() argument `${}` has no local variable slot", array_name.trim_start_matches('$'))
                    });
                    let dest = self.fresh_var("array_pop", IrType::I64);
                    self.emit(IrInstruction::ArrayPop { dest: dest.clone(), array_slot });
                    return Some(IrValue::Var(dest));
                }

                if func_name.trim_start_matches('\\').eq_ignore_ascii_case("array_push") {
                    let Some(Expression::Variable(array_name)) = args.first() else {
                        panic!("array_push() requires an array variable as its first argument");
                    };
                    if args.len() < 2 {
                        panic!("array_push() requires at least one value to append");
                    }
                    let array_slot = self.allocas.get(array_name).cloned().unwrap_or_else(|| {
                        panic!("array_push() argument `${}` has no local variable slot", array_name.trim_start_matches('$'))
                    });
                    let mut last = None;
                    for arg in &args[1..] {
                        let value = self.build_expression(arg)?;
                        let dest = self.fresh_var("array_push", IrType::I64);
                        self.emit(IrInstruction::ArrayPush {
                            dest: dest.clone(),
                            array_slot: array_slot.clone(),
                            value: value.clone(),
                        });
                        self.release_owned_read_after_use(&value);
                        last = Some(IrValue::Var(dest));
                    }
                    return last;
                }

                // intdiv() lowers inline to a native truncating integer
                // divide: no runtime call, so it also works --freestanding.
                if func_name.trim_start_matches('\\').eq_ignore_ascii_case("intdiv") && args.len() == 2
                    && !self.call_defs.contains_key("intdiv")
                {
                    let a = self.build_expression(&args[0])?;
                    let b = self.build_expression(&args[1])?;
                    if ir_value_type(&a) == IrType::F64 || ir_value_type(&b) == IrType::F64 {
                        let func = self.current_func.as_ref().map(|f| f.name.clone()).unwrap_or_else(|| "<top-level>".into());
                        self.errors.push(format!("in '{}': intdiv() requires int operands, got a float", func));
                    }
                    let dest = self.fresh_var("intdiv", IrType::I64);
                    self.emit(IrInstruction::Div { dest: dest.clone(), a, b });
                    return Some(IrValue::Var(dest));
                }

                if func_name == "stack_alloc" {
                    let size_bytes = match args.as_slice() {
                        [Expression::IntLiteral(n)] if *n > 0 => *n as u64,
                        _ => panic!(
                            "stack_alloc() takes exactly one argument: a positive integer literal \
                             known at compile time (e.g. stack_alloc(256)), got {:?}",
                            args
                        ),
                    };
                    let dest = self.fresh_var("stkbuf", IrType::I64);
                    self.emit(IrInstruction::StackAlloc { dest: dest.clone(), size_bytes });
                    return Some(IrValue::Var(dest));
                }

                if let Some(sig) = self.extern_fns.get(&func_name).cloned() {
                    let mut ir_args = Vec::new();
                    for arg in args {
                        if let Some(v) = self.build_expression(arg) {
                            ir_args.push(v);
                        }
                    }
                    if ir_args.len() != sig.params.len() {
                        panic!(
                            "extern function `{}` expects {} argument(s), got {}",
                            func_name, sig.params.len(), ir_args.len()
                        );
                    }
                    let arg_types: Vec<CType> = sig.params.iter().map(|(_, t)| *t).collect();
                    let dest = if sig.return_type == CType::CVoid {
                        None
                    } else {
                        let ty = if sig.return_type == CType::CDouble { IrType::F64 } else { IrType::I64 };
                        Some(self.fresh_var("extc", ty))
                    };
                    self.emit(IrInstruction::ExternCall {
                        dest: dest.clone(),
                        name: sig.symbol.clone(),
                        args: ir_args,
                        arg_types,
                        ret_type: sig.return_type,
                    });
                    return dest.map(IrValue::Var);
                }

                let capture_count = binding.as_ref().map_or(0, |b| b.captures.len());
                let callable_params = self.call_defs.get(&func_name.to_ascii_lowercase())
                    .map(|def| def.params[capture_count..].to_vec());
                let mut ir_args = Vec::new();
                if let Some(binding) = &binding {
                    for (index, capture) in binding.captures.iter().enumerate() {
                        if binding.capture_refs.get(index).copied().unwrap_or(false) {
                            let slot = self.allocas.get(capture).cloned().unwrap_or_else(|| {
                                panic!("by-reference closure capture `{capture}` has no local variable slot")
                            });
                            ir_args.push(IrValue::Address(slot));
                        } else if let Some(value) = self.build_expression(&Expression::Variable(capture.clone())) {
                            ir_args.push(value);
                        }
                    }
                }
                if let Some(params) = callable_params {
                    ir_args.extend(self.build_normalized_call_args(args, &params));
                } else {
                    for arg in args {
                        if let Some(v) = self.build_expression(arg) { ir_args.push(v); }
                    }
                }

                let returned_class = self.call_defs.get(&func_name.to_ascii_lowercase())
                    .and_then(|def| match &def.return_type {
                        Some(TypeAnnotation::Named(class)) if self.module.classes.iter().any(|def| def.name.eq_ignore_ascii_case(class)) => Some(class.clone()),
                        _ => None,
                    });
                let dest_ty = self.call_defs.get(&func_name.to_ascii_lowercase())
                    .and_then(|def| def.return_type.as_ref().map(|ty| self.type_to_ir(ty)))
                    .unwrap_or(IrType::I64);
                let may_return_argument = self.call_may_return_parameter(&func_name);
                let dest = self.fresh_var("call", dest_ty);
                self.emit(IrInstruction::Call {
                    dest: Some(dest.clone()),
                    func: func_name,
                    args: ir_args.clone(),
                });
                if !may_return_argument {
                    for arg in &ir_args {
                        self.release_owned_read_after_use(arg);
                    }
                }
                if let Some(class) = returned_class {
                    self.class_vars.insert(dest.name.clone(), class);
                }
                Some(IrValue::Var(dest))
            }
            Expression::Match { scrutinee, arms } => {
                let scrut_val = self.build_expression(scrutinee)?;
                let merge_label = self.fresh_label("match_merge");
                let default_idx = arms.iter().position(|arm| arm.conditions.is_empty());
                let body_labels: Vec<String> = (0..arms.len())
                    .map(|i| self.fresh_label(&format!("match_body_{i}")))
                    .collect();
                let condition_labels: Vec<Vec<String>> = arms.iter().enumerate().map(|(i, arm)| {
                    arm.conditions.iter().enumerate()
                        .map(|(j, _)| self.fresh_label(&format!("match_check_{i}_{j}")))
                        .collect()
                }).collect();
                let unmatched_label = if default_idx.is_none() {
                    Some(self.fresh_label("match_unhandled"))
                } else {
                    None
                };

                let result_ptr = self.fresh_var("match_result_ptr", IrType::Ptr);
                self.emit(IrInstruction::Alloca { dest: result_ptr.clone(), ty: IrType::I64 });

                let first_check = condition_labels.iter().find_map(|labels| labels.first().cloned());
                self.terminate(IrTerminator::Jump(first_check
                    .or_else(|| default_idx.map(|i| body_labels[i].clone()))
                    .or(unmatched_label.clone())
                    .expect("non-empty match expression has a dispatch target")));
                let entry = self.current_bb.take().unwrap();
                self.push_bb(entry);

                // Build every arm body once. Its expression value becomes the
                // value of the whole match expression.
                for (i, arm) in arms.iter().enumerate() {
                    self.current_bb = Some(IrBasicBlock {
                        label: body_labels[i].clone(), instructions: Vec::new(), terminator: None,
                    });
                    if let Some(value) = self.build_expression(&arm.body) {
                        self.emit(IrInstruction::Store { ptr: result_ptr.clone(), value });
                    }
                    if !self.current_bb.as_ref().is_some_and(|bb| bb.terminator.is_some()) {
                        self.terminate(IrTerminator::Jump(merge_label.clone()));
                    }
                    let body = self.current_bb.take().unwrap();
                    self.push_bb(body);
                }

                // Compare arms and conditions in source order. Match uses ===,
                // and each condition in an arm is an alternative to the rest.
                for (i, arm) in arms.iter().enumerate() {
                    for (j, condition) in arm.conditions.iter().enumerate() {
                        self.current_bb = Some(IrBasicBlock {
                            label: condition_labels[i][j].clone(),
                            instructions: Vec::new(), terminator: None,
                        });
                        let case_value = self.build_expression(condition)?;
                        let cmp = self.fresh_var("match_identical", IrType::I64);
                        self.emit(IrInstruction::Identical {
                            dest: cmp.clone(), a: scrut_val.clone(), b: case_value,
                        });
                        let next_condition = condition_labels[i].get(j + 1).cloned();
                        let next_arm = condition_labels.iter().skip(i + 1)
                            .find_map(|labels| labels.first().cloned());
                        let false_target = next_condition.or(next_arm)
                            .or_else(|| default_idx.map(|index| body_labels[index].clone()))
                            .or_else(|| unmatched_label.clone())
                            .expect("non-empty match expression has a failure target");
                        self.terminate(IrTerminator::Branch {
                            condition: IrValue::Var(cmp),
                            true_block: body_labels[i].clone(),
                            false_block: false_target,
                        });
                        let check = self.current_bb.take().unwrap();
                        self.push_bb(check);
                    }
                }

                if let Some(label) = unmatched_label {
                    self.current_bb = Some(IrBasicBlock {
                        label, instructions: Vec::new(), terminator: None,
                    });
                    let error = self.build_expression(&Expression::New {
                        class: "UnhandledMatchError".into(), args: Vec::new(),
                    })?;
                    self.emit_throw_with_finally(error);
                    let unmatched = self.current_bb.take().unwrap();
                    self.push_bb(unmatched);
                }

                self.current_bb = Some(IrBasicBlock {
                    label: merge_label, instructions: Vec::new(), terminator: None,
                });
                let result = self.fresh_var("match_result", IrType::I64);
                self.emit(IrInstruction::Load { dest: result.clone(), ptr: result_ptr });
                Some(IrValue::Var(result))
            }
            Expression::ArrayLiteral(elements) => {
                let mut ir_elements = Vec::with_capacity(elements.len());
                let mut ir_keys = Vec::with_capacity(elements.len());
                for element in elements {
                    ir_keys.push(match &element.key {
                        Some(key) => Some(self.build_expression(key)?),
                        None => None,
                    });
                    ir_elements.push(self.build_expression(&element.value)?);
                }
                // PHP variables hold a tagged array value (i64), not the raw
                // payload pointer used by the allocator.
                let dest = self.fresh_var("arr", IrType::I64);
                self.emit(IrInstruction::ArrayCreate {
                    dest: dest.clone(), elements: ir_elements, keys: ir_keys, is_local: false,
                });
                self.heap_vars.insert(dest.name.clone());
                Some(IrValue::Var(dest))
            }
            Expression::ArrayAccess { array, index } => {
                let arr_val = self.build_expression(array)?;
                let idx_val = self.build_expression(index)?;
                let dest = self.fresh_var("elem", IrType::I64);
                self.emit(IrInstruction::ArrayGet { dest: dest.clone(), array: arr_val, index: idx_val, retain_array_value: false });
                self.track_owned_read(&dest);
                Some(IrValue::Var(dest))
            }
            Expression::New { class, args } => {
                let ir_args = self.build_method_call_args(class, "__construct", args);
                let dest = self.fresh_var("obj", IrType::PhpValue);
                self.emit(IrInstruction::ObjectNew {
                    dest: dest.clone(),
                    class: class.clone(),
                    args: ir_args,
                    is_local: false,
                });
                self.class_vars.insert(dest.name.clone(), class.clone());
                self.heap_vars.insert(dest.name.clone());
                Some(IrValue::Var(dest))
            }
            Expression::PropertyAccess { object, property } => {
                // Handle self::$prop / ClassName::$prop — static property access
                if let Expression::Variable(name) = object.as_ref() {
                    if !name.starts_with('$') {
                        if let Some(enum_def) = self.enum_defs.get(&name.to_ascii_lowercase()) {
                            if let Some(index) = enum_def.cases.iter().position(|case| case.name == *property) {
                                return self.enum_case_value(name, index);
                            }
                        }
                        let class = if name == "self" || name == "$self" {
                            self.current_class.clone().unwrap_or_default()
                        } else {
                            name.clone()
                        };
                        let dest = self.fresh_var("sprop", IrType::I64);
                        self.emit(IrInstruction::StaticGet {
                            dest: dest.clone(),
                            class,
                            property: property.clone(),
                        });
                        return Some(IrValue::Var(dest));
                    }
                }

                let obj_val = self.build_expression(object)?;
                let class = self.infer_class_name(object);
                let dest = self.fresh_var("prop", IrType::I64);
                self.emit(IrInstruction::ObjectGet {
                    dest: dest.clone(),
                    object: obj_val,
                    class,
                    property: property.clone(),
                });
                self.track_owned_read(&dest);
                Some(IrValue::Var(dest))
            }
            Expression::MethodCall { object, method, args } => {
                let method_name = method.trim_start_matches('$');

                // Handle parent::method() — call parent's implementation on $this
                if let Expression::Variable(name) = object.as_ref() {
                    if name == "$parent" || name == "parent" {
                        let this_var = IrValue::Var(IrVar::new("$this", IrType::Ptr));
                        let parent_class = self.current_extends.clone().unwrap_or_default();
                        let ir_args = self.build_method_call_args(&parent_class, method_name, args);
                        let has_return = self.method_has_return(&parent_class, method_name);
                        if has_return {
                            let dest = self.fresh_var("pcall", self.method_return_ir_type(&parent_class, method_name));
                            self.emit(IrInstruction::MethodCall {
                                dest: Some(dest.clone()),
                                object: this_var,
                                class: parent_class,
                                method: method_name.to_string(),
                                args: ir_args,
                            });
                            return Some(IrValue::Var(dest));
                        } else {
                            self.emit(IrInstruction::MethodCall {
                                dest: None,
                                object: this_var,
                                class: parent_class,
                                method: method_name.to_string(),
                                args: ir_args,
                            });
                            return None;
                        }
                    }

                    // Handle self::method() — static call on current class
                    if name == "$self" || name == "self" {
                        if let Some(cur_class) = self.current_class.clone() {
                            let ir_args = self.build_method_call_args(&cur_class, method_name, args);
                            let has_return = self.method_has_return(&cur_class, method_name);
                            if has_return {
                                let dest = self.fresh_var("scall", self.method_return_ir_type(&cur_class, method_name));
                                self.emit(IrInstruction::StaticCall {
                                    dest: Some(dest.clone()),
                                    class: cur_class,
                                    method: method_name.to_string(),
                                    args: ir_args,
                                });
                                return Some(IrValue::Var(dest));
                            } else {
                                self.emit(IrInstruction::StaticCall {
                                    dest: None,
                                    class: cur_class,
                                    method: method_name.to_string(),
                                    args: ir_args,
                                });
                                return None;
                            }
                        }
                    }
                }

                // Detect ClassName::method() — object is a bare identifier (no $)
                if let Expression::Variable(name) = object.as_ref() {
                    if !name.starts_with('$') {
                        if let Some(enum_def) = self.enum_defs.get(&name.to_ascii_lowercase()).cloned() {
                            if method_name.eq_ignore_ascii_case("cases") {
                                if !args.is_empty() { panic!("{}::cases() expects no arguments", enum_def.name); }
                                let mut elements = Vec::with_capacity(enum_def.cases.len());
                                for index in 0..enum_def.cases.len() {
                                    elements.push(self.enum_case_value(&enum_def.name, index)?);
                                }
                                let dest = self.fresh_var("enum_cases", IrType::I64);
                                self.emit(IrInstruction::ArrayCreate {
                                    dest: dest.clone(), elements,
                                    keys: vec![None; enum_def.cases.len()], is_local: false,
                                });
                                self.heap_vars.insert(dest.name.clone());
                                return Some(IrValue::Var(dest));
                            }
                            if method_name.eq_ignore_ascii_case("from") || method_name.eq_ignore_ascii_case("tryFrom") {
                                let expects_string = match enum_def.backed_type.as_deref() {
                                    Some("string") => true,
                                    Some("int") => false,
                                    _ => panic!("{}::{}() is only available on backed enums", enum_def.name, method_name),
                                };
                                if args.len() != 1 { panic!("{}::{}() expects exactly one argument", enum_def.name, method_name); }
                                let value = self.build_expression(&args[0])?;
                                let mut cases = Vec::with_capacity(enum_def.cases.len());
                                for (index, case) in enum_def.cases.iter().enumerate() {
                                    let backing_expr = case.value.as_ref().expect("backed enum case was validated");
                                    let backing = self.enum_case_backing_value(backing_expr)?;
                                    let name_id = self.module.global_strings.len();
                                    self.module.global_strings.push(IrString { id: name_id, value: case.name.clone() });
                                    cases.push((index as u64, IrValue::Const(IrConst::String(name_id)), backing));
                                }
                                let dest = self.fresh_var("enum_from", IrType::PhpValue);
                                self.emit(IrInstruction::EnumFrom {
                                    dest: dest.clone(), class: enum_def.name.clone(), expects_string, value,
                                    try_from: method_name.eq_ignore_ascii_case("tryFrom"), cases,
                                });
                                self.class_vars.insert(dest.name.clone(), enum_def.name);
                                return Some(IrValue::Var(dest));
                            }
                        }
                        let ir_args = self.build_method_call_args(name, method_name, args);
                        let has_return = self.method_has_return(name, method_name);
                        if has_return {
                            let dest = self.fresh_var("scall", self.method_return_ir_type(name, method_name));
                            self.emit(IrInstruction::StaticCall {
                                dest: Some(dest.clone()),
                                class: name.clone(),
                                method: method_name.to_string(),
                                args: ir_args,
                            });
                            return Some(IrValue::Var(dest));
                        } else {
                            self.emit(IrInstruction::StaticCall {
                                dest: None,
                                class: name.clone(),
                                method: method_name.to_string(),
                                args: ir_args,
                            });
                            return None;
                        }
                    }
                }

                let obj_val = self.build_expression(object)?;
                let class = self.infer_class_name(object);
                let ir_args = self.build_method_call_args(&class, method_name, args);

                let has_return = self.method_has_return(&class, method_name);
                if has_return {
                    let dest = self.fresh_var("mcall", self.method_return_ir_type(&class, method_name));
                    self.emit(IrInstruction::MethodCall {
                        dest: Some(dest.clone()),
                        object: obj_val,
                        class: class.to_string(),
                        method: method_name.to_string(),
                        args: ir_args,
                    });
                    Some(IrValue::Var(dest))
                } else {
                    self.emit(IrInstruction::MethodCall {
                        dest: None,
                        object: obj_val,
                        class: class.to_string(),
                        method: method_name.to_string(),
                        args: ir_args,
                    });
                    None
                }
            }
            Expression::Cast { ty, expr } => {
                let val = self.build_expression(expr)?;
                let cast_kind = match ty {
                    CastType::Int => crate::ir::CastKind::PhpToInt,
                    CastType::Float => crate::ir::CastKind::PhpToFloat,
                    CastType::String => crate::ir::CastKind::PhpToString,
                    CastType::Bool => crate::ir::CastKind::PhpToBool,
                    CastType::Array => crate::ir::CastKind::PhpToArray,
                    CastType::Object => crate::ir::CastKind::BitCast,
                };
                let cast_ty = match ty {
                    CastType::Float => IrType::F64,
                    CastType::String => IrType::StringValue,
                    CastType::Bool | CastType::Array | CastType::Object => IrType::PhpValue,
                    CastType::Int => IrType::I64,
                };
                let dest = self.fresh_var("cast", cast_ty);
                self.emit(IrInstruction::Cast { dest: dest.clone(), cast_type: cast_kind, value: val });
                Some(IrValue::Var(dest))
            }
            Expression::InstanceOf { expr, class: _ } => {
                let _ = self.build_expression(expr);
                let dest = self.fresh_var("instof", IrType::I1);
                self.emit(IrInstruction::Const {
                    dest: dest.clone(),
                    value: IrConst::Bool(true),
                });
                Some(IrValue::Var(dest))
            }
            _ => None,
        }
    }

    fn constant_ir_value(&mut self, name: &str, visiting: &mut HashSet<String>) -> Option<IrConst> {
        if !visiting.insert(name.to_string()) {
            return None;
        }
        let expr = self.constant_defs.get(name)?.clone();
        let result = match expr {
            Expression::IntLiteral(value) => Some(IrConst::Int(value)),
            Expression::FloatLiteral(value) => Some(IrConst::Float(value)),
            Expression::BoolLiteral(value) => Some(IrConst::Bool(value)),
            Expression::NullLiteral => Some(IrConst::Null),
            Expression::StringLiteral(value) => {
                let id = self.module.global_strings.len();
                self.module.global_strings.push(IrString { id, value });
                Some(IrConst::String(id))
            }
            Expression::Variable(referenced) => self.constant_ir_value(&referenced, visiting),
            Expression::UnaryOp { op: UnaryOperator::Neg, expr } => match self.constant_ir_value_expr(&expr, visiting)? {
                IrConst::Int(value) => Some(IrConst::Int(-value)),
                IrConst::Float(value) => Some(IrConst::Float(-value)),
                _ => None,
            },
            _ => None,
        };
        visiting.remove(name);
        result
    }

    fn constant_ir_value_expr(&mut self, expr: &Expression, visiting: &mut HashSet<String>) -> Option<IrConst> {
        match expr {
            Expression::IntLiteral(value) => Some(IrConst::Int(*value)),
            Expression::FloatLiteral(value) => Some(IrConst::Float(*value)),
            Expression::BoolLiteral(value) => Some(IrConst::Bool(*value)),
            Expression::NullLiteral => Some(IrConst::Null),
            Expression::StringLiteral(value) => {
                let id = self.module.global_strings.len();
                self.module.global_strings.push(IrString { id, value: value.clone() });
                Some(IrConst::String(id))
            }
            Expression::Variable(name) => self.constant_ir_value(name, visiting),
            Expression::UnaryOp { op: UnaryOperator::Neg, expr } => match self.constant_ir_value_expr(expr, visiting)? {
                IrConst::Int(value) => Some(IrConst::Int(value.wrapping_neg())),
                IrConst::Float(value) => Some(IrConst::Float(-value)),
                _ => None,
            },
            _ => None,
        }
    }

    fn infer_class_name(&self, expr: &Expression) -> String {
        match expr {
            Expression::New { class, .. } => class.clone(),
            Expression::PropertyAccess { object, property } => {
                if let Expression::Variable(name) = object.as_ref() {
                    if self.enum_defs.get(&name.to_ascii_lowercase()).is_some_and(|definition| {
                        definition.cases.iter().any(|case| case.name == *property)
                    }) {
                        return name.clone();
                    }
                }
                "unknown".to_string()
            }
            Expression::Variable(name) => {
                self.class_vars.get(name).cloned()
                    .unwrap_or_else(|| name.clone())
            }
            _ => "unknown".to_string(),
        }
    }

    fn method_has_return(&self, class: &str, method: &str) -> bool {
        // __construct/__destruct are always void in PHP
        if method == "__construct" || method == "__destruct" {
            return false;
        }
        let mut current = Some(class.to_string());
        while let Some(cls) = current {
            let method_name = format!("{}_{}", cls, method);
            let mut found = false;
            for func in &self.module.functions {
                if func.name == method_name {
                    found = true;
                    if func.return_type != IrType::Void {
                        return true;
                    } else {
                        return false;
                    }
                }
            }
            // If class exists but method not found, keep looking up parent
            // If class doesn't exist yet (forward reference), assume it has return
            // to avoid dropping the value (the common case; void is rare).
            if !found {
                // Check if class has been seen at all
                let class_known = self.module.classes.iter().any(|c| c.name == cls);
                if !class_known {
                    return true;
                }
            }
            current = self.module.classes.iter()
                .find(|c| c.name == cls)
                .and_then(|c| c.parent.clone());
        }
        // Unknown method (forward ref) — assume non-void to keep the value
        true
    }
}

pub fn generate_ir(ast: &AstNode) -> IrModule {
    generate_ir_with_options(ast, false).unwrap_or_else(|e| panic!("{e}"))
}

pub fn generate_ir_with_options(ast: &AstNode, freestanding: bool) -> Result<IrModule, String> {
    let mut builder = IrBuilder::new();
    builder.freestanding = freestanding;
    let module = builder.build(ast);
    if builder.errors.is_empty() { Ok(module) } else { Err(builder.errors.join("\n")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::Parser;

    fn compile_to_ir(source: &str) -> IrModule {
        let mut lexer = crate::lexer::Lexer::new(source);
        let tokens = lexer.lex_all().unwrap();
        let mut parser = Parser::new(tokens);
        let ast = parser.parse_file().unwrap();
        generate_ir(&ast)
    }

    #[test]
    fn test_simple_return() {
        let ir = compile_to_ir("<?php fn main(): int { return 42; }");
        assert_eq!(ir.functions.len(), 1);
        let f = &ir.functions[0];
        assert_eq!(f.name, "main");
        assert_eq!(f.basic_blocks.len(), 1);
        assert!(f.basic_blocks[0].terminator.is_some());
        let output = format!("{}", ir);
        assert!(output.contains("ret i64 42"));
    }

    #[test]
    fn test_add_function() {
        let ir = compile_to_ir("<?php fn add(int $a, int $b): int { return $a + $b; }");
        assert_eq!(ir.functions.len(), 1);
        let f = &ir.functions[0];
        assert_eq!(f.params.len(), 2);
        assert_eq!(f.name, "add");
        let output = format!("{}", ir);
        assert!(output.contains("add i64"));
    }

    #[test]
    fn test_if_statement() {
        let ir = compile_to_ir("<?php fn clamp_neg(int $x): int { if ($x < 0) { return 0; } return $x; }");
        assert_eq!(ir.functions.len(), 1);
        let f = &ir.functions[0];
        assert!(f.basic_blocks.len() >= 2);
    }

    #[test]
    fn test_do_while_builds_body_and_condition_blocks() {
        let ir = compile_to_ir("<?php fn main(): void { $x = 0; do { $x = $x + 1; } while ($x < 1); }");
        let output = format!("{}", ir);
        assert!(output.contains("do_while_body"));
        assert!(output.contains("do_while_condition"));
        assert!(output.contains("br i1"));
    }

    #[test]
    fn test_ir_display_format() {
        let ir = compile_to_ir("<?php fn zero(): int { return 0; }");
        let output = format!("{}", ir);
        assert!(output.contains("define i64 @zero()"));
        assert!(output.contains("ret i64 0"));
    }
}
