//! Conservative static checks for the typed PHP subset.
//!
//! This pass deliberately rejects only mismatches it can prove from syntax;
//! unknown and mixed values remain dynamically tagged and are not narrowed.

use std::collections::HashMap;

use crate::parser::ast::*;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Ty {
    Int,
    Float,
    String,
    Bool,
    Null,
    Array,
    Object,
    Callable,
    Closure(Vec<ClosureParamType>),
    Mixed,
    Void,
    Never,
    Named(String),
    Nullable(Box<Ty>),
    Union(Vec<Ty>),
    Intersection(Vec<Ty>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ClosureParamType { name: String, ty: Option<Ty>, optional: bool, variadic: bool, by_ref: bool }

pub fn check_file(file: &AstNode) -> Result<(), String> {
    let AstNode::File { items, .. } = file;
    validate_item_labels(items)?;
    let mut functions = HashMap::new();
    let mut classes = HashMap::new();
    let mut traits = HashMap::new();
    let mut constants = HashMap::new();
    let mut top_level_statements = Vec::new();
    for item in items {
        match item {
            TopLevelItem::Function(f) => { functions.insert(f.name.to_ascii_lowercase(), f.clone()); }
            TopLevelItem::Class(c) => { classes.insert(c.name.to_ascii_lowercase(), c.clone()); }
            TopLevelItem::Interface(i) => {
                classes.insert(i.name.to_ascii_lowercase(), ClassDef {
                    name: i.name.clone(), extends: None, implements: i.extends.clone(),
                    is_abstract: true, is_final: false, is_readonly: false, members: i.members.clone(),
                });
            }
            TopLevelItem::Enum(e) => {
                validate_enum_definition(e)?;
                let mut members = vec![ClassMember::Property(PropertyDef {
                    name: "name".into(), ty: Some(TypeAnnotation::Named("string".into())),
                    default: None, visibility: Visibility::Public, is_static: false, is_readonly: true,
                })];
                if let Some(backed_type) = &e.backed_type {
                    members.push(ClassMember::Property(PropertyDef {
                        name: "value".into(), ty: Some(TypeAnnotation::Named(backed_type.clone())),
                        default: None, visibility: Visibility::Public, is_static: false, is_readonly: true,
                    }));
                }
                members.extend(e.cases.iter().map(|case| ClassMember::Constant(ConstantDef {
                    name: case.name.clone(), value: Expression::NullLiteral,
                })));
                members.extend(e.methods.iter().cloned().map(ClassMember::Method));
                let mut implements = e.implements.clone();
                implements.push(if e.backed_type.is_some() { "BackedEnum" } else { "UnitEnum" }.into());
                classes.insert(e.name.to_ascii_lowercase(), ClassDef {
                    name: e.name.clone(), extends: None, implements, is_abstract: false,
                    is_final: true, is_readonly: false, members,
                });
            }
            TopLevelItem::Trait(t) => { traits.insert(t.name.to_ascii_lowercase(), t.clone()); }
            TopLevelItem::Constant(c) => { constants.insert(c.name.clone(), constant_type(&c.value)); }
            TopLevelItem::ExternFunction(ext) => {
                // Register externs so calls infer a concrete return type
                // instead of mixed. Params stay untyped (ty: None) so call
                // sites aren't arg-checked against C ABI types they can't
                // express in PHP annotations.
                functions.insert(ext.name.to_ascii_lowercase(), FunctionDef {
                    name: ext.name.clone(),
                    params: ext.params.iter().map(|(name, _)| Parameter {
                        name: name.clone(), ty: None, default: None,
                        by_ref: false, variadic: false,
                    }).collect(),
                    return_type: Some(match ext.return_type {
                        CType::CInt | CType::CUInt | CType::CLong | CType::CSizeT => TypeAnnotation::Named("int".into()),
                        CType::CDouble => TypeAnnotation::Named("float".into()),
                        CType::CBool => TypeAnnotation::Named("bool".into()),
                        CType::CStr => TypeAnnotation::Named("string".into()),
                        CType::CPtr => TypeAnnotation::Named("cptr".into()),
                        CType::CVoid => TypeAnnotation::Void,
                    }),
                    body: Vec::new(), is_static: false, is_abstract: false,
                    visibility: Visibility::Public, has_override_attribute: false, is_exported: false,
                });
            }
            _ => {}
        }
    }
    validate_readonly_properties(items, &classes)?;
    for class in classes.values() {
        if let Some(parent_name) = &class.extends {
            if classes.get(&parent_name.to_ascii_lowercase()).is_some_and(|parent| parent.is_final) {
                return Err(format!("class '{}' cannot extend final class '{}'", class.name, parent_name));
            }
        }
        check_trait_conflicts(class, &traits)?;
    }
    for item in items {
        if let TopLevelItem::Enum(e) = item {
            for interface_name in &e.implements {
                let Some(interface) = classes.get(&interface_name.to_ascii_lowercase()) else {
                    return Err(format!("enum '{}' implements unknown interface '{}'", e.name, interface_name));
                };
                for required in interface.members.iter().filter_map(|member| match member {
                    ClassMember::Method(method) => Some(method), _ => None,
                }) {
                    let implementation = e.methods.iter().find(|method| method.name.eq_ignore_ascii_case(&required.name));
                    if implementation.is_none() {
                        return Err(format!("enum '{}' does not implement '{}::{}'", e.name, interface.name, required.name));
                    }
                }
            }
        }
    }
    for item in items {
        match item {
            TopLevelItem::Function(f) => {
                if f.has_override_attribute {
                    return Err(format!("#[Override] can only be used on methods ('{}')", f.name));
                }
                check_function(f, &functions, &classes, &constants, None)?;
            }
            TopLevelItem::Class(c) => {
                for member in &c.members {
                    if let ClassMember::Method(f) = member {
                        if f.has_override_attribute
                            && !class_method_overrides(c, &f.name, &classes)
                        {
                            return Err(format!(
                                "method '{}::{}' has #[Override] but does not override a parent or interface method",
                                c.name, f.name
                            ));
                        }
                        check_function(f, &functions, &classes, &constants, Some(&c.name))?;
                    }
                }
            }
            TopLevelItem::Interface(c) => {
                for member in &c.members {
                    if let ClassMember::Method(f) = member {
                        // Interface methods are declarations with no implementation body.
                        // Their types are checked against implementing methods elsewhere.
                        if !f.body.is_empty() {
                            check_function(f, &functions, &classes, &constants, None)?;
                        }
                    }
                }
            }
            TopLevelItem::Trait(c) => {
                for member in &c.members {
                    if let ClassMember::Method(f) = member {
                        check_function(f, &functions, &classes, &constants, None)?;
                    }
                }
            }
            TopLevelItem::Enum(e) => {
                for f in &e.methods {
                    if enum_method_writes_case_property(&f.body) {
                        return Err(format!("enum method '{}::{}' cannot modify readonly case properties", e.name, f.name));
                    }
                    check_function(f, &functions, &classes, &constants, Some(&e.name))?;
                }
            }
            TopLevelItem::Statement(stmt) => top_level_statements.push(stmt.clone()),
            _ => {}
        }
    }
    if !top_level_statements.is_empty() {
        let mut vars = constants;
        check_statements(&top_level_statements, &mut vars, &Ty::Mixed, &functions, &classes, "<top-level>", None)?;
    }
    Ok(())
}

fn class_method_overrides(class: &ClassDef, method: &str, classes: &HashMap<String, ClassDef>) -> bool {
    if let Some(parent_name) = &class.extends {
        let mut current = classes.get(&parent_name.to_ascii_lowercase());
        while let Some(parent) = current {
            let has_visible_method = parent.members.iter().any(|member| matches!(member,
                ClassMember::Method(candidate)
                    if candidate.name.eq_ignore_ascii_case(method)
                        && !matches!(candidate.visibility, Visibility::Private)
            ));
            if has_visible_method {
                return true;
            }
            if parent.implements.iter().any(|interface| interface_has_method(interface, method, classes, &mut std::collections::HashSet::new())) {
                return true;
            }
            current = parent.extends.as_ref().and_then(|name| classes.get(&name.to_ascii_lowercase()));
        }
    }

    class.implements.iter().any(|interface| {
        interface_has_method(interface, method, classes, &mut std::collections::HashSet::new())
    })
}

fn validate_readonly_properties(items: &[TopLevelItem], classes: &HashMap<String, ClassDef>) -> Result<(), String> {
    for class in classes.values() {
        for property in class.members.iter().filter_map(|member| match member {
            ClassMember::Property(property) => Some(property),
            _ => None,
        }) {
            let readonly = class.is_readonly || property.is_readonly;
            if class.is_readonly && property.is_static {
                return Err(format!("readonly class '{}' cannot declare static property '${}'", class.name, property.name.trim_start_matches('$')));
            }
            if readonly && property.is_static {
                return Err(format!("readonly property '{}::${}' cannot be static", class.name, property.name.trim_start_matches('$')));
            }
            if readonly && property.ty.is_none() {
                return Err(format!("readonly property '{}::${}' must have a type", class.name, property.name.trim_start_matches('$')));
            }
            if readonly && property.default.is_some() {
                return Err(format!("readonly property '{}::${}' cannot have a default value", class.name, property.name.trim_start_matches('$')));
            }
        }
    }

    for item in items {
        match item {
            TopLevelItem::Class(class) => {
                let mut constructor_initialized = std::collections::HashSet::new();
                if let Some(constructor) = class.members.iter().find_map(|member| match member {
                    ClassMember::Method(method) if method.name.eq_ignore_ascii_case("__construct") => Some(method),
                    _ => None,
                }) {
                    constructor_initialized = definitely_initialized_readonly_properties(&constructor.body, &class.name, classes);
                }
                for method in class.members.iter().filter_map(|member| match member {
                    ClassMember::Method(method) => Some(method),
                    _ => None,
                }) {
                    let mut vars = method_parameter_types(method, Some(&class.name));
                    // A clone is a fresh object copy; PHP explicitly permits
                    // one readonly reinitialization in __clone(). Other
                    // methods start with fields definitely written by the
                    // constructor, so an obvious later write is rejected.
                    let mut initialized = if method.name.eq_ignore_ascii_case("__construct")
                        || method.name.eq_ignore_ascii_case("__clone")
                    {
                        std::collections::HashSet::new()
                    } else {
                        constructor_initialized.clone()
                    };
                    check_readonly_statements(
                        &method.body, &mut vars, &method.name, Some(&class.name), classes, &mut initialized,
                    )?;
                }
            }
            TopLevelItem::Function(function) => {
                let mut vars = method_parameter_types(function, None);
                check_readonly_statements(
                    &function.body, &mut vars, &function.name, None, classes, &mut std::collections::HashSet::new(),
                )?;
            }
            _ => {}
        }
    }

    let mut top_level_vars = HashMap::new();
    let top_level: Vec<Statement> = items.iter().filter_map(|item| match item {
        TopLevelItem::Statement(statement) => Some(statement.clone()),
        _ => None,
    }).collect();
    check_readonly_statements(
        &top_level, &mut top_level_vars, "<top-level>", None, classes, &mut std::collections::HashSet::new(),
    )
}

fn method_parameter_types(method: &FunctionDef, class_context: Option<&str>) -> HashMap<String, Ty> {
    let mut vars: HashMap<String, Ty> = method.params.iter().map(|param| (
        param.name.clone(), param.ty.as_ref().map(ty_from_annotation).unwrap_or(Ty::Mixed),
    )).collect();
    if let Some(class) = class_context {
        vars.insert("$this".into(), Ty::Named(class.to_ascii_lowercase()));
    }
    vars
}

fn check_readonly_statements(
    statements: &[Statement],
    vars: &mut HashMap<String, Ty>,
    function: &str,
    class_context: Option<&str>,
    classes: &HashMap<String, ClassDef>,
    initialized: &mut std::collections::HashSet<String>,
) -> Result<(), String> {
    for statement in statements {
        match statement {
            Statement::Expression(expression) | Statement::Throw(expression) => {
                check_readonly_expression(expression, vars, function, class_context, classes, initialized)?;
            }
            Statement::Return(Some(expression)) => {
                check_readonly_expression(expression, vars, function, class_context, classes, initialized)?;
            }
            Statement::Block(body) => check_readonly_statements(body, vars, function, class_context, classes, initialized)?,
            Statement::If { condition, then_body, else_body } => {
                check_readonly_expression(condition, vars, function, class_context, classes, initialized)?;
                let before = initialized.clone();
                let mut then_initialized = before.clone();
                let mut then_vars = vars.clone();
                check_readonly_statements(then_body, &mut then_vars, function, class_context, classes, &mut then_initialized)?;
                let mut else_initialized = before.clone();
                if let Some(body) = else_body {
                    let mut else_vars = vars.clone();
                    check_readonly_statements(body, &mut else_vars, function, class_context, classes, &mut else_initialized)?;
                }
                *initialized = then_initialized.union(&else_initialized).cloned().collect();
            }
            Statement::While { condition, body } | Statement::DoWhile { condition, body } => {
                check_readonly_expression(condition, vars, function, class_context, classes, initialized)?;
                // Loop bodies are checked for duplicate writes within one
                // pass, but iteration counts and writes reached through
                // escaped aliases are not modeled yet.
                let mut loop_initialized = initialized.clone();
                let mut loop_vars = vars.clone();
                check_readonly_statements(body, &mut loop_vars, function, class_context, classes, &mut loop_initialized)?;
            }
            Statement::For { init, condition, step, body } => {
                for expression in [init.as_ref(), condition.as_ref(), step.as_ref()].into_iter().flatten() {
                    check_readonly_expression(expression, vars, function, class_context, classes, initialized)?;
                }
                let mut loop_initialized = initialized.clone();
                let mut loop_vars = vars.clone();
                check_readonly_statements(body, &mut loop_vars, function, class_context, classes, &mut loop_initialized)?;
            }
            Statement::Foreach { iterable, value, key, body } => {
                check_readonly_expression(iterable, vars, function, class_context, classes, initialized)?;
                if let Some(key) = key {
                    check_readonly_expression(key, vars, function, class_context, classes, initialized)?;
                }
                check_readonly_expression(value, vars, function, class_context, classes, initialized)?;
                let mut loop_initialized = initialized.clone();
                let mut loop_vars = vars.clone();
                check_readonly_statements(body, &mut loop_vars, function, class_context, classes, &mut loop_initialized)?;
            }
            Statement::Switch { scrutinee, cases } => {
                check_readonly_expression(scrutinee, vars, function, class_context, classes, initialized)?;
                let before = initialized.clone();
                let mut paths = Vec::new();
                let has_default = cases.iter().any(|case| case.condition.is_none());
                if !has_default { paths.push(before.clone()); }
                for case in cases {
                    let mut path = before.clone();
                    let mut case_vars = vars.clone();
                    if let Some(condition) = &case.condition {
                        check_readonly_expression(condition, &mut case_vars, function, class_context, classes, &mut path)?;
                    }
                    check_readonly_statements(&case.body, &mut case_vars, function, class_context, classes, &mut path)?;
                    paths.push(path);
                }
                if let Some(first) = paths.first().cloned() {
                    *initialized = paths.iter().skip(1).fold(first, |acc, path| acc.union(path).cloned().collect());
                }
            }
            Statement::Try { body, catches, finally_body } => {
                let before = initialized.clone();
                let mut paths = Vec::new();
                let mut try_initialized = before.clone();
                let mut try_vars = vars.clone();
                check_readonly_statements(body, &mut try_vars, function, class_context, classes, &mut try_initialized)?;
                paths.push(try_initialized);
                for catch in catches {
                    let mut catch_initialized = before.clone();
                    let mut catch_vars = vars.clone();
                    check_readonly_statements(&catch.body, &mut catch_vars, function, class_context, classes, &mut catch_initialized)?;
                    paths.push(catch_initialized);
                }
                if let Some(first) = paths.first().cloned() {
                    *initialized = paths.iter().skip(1).fold(first, |acc, path| acc.union(path).cloned().collect());
                }
                if let Some(finally) = finally_body {
                    check_readonly_statements(finally, vars, function, class_context, classes, initialized)?;
                }
            }
            Statement::Print(expressions) => for expression in expressions {
                check_readonly_expression(expression, vars, function, class_context, classes, initialized)?;
            },
            Statement::Return(None) | Statement::Break(_) | Statement::Continue(_) | Statement::Label(_) | Statement::Goto(_) => {}
        }
    }
    Ok(())
}

fn check_readonly_expression(
    expression: &Expression,
    vars: &mut HashMap<String, Ty>,
    function: &str,
    class_context: Option<&str>,
    classes: &HashMap<String, ClassDef>,
    initialized: &mut std::collections::HashSet<String>,
) -> Result<(), String> {
    match expression {
        Expression::Assign { target, value } => {
            if let Some((object, property, indirect)) = readonly_property_path(target) {
                if let Some(class_name) = access_object_class(object, vars, classes) {
                    if let Some((owner, property_def)) = resolve_property(&class_name, property, classes) {
                        let owner_readonly = classes.get(&owner.to_ascii_lowercase()).is_some_and(|class| class.is_readonly);
                        if property_def.is_readonly || owner_readonly {
                            if indirect {
                                return Err(format!("cannot modify readonly property '{}::${}' indirectly", owner, property_def.name.trim_start_matches('$')));
                            }
                            let allowed = class_context.is_some_and(|context| is_subclass_or_same(context, owner, classes));
                            if !allowed {
                                return Err(format!(
                                    "cannot modify readonly property '{}::${}' outside its declaring or child class scope",
                                    owner, property_def.name.trim_start_matches('$')
                                ));
                            }
                            let receiver = match object {
                                Expression::Variable(name) => name.clone(),
                                _ => format!("{:?}", object),
                            };
                            let key = format!("{}::{}::{}", owner.to_ascii_lowercase(), receiver, property_def.name.to_ascii_lowercase());
                            if !initialized.insert(key) {
                                return Err(format!("readonly property '{}::${}' is initialized more than once", owner, property_def.name.trim_start_matches('$')));
                            }
                        }
                    }
                }
            }
            check_readonly_expression(target, vars, function, class_context, classes, initialized)?;
            check_readonly_expression(value, vars, function, class_context, classes, initialized)?;
            if let Expression::Variable(name) = target.as_ref() {
                vars.insert(name.clone(), infer(value, vars, &HashMap::new(), classes));
            }
        }
        Expression::BinaryOp { left, right, .. } => {
            check_readonly_expression(left, vars, function, class_context, classes, initialized)?;
            check_readonly_expression(right, vars, function, class_context, classes, initialized)?;
        }
        Expression::UnaryOp { expr, .. } | Expression::Cast { expr, .. } | Expression::Reference(expr)
        | Expression::UnpackArgument { value: expr } => check_readonly_expression(expr, vars, function, class_context, classes, initialized)?,
        Expression::FunctionCall { name, args } | Expression::MethodCall { object: name, args, .. } => {
            check_readonly_expression(name, vars, function, class_context, classes, initialized)?;
            for arg in args { check_readonly_expression(arg, vars, function, class_context, classes, initialized)?; }
        }
        Expression::NamedArgument { value, .. } => check_readonly_expression(value, vars, function, class_context, classes, initialized)?,
        Expression::FirstClassCallable { target } => check_readonly_expression(target, vars, function, class_context, classes, initialized)?,
        Expression::PropertyAccess { object, .. } => check_readonly_expression(object, vars, function, class_context, classes, initialized)?,
        Expression::New { args, .. } => for arg in args { check_readonly_expression(arg, vars, function, class_context, classes, initialized)?; },
        Expression::Ternary { condition, then_expr, else_expr } => {
            check_readonly_expression(condition, vars, function, class_context, classes, initialized)?;
            let mut then_initialized = initialized.clone();
            let mut then_vars = vars.clone();
            check_readonly_expression(then_expr, &mut then_vars, function, class_context, classes, &mut then_initialized)?;
            let mut else_initialized = initialized.clone();
            let mut else_vars = vars.clone();
            check_readonly_expression(else_expr, &mut else_vars, function, class_context, classes, &mut else_initialized)?;
            *initialized = then_initialized.union(&else_initialized).cloned().collect();
        }
        Expression::Match { scrutinee, arms } => {
            check_readonly_expression(scrutinee, vars, function, class_context, classes, initialized)?;
            let before = initialized.clone();
            let mut paths = Vec::new();
            for arm in arms {
                let mut path = before.clone();
                let mut arm_vars = vars.clone();
                for condition in &arm.conditions {
                    check_readonly_expression(condition, &mut arm_vars, function, class_context, classes, &mut path)?;
                }
                check_readonly_expression(&arm.body, &mut arm_vars, function, class_context, classes, &mut path)?;
                paths.push(path);
            }
            if let Some(first) = paths.first().cloned() {
                *initialized = paths.iter().skip(1).fold(first, |acc, path| acc.union(path).cloned().collect());
            }
        }
        Expression::ArrayLiteral(elements) => for element in elements {
            if let Some(key) = &element.key { check_readonly_expression(key, vars, function, class_context, classes, initialized)?; }
            check_readonly_expression(&element.value, vars, function, class_context, classes, initialized)?;
        },
        Expression::ArrayAccess { array, index } => {
            check_readonly_expression(array, vars, function, class_context, classes, initialized)?;
            check_readonly_expression(index, vars, function, class_context, classes, initialized)?;
        }
        Expression::Closure { body, .. } => {
            let mut closure_vars = vars.clone();
            let mut closure_initialized = initialized.clone();
            check_readonly_statements(body, &mut closure_vars, function, class_context, classes, &mut closure_initialized)?;
        }
        Expression::ArrowFunction { body, .. } => {
            let mut closure_vars = vars.clone();
            let mut closure_initialized = initialized.clone();
            check_readonly_expression(body, &mut closure_vars, function, class_context, classes, &mut closure_initialized)?;
        }
        Expression::InstanceOf { expr, .. } => check_readonly_expression(expr, vars, function, class_context, classes, initialized)?,
        Expression::IntLiteral(_) | Expression::FloatLiteral(_) | Expression::StringLiteral(_) | Expression::BoolLiteral(_)
        | Expression::NullLiteral | Expression::Variable(_) => {}
    }
    Ok(())
}

fn readonly_property_path(expression: &Expression) -> Option<(&Expression, &str, bool)> {
    match expression {
        Expression::PropertyAccess { object, property } => Some((object, property, false)),
        Expression::ArrayAccess { array, .. } => readonly_property_path(array).map(|(object, property, _)| (object, property, true)),
        _ => None,
    }
}

fn definitely_initialized_readonly_properties(
    statements: &[Statement],
    class_context: &str,
    classes: &HashMap<String, ClassDef>,
) -> std::collections::HashSet<String> {
    fn scan_expression(expression: &Expression, class_context: &str, classes: &HashMap<String, ClassDef>, initialized: &mut std::collections::HashSet<String>) {
        match expression {
            Expression::Assign { target, value } => {
                if let Some((Expression::Variable(receiver), property, false)) = readonly_property_path(target) {
                    if receiver == "$this" {
                        if let Some((owner, definition)) = resolve_property(class_context, property, classes) {
                            let owner_readonly = classes.get(&owner.to_ascii_lowercase()).is_some_and(|class| class.is_readonly);
                            if definition.is_readonly || owner_readonly {
                                initialized.insert(format!("{}::$this::{}", owner.to_ascii_lowercase(), definition.name.to_ascii_lowercase()));
                            }
                        }
                    }
                }
                scan_expression(value, class_context, classes, initialized);
            }
            Expression::BinaryOp { left, right, .. } => {
                scan_expression(left, class_context, classes, initialized);
                scan_expression(right, class_context, classes, initialized);
            }
            Expression::Ternary { condition, then_expr, else_expr } => {
                scan_expression(condition, class_context, classes, initialized);
                let mut then_path = initialized.clone();
                scan_expression(then_expr, class_context, classes, &mut then_path);
                let mut else_path = initialized.clone();
                scan_expression(else_expr, class_context, classes, &mut else_path);
                *initialized = then_path.intersection(&else_path).cloned().collect();
            }
            Expression::FunctionCall { name, args } => {
                scan_expression(name, class_context, classes, initialized);
                for arg in args { scan_expression(arg, class_context, classes, initialized); }
            }
            Expression::MethodCall { object, args, .. } => {
                scan_expression(object, class_context, classes, initialized);
                for arg in args { scan_expression(arg, class_context, classes, initialized); }
            }
            Expression::ArrayLiteral(elements) => for element in elements {
                if let Some(key) = &element.key { scan_expression(key, class_context, classes, initialized); }
                scan_expression(&element.value, class_context, classes, initialized);
            },
            Expression::ArrayAccess { array, index } => {
                scan_expression(array, class_context, classes, initialized);
                scan_expression(index, class_context, classes, initialized);
            }
            Expression::UnaryOp { expr, .. } | Expression::Cast { expr, .. } | Expression::Reference(expr)
            | Expression::NamedArgument { value: expr, .. } | Expression::UnpackArgument { value: expr }
            | Expression::InstanceOf { expr, .. } => scan_expression(expr, class_context, classes, initialized),
            Expression::PropertyAccess { object, .. } => scan_expression(object, class_context, classes, initialized),
            Expression::New { args, .. } => for arg in args { scan_expression(arg, class_context, classes, initialized); },
            Expression::Match { scrutinee, arms } => {
                scan_expression(scrutinee, class_context, classes, initialized);
                let before = initialized.clone();
                let paths: Vec<_> = arms.iter().map(|arm| {
                    let mut path = before.clone();
                    for condition in &arm.conditions { scan_expression(condition, class_context, classes, &mut path); }
                    scan_expression(&arm.body, class_context, classes, &mut path);
                    path
                }).collect();
                if let Some(first) = paths.first().cloned() {
                    *initialized = paths.iter().skip(1).fold(first, |acc, path| acc.intersection(path).cloned().collect());
                }
            }
            Expression::Closure { .. } | Expression::ArrowFunction { .. } | Expression::FirstClassCallable { .. }
            | Expression::IntLiteral(_) | Expression::FloatLiteral(_) | Expression::StringLiteral(_)
            | Expression::BoolLiteral(_) | Expression::NullLiteral | Expression::Variable(_) => {}
        }
    }

    let mut initialized = std::collections::HashSet::new();
    for statement in statements {
        match statement {
            Statement::Expression(expression) | Statement::Throw(expression) => scan_expression(expression, class_context, classes, &mut initialized),
            Statement::Return(Some(expression)) => scan_expression(expression, class_context, classes, &mut initialized),
            Statement::Block(body) => {
                let nested = definitely_initialized_readonly_properties(body, class_context, classes);
                initialized.extend(nested);
            }
            Statement::If { condition, then_body, else_body } => {
                scan_expression(condition, class_context, classes, &mut initialized);
                let before = initialized.clone();
                let then_path = definitely_initialized_readonly_properties(then_body, class_context, classes);
                let mut then_path = before.union(&then_path).cloned().collect::<std::collections::HashSet<_>>();
                let else_writes = else_body.as_ref().map(|body| definitely_initialized_readonly_properties(body, class_context, classes));
                let mut else_path = before.clone();
                if let Some(else_writes) = else_writes { else_path.extend(else_writes); }
                then_path.retain(|item| else_path.contains(item));
                initialized = then_path;
            }
            // Loops may run zero times or multiple times; we do not use their
            // assignments as proof that a property is definitely initialized.
            Statement::While { condition, .. } | Statement::DoWhile { condition, .. } => scan_expression(condition, class_context, classes, &mut initialized),
            Statement::For { init, condition, step, .. } => for expression in [init.as_ref(), condition.as_ref(), step.as_ref()].into_iter().flatten() {
                scan_expression(expression, class_context, classes, &mut initialized);
            },
            Statement::Foreach { iterable, .. } => scan_expression(iterable, class_context, classes, &mut initialized),
            Statement::Switch { scrutinee, cases } => {
                scan_expression(scrutinee, class_context, classes, &mut initialized);
                let before = initialized.clone();
                let has_default = cases.iter().any(|case| case.condition.is_none());
                let mut paths: Vec<_> = cases.iter().map(|case| {
                    let mut path = before.clone();
                    if let Some(condition) = &case.condition { scan_expression(condition, class_context, classes, &mut path); }
                    path.extend(definitely_initialized_readonly_properties(&case.body, class_context, classes));
                    path
                }).collect();
                if !has_default { paths.push(before); }
                if let Some(first) = paths.first().cloned() {
                    initialized = paths.iter().skip(1).fold(first, |acc, path| acc.intersection(path).cloned().collect());
                }
            }
            Statement::Try { body, catches, finally_body } => {
                let before = initialized.clone();
                let mut paths = vec![before.union(&definitely_initialized_readonly_properties(body, class_context, classes)).cloned().collect()];
                paths.extend(catches.iter().map(|catch| before.union(&definitely_initialized_readonly_properties(&catch.body, class_context, classes)).cloned().collect()));
                if let Some(first) = paths.first().cloned() {
                    initialized = paths.iter().skip(1).fold(first, |acc, path| acc.intersection(path).cloned().collect());
                }
                if let Some(finally) = finally_body {
                    initialized.extend(definitely_initialized_readonly_properties(finally, class_context, classes));
                }
            }
            Statement::Print(expressions) => for expression in expressions { scan_expression(expression, class_context, classes, &mut initialized); },
            Statement::Return(None) | Statement::Break(_) | Statement::Continue(_) | Statement::Label(_) | Statement::Goto(_) => {}
        }
    }
    initialized
}

fn validate_enum_definition(enum_def: &EnumDef) -> Result<(), String> {
    let backed_type = enum_def.backed_type.as_deref();
    if backed_type.is_some_and(|ty| !ty.eq_ignore_ascii_case("int") && !ty.eq_ignore_ascii_case("string")) {
        return Err(format!("enum '{}' must be backed by int or string", enum_def.name));
    }
    let mut names = std::collections::HashSet::new();
    let mut values = std::collections::HashSet::new();
    for case in &enum_def.cases {
        if !names.insert(case.name.clone()) {
            return Err(format!("enum '{}' declares case '{}' more than once", enum_def.name, case.name));
        }
        match (backed_type, &case.value) {
            (None, Some(_)) => return Err(format!("unit enum case '{}::{}' cannot have a backing value", enum_def.name, case.name)),
            (Some(_), None) => return Err(format!("backed enum case '{}::{}' must have a value", enum_def.name, case.name)),
            (Some(ty), Some(value)) => {
                let (key, actual_type) = match value {
                    Expression::IntLiteral(value) => (Some(format!("i:{value}")), "int"),
                    Expression::StringLiteral(value) => (Some(format!("s:{value}")), "string"),
                    Expression::UnaryOp { op: UnaryOperator::Neg, expr } => match expr.as_ref() {
                        Expression::IntLiteral(value) => (Some(format!("i:{}", -*value)), "int"),
                        _ => (None, "unsupported"),
                    },
                    _ => (None, "unsupported"),
                };
                if actual_type != "unsupported" && !ty.eq_ignore_ascii_case(actual_type) {
                    return Err(format!("backing value of '{}::{}' must be {}", enum_def.name, case.name, ty));
                }
                if actual_type == "unsupported" {
                    return Err(format!("backing value of '{}::{}' must be a compile-time {} literal", enum_def.name, case.name, ty));
                }
                if let Some(key) = key {
                    if !values.insert(key) {
                        return Err(format!("enum '{}' has a duplicate backing value", enum_def.name));
                    }
                }
            }
            (None, None) => {}
        }
    }
    if enum_def.methods.iter().any(|method| ["cases", "from", "tryfrom"].iter().any(|reserved| method.name.eq_ignore_ascii_case(reserved))) {
        return Err(format!("enum '{}' cannot redeclare built-in enum method cases(), from(), or tryFrom()", enum_def.name));
    }
    if enum_def.methods.iter().any(|method| ["__construct", "__destruct"].iter().any(|reserved| method.name.eq_ignore_ascii_case(reserved))) {
        return Err(format!("enum '{}' cannot declare a constructor or destructor", enum_def.name));
    }
    Ok(())
}

fn enum_case_names(class: &ClassDef) -> Option<Vec<String>> {
    let has_readonly_name = class.members.iter().any(|member| matches!(member,
        ClassMember::Property(property) if property.name == "name" && property.is_readonly
    ));
    if !has_readonly_name { return None; }
    Some(class.members.iter().filter_map(|member| match member {
        ClassMember::Constant(constant) => Some(constant.name.clone()),
        _ => None,
    }).collect())
}

fn enum_method_writes_case_property(statements: &[Statement]) -> bool {
    fn scan_expr(expression: &Expression) -> bool {
        match expression {
            Expression::Assign { target, value } => {
                let writes_case_slot = matches!(target.as_ref(), Expression::PropertyAccess { object, property }
                    if matches!(object.as_ref(), Expression::Variable(name) if name == "$this")
                        && (property == "name" || property == "value"));
                writes_case_slot || scan_expr(target) || scan_expr(value)
            }
            Expression::BinaryOp { left, right, .. } => scan_expr(left) || scan_expr(right),
            Expression::UnaryOp { expr, .. } | Expression::Cast { expr, .. } | Expression::Reference(expr) => scan_expr(expr),
            Expression::PropertyAccess { object, .. } => scan_expr(object),
            Expression::ArrayAccess { array, index } => scan_expr(array) || scan_expr(index),
            Expression::FunctionCall { name, args } => scan_expr(name) || args.iter().any(scan_expr),
            Expression::MethodCall { object, args, .. } => scan_expr(object) || args.iter().any(scan_expr),
            Expression::ArrayLiteral(elements) => elements.iter().any(|element| element.key.as_ref().is_some_and(scan_expr) || scan_expr(&element.value)),
            Expression::Ternary { condition, then_expr, else_expr } => scan_expr(condition) || scan_expr(then_expr) || scan_expr(else_expr),
            Expression::Match { scrutinee, arms } => scan_expr(scrutinee) || arms.iter().any(|arm| arm.conditions.iter().any(scan_expr) || scan_expr(&arm.body)),
            Expression::NamedArgument { value, .. } | Expression::UnpackArgument { value } => scan_expr(value),
            Expression::FirstClassCallable { target } => scan_expr(target),
            Expression::New { args, .. } => args.iter().any(scan_expr),
            Expression::InstanceOf { expr, .. } => scan_expr(expr),
            Expression::Closure { body, .. } => enum_method_writes_case_property(body),
            Expression::ArrowFunction { body, .. } => scan_expr(body),
            Expression::IntLiteral(_) | Expression::FloatLiteral(_) | Expression::StringLiteral(_) | Expression::BoolLiteral(_)
            | Expression::NullLiteral | Expression::Variable(_) => false,
        }
    }
    statements.iter().any(|statement| match statement {
        Statement::Expression(expression) | Statement::Throw(expression) => scan_expr(expression),
        Statement::Return(Some(expression)) => scan_expr(expression),
        Statement::Block(body) | Statement::While { body, .. } | Statement::DoWhile { body, .. }
        | Statement::For { body, .. } | Statement::Foreach { body, .. } => enum_method_writes_case_property(body),
        Statement::If { condition, then_body, else_body } => scan_expr(condition) || enum_method_writes_case_property(then_body)
            || else_body.as_ref().is_some_and(|body| enum_method_writes_case_property(body)),
        Statement::Switch { scrutinee, cases } => scan_expr(scrutinee) || cases.iter().any(|case| enum_method_writes_case_property(&case.body)),
        Statement::Try { body, catches, finally_body } => enum_method_writes_case_property(body)
            || catches.iter().any(|catch| enum_method_writes_case_property(&catch.body))
            || finally_body.as_ref().is_some_and(|body| enum_method_writes_case_property(body)),
        Statement::Print(expressions) => expressions.iter().any(scan_expr),
        Statement::Return(None) | Statement::Break(_) | Statement::Continue(_) | Statement::Label(_) | Statement::Goto(_) => false,
    })
}

fn interface_has_method(
    interface: &str,
    method: &str,
    classes: &HashMap<String, ClassDef>,
    seen: &mut std::collections::HashSet<String>,
) -> bool {
    let key = interface.trim_start_matches('\\').to_ascii_lowercase();
    if !seen.insert(key.clone()) {
        return false;
    }
    let Some(definition) = classes.get(&key) else { return false; };
    if definition.members.iter().any(|member| matches!(member,
        ClassMember::Method(candidate) if candidate.name.eq_ignore_ascii_case(method)
    )) {
        return true;
    }
    definition.implements.iter().any(|parent| interface_has_method(parent, method, classes, seen))
}

fn validate_item_labels(items: &[TopLevelItem]) -> Result<(), String> {
    let mut top_level = Vec::new();
    for item in items {
        match item {
            TopLevelItem::Function(function) => validate_label_scope(&function.body, &function.name)?,
            TopLevelItem::Class(class) => for member in &class.members {
                if let ClassMember::Method(function) = member {
                    validate_label_scope(&function.body, &format!("{}::{}", class.name, function.name))?;
                }
            },
            TopLevelItem::Interface(interface) => for member in &interface.members {
                if let ClassMember::Method(function) = member {
                    validate_label_scope(&function.body, &format!("{}::{}", interface.name, function.name))?;
                }
            },
            TopLevelItem::Trait(trait_def) => for member in &trait_def.members {
                if let ClassMember::Method(function) = member {
                    validate_label_scope(&function.body, &format!("{}::{}", trait_def.name, function.name))?;
                }
            },
            TopLevelItem::Enum(enum_def) => for function in &enum_def.methods {
                validate_label_scope(&function.body, &format!("{}::{}", enum_def.name, function.name))?;
            },
            TopLevelItem::Statement(statement) => top_level.push(statement.clone()),
            _ => {}
        }
    }
    if !top_level.is_empty() {
        validate_label_scope(&top_level, "<top-level>")?;
    }
    Ok(())
}

fn validate_label_scope(stmts: &[Statement], function: &str) -> Result<(), String> {
    fn gather(stmts: &[Statement], function: &str, labels: &mut std::collections::HashSet<String>, gotos: &mut Vec<String>) -> Result<(), String> {
        for stmt in stmts {
            match stmt {
                Statement::Label(name) => {
                    if !labels.insert(name.clone()) {
                        return Err(format!("duplicate label '{}' in '{}'", name, function));
                    }
                }
                Statement::Goto(name) => gotos.push(name.clone()),
                Statement::Block(body) => gather(body, function, labels, gotos)?,
                Statement::If { then_body, else_body, .. } => {
                    gather(then_body, function, labels, gotos)?;
                    if let Some(body) = else_body { gather(body, function, labels, gotos)?; }
                }
                Statement::While { body, .. } | Statement::DoWhile { body, .. } | Statement::For { body, .. }
                | Statement::Foreach { body, .. } => gather(body, function, labels, gotos)?,
                Statement::Switch { cases, .. } => for case in cases { gather(&case.body, function, labels, gotos)?; },
                Statement::Try { body, catches, finally_body } => {
                    gather(body, function, labels, gotos)?;
                    for catch in catches { gather(&catch.body, function, labels, gotos)?; }
                    if let Some(body) = finally_body { gather(body, function, labels, gotos)?; }
                }
                _ => {}
            }
        }
        Ok(())
    }
    let mut labels = std::collections::HashSet::new();
    let mut gotos = Vec::new();
    gather(stmts, function, &mut labels, &mut gotos)?;
    for target in gotos {
        if !labels.contains(&target) {
            return Err(format!("undefined label '{}' in '{}'", target, function));
        }
    }
    Ok(())
}

fn check_trait_conflicts(class: &ClassDef, traits: &HashMap<String, TraitDef>) -> Result<(), String> {
    let own_methods: std::collections::HashSet<String> = class.members.iter().filter_map(|member| match member {
        ClassMember::Method(method) => Some(method.name.to_ascii_lowercase()),
        _ => None,
    }).collect();
    for member in &class.members {
        let ClassMember::TraitUse { traits: used, adaptations } = member else { continue; };
        let mut providers: HashMap<String, Vec<String>> = HashMap::new();
        for trait_name in used {
            if let Some(trait_def) = traits.get(&trait_name.to_ascii_lowercase()) {
                for method in trait_def.members.iter().filter_map(|member| match member {
                    ClassMember::Method(method) => Some(method),
                    _ => None,
                }) {
                    providers.entry(method.name.to_ascii_lowercase()).or_default().push(trait_name.clone());
                }
            }
        }
        for (method, sources) in providers {
            if sources.len() < 2 || own_methods.contains(&method) { continue; }
            let resolved = adaptations.iter().any(|adaptation| match adaptation {
                TraitAdaptation::InsteadOf { trait_name: winner, method: adapted, instead_of } => {
                    adapted.eq_ignore_ascii_case(&method)
                        && sources.iter().any(|source| source.eq_ignore_ascii_case(winner))
                        && sources.iter().filter(|source| !source.eq_ignore_ascii_case(winner))
                            .all(|source| instead_of.iter().any(|loser| loser.eq_ignore_ascii_case(source)))
                }
                _ => false,
            });
            if !resolved {
                return Err(format!(
                    "class '{}' has unresolved trait method conflict '{}' from {}",
                    class.name, method, sources.join(", ")
                ));
            }
        }
    }
    Ok(())
}

fn check_function(f: &FunctionDef, functions: &HashMap<String, FunctionDef>, classes: &HashMap<String, ClassDef>, constants: &HashMap<String, Ty>, class_context: Option<&str>) -> Result<(), String> {
    if f.params.iter().any(|p| p.by_ref && p.variadic) {
        return Err(format!("by-reference variadic parameters are not supported in '{}'", f.name));
    }
    if f.is_abstract {
        return Ok(());
    }
    let mut vars = HashMap::new();
    vars.extend(constants.iter().map(|(name, ty)| (name.clone(), ty.clone())));
    for p in &f.params {
        let ty = p.ty.as_ref().map(ty_from_annotation).unwrap_or(Ty::Mixed);
        if let Some(default) = &p.default {
            let actual = infer(default, &vars, functions, classes);
            if !compatible_with_hierarchy(&ty, &actual, classes) {
                return Err(format!(
                    "default value for parameter '${}' of '{}' has type {}, expected {}",
                    p.name, f.name, show(&actual), show(&ty)
                ));
            }
        }
        vars.insert(p.name.clone(), ty);
    }
    if let Some(class) = class_context { vars.insert("$this".into(), Ty::Named(class.to_string())); }
    let ret = f.return_type.as_ref().map(ty_from_annotation).unwrap_or(Ty::Mixed);
    check_statements(&f.body, &mut vars, &ret, functions, classes, &f.name, class_context)?;
    if ret == Ty::Never && !always_terminates(&f.body) {
        return Err(format!("never function '{}' can complete normally", f.name));
    }
    if !matches!(ret, Ty::Mixed | Ty::Void | Ty::Never) && !always_terminates(&f.body) {
        return Err(format!("function '{}' may complete without returning {}", f.name, show(&ret)));
    }
    Ok(())
}

fn always_terminates(stmts: &[Statement]) -> bool {
    stmts.iter().any(|stmt| match stmt {
        Statement::Return(_) | Statement::Throw(_) => true,
        Statement::Block(body) => always_terminates(body),
        Statement::If { then_body, else_body: Some(else_body), .. } => {
            always_terminates(then_body) && always_terminates(else_body)
        }
        Statement::Try { body, catches, finally_body } => {
            if let Some(finally_body) = finally_body {
                always_terminates(finally_body)
            } else {
                always_terminates(body) && catches.iter().all(|c| always_terminates(&c.body))
            }
        }
        // With fallthrough, every case entry eventually reaches the last case
        // body, so a switch terminates when it has a default, nothing can
        // break/continue out of it, and its final body terminates.
        Statement::Switch { cases, .. } => {
            cases.iter().any(|c| c.condition.is_none())
                && !cases.iter().any(|c| contains_break_or_continue(&c.body))
                && cases.last().is_some_and(|c| always_terminates(&c.body))
        }
        // An infinite loop never completes normally unless something breaks
        // out of it (conservatively: any `break`, or a multi-level continue).
        Statement::While { condition: Expression::BoolLiteral(true), body }
        | Statement::DoWhile { condition: Expression::BoolLiteral(true), body }
        | Statement::For { condition: None, body, .. } => !escapes_loop(body),
        _ => false,
    })
}

fn escapes_loop(stmts: &[Statement]) -> bool {
    stmts.iter().any(|stmt| match stmt {
        Statement::Break(_) => true,
        Statement::Continue(n) => n.is_some_and(|n| n > 1),
        Statement::Block(body) | Statement::While { body, .. } | Statement::DoWhile { body, .. } | Statement::For { body, .. } | Statement::Foreach { body, .. } => escapes_loop(body),
        Statement::If { then_body, else_body, .. } => escapes_loop(then_body) || else_body.as_ref().is_some_and(|b| escapes_loop(b)),
        Statement::Switch { cases, .. } => cases.iter().any(|c| escapes_loop(&c.body)),
        Statement::Try { body, catches, finally_body } => {
            escapes_loop(body)
                || catches.iter().any(|c| escapes_loop(&c.body))
                || finally_body.as_ref().is_some_and(|b| escapes_loop(b))
        }
        _ => false,
    })
}

/// Conservative: true if any break/continue appears anywhere in `stmts`,
/// including inside nested loops (which could target an outer level).
fn contains_break_or_continue(stmts: &[Statement]) -> bool {
    stmts.iter().any(|stmt| match stmt {
        Statement::Break(_) | Statement::Continue(_) => true,
        Statement::Block(body) | Statement::While { body, .. } | Statement::DoWhile { body, .. } | Statement::For { body, .. } => contains_break_or_continue(body),
        Statement::Foreach { body, .. } => contains_break_or_continue(body),
        Statement::If { then_body, else_body, .. } => contains_break_or_continue(then_body) || else_body.as_ref().is_some_and(|b| contains_break_or_continue(b)),
        Statement::Switch { cases, .. } => cases.iter().any(|c| contains_break_or_continue(&c.body)),
        Statement::Try { body, catches, finally_body } => {
            contains_break_or_continue(body)
                || catches.iter().any(|c| contains_break_or_continue(&c.body))
                || finally_body.as_ref().is_some_and(|b| contains_break_or_continue(b))
        }
        _ => false,
    })
}

fn check_statements(
    stmts: &[Statement], vars: &mut HashMap<String, Ty>, ret: &Ty,
    functions: &HashMap<String, FunctionDef>, classes: &HashMap<String, ClassDef>, function: &str,
    class_context: Option<&str>,
) -> Result<(), String> {
    for stmt in stmts {
        match stmt {
            Statement::Return(value) => match (ret, value) {
                (Ty::Void, Some(_)) => return Err(format!("void function '{}' cannot return a value", function)),
                (Ty::Never, _) => return Err(format!("never function '{}' cannot return", function)),
                (_, None) if !matches!(ret, Ty::Mixed | Ty::Void) => {
                    return Err(format!("function '{}' must return {}", function, show(ret)));
                }
                (_, Some(expr)) => {
                    check_call_args(expr, vars, functions, classes, class_context)?;
                    let actual = infer(expr, vars, functions, classes);
                    if !compatible_with_hierarchy(ret, &actual, classes) {
                        return Err(format!("function '{}' returns {}, expected {}", function, show(&actual), show(ret)));
                    }
                }
                _ => {}
            },
            Statement::Expression(expr) => {
                check_call_args(expr, vars, functions, classes, class_context)?;
                if let Expression::Assign { target, value } = expr {
                    let actual = infer(value, vars, functions, classes);
                    if let Expression::Variable(name) = target.as_ref() {
                        if let Some(expected) = vars.get(name) {
                            if !compatible_with_hierarchy(expected, &actual, classes) {
                                return Err(format!("cannot assign {} to ${} of type {}", show(&actual), name, show(expected)));
                            }
                        }
                        vars.insert(name.clone(), actual.clone());
                    }
                    if let Expression::PropertyAccess { object, property } = target.as_ref() {
                        if let Some(expected) = property_type(object, property, vars, functions, classes) {
                            if !compatible_with_hierarchy(&expected, &actual, classes) {
                                return Err(format!("cannot assign {} to property '{}' of type {}", show(&actual), property, show(&expected)));
                            }
                        }
                    }
                }
            }
            Statement::Block(body) => check_statements(body, vars, ret, functions, classes, function, class_context)?,
            Statement::If { condition, then_body, else_body } => {
                let mut then_vars = vars.clone();
                narrow_condition(condition, &mut then_vars, true);
                check_call_args(condition, vars, functions, classes, class_context)?;
                check_statements(then_body, &mut then_vars, ret, functions, classes, function, class_context)?;
                if let Some(body) = else_body {
                    let mut else_vars = vars.clone();
                    narrow_condition(condition, &mut else_vars, false);
                    check_statements(body, &mut else_vars, ret, functions, classes, function, class_context)?;
                } else if always_terminates(then_body) {
                    // If the true branch cannot continue, subsequent code is
                    // reached only when the guard is false.
                    narrow_condition(condition, vars, false);
                }
            }
            Statement::While { condition, body } | Statement::DoWhile { condition, body } => {
                check_call_args(condition, vars, functions, classes, class_context)?;
                check_statements(body, &mut vars.clone(), ret, functions, classes, function, class_context)?;
            }
            Statement::For { init, condition, step, body } => {
                for expr in [init.as_ref(), condition.as_ref(), step.as_ref()].into_iter().flatten() {
                    check_call_args(expr, vars, functions, classes, class_context)?;
                }
                check_statements(body, &mut vars.clone(), ret, functions, classes, function, class_context)?;
            }
            Statement::Foreach { iterable, body, .. } => {
                check_call_args(iterable, vars, functions, classes, class_context)?;
                check_statements(body, &mut vars.clone(), ret, functions, classes, function, class_context)?;
            }
            Statement::Switch { scrutinee, cases } => {
                check_call_args(scrutinee, vars, functions, classes, class_context)?;
                for case in cases {
                    if let Some(condition) = &case.condition { check_call_args(condition, vars, functions, classes, class_context)?; }
                    check_statements(&case.body, &mut vars.clone(), ret, functions, classes, function, class_context)?;
                }
            }
            Statement::Try { body, catches, finally_body } => {
                check_statements(body, &mut vars.clone(), ret, functions, classes, function, class_context)?;
                for catch in catches {
                    let mut catch_vars = vars.clone();
                    if let Some(variable) = &catch.variable {
                        if let Some(ty) = catch.types.first() {
                            catch_vars.insert(variable.clone(), Ty::Named(ty.clone()));
                        }
                    }
                    check_statements(&catch.body, &mut catch_vars, ret, functions, classes, function, class_context)?;
                }
                if let Some(body) = finally_body { check_statements(body, &mut vars.clone(), ret, functions, classes, function, class_context)?; }
            }
            Statement::Print(exprs) => for expr in exprs { check_call_args(expr, vars, functions, classes, class_context)?; },
            Statement::Throw(expr) => {
                check_call_args(expr, vars, functions, classes, class_context)?;
                let thrown = infer(expr, vars, functions, classes);
                if !is_throwable(&thrown, classes) {
                    return Err(format!("cannot throw {}: expected a Throwable object", show(&thrown)));
                }
            }
            Statement::Break(_) | Statement::Continue(_) | Statement::Label(_) | Statement::Goto(_) => {}
        }
    }
    Ok(())
}

fn check_call_args(expr: &Expression, vars: &HashMap<String, Ty>, functions: &HashMap<String, FunctionDef>, classes: &HashMap<String, ClassDef>, class_context: Option<&str>) -> Result<(), String> {
    match expr {
        Expression::New { class, args } => {
            if let Some(class_def) = classes.get(&class.to_ascii_lowercase()) {
                if let Some(ctor) = resolve_method(class_def, "__construct", classes) {
                    let owner = resolve_method_owner(class_def, "__construct", classes).unwrap_or(&class_def.name);
                    if !visibility_allowed(&ctor.visibility, owner, class_context, classes) {
                        return Err(format!("cannot access {} constructor of '{}' from {}", visibility_name(&ctor.visibility), class_def.name, class_context.unwrap_or("global scope")));
                    }
                    let expanded = expand_static_call_args(args)?;
                    let mapping = map_call_arguments(&expanded, &ctor.params, &format!("{}::__construct", class_def.name))?;
                    for (i, arg) in expanded.iter().enumerate() {
                        if let Some(param) = mapping[i].and_then(|idx| ctor.params.get(idx)) {
                            if param.by_ref {
                                if param.variadic { return Err("by-reference variadic constructor parameters are not supported".into()); }
                                ensure_local_variable_argument(arg, "constructor", vars)?;
                            }
                            if let Some(annotation) = &param.ty {
                                let expected = ty_from_annotation(annotation);
                                let actual = infer(call_arg_value(arg), vars, functions, classes);
                                if !compatible_with_hierarchy(&expected, &actual, classes) {
                                    return Err(format!("argument {} for '${}' to constructor '{}::__construct' has type {}, expected {}", i + 1, param.name.trim_start_matches('$'), class_def.name, show(&actual), show(&expected)));
                                }
                            }
                        }
                    }
                }
            }
            for arg in args { check_call_args(arg, vars, functions, classes, class_context)?; }
        }
        Expression::FunctionCall { name, args } => {
            if let Expression::Variable(callee) = name.as_ref() {
                if callee.trim_start_matches('\\').eq_ignore_ascii_case("unset") {
                    if args.is_empty() || args.iter().any(|arg| !matches!(arg, Expression::Variable(name) if name.starts_with('$'))) {
                        return Err("unset() currently requires one or more simple local variables".into());
                    }
                    return Ok(());
                }
                if callee.trim_start_matches('\\').eq_ignore_ascii_case("array_pop") {
                    let [Expression::Variable(array_name)] = args.as_slice() else {
                        return Err("array_pop() requires exactly one array variable argument".into());
                    };
                    let actual = vars.get(array_name).cloned().unwrap_or(Ty::Mixed);
                    if !matches!(actual, Ty::Array | Ty::Mixed) {
                        return Err(format!("array_pop() expects an array variable, got {}", show(&actual)));
                    }
                }
                if callee.trim_start_matches('\\').eq_ignore_ascii_case("array_push") {
                    if args.len() < 2 {
                        return Err("array_push() requires an array variable and at least one value".into());
                    }
                    let Some(Expression::Variable(array_name)) = args.first() else {
                        return Err("array_push() requires an array variable as its first argument".into());
                    };
                    let actual = vars.get(array_name).cloned().unwrap_or(Ty::Mixed);
                    if !matches!(actual, Ty::Array | Ty::Mixed) {
                        return Err(format!("array_push() expects an array variable, got {}", show(&actual)));
                    }
                }
                let function_name = callable_target(vars.get(callee)).unwrap_or(callee);
                if let Some(f) = functions.get(&function_name.to_ascii_lowercase()) {
                    let expanded = expand_static_call_args(args)?;
                    let mapping = map_call_arguments(&expanded, &f.params, &f.name)?;
                    for (i, arg) in expanded.iter().enumerate() {
                        if let Some(param) = mapping[i].and_then(|idx| f.params.get(idx)) {
                            if param.by_ref {
                                if param.variadic { return Err(format!("by-reference variadic parameters are not supported in '{}'", f.name)); }
                                ensure_local_variable_argument(arg, &f.name, vars)?;
                            }
                            if let Some(expected) = &param.ty {
                                let expected = ty_from_annotation(expected);
                                let value = call_arg_value(arg);
                                let actual = infer(value, vars, functions, classes);
                                if !compatible_with_hierarchy(&expected, &actual, classes) {
                                    return Err(format!("argument {} for '${}' to '{}' has type {}, expected {}", i + 1, param.name.trim_start_matches('$'), f.name, show(&actual), show(&expected)));
                                }
                            }
                        }
                    }
                } else if let Some(Ty::Named(encoded)) = vars.get(callee).filter(|ty| matches!(ty, Ty::Named(name) if name.starts_with("__callable_method:"))) {
                    let target = encoded.strip_prefix("__callable_method:").unwrap();
                    let Some((class_name, method_name)) = target.split_once("::") else { return Err("invalid method callable metadata".into()); };
                    let class = classes.get(&class_name.to_ascii_lowercase()).ok_or_else(|| format!("unknown callable class `{class_name}`"))?;
                    let method = resolve_method(class, method_name, classes).ok_or_else(|| format!("unknown method callable `{}::{}`", class.name, method_name))?;
                    if method.params.iter().any(|p| p.by_ref) {
                        return Err(format!("by-reference method parameters are not supported for callable '{}::{}'", class.name, method.name));
                    }
                    let expanded = expand_static_call_args(args)?;
                    let mapping = map_call_arguments(&expanded, &method.params, &format!("{}::{}", class.name, method.name))?;
                    for (i, arg) in expanded.iter().enumerate() {
                        if let Some(param) = mapping[i].and_then(|idx| method.params.get(idx)) {
                            if let Some(annotation) = &param.ty {
                                let expected = ty_from_annotation(annotation);
                                let actual = infer(call_arg_value(arg), vars, functions, classes);
                                if !compatible_with_hierarchy(&expected, &actual, classes) {
                                    return Err(format!("argument {} for '${}' to method callable '{}::{}' has type {}, expected {}", i + 1, param.name.trim_start_matches('$'), class.name, method.name, show(&actual), show(&expected)));
                                }
                            }
                        }
                    }
                } else if let Some(Ty::Closure(params)) = vars.get(callee) {
                    let expanded = expand_static_call_args(args)?;
                    let mut used = std::collections::HashSet::new();
                    let mut next_pos = 0usize;
                    for (i, arg) in expanded.iter().enumerate() {
                        let (name, value) = match arg {
                            Expression::NamedArgument { name, value } => (Some(name.as_str()), value.as_ref()),
                            other => (None, call_arg_value(other)),
                        };
                        let index = if let Some(name) = name {
                            params.iter().position(|p| p.name.trim_start_matches('$') == name)
                                .ok_or_else(|| format!("unknown named argument '{}' for closure", name))?
                        } else {
                            while used.contains(&next_pos) { next_pos += 1; }
                            let index = next_pos;
                            next_pos += 1;
                            index
                        };
                        if !used.insert(index) { return Err(format!("argument {} supplied more than once to closure", i + 1)); }
                        if index >= params.len() && !params.last().map_or(false, |p| p.variadic) {
                            return Err(format!("too many arguments for closure (got at least {})", i + 1));
                        }
                        let parameter = params.get(index).or_else(|| params.last().filter(|p| p.variadic));
                        if parameter.map_or(false, |p| p.by_ref) {
                            if parameter.unwrap().variadic { return Err("by-reference variadic closure parameters are not supported".into()); }
                            ensure_local_variable_argument(arg, "closure", vars)?;
                        }
                        if let Some(expected) = parameter.and_then(|p| p.ty.as_ref()) {
                            let actual = infer(value, vars, functions, classes);
                            if !compatible_with_hierarchy(expected, &actual, classes) {
                                return Err(format!("argument {} to closure has type {}, expected {}", i + 1, show(&actual), show(expected)));
                            }
                        }
                    }
                    for (i, param) in params.iter().enumerate() {
                        if !param.optional && !param.variadic && !used.contains(&i) {
                            return Err(format!("missing required argument '{}' for closure", param.name));
                        }
                    }
                }
            }
            for arg in expand_static_call_args(args)? { check_call_args(call_arg_value(&arg), vars, functions, classes, class_context)?; }
        }
        Expression::MethodCall { object, method, args } => {
            let class_name = match object.as_ref() {
                Expression::Variable(name) if !name.starts_with('$') => Some(match name.as_str() {
                    "self" => class_context.unwrap_or(name).to_string(),
                    "parent" => class_context.and_then(|c| classes.get(&c.to_ascii_lowercase())).and_then(|c| c.extends.clone()).unwrap_or_default(),
                    _ => name.clone(),
                }),
                _ => match infer(object, vars, functions, classes) { Ty::Named(name) => Some(name), _ => None },
            };
            if let Some(class_name) = class_name {
                if let Some(class) = classes.get(&class_name.to_ascii_lowercase()) {
                    if enum_case_names(class).is_some() {
                        let static_syntax = matches!(object.as_ref(), Expression::Variable(name) if !name.starts_with('$'));
                        if method.eq_ignore_ascii_case("cases") {
                            if !static_syntax { return Err(format!("{}::cases() must be called statically", class.name)); }
                            if !args.is_empty() { return Err(format!("{}::cases() expects no arguments", class.name)); }
                        } else if method.eq_ignore_ascii_case("from") || method.eq_ignore_ascii_case("tryFrom") {
                            if !static_syntax { return Err(format!("{}::{}() must be called statically", class.name, method)); }
                            let backed = class.members.iter().any(|member| matches!(member,
                                ClassMember::Property(property) if property.name == "value"
                            ));
                            if !backed { return Err(format!("{}::{}() is only available on backed enums", class.name, method)); }
                            if args.len() != 1 { return Err(format!("{}::{}() expects exactly one argument", class.name, method)); }
                            let property = resolve_property(&class.name, "value", classes).unwrap().1;
                            let expected = property.ty.as_ref().map(ty_from_annotation).unwrap_or(Ty::Mixed);
                            let actual = infer(call_arg_value(&args[0]), vars, functions, classes);
                            if actual != Ty::Mixed && !compatible_with_hierarchy(&expected, &actual, classes) {
                                return Err(format!("argument to {}::{}() has type {}, expected {}", class.name, method, show(&actual), show(&expected)));
                            }
                        }
                    }
                    if let Some(f) = resolve_method(class, method, classes) {
                        let owner = resolve_method_owner(class, method, classes).unwrap_or(&class.name);
                        if !visibility_allowed(&f.visibility, owner, class_context, classes) {
                            return Err(format!("cannot access {} method '{}::{}' from {}", visibility_name(&f.visibility), owner, method, class_context.unwrap_or("global scope")));
                        }
                        let expanded = expand_static_call_args(args)?;
                        let mapping = map_call_arguments(&expanded, &f.params, &format!("{}::{}", class.name, method))?;
                        for (i, arg) in expanded.iter().enumerate() {
                            if let Some(param) = mapping[i].and_then(|idx| f.params.get(idx)) {
                                if param.by_ref {
                                    if param.variadic { return Err(format!("by-reference variadic method parameters are not supported in '{}::{}'", class.name, method)); }
                                    ensure_local_variable_argument(arg, &format!("{}::{}", class.name, method), vars)?;
                                }
                                if let Some(annotation) = &param.ty {
                                    let expected = ty_from_annotation(annotation);
                                    let actual = infer(call_arg_value(arg), vars, functions, classes);
                                    if !compatible_with_hierarchy(&expected, &actual, classes) {
                                        return Err(format!("argument {} for '${}' to method '{}::{}' has type {}, expected {}", i + 1, param.name.trim_start_matches('$'), class.name, method, show(&actual), show(&expected)));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            check_call_args(object, vars, functions, classes, class_context)?;
            for arg in expand_static_call_args(args)? { check_call_args(call_arg_value(&arg), vars, functions, classes, class_context)?; }
        }
        Expression::PropertyAccess { object, property } => {
            if !matches!(object.as_ref(), Expression::Variable(name) if !name.starts_with('$')) {
                if let Some(class_name) = access_object_class(object, vars, classes) {
                    if let Some(class) = classes.get(&class_name.to_ascii_lowercase()).filter(|class| enum_case_names(class).is_some()) {
                        let exists = property == "name" || (property == "value" && class.members.iter().any(|member| matches!(member,
                            ClassMember::Property(property) if property.name == "value"
                        )));
                        if !exists { return Err(format!("enum case of '{}' has no property '${}'", class.name, property)); }
                    }
                }
            }
            if let Some(class_name) = access_object_class(object, vars, classes) {
                if let Some((owner, property_def)) = resolve_property(&class_name, property, classes) {
                    if !visibility_allowed(&property_def.visibility, owner, class_context, classes) {
                        return Err(format!("cannot access {} property '{}::${}' from {}", visibility_name(&property_def.visibility), owner, property, class_context.unwrap_or("global scope")));
                    }
                }
            }
            check_call_args(object, vars, functions, classes, class_context)?;
        }
        Expression::ArrayLiteral(elements) => {
            for element in elements {
                if let Some(key) = &element.key { check_call_args(key, vars, functions, classes, class_context)?; }
                check_call_args(&element.value, vars, functions, classes, class_context)?;
            }
        }
        Expression::ArrayAccess { array, index } => {
            check_call_args(array, vars, functions, classes, class_context)?;
            check_call_args(index, vars, functions, classes, class_context)?;
        }
        Expression::Assign { target, value } => {
            if let Expression::FirstClassCallable { target: callable_target } = value.as_ref() {
                let Expression::Variable(destination) = target.as_ref() else { return Err("first-class callable must be assigned to a local variable".into()); };
                if !destination.starts_with('$') {
                    return Err("first-class callable assignment target must be a variable".into());
                }
                match callable_target.as_ref() {
                    Expression::Variable(function) => {
                        if !functions.contains_key(&function.to_ascii_lowercase()) {
                            return Err(format!("first-class callable target `{function}` is not a declared function"));
                        }
                    }
                    Expression::MethodCall { object, method, .. } => {
                        let is_static = matches!(object.as_ref(), Expression::Variable(name) if !name.starts_with('$'));
                        let class_name = if is_static {
                            match object.as_ref() {
                                Expression::Variable(name) if name == "self" => class_context.unwrap_or(name).to_string(),
                                Expression::Variable(name) if name == "parent" => class_context.and_then(|c| classes.get(&c.to_ascii_lowercase())).and_then(|c| c.extends.clone()).unwrap_or_default(),
                                Expression::Variable(name) => name.clone(),
                                _ => String::new(),
                            }
                        } else {
                            match infer(object, vars, functions, classes) { Ty::Named(name) => name, _ => return Err("first-class instance method callable requires a statically known receiver class".into()) }
                        };
                        let class = classes.get(&class_name.to_ascii_lowercase()).ok_or_else(|| format!("first-class method callable class `{class_name}` is not declared"))?;
                        let method_def = resolve_method(class, method, classes).ok_or_else(|| format!("first-class callable target `{}::{method}` is not a declared method", class.name))?;
                        if method_def.params.iter().any(|p| p.by_ref) {
                            return Err(format!("by-reference method callables are not supported for '{}::{method}'", class.name));
                        }
                        if method_def.is_static != is_static {
                            return Err(format!("first-class callable target `{}::{method}` uses {} syntax for a {} method", class.name, if is_static { "static" } else { "instance" }, if method_def.is_static { "static" } else { "non-static" }));
                        }
                        let owner = resolve_method_owner(class, method, classes).unwrap_or(&class.name);
                        if !visibility_allowed(&method_def.visibility, owner, class_context, classes) {
                            return Err(format!("cannot create callable for {} method '{}::{}' from {}", visibility_name(&method_def.visibility), owner, method, class_context.unwrap_or("global scope")));
                        }
                    }
                    _ => return Err("unsupported first-class callable target".into()),
                }
            } else {
                check_call_args(target, vars, functions, classes, class_context)?;
                check_call_args(value, vars, functions, classes, class_context)?;
            }
        }
        Expression::FirstClassCallable { .. } => {
            return Err("first-class callable must be assigned to a local variable before invocation".into());
        }
        Expression::BinaryOp { op, left, right } => {
            check_call_args(left, vars, functions, classes, class_context)?;
            check_call_args(right, vars, functions, classes, class_context)?;
            validate_operator(op, &infer(left, vars, functions, classes), &infer(right, vars, functions, classes))?;
        }
        Expression::Ternary { condition, then_expr, else_expr } => {
            check_call_args(condition, vars, functions, classes, class_context)?;
            check_call_args(then_expr, vars, functions, classes, class_context)?;
            check_call_args(else_expr, vars, functions, classes, class_context)?;
        }
        Expression::Match { scrutinee, arms } => {
            check_call_args(scrutinee, vars, functions, classes, class_context)?;
            for arm in arms {
                for condition in &arm.conditions { check_call_args(condition, vars, functions, classes, class_context)?; }
                check_call_args(&arm.body, vars, functions, classes, class_context)?;
            }
        }
        Expression::UnaryOp { op, expr } => {
            check_call_args(expr, vars, functions, classes, class_context)?;
            validate_unary_operator(op, &infer(expr, vars, functions, classes))?;
        }
        Expression::Cast { expr, .. } | Expression::Reference(expr) => check_call_args(expr, vars, functions, classes, class_context)?,
        _ => {}
    }
    Ok(())
}

fn call_arg_value(arg: &Expression) -> &Expression {
    match arg {
        Expression::NamedArgument { value, .. } => value,
        other => other,
    }
}

fn ensure_local_variable_argument(arg: &Expression, callee: &str, vars: &HashMap<String, Ty>) -> Result<(), String> {
    if let Expression::Variable(name) = call_arg_value(arg) {
        if name.starts_with('$') && vars.contains_key(name) { return Ok(()); }
    }
    Err(format!("by-reference argument to '{}' must be a declared local variable", callee))
}

fn validate_operator(op: &BinaryOperator, left: &Ty, right: &Ty) -> Result<(), String> {
    let numeric = |t: &Ty| match t {
        Ty::Int | Ty::Float | Ty::Mixed => true,
        Ty::Union(members) => members.iter().all(|m| matches!(m, Ty::Int | Ty::Float | Ty::Mixed)),
        _ => false,
    };
    let scalar = |t: &Ty| match t {
        Ty::Int | Ty::Float | Ty::String | Ty::Bool | Ty::Null | Ty::Mixed => true,
        Ty::Union(members) => members.iter().all(|m| matches!(m, Ty::Int | Ty::Float | Ty::String | Ty::Bool | Ty::Null | Ty::Mixed)),
        _ => false,
    };
    match op {
        BinaryOperator::Add if *left == Ty::Array && *right == Ty::Array => Ok(()),
        BinaryOperator::Add | BinaryOperator::Sub | BinaryOperator::Mul | BinaryOperator::Div
        | BinaryOperator::Mod | BinaryOperator::Pow | BinaryOperator::ShiftLeft | BinaryOperator::ShiftRight => {
            if numeric(left) && numeric(right) { Ok(()) }
            else { Err(format!("arithmetic operator requires numeric operands, got {} and {}", show(left), show(right))) }
        }
        BinaryOperator::BitAnd | BinaryOperator::BitOr | BinaryOperator::BitXor => {
            let bitwise = |t: &Ty| matches!(t, Ty::Int | Ty::String | Ty::Mixed);
            if bitwise(left) && bitwise(right) { Ok(()) }
            else { Err(format!("bitwise operator requires int or string operands, got {} and {}", show(left), show(right))) }
        }
        BinaryOperator::Concat => {
            if scalar(left) && scalar(right) { Ok(()) }
            else { Err(format!("string concatenation requires scalar operands, got {} and {}", show(left), show(right))) }
        }
        _ => Ok(()),
    }
}

fn validate_unary_operator(op: &UnaryOperator, operand: &Ty) -> Result<(), String> {
    let numeric = |t: &Ty| match t {
        Ty::Int | Ty::Float | Ty::Mixed => true,
        Ty::Union(members) => members.iter().all(|m| matches!(m, Ty::Int | Ty::Float | Ty::Mixed)),
        _ => false,
    };
    let bitwise = |t: &Ty| match t {
        Ty::Int | Ty::String | Ty::Mixed => true,
        Ty::Union(members) => members.iter().all(|m| matches!(m, Ty::Int | Ty::String | Ty::Mixed)),
        _ => false,
    };
    match op {
        UnaryOperator::Neg if !numeric(operand) => Err(format!("unary minus requires a numeric operand, got {}", show(operand))),
        UnaryOperator::BitNot if !bitwise(operand) => Err(format!("bitwise not requires an int or string operand, got {}", show(operand))),
        UnaryOperator::PreInc | UnaryOperator::PreDec | UnaryOperator::PostInc | UnaryOperator::PostDec if !numeric(operand) && *operand != Ty::String => {
            Err(format!("increment/decrement requires a numeric or string operand, got {}", show(operand)))
        }
        _ => Ok(()),
    }
}

fn expand_static_call_args(args: &[Expression]) -> Result<Vec<Expression>, String> {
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
                            Some(_) => return Err("argument unpack keys must be integer or literal string".into()),
                        }
                    }
                }
                _ => return Err("argument unpack requires a statically known array literal".into()),
            },
            other => expanded.push(other.clone()),
        }
    }
    Ok(expanded)
}

fn map_call_arguments(args: &[Expression], params: &[Parameter], callee: &str) -> Result<Vec<Option<usize>>, String> {
    let variadic = params.iter().position(|p| p.variadic);
    let mut used = vec![false; params.len()];
    let mut mapping = Vec::with_capacity(args.len());
    let mut next = 0usize;
    let mut named_seen = false;
    for arg in args {
        let index = if let Expression::NamedArgument { name, .. } = arg {
            named_seen = true;
            let idx = params.iter().position(|p| p.name.trim_start_matches('$') == name)
                .ok_or_else(|| format!("unknown named argument `{name}` for `{callee}`"))?;
            if used[idx] { return Err(format!("argument `{name}` supplied more than once to `{callee}`")); }
            used[idx] = true;
            Some(idx)
        } else {
            if named_seen { return Err(format!("positional argument cannot follow a named argument in `{callee}`")); }
            while next < params.len() && used[next] { next += 1; }
            if variadic.is_some_and(|v| next >= v) {
                variadic
            } else if next < params.len() {
                let idx = next;
                used[idx] = true;
                next += 1;
                Some(idx)
            } else {
                return Err(format!("too many arguments for `{callee}`"));
            }
        };
        mapping.push(index);
    }
    for (idx, param) in params.iter().enumerate() {
        if !used[idx] && param.default.is_none() && !param.variadic {
            return Err(format!("missing required argument `${}` for `{callee}`", param.name.trim_start_matches('$')));
        }
    }
    Ok(mapping)
}

fn infer(e: &Expression, vars: &HashMap<String, Ty>, functions: &HashMap<String, FunctionDef>, classes: &HashMap<String, ClassDef>) -> Ty {
    match e {
        Expression::IntLiteral(_) => Ty::Int,
        Expression::FloatLiteral(_) => Ty::Float,
        Expression::StringLiteral(_) => Ty::String,
        Expression::BoolLiteral(_) => Ty::Bool,
        Expression::NullLiteral => Ty::Null,
        Expression::ArrayLiteral(_) => Ty::Array,
        Expression::Closure { params, .. } | Expression::ArrowFunction { params, .. } => Ty::Closure(params.iter().map(|p| ClosureParamType {
            name: p.name.clone(),
            ty: p.ty.as_ref().map(ty_from_annotation),
            optional: p.default.is_some(),
            variadic: p.variadic,
            by_ref: p.by_ref,
        }).collect()),
        Expression::NamedArgument { value, .. } => infer(value, vars, functions, classes),
        Expression::UnpackArgument { .. } => Ty::Mixed,
        Expression::FirstClassCallable { target } => match target.as_ref() {
            Expression::Variable(name) => Ty::Named(format!("__callable:{}", name.to_ascii_lowercase())),
            Expression::MethodCall { object, method, .. } => {
                let class_name = match object.as_ref() {
                    Expression::Variable(name) if !name.starts_with('$') => name.clone(),
                    _ => match infer(object, vars, functions, classes) { Ty::Named(name) => name, _ => return Ty::Callable },
                };
                Ty::Named(format!("__callable_method:{}::{}", class_name.to_ascii_lowercase(), method.to_ascii_lowercase()))
            }
            _ => Ty::Callable,
        },
        Expression::Variable(n) => vars.get(n).cloned().unwrap_or(Ty::Mixed),
        Expression::Cast { ty, .. } => match ty { CastType::Int => Ty::Int, CastType::Float => Ty::Float, CastType::String => Ty::String, CastType::Bool => Ty::Bool, CastType::Array => Ty::Array, CastType::Object => Ty::Object },
        Expression::Assign { value, .. } => infer(value, vars, functions, classes),
        Expression::New { class, .. } => Ty::Named(class.to_ascii_lowercase()),
        Expression::PropertyAccess { object, property } => {
            if let Expression::Variable(class_name) = object.as_ref() {
                if !class_name.starts_with('$') {
                    if let Some(class) = classes.get(&class_name.to_ascii_lowercase()) {
                        if enum_case_names(class).is_some_and(|cases| cases.iter().any(|case| case == property)) {
                            return Ty::Named(class.name.to_ascii_lowercase());
                        }
                    }
                }
            }
            property_type(object, property, vars, functions, classes).unwrap_or(Ty::Mixed)
        }
        Expression::MethodCall { object, method, .. } => {
            if let Expression::Variable(class_name) = object.as_ref() {
                if !class_name.starts_with('$') {
                    if let Some(class) = classes.get(&class_name.to_ascii_lowercase()) {
                        if enum_case_names(class).is_some() {
                            if method.eq_ignore_ascii_case("from") { return Ty::Named(class.name.to_ascii_lowercase()); }
                            if method.eq_ignore_ascii_case("tryFrom") { return Ty::Nullable(Box::new(Ty::Named(class.name.to_ascii_lowercase()))); }
                            if method.eq_ignore_ascii_case("cases") { return Ty::Array; }
                        }
                    }
                }
            }
            if let Ty::Named(class_name) = infer(object, vars, functions, classes) {
                classes.get(&class_name.to_ascii_lowercase()).and_then(|class| resolve_method(class, method, classes)).and_then(|f| f.return_type.as_ref().map(ty_from_annotation)).unwrap_or(Ty::Mixed)
            } else { Ty::Mixed }
        }
        Expression::FunctionCall { name, .. } => if let Expression::Variable(n) = name.as_ref() {
            let target = callable_target(vars.get(n)).unwrap_or(n);
            functions.get(&target.to_ascii_lowercase()).and_then(|f| f.return_type.as_ref()).map(ty_from_annotation).unwrap_or_else(|| match target.to_ascii_lowercase().as_str() {
                "count" | "strlen" | "strpos" | "array_key_first" | "array_key_last" | "array_push" => Ty::Int,
                "array_key_exists" | "in_array" | "is_int" | "is_float" | "is_string" | "is_bool" | "is_null" | "is_array" | "is_object" => Ty::Bool,
                _ => Ty::Mixed,
            })
        } else { Ty::Mixed },
        Expression::BinaryOp { op, left, right } => match op {
            BinaryOperator::Concat => Ty::String,
            BinaryOperator::Add if infer(left, vars, functions, classes) == Ty::Array && infer(right, vars, functions, classes) == Ty::Array => Ty::Array,
            BinaryOperator::Eq | BinaryOperator::NotEq | BinaryOperator::Identical | BinaryOperator::NotIdentical | BinaryOperator::Lt | BinaryOperator::Gt | BinaryOperator::Le | BinaryOperator::Ge | BinaryOperator::And | BinaryOperator::Or | BinaryOperator::Xor => Ty::Bool,
            BinaryOperator::NullCoalesce => { let l = infer(left, vars, functions, classes); if l == Ty::Null { infer(right, vars, functions, classes) } else { l } },
            _ => { let l = infer(left, vars, functions, classes); let r = infer(right, vars, functions, classes); if l == Ty::Float || r == Ty::Float { Ty::Float } else { Ty::Int } },
        },
        Expression::UnaryOp { op, expr } => match op {
            UnaryOperator::Not => Ty::Bool,
            UnaryOperator::BitNot => match infer(expr, vars, functions, classes) { Ty::String => Ty::String, Ty::Int => Ty::Int, _ => Ty::Mixed },
            _ => match infer(expr, vars, functions, classes) { t @ (Ty::Int | Ty::Float) => t, _ => Ty::Mixed },
        },
        Expression::Ternary { then_expr, else_expr, .. } => {
            let a = infer(then_expr, vars, functions, classes); let b = infer(else_expr, vars, functions, classes); if a == b { a } else { Ty::Mixed }
        }
        Expression::Match { arms, .. } => {
            let mut result_types = Vec::new();
            for arm in arms {
                match infer(&arm.body, vars, functions, classes) {
                    Ty::Mixed => return Ty::Mixed,
                    Ty::Union(members) => result_types.extend(members),
                    ty if !result_types.contains(&ty) => result_types.push(ty),
                    _ => {}
                }
            }
            match result_types.len() {
                0 => Ty::Mixed,
                1 => result_types.pop().unwrap(),
                _ => Ty::Union(result_types),
            }
        }
        _ => Ty::Mixed,
    }
}

fn resolve_method<'a>(class: &'a ClassDef, method: &str, classes: &'a HashMap<String, ClassDef>) -> Option<&'a FunctionDef> {
    if let Some(f) = class.members.iter().find_map(|m| match m { ClassMember::Method(f) if f.name.eq_ignore_ascii_case(method) => Some(f), _ => None }) { return Some(f); }
    class.extends.as_ref().and_then(|parent| classes.get(&parent.to_ascii_lowercase())).and_then(|parent| resolve_method(parent, method, classes))
}

fn resolve_method_owner<'a>(class: &'a ClassDef, method: &str, classes: &'a HashMap<String, ClassDef>) -> Option<&'a str> {
    if class.members.iter().any(|member| matches!(member, ClassMember::Method(f) if f.name.eq_ignore_ascii_case(method))) {
        return Some(&class.name);
    }
    class.extends.as_ref().and_then(|parent| classes.get(&parent.to_ascii_lowercase()))
        .and_then(|parent| resolve_method_owner(parent, method, classes))
}

fn resolve_property<'a>(class_name: &str, property: &str, classes: &'a HashMap<String, ClassDef>) -> Option<(&'a str, &'a PropertyDef)> {
    let class = classes.get(&class_name.to_ascii_lowercase())?;
    for member in &class.members {
        if let ClassMember::Property(prop) = member {
            if prop.name.trim_start_matches('$').eq_ignore_ascii_case(property.trim_start_matches('$')) {
                return Some((&class.name, prop));
            }
        }
    }
    class.extends.as_ref().and_then(|parent| resolve_property(parent, property, classes))
}

fn access_object_class(object: &Expression, vars: &HashMap<String, Ty>, classes: &HashMap<String, ClassDef>) -> Option<String> {
    match object {
        Expression::Variable(name) if !name.starts_with('$') => Some(name.to_ascii_lowercase()),
        _ => match infer(object, vars, &HashMap::new(), classes) {
            Ty::Named(name) => Some(name.to_ascii_lowercase()),
            _ => None,
        },
    }
}

fn visibility_allowed(visibility: &Visibility, owner: &str, context: Option<&str>, classes: &HashMap<String, ClassDef>) -> bool {
    match visibility {
        Visibility::Public => true,
        Visibility::Private => context.is_some_and(|context| context.eq_ignore_ascii_case(owner)),
        Visibility::Protected => context.is_some_and(|context| {
            is_subclass_or_same(context, owner, classes) || is_subclass_or_same(owner, context, classes)
        }),
    }
}

fn is_subclass_or_same(class_name: &str, ancestor: &str, classes: &HashMap<String, ClassDef>) -> bool {
    let mut current = classes.get(&class_name.to_ascii_lowercase());
    while let Some(class) = current {
        if class.name.eq_ignore_ascii_case(ancestor) { return true; }
        current = class.extends.as_ref().and_then(|parent| classes.get(&parent.to_ascii_lowercase()));
    }
    false
}

fn visibility_name(visibility: &Visibility) -> &'static str {
    match visibility {
        Visibility::Public => "public",
        Visibility::Protected => "protected",
        Visibility::Private => "private",
    }
}

fn property_type(object: &Expression, property: &str, vars: &HashMap<String, Ty>, functions: &HashMap<String, FunctionDef>, classes: &HashMap<String, ClassDef>) -> Option<Ty> {
    // `ClassName::$prop` parses as a property access on a bare class-name
    // variable; resolve it against the class directly.
    let name = match object {
        Expression::Variable(class_name) if !class_name.starts_with('$') && classes.contains_key(&class_name.to_ascii_lowercase()) => class_name.clone(),
        _ => { let Ty::Named(name) = infer(object, vars, functions, classes) else { return None; }; name }
    };
    let property = property.trim_start_matches('$');
    if (name.eq_ignore_ascii_case("UnitEnum") || name.eq_ignore_ascii_case("BackedEnum")) && property == "name" {
        return Some(Ty::String);
    }
    if name.eq_ignore_ascii_case("BackedEnum") && property == "value" {
        return Some(Ty::Union(vec![Ty::Int, Ty::String]));
    }
    let mut class = classes.get(&name.to_ascii_lowercase());
    while let Some(current) = class {
        if let Some(ty) = current.members.iter().find_map(|m| match m {
            ClassMember::Property(p) if p.name.trim_start_matches('$') == property => p.ty.as_ref().map(ty_from_annotation),
            _ => None,
        }) { return Some(ty); }
        class = current.extends.as_ref().and_then(|parent| classes.get(&parent.to_ascii_lowercase()));
    }
    None
}

/// Narrow a variable in an if branch for PHP's standard runtime type guards.
/// Unrecognized calls leave the environment alone.
fn narrow_condition(condition: &Expression, vars: &mut HashMap<String, Ty>, truthy: bool) {
    let Expression::FunctionCall { name, args } = condition else { return; };
    let Expression::Variable(function) = name.as_ref() else { return; };
    let Some(Expression::Variable(variable)) = args.first() else { return; };
    let narrowed = match function.trim_start_matches('\\').to_ascii_lowercase().as_str() {
        "is_int"|"is_integer"|"is_long" => Ty::Int,
        "is_float"|"is_double"|"is_real" => Ty::Float,
        "is_string" => Ty::String,
        "is_bool" => Ty::Bool,
        "is_array" => Ty::Array,
        "is_object" => Ty::Object,
        "is_null" => Ty::Null,
        _ => return,
    };
    let Some(old) = vars.get(variable).cloned() else { return; };
    if truthy {
        if compatible(&old, &narrowed) || matches!(old, Ty::Mixed) {
            vars.insert(variable.clone(), narrowed);
        }
    } else {
        let reduced = match old {
            Ty::Nullable(inner) if narrowed == Ty::Null => Some(*inner),
            Ty::Union(members) => {
                let remaining: Vec<_> = members.into_iter().filter(|m| !compatible(m, &narrowed)).collect();
                if remaining.len() == 1 { remaining.into_iter().next() }
                else if !remaining.is_empty() { Some(Ty::Union(remaining)) }
                else { None }
            }
            _ => None,
        };
        if let Some(reduced) = reduced { vars.insert(variable.clone(), reduced); }
    }
}

fn ty_from_annotation(t: &TypeAnnotation) -> Ty {
    match t {
        TypeAnnotation::Void => Ty::Void, TypeAnnotation::Never => Ty::Never, TypeAnnotation::Mixed => Ty::Mixed,
        TypeAnnotation::Nullable(t) => Ty::Nullable(Box::new(ty_from_annotation(t))),
        TypeAnnotation::Union(ts) => Ty::Union(ts.iter().map(ty_from_annotation).collect()),
        TypeAnnotation::Intersection(ts) => Ty::Intersection(ts.iter().map(ty_from_annotation).collect()),
        TypeAnnotation::Named(n) => match n.to_ascii_lowercase().as_str() {
            "int" => Ty::Int, "float"|"double" => Ty::Float, "string" => Ty::String, "bool" => Ty::Bool,
            "null" => Ty::Null, "array" => Ty::Array, "object" => Ty::Object, "callable" => Ty::Callable, "iterable" => Ty::Mixed,
            _ => Ty::Named(n.clone()),
        },
        TypeAnnotation::Self_ => Ty::Named("self".into()), TypeAnnotation::Parent => Ty::Named("parent".into()), TypeAnnotation::Static => Ty::Named("static".into()),
    }
}

fn compatible(expected: &Ty, actual: &Ty) -> bool {
    match (expected, actual) {
        (Ty::Mixed, _) => true,
        (Ty::Callable, Ty::Named(name)) if name.starts_with("__callable:") || name.starts_with("__callable_method:") => true,
        (Ty::Nullable(inner), actual) => match actual {
            Ty::Null => true,
            Ty::Nullable(actual_inner) => compatible(inner, actual_inner),
            Ty::Union(members) => members.iter().all(|m| compatible(expected, m)),
            _ => compatible(inner, actual),
        },
        (Ty::Union(ts), Ty::Union(actual_members)) => actual_members.iter().all(|a| ts.iter().any(|t| compatible(t, a))),
        (Ty::Union(ts), actual) => ts.iter().any(|t| compatible(t, actual)),
        (Ty::Intersection(ts), actual) => ts.iter().all(|t| compatible(t, actual)),
        (Ty::Named(a), Ty::Named(b)) => a.eq_ignore_ascii_case(b),
        _ => expected == actual,
    }
}

fn compatible_with_hierarchy(expected: &Ty, actual: &Ty, classes: &HashMap<String, ClassDef>) -> bool {
    // An un-inferred value (array element, untyped call, ...) cannot be
    // proven wrong statically; leave it to the runtime check.
    if *actual == Ty::Mixed { return true; }
    if compatible(expected, actual) { return true; }
    match (expected, actual) {
        (Ty::Object, Ty::Named(_)) => true,
        (Ty::Nullable(inner), Ty::Nullable(actual_inner)) => compatible_with_hierarchy(inner, actual_inner, classes),
        (Ty::Nullable(inner), actual) => compatible_with_hierarchy(inner, actual, classes),
        (Ty::Union(expected_members), Ty::Union(actual_members)) => actual_members.iter().all(|actual| expected_members.iter().any(|expected| compatible_with_hierarchy(expected, actual, classes))),
        (Ty::Union(expected_members), actual) => expected_members.iter().any(|expected| compatible_with_hierarchy(expected, actual, classes)),
        (Ty::Intersection(expected_members), actual) => expected_members.iter().all(|expected| compatible_with_hierarchy(expected, actual, classes)),
        (Ty::Named(expected_name), Ty::Named(actual_name)) => is_subtype(actual_name, expected_name, classes),
        _ => false,
    }
}

/// True when `actual` names a class that extends or implements `expected`.
/// Interface inheritance is represented in the index's `implements` edges.
fn is_subtype(actual: &str, expected: &str, classes: &HashMap<String, ClassDef>) -> bool {
    let target = expected.trim_start_matches('\\').to_ascii_lowercase();
    let mut pending = vec![actual.trim_start_matches('\\').to_ascii_lowercase()];
    let mut seen = std::collections::HashSet::new();
    while let Some(name) = pending.pop() {
        if name == target { return true; }
        if !seen.insert(name.clone()) { continue; }
        let Some(class) = classes.get(&name) else { continue; };
        if let Some(parent) = &class.extends { pending.push(parent.trim_start_matches('\\').to_ascii_lowercase()); }
        pending.extend(class.implements.iter().map(|interface| interface.trim_start_matches('\\').to_ascii_lowercase()));
    }
    false
}

fn callable_target<'a>(ty: Option<&'a Ty>) -> Option<&'a str> {
    let Ty::Named(encoded) = ty? else { return None; };
    encoded.strip_prefix("__callable:")
}

fn is_throwable(ty: &Ty, classes: &HashMap<String, ClassDef>) -> bool {
    let Ty::Named(name) = ty else { return false; };
    let mut current = Some(name.as_str());
    let mut seen = std::collections::HashSet::new();
    while let Some(name) = current {
        let lower = name.trim_start_matches('\\').to_ascii_lowercase();
        if matches!(lower.as_str(),
            "throwable" | "exception" | "error" | "runtimeexception" | "logicexception"
            | "invalidargumentexception" | "domainexception" | "outofrangeexception"
            | "rangeexception" | "overflowexception" | "underflowexception"
            | "unexpectedvalueexception" | "lengthexception" | "typeerror"
            | "argumentcounterror" | "valueerror" | "arithmeticerror"
            | "divisionbyzeroerror" | "assertionerror" | "compileerror"
            | "parseerror" | "unhandledmatcherror" | "fibererror"
        ) {
            return true;
        }
        if !seen.insert(lower.clone()) { return false; }
        let Some(class) = classes.get(&lower) else { return false; };
        if class.implements.iter().any(|interface| interface.eq_ignore_ascii_case("Throwable")) {
            return true;
        }
        current = class.extends.as_deref();
    }
    false
}

fn show(t: &Ty) -> String {
    match t {
        Ty::Int => "int".into(), Ty::Float => "float".into(), Ty::String => "string".into(), Ty::Bool => "bool".into(),
        Ty::Null => "null".into(), Ty::Array => "array".into(), Ty::Object => "object".into(), Ty::Callable | Ty::Closure(_) => "callable".into(), Ty::Mixed => "mixed/unknown".into(),
        Ty::Void => "void".into(), Ty::Never => "never".into(), Ty::Named(n) => n.clone(),
        Ty::Nullable(t) => format!("?{}", show(t)), Ty::Union(ts) => ts.iter().map(show).collect::<Vec<_>>().join("|"),
        Ty::Intersection(ts) => ts.iter().map(show).collect::<Vec<_>>().join("&"),
    }
}

fn constant_type(value: &Expression) -> Ty {
    match value {
        Expression::IntLiteral(_) => Ty::Int,
        Expression::FloatLiteral(_) => Ty::Float,
        Expression::StringLiteral(_) => Ty::String,
        Expression::BoolLiteral(_) => Ty::Bool,
        Expression::NullLiteral => Ty::Null,
        Expression::ArrayLiteral(_) => Ty::Array,
        Expression::UnaryOp { op: UnaryOperator::Neg, expr } => constant_type(expr),
        _ => Ty::Mixed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::Lexer;
    use crate::parser::Parser;

    fn check(source: &str) -> Result<(), String> {
        let tokens = Lexer::new(source).lex_all().unwrap();
        let ast = Parser::new(tokens).parse_file().unwrap();
        check_file(&ast)
    }

    #[test]
    fn accepts_exact_parameter_argument_and_return_types() {
        check("<?php function add(int $a, int $b): int { return $a + $b; } function main(): int { return add(2, 3); }").unwrap();
    }

    #[test]
    fn rejects_argument_without_strict_coercion() {
        let err = check("<?php function take(int $x): int { return $x; } function main(): int { return take('2'); }").unwrap_err();
        assert!(err.contains("argument 1"), "{err}");
        assert!(err.contains("expected int"), "{err}");
    }

    #[test]
    fn rejects_return_type_mismatch() {
        let err = check("<?php function value(): int { return 'wrong'; }").unwrap_err();
        assert!(err.contains("returns string, expected int"), "{err}");
    }

    #[test]
    fn rejects_values_returned_from_void_function() {
        let err = check("<?php function nothing(): void { return 1; }").unwrap_err();
        assert!(err.contains("void function"), "{err}");
    }

    #[test]
    fn rejects_any_return_from_never_function() {
        let err = check("<?php function stop(): never { return; }").unwrap_err();
        assert!(err.contains("never function"), "{err}");
    }

    #[test]
    fn rejects_non_void_function_that_can_fall_through() {
        let err = check("<?php function maybe(bool $b): int { if ($b) { return 1; } }").unwrap_err();
        assert!(err.contains("may complete without returning int"), "{err}");
    }

    #[test]
    fn accepts_nullable_return_of_null() {
        check("<?php function maybe(): ?int { return null; }").unwrap();
    }

    #[test]
    fn infers_global_and_namespaced_imported_constants() {
        check(r#"<?php
namespace Library { const ANSWER = 37; }
namespace { use const Library\ANSWER as IMPORTED; const GLOBAL_VALUE = 5; function value(): int { return IMPORTED; } function global_value(): int { return GLOBAL_VALUE; } }
"#).unwrap();
    }

    #[test]
    fn accepts_identity_union_and_nullable_values() {
        check("<?php function id(int|string $x): int|string { return $x; } function maybe(?int $x): ?int { return $x; }").unwrap();
    }

    #[test]
    fn checks_method_call_arguments_and_return_types() {
        let err = check("<?php class Box { public function get(int $key): int { return $key; } public function bad(): int { return $this->get('x'); } }").unwrap_err();
        assert!(err.contains("method 'Box::get'"), "{err}");
    }

    #[test]
    fn allows_public_and_same_class_private_access() {
        check(r#"<?php
class Box {
    private int $value;
    private function secret(): int { return $this->value; }
    public int $publicValue;
    public function read(Box $other): int { return $other->value + $other->secret(); }
}
function read_public(Box $box): int { return $box->publicValue; }
"#).unwrap();
    }

    #[test]
    fn allows_protected_access_from_child_class() {
        check(r#"<?php
class Base {
    protected int $value;
    protected function getValue(): int { return $this->value; }
}
class Child extends Base {
    public function read(): int { return $this->value + $this->getValue(); }
}
"#).unwrap();
    }

    #[test]
    fn rejects_private_and_protected_property_access_outside_scope() {
        for visibility in ["private", "protected"] {
            let source = format!(r#"<?php class Box {{ {visibility} int $value; }} function read(Box $box): int {{ return $box->value; }}"#);
            let error = check(&source).unwrap_err();
            assert!(error.contains("cannot access"), "{error}");
            assert!(error.contains("property"), "{error}");
        }
    }

    #[test]
    fn rejects_private_method_access_outside_scope() {
        let error = check("<?php class Box { private function secret(): int { return 1; } } function read(Box $box): int { return $box->secret(); }").unwrap_err();
        assert!(error.contains("cannot access private method"), "{error}");
    }

    #[test]
    fn rejects_parent_private_access_from_child() {
        let error = check("<?php class Base { private int $value; } class Child extends Base { public function read(): int { return $this->value; } }").unwrap_err();
        assert!(error.contains("cannot access private property"), "{error}");
    }

    #[test]
    fn allows_private_constructor_inside_declaring_class() {
        check("<?php class Secret { private function __construct() {} public function create(): Secret { return new Secret(); } }").unwrap();
    }

    #[test]
    fn rejects_private_constructor_outside_declaring_class() {
        let error = check("<?php class Secret { private function __construct() {} } function create(): Secret { return new Secret(); }").unwrap_err();
        assert!(error.contains("cannot access private constructor"), "{error}");
    }

    #[test]
    fn checks_typed_property_assignments() {
        let err = check("<?php class Box { public int $count; public function bad(): void { $this->count = 'x'; } }").unwrap_err();
        assert!(err.contains("property 'count'"), "{err}");
    }

    #[test]
    fn narrows_union_in_positive_is_type_branch() {
        check("<?php function value(int|string $x): int { if (is_int($x)) { return $x; } return 0; }").unwrap();
    }

    #[test]
    fn does_not_narrow_union_outside_type_guard() {
        let err = check("<?php function value(int|string $x): int { if (is_int($x)) { } return $x; }").unwrap_err();
        assert!(err.contains("returns int|string, expected int"), "{err}");
    }

    #[test]
    fn narrows_nullable_in_negative_is_null_branch() {
        check("<?php function value(?int $x): int { if (is_null($x)) { return 0; } return $x; }").unwrap();
    }

    #[test]
    fn rejects_throwing_a_scalar() {
        let err = check("<?php function main(): void { throw 1; }").unwrap_err();
        assert!(err.contains("expected a Throwable object"), "{err}");
    }

    #[test]
    fn accepts_throwable_subclasses_and_declared_throwable_implementations() {
        check("<?php interface Throwable {} class BaseProblem extends Exception {} class Problem extends BaseProblem {} class Signal implements Throwable {} function a(): never { throw new Problem(); } function b(): never { throw new Signal(); }").unwrap();
    }

    #[test]
    fn does_not_treat_class_name_suffix_as_throwable_proof() {
        let err = check("<?php class MisleadingException {} function fail(): never { throw new MisleadingException(); }").unwrap_err();
        assert!(err.contains("expected a Throwable object"), "{err}");
    }

    #[test]
    fn accepts_parent_and_interface_assignability() {
        check("<?php interface Labelled {} class Base {} class Child extends Base implements Labelled {} function takeBase(Base $x): Base { return $x; } function takeLabelled(Labelled $x): Labelled { return $x; } function run(): void { $child = new Child(); takeBase($child); takeLabelled($child); }").unwrap();
    }

    #[test]
    fn accepts_class_implementing_child_interface_as_parent_interface() {
        check("<?php interface Entity {} interface Labelled extends Entity {} class Item implements Labelled {} function take(Entity $x): Entity { return $x; } function run(): void { take(new Item()); }").unwrap();
    }

    #[test]
    fn rejects_unrelated_object_assignment() {
        let err = check("<?php class Base {} class Other {} function take(Base $x): Base { return $x; } function run(): void { take(new Other()); }").unwrap_err();
        assert!(err.contains("expected Base"), "{err}");
    }

    #[test]
    fn rejects_known_non_numeric_arithmetic_operands() {
        let err = check("<?php function bad(): int { return 'one' + 1; }").unwrap_err();
        assert!(err.contains("arithmetic operator requires numeric operands"), "{err}");
    }

    #[test]
    fn accepts_numeric_operators_and_array_union() {
        check("<?php function calculate(float $x): float { return $x * 2.0; } function combine(array $a, array $b): array { return $a + $b; }").unwrap();
    }

    #[test]
    fn rejects_non_numeric_unary_minus() {
        let err = check("<?php function bad(string $s): int { return -$s; }").unwrap_err();
        assert!(err.contains("unary minus requires a numeric operand"), "{err}");
    }
}
