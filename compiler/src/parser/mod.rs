pub mod ast;
mod builtins;

use ast::*;
use crate::lexer::{SpannedToken, Token};
use std::fmt;

#[derive(Debug, Clone)]
pub struct ParseError {
    pub message: String,
    pub line: usize,
    pub column: usize,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Parse error at {}:{}: {}", self.line, self.column, self.message)
    }
}

impl std::error::Error for ParseError {}

/// A parsed `#[Name(args...)]` group entry. Purely a parsing-time concept —
/// only `#[Extern(...)]` is currently interpreted; anything else is parsed
/// (so it doesn't break on unrecognized attributes) and then dropped.
struct ParsedAttribute {
    name: String,
    args: Vec<AttributeArgValue>,
}

enum AttributeArgValue {
    Str(String),
    Int(i64),
    Bool(bool),
    Null,
}

fn attribute_name_is(name: &str, expected: &str) -> bool {
    name.trim_start_matches('\\').eq_ignore_ascii_case(expected)
}

pub struct Parser {
    tokens: Vec<SpannedToken>,
    pos: usize,
    current_namespace: Option<String>,
    name_aliases: std::collections::HashMap<String, String>,
    function_aliases: std::collections::HashMap<String, String>,
    constant_aliases: std::collections::HashMap<String, String>,
    in_braced_namespace: bool,
    loop_depth: usize,
}

impl Parser {
    pub fn new(tokens: Vec<SpannedToken>) -> Self {
        Self { tokens, pos: 0, current_namespace: None, name_aliases: std::collections::HashMap::new(), function_aliases: std::collections::HashMap::new(), constant_aliases: std::collections::HashMap::new(), in_braced_namespace: false, loop_depth: 0 }
    }

    pub fn parse(source: &str) -> Result<AstNode, ParseError> {
        let mut lexer = crate::lexer::Lexer::new(source);
        let tokens = lexer.lex_all().map_err(|e| ParseError {
            message: e.message,
            line: e.line,
            column: e.column,
        })?;
        let mut parser = Parser::new(tokens);
        parser.parse_file()
    }

    // ─── Cursor ────────────────────────────────────────────────

    fn peek(&self) -> &Token {
        &self.current().token
    }

    fn at_first_class_callable_marker(&self) -> bool {
        self.at(&Token::Ellipsis)
            && matches!(self.tokens.get(self.pos + 1).map(|t| &t.token), Some(Token::RParen))
    }

    fn current(&self) -> &SpannedToken {
        self.tokens.get(self.pos).unwrap_or(&SpannedToken {
            token: Token::Eof,
            line: 0,
            column: 0,
        })
    }

    fn advance(&mut self) -> &SpannedToken {
        if self.pos < self.tokens.len() {
            let t = &self.tokens[self.pos];
            self.pos += 1;
            t
        } else {
            static EOF: SpannedToken = SpannedToken {
                token: Token::Eof,
                line: 0,
                column: 0,
            };
            &EOF
        }
    }

    fn expect(&mut self, expected: &Token) -> Result<&SpannedToken, ParseError> {
        if self.peek() == expected {
            Ok(self.advance())
        } else {
            let tok = self.current();
            Err(self.error(format!(
                "Expected {:?}, got {:?}",
                expected, tok.token
            )))
        }
    }

    fn expect_semicolon(&mut self) -> Result<(), ParseError> {
        match self.peek() {
            Token::Semicolon => {
                self.advance();
                Ok(())
            }
            Token::Eof => Ok(()),
            _ => {
                let tok = self.current();
                Err(self.error(format!("Expected ';', got {:?}", tok.token)))
            }
        }
    }

    fn expect_identifier(&mut self) -> Result<String, ParseError> {
        match self.peek().clone() {
            Token::Identifier(name) => {
                self.advance();
                Ok(name)
            }
            other => Err(self.error(format!("Expected identifier, got {:?}", other))),
        }
    }

    fn expect_qualified_name(&mut self) -> Result<String, ParseError> {
        let leading_slash = if self.at(&Token::Backslash) {
            self.advance();
            true
        } else {
            false
        };
        let mut parts = vec![self.expect_identifier()?];
        while self.at(&Token::Backslash) {
            self.advance();
            parts.push(self.expect_identifier()?);
        }
        let name = parts.join("\\");
        Ok(if leading_slash { format!("\\{name}") } else { name })
    }

    fn expect_variable_name(&mut self) -> Result<String, ParseError> {
        match self.peek().clone() {
            Token::Variable(name) => {
                self.advance();
                Ok(name)
            }
            Token::Identifier(name) => {
                self.advance();
                Ok(name)
            }
            other => Err(self.error(format!("Expected variable or identifier, got {:?}", other))),
        }
    }

    fn at(&self, tok: &Token) -> bool {
        self.peek() == tok
    }

    fn skip_semicolons(&mut self) {
        while self.at(&Token::Semicolon) {
            self.advance();
        }
    }

    fn skip_commas(&mut self) {
        while self.at(&Token::Comma) {
            self.advance();
        }
    }

    fn error(&self, message: String) -> ParseError {
        let tok = self.current();
        ParseError {
            message,
            line: tok.line,
            column: tok.column,
        }
    }

    // ─── File ──────────────────────────────────────────────────

    pub fn parse_file(&mut self) -> Result<AstNode, ParseError> {
        // Optional PHP open tag
        if self.at(&Token::PhpOpen) {
            self.advance();
        }

        // Optional declare(strict_types=1)
        self.skip_declare();

        let mut namespace = None;
        let mut uses = Vec::new();
        let mut items = Vec::new();

        while !self.at(&Token::Eof) {
            self.skip_semicolons();

            if self.at(&Token::PhpClose) {
                self.advance();
                continue;
            }

            match self.peek() {
                Token::Namespace => {
                    let (name, braced) = self.parse_namespace()?;
                    if namespace.is_none() {
                        namespace = Some(name.clone());
                    }
                    self.current_namespace = if name.is_empty() { None } else { Some(name) };
                    self.in_braced_namespace = braced;
                    self.name_aliases.clear();
                    self.function_aliases.clear();
                    self.constant_aliases.clear();
                    if braced {
                        // Parse the namespace body with the same top-level
                        // item parser; its matching `}` is handled below.
                    }
                }
                Token::Use => {
                    let imports = self.parse_use()?;
                    for import in imports {
                        let alias = import.alias.clone().unwrap_or_else(|| {
                            import.path.rsplit('\\').next().unwrap_or(&import.path).to_string()
                        });
                        match import.kind {
                            UseKind::Class => { self.name_aliases.insert(alias.to_ascii_lowercase(), import.path.clone()); }
                            UseKind::Function => { self.function_aliases.insert(alias.to_ascii_lowercase(), import.path.clone()); }
                            UseKind::Constant => { self.constant_aliases.insert(alias, import.path.clone()); }
                        }
                        uses.push(import);
                    }
                    self.expect_semicolon()?;
                }
                Token::RBrace if self.in_braced_namespace => {
                    self.advance();
                    self.current_namespace = None;
                    self.name_aliases.clear();
                    self.function_aliases.clear();
                    self.constant_aliases.clear();
                    self.in_braced_namespace = false;
                }
                Token::Declare => {
                    // declare(strict_types=1); — skip it
                    self.advance();
                    if self.at(&Token::LParen) {
                        self.advance(); // (
                        while !self.at(&Token::RParen) && !self.at(&Token::Eof) {
                            self.advance();
                        }
                        if self.at(&Token::RParen) {
                            self.advance(); // )
                        }
                    }
                    self.expect_semicolon()?;
                }
                Token::Fn => {
                    let mut fdef = self.parse_function()?;
                    fdef.name = self.qualify_name(&fdef.name);
                    self.check_no_builtin_collision(&fdef.name)?;
                    items.push(TopLevelItem::Function(fdef));
                }
                Token::AttributeStart => {
                    items.push(self.parse_attributed_item()?);
                }
                Token::Class | Token::Abstract | Token::Final | Token::Readonly => {
                    let mut class = self.parse_class()?;
                    class.name = self.qualify_name(&class.name);
                    for member in &mut class.members {
                        if let ClassMember::TraitUse { traits, .. } = member {
                            *traits = traits.iter().map(|name| self.resolve_name(name)).collect();
                        }
                    }
                    items.push(TopLevelItem::Class(class));
                }
                Token::Interface => {
                    let mut interface = self.parse_interface()?;
                    interface.name = self.qualify_name(&interface.name);
                    interface.extends = interface.extends.iter().map(|name| self.resolve_name(name)).collect();
                    items.push(TopLevelItem::Interface(interface));
                }
                Token::Trait => {
                    let mut trait_def = self.parse_trait()?;
                    trait_def.name = self.qualify_name(&trait_def.name);
                    items.push(TopLevelItem::Trait(trait_def));
                }
                Token::Enum => {
                    let mut enum_def = self.parse_enum()?;
                    enum_def.name = self.qualify_name(&enum_def.name);
                    items.push(TopLevelItem::Enum(enum_def));
                }
                Token::Const => {
                    self.advance();
                    let (name, value) = self.parse_const_def()?;
                    self.expect_semicolon()?;
                    items.push(TopLevelItem::Constant(ConstantDef { name: self.qualify_name(&name), value }));
                }
                Token::PhpOpen => {
                    self.advance();
                    continue;
                }
                Token::Echo => {
                    self.advance();
                    let mut args = vec![self.parse_expression(0)?];
                    while self.at(&Token::Comma) {
                        self.advance();
                        args.push(self.parse_expression(0)?);
                    }
                    self.expect_semicolon()?;
                    items.push(TopLevelItem::Statement(Statement::Print(args)));
                }
                Token::Goto => items.push(TopLevelItem::Statement(self.parse_statement()?)),
                Token::Identifier(_) if matches!(self.tokens.get(self.pos + 1).map(|token| &token.token), Some(Token::Colon)) => {
                    items.push(TopLevelItem::Statement(self.parse_statement()?));
                }
                _ => {
                    // PHP files may execute any statement at top level, not
                    // only echo and expression statements. Route the fallback
                    // through the statement parser so top-level conditionals,
                    // loops, and switch/try constructs share normal parsing.
                    items.push(TopLevelItem::Statement(self.parse_statement()?));
                }
            }
        }

        Ok(AstNode::File {
            namespace,
            uses,
            items,
        })
    }

    fn skip_declare(&mut self) {
        if !self.at(&Token::Const) {
            return;
        }
        // declare(strict_types=1); — just skip it
        let save = self.pos;
        self.advance(); // const
        if let Token::Identifier(name) = self.peek().clone() {
            if name == "declare" {
                if self.at(&Token::LParen) {
                    self.advance();
                    let _ = self.expect(&Token::RParen);
                    let _ = self.expect_semicolon();
                    return;
                }
            }
        }
        self.pos = save;
    }

    // ─── Namespace ─────────────────────────────────────────────

    fn parse_namespace(&mut self) -> Result<(String, bool), ParseError> {
        self.advance(); // namespace
        let mut parts = Vec::new();
        if self.at(&Token::LBrace) {
            self.advance();
            return Ok((String::new(), true));
        }
        parts.push(self.expect_identifier()?);
        while self.at(&Token::Backslash) {
            self.advance();
            parts.push(self.expect_identifier()?);
        }
        if self.at(&Token::LBrace) {
            self.advance();
            Ok((parts.join("\\"), true))
        } else {
            self.expect_semicolon()?;
            Ok((parts.join("\\"), false))
        }
    }

    // ─── Use ───────────────────────────────────────────────────

    fn parse_use(&mut self) -> Result<Vec<UseStatement>, ParseError> {
        self.advance(); // use
        let kind = if self.at(&Token::Fn) {
            self.advance();
            UseKind::Function
        } else if self.at(&Token::Const) {
            self.advance();
            UseKind::Constant
        } else {
            UseKind::Class
        };
        if self.at(&Token::Backslash) {
            self.advance();
        }
        let mut path_parts = Vec::new();
        path_parts.push(self.expect_identifier()?);
        while self.at(&Token::Backslash) && !self.tokens.get(self.pos + 1).is_some_and(|t| t.token == Token::LBrace) {
            self.advance();
            path_parts.push(self.expect_identifier()?);
        }
        let prefix = path_parts.join("\\");
        let mut imports = Vec::new();
        if self.at(&Token::Backslash) {
            self.advance();
            self.expect(&Token::LBrace)?;
            while !self.at(&Token::RBrace) && !self.at(&Token::Eof) {
                let mut member = vec![self.expect_identifier()?];
                while self.at(&Token::Backslash) {
                    self.advance();
                    member.push(self.expect_identifier()?);
                }
                let alias = if self.at(&Token::As) {
                    self.advance();
                    Some(self.expect_identifier()?)
                } else { None };
                imports.push(UseStatement { path: format!("{prefix}\\{}", member.join("\\")), alias, kind });
                if self.at(&Token::Comma) { self.advance(); } else { break; }
            }
            self.expect(&Token::RBrace)?;
        } else {
            let alias = if self.at(&Token::As) {
                self.advance();
                Some(self.expect_identifier()?)
            } else { None };
            imports.push(UseStatement { path: prefix, alias, kind });
        }
        Ok(imports)
    }

    fn qualify_name(&self, name: &str) -> String {
        if name.starts_with('\\') || self.current_namespace.is_none() {
            name.trim_start_matches('\\').to_string()
        } else {
            format!("{}\\{}", self.current_namespace.as_deref().unwrap(), name)
        }
    }

    fn resolve_name(&self, name: &str) -> String {
        if name.starts_with('\\') {
            return name.trim_start_matches('\\').to_string();
        }
        let mut parts = name.splitn(2, '\\');
        let first = parts.next().unwrap_or(name);
        if let Some(imported) = self.constant_aliases.get(first) {
            return parts.next().map(|rest| format!("{imported}\\{rest}")).unwrap_or_else(|| imported.clone());
        }
        if let Some(imported) = self.name_aliases.get(&first.to_ascii_lowercase()) {
            if let Some(rest) = parts.next() {
                return format!("{}\\{}", imported, rest);
            }
            return imported.clone();
        }
        self.qualify_name(name)
    }

    fn resolve_function_name(&self, name: &str) -> String {
        if name.starts_with('\\') {
            return name.trim_start_matches('\\').to_string();
        }
        let mut parts = name.splitn(2, '\\');
        let first = parts.next().unwrap_or(name);
        if let Some(imported) = self.function_aliases.get(&first.to_ascii_lowercase()) {
            return parts.next().map(|rest| format!("{imported}\\{rest}")).unwrap_or_else(|| imported.clone());
        }
        if name.contains('\\') || self.name_aliases.contains_key(&name.to_ascii_lowercase()) {
            return self.resolve_name(name);
        }
        if crate::parser::builtins::PHP_BUILTIN_FUNCTIONS.iter().any(|builtin| builtin.eq_ignore_ascii_case(name)) {
            name.to_string()
        } else {
            self.qualify_name(name)
        }
    }

    // ─── Function ──────────────────────────────────────────────

    fn parse_function(&mut self) -> Result<FunctionDef, ParseError> {
        let mut is_static = false;
        let mut visibility = Visibility::Private;

        // Parse modifiers (for class methods)
        loop {
            match self.peek() {
                Token::Static => {
                    self.advance();
                    is_static = true;
                }
                Token::Public => {
                    self.advance();
                    visibility = Visibility::Public;
                }
                Token::Protected => {
                    self.advance();
                    visibility = Visibility::Protected;
                }
                Token::Private => {
                    self.advance();
                    visibility = Visibility::Private;
                }
                _ => break,
            }
        }

        match self.peek() {
            Token::Fn => { self.advance(); }
            _ => return Err(self.error(format!("Expected 'fn', got {:?}", self.peek()))),
        }

        let name = self.expect_identifier()?;
        self.expect(&Token::LParen)?;
        let params = self.parse_params()?;
        self.expect(&Token::RParen)?;

        let return_type = if self.at(&Token::Colon) {
            self.advance();
            Some(self.parse_type()?)
        } else {
            None
        };

        let body = if self.at(&Token::LBrace) {
            self.parse_block()?
        } else {
            self.expect_semicolon()?;
            Vec::new()
        };

        Ok(FunctionDef {
            name,
            params,
            return_type,
            body,
            is_static,
            is_abstract: false,
            visibility,
            has_override_attribute: false,
            is_exported: false,
        })
    }

    fn parse_params(&mut self) -> Result<Vec<Parameter>, ParseError> {
        let mut params = Vec::new();
        if self.at(&Token::RParen) {
            return Ok(params);
        }
        loop {
            let mut by_ref = false;
            let mut variadic = false;

            if self.at(&Token::Amp) {
                self.advance();
                by_ref = true;
            }
            if self.at(&Token::Ellipsis) {
                self.advance();
                variadic = true;
            }

            if self.at(&Token::Amp) {
                self.advance();
                by_ref = true;
            }

            let ty = if matches!(self.peek(), Token::Identifier(_)) || self.at(&Token::Question) {
                let t = self.parse_type()?;
                if self.at(&Token::Ellipsis) && !variadic {
                    self.advance();
                    variadic = true;
                }
                if self.at(&Token::Amp) {
                    self.advance();
                    by_ref = true;
                }
                Some(t)
            } else {
                None
            };

            // PHP allows both `&Type $value` and `Type &$value`.
            if self.at(&Token::Amp) {
                self.advance();
                by_ref = true;
            }

            let name = self.expect_variable_name()?;

            let default = if self.at(&Token::Eq) {
                self.advance();
                Some(self.parse_expression(0)?)
            } else {
                None
            };

            params.push(Parameter {
                name,
                ty,
                default,
                by_ref,
                variadic,
            });

            if self.at(&Token::Comma) {
                self.advance();
            } else {
                break;
            }
        }
        Ok(params)
    }

    // ─── Attributes (#[...]) ───────────────────────────────────
    //
    // Real PHP attribute syntax, e.g. `#[Extern("m")] function pow(...): ... {}`.
    // Chosen over a bespoke `extern` keyword so aPHP source parses cleanly under
    // any real PHP tool (php -l, Intelephense, PHPStorm, ...) with zero special
    // casing on their end — attributes and empty function bodies are both
    // ordinary, valid PHP.

    fn parse_attributed_item(&mut self) -> Result<TopLevelItem, ParseError> {
        let mut attrs = Vec::new();
        while self.at(&Token::AttributeStart) {
            attrs.extend(self.parse_attribute_group()?);
        }

        match self.peek() {
            Token::Fn => {
                let mut fdef = self.parse_function()?;
                self.check_no_builtin_collision(&fdef.name)?;
                if let Some(extern_attr) = attrs.iter().find(|a| attribute_name_is(&a.name, "Extern")) {
                    return Ok(TopLevelItem::ExternFunction(
                        self.extern_def_from_attribute(fdef, extern_attr)?,
                    ));
                }
                fdef.has_override_attribute = attrs.iter().any(|a| attribute_name_is(&a.name, "Override"));
                if attrs.iter().any(|a| attribute_name_is(&a.name, "Export")) {
                    if !fdef.params.is_empty() {
                        return Err(self.error(format!(
                            "#[Export] function '{}' must take no parameters (v1 only supports zero-arg, void entry points)",
                            fdef.name
                        )));
                    }
                    let is_void = matches!(fdef.return_type, None | Some(TypeAnnotation::Void));
                    if !is_void {
                        return Err(self.error(format!(
                            "#[Export] function '{}' must return void (v1 only supports zero-arg, void entry points)",
                            fdef.name
                        )));
                    }
                    return Ok(TopLevelItem::Function(FunctionDef { is_exported: true, ..fdef }));
                }
                Ok(TopLevelItem::Function(fdef))
            }
            Token::Class | Token::Abstract => {
                if attrs.iter().any(|a| attribute_name_is(&a.name, "Override")) {
                    return Err(self.error("#[Override] can only be used on methods".into()));
                }
                Ok(TopLevelItem::Class(self.parse_class()?))
            }
            other => Err(self.error(format!(
                "Expected a function or class declaration after attribute, got {:?}",
                other
            ))),
        }
    }

    fn parse_attribute_group(&mut self) -> Result<Vec<ParsedAttribute>, ParseError> {
        self.advance(); // '#['
        let mut attrs = Vec::new();
        loop {
            let name = self.expect_qualified_name()?;
            let mut args = Vec::new();
            if self.at(&Token::LParen) {
                self.advance();
                if !self.at(&Token::RParen) {
                    loop {
                        args.push(self.parse_attribute_arg()?);
                        if self.at(&Token::Comma) {
                            self.advance();
                        } else {
                            break;
                        }
                    }
                }
                self.expect(&Token::RParen)?;
            }
            attrs.push(ParsedAttribute { name, args });

            if self.at(&Token::Comma) {
                self.advance();
            } else {
                break;
            }
        }
        self.expect(&Token::RBracket)?;
        Ok(attrs)
    }

    fn parse_attribute_arg(&mut self) -> Result<AttributeArgValue, ParseError> {
        match self.peek().clone() {
            Token::String(s) => {
                self.advance();
                Ok(AttributeArgValue::Str(s))
            }
            Token::Integer(n) => {
                self.advance();
                Ok(AttributeArgValue::Int(n))
            }
            Token::Bool(b) => {
                self.advance();
                Ok(AttributeArgValue::Bool(b))
            }
            Token::Null => {
                self.advance();
                Ok(AttributeArgValue::Null)
            }
            other => Err(self.error(format!("Expected a literal attribute argument, got {:?}", other))),
        }
    }

    /// Converts a regular (empty-bodied) `FunctionDef` decorated with
    /// `#[Extern(...)]` into an `ExternFunctionDef`. Param/return types come
    /// from the same marker type-hints as before (cint, cdouble, cstr, ...) —
    /// only the declaration syntax around them changed.
    fn extern_def_from_attribute(
        &self,
        fdef: FunctionDef,
        extern_attr: &ParsedAttribute,
    ) -> Result<ExternFunctionDef, ParseError> {
        // #[Extern], #[Extern("lib")], or #[Extern("lib"|null, "real_symbol")] —
        // the second, optional arg renames the linked C symbol, for when the
        // PHP-visible name would collide with a real PHP builtin (time, pow,
        // getenv, srand, rand, ... are all real libc names *and* real PHP
        // builtins).
        let library = match extern_attr.args.first() {
            Some(AttributeArgValue::Str(s)) => Some(s.clone()),
            Some(AttributeArgValue::Null) | None => None,
            Some(_) => return Err(self.error("#[Extern(...)] library argument must be a string or null".to_string())),
        };
        let symbol = match extern_attr.args.get(1) {
            Some(AttributeArgValue::Str(s)) => s.clone(),
            Some(_) => return Err(self.error("#[Extern(...)] symbol argument must be a string".to_string())),
            None => fdef.name.clone(),
        };

        let mut params = Vec::new();
        for p in &fdef.params {
            let ty = p.ty.as_ref().ok_or_else(|| {
                self.error(format!(
                    "extern function '{}' parameter '${}' needs a C type hint (cint, cuint, clong, csize_t, cdouble, cbool, cstr, cptr)",
                    fdef.name, p.name
                ))
            })?;
            let ctype = Self::ctype_from_annotation(ty).ok_or_else(|| {
                self.error(format!(
                    "extern function '{}' parameter '${}' has an unsupported type — expected cint, cuint, clong, csize_t, cdouble, cbool, cstr, or cptr",
                    fdef.name, p.name
                ))
            })?;
            params.push((p.name.clone(), ctype));
        }

        let return_type = match &fdef.return_type {
            Some(t) => Self::ctype_from_annotation(t).ok_or_else(|| {
                self.error(format!(
                    "extern function '{}' return type must be void, cint, cuint, clong, csize_t, cdouble, cbool, cstr, or cptr",
                    fdef.name
                ))
            })?,
            None => CType::CVoid,
        };

        Ok(ExternFunctionDef {
            name: fdef.name,
            symbol,
            params,
            return_type,
            library,
        })
    }

    fn ctype_from_annotation(ty: &TypeAnnotation) -> Option<CType> {
        match ty {
            TypeAnnotation::Void => Some(CType::CVoid),
            TypeAnnotation::Named(name) => match name.as_str() {
                "cint" => Some(CType::CInt),
                "cuint" => Some(CType::CUInt),
                "clong" => Some(CType::CLong),
                "csize_t" => Some(CType::CSizeT),
                "cdouble" => Some(CType::CDouble),
                "cbool" => Some(CType::CBool),
                "cstr" => Some(CType::CStr),
                "cptr" => Some(CType::CPtr),
                _ => None,
            },
            _ => None,
        }
    }

    // ─── Builtin collision check ────────────────────────────────
    //
    // Declaring a top-level function whose name matches a real PHP builtin
    // (e.g. `time`, `pow`, `getenv`) is a hard fatal under any real PHP
    // parser ("Cannot redeclare function"), not just a lint nitpick — we hit
    // this for real with #[Extern] declarations mirroring libc names that
    // happen to also be PHP builtins. Catch it here instead of leaving the
    // user to discover it via `php -l`.

    fn check_no_builtin_collision(&self, name: &str) -> Result<(), ParseError> {
        if builtins::PHP_BUILTIN_FUNCTIONS.binary_search(&name).is_ok() {
            return Err(self.error(format!(
                "function '{}' collides with a real PHP builtin of the same name — pick a different name, \
                 or if this is #[Extern], rename it via #[Extern(\"lib\", \"{}\")] (or #[Extern(null, \"{}\")] \
                 if no extra library is needed) to keep the real symbol while giving PHP callers a different name",
                name, name, name
            )));
        }
        Ok(())
    }

    // ─── Type Annotations ──────────────────────────────────────

    fn parse_type(&mut self) -> Result<TypeAnnotation, ParseError> {
        let mut types = Vec::new();
        types.push(self.parse_single_type()?);

        // Union: Type1|Type2
        while self.at(&Token::Pipe) {
            self.advance();
            types.push(self.parse_single_type()?);
        }

        if types.len() == 1 {
            Ok(types.remove(0))
        } else {
            Ok(TypeAnnotation::Union(types))
        }
    }

    fn parse_single_type(&mut self) -> Result<TypeAnnotation, ParseError> {
        // Nullable: ?Type
        if self.at(&Token::Question) {
            self.advance();
            let inner = self.parse_single_type()?;
            return Ok(TypeAnnotation::Nullable(Box::new(inner)));
        }

        match self.peek().clone() {
            Token::Identifier(name) => {
                self.advance();
                match name.as_str() {
                    "void" => Ok(TypeAnnotation::Void),
                    "never" => Ok(TypeAnnotation::Never),
                    "mixed" => Ok(TypeAnnotation::Mixed),
                    "self" => Ok(TypeAnnotation::Self_),
                    "parent" => Ok(TypeAnnotation::Parent),
                    "static" => Ok(TypeAnnotation::Static),
                    _ => Ok(TypeAnnotation::Named(name)),
                }
            }
            other => Err(self.error(format!("Expected type, got {:?}", other))),
        }
    }

    // ─── Class ─────────────────────────────────────────────────

    fn parse_class(&mut self) -> Result<ClassDef, ParseError> {
        let mut is_abstract = false;
        let mut is_final = false;
        let mut is_readonly = false;

        loop {
            match self.peek() {
                Token::Abstract => {
                    self.advance();
                    is_abstract = true;
                }
                Token::Final => {
                    self.advance();
                    is_final = true;
                }
                Token::Readonly => {
                    self.advance();
                    is_readonly = true;
                }
                _ => break,
            }
        }

        self.expect(&Token::Class)?;
        let name = self.expect_identifier()?;

        let extends = if self.at(&Token::Extends) {
            self.advance();
            let name = self.expect_qualified_name()?;
            Some(self.resolve_name(&name))
        } else {
            None
        };

        let implements = if self.at(&Token::Implements) {
            self.advance();
            self.parse_ident_list()?.into_iter().map(|n| self.resolve_name(&n)).collect()
        } else {
            Vec::new()
        };

        self.expect(&Token::LBrace)?;
        let members = self.parse_class_body()?;
        self.expect(&Token::RBrace)?;

        Ok(ClassDef {
            name,
            extends,
            implements,
            is_abstract,
            is_final,
            is_readonly,
            members,
        })
    }

    fn parse_ident_list(&mut self) -> Result<Vec<String>, ParseError> {
        let mut names = vec![self.expect_identifier()?];
        while self.at(&Token::Comma) {
            self.advance();
            names.push(self.expect_identifier()?);
        }
        Ok(names)
    }

    fn parse_class_body(&mut self) -> Result<Vec<ClassMember>, ParseError> {
        let mut members = Vec::new();
        while !self.at(&Token::RBrace) && !self.at(&Token::Eof) {
            self.skip_semicolons();

            let mut has_override_attribute = false;
            while self.at(&Token::AttributeStart) {
                let attrs = self.parse_attribute_group()?;
                has_override_attribute |= attrs.iter().any(|attr| {
                    attr.name.trim_start_matches('\\').eq_ignore_ascii_case("Override")
                });
            }

            let mut is_static = false;
            let mut is_readonly = false;
            let mut is_abstract = false;
            let mut visibility = Visibility::Private;

            loop {
                match self.peek() {
                    Token::Public => {
                        self.advance();
                        visibility = Visibility::Public;
                    }
                    Token::Protected => {
                        self.advance();
                        visibility = Visibility::Protected;
                    }
                    Token::Private => {
                        self.advance();
                        visibility = Visibility::Private;
                    }
                    Token::Static => {
                        self.advance();
                        is_static = true;
                    }
                    Token::Abstract => {
                        self.advance();
                        is_abstract = true;
                    }
                    Token::Readonly => {
                        self.advance();
                        is_readonly = true;
                    }
                    _ => break,
                }
            }

            match self.peek() {
                Token::Use => {
                    self.advance();
                    let mut traits = Vec::new();
                    loop {
                        let name = self.expect_qualified_name()?;
                        traits.push(self.resolve_name(&name));
                        if !self.at(&Token::Comma) {
                            break;
                        }
                        self.advance();
                    }
                    let mut adaptations = Vec::new();
                    if self.at(&Token::LBrace) {
                        self.advance();
                        while !self.at(&Token::RBrace) && !self.at(&Token::Eof) {
                            let first = self.expect_qualified_name()?;
                            let (trait_name, method) = if self.at(&Token::DoubleColon) {
                                self.advance();
                                (Some(self.resolve_name(&first)), self.expect_identifier()?)
                            } else {
                                (None, first)
                            };
                            if self.at(&Token::InsteadOf) {
                                self.advance();
                                let first_excluded = self.expect_qualified_name()?;
                                let mut excluded = vec![self.resolve_name(&first_excluded)];
                                while self.at(&Token::Comma) {
                                    self.advance();
                                    let excluded_name = self.expect_qualified_name()?;
                                    excluded.push(self.resolve_name(&excluded_name));
                                }
                                adaptations.push(TraitAdaptation::InsteadOf {
                                    trait_name: trait_name.unwrap_or_default(),
                                    method,
                                    instead_of: excluded,
                                });
                            } else if self.at(&Token::As) {
                                self.advance();
                                let visibility = match self.peek() {
                                    Token::Public => { self.advance(); Some(Visibility::Public) }
                                    Token::Protected => { self.advance(); Some(Visibility::Protected) }
                                    Token::Private => { self.advance(); Some(Visibility::Private) }
                                    _ => None,
                                };
                                let alias = if matches!(self.peek(), Token::Identifier(_)) {
                                    Some(self.expect_identifier()?)
                                } else { None };
                                adaptations.push(TraitAdaptation::Alias { trait_name, method, visibility, alias });
                            } else {
                                return Err(self.error("Expected `as` or `insteadof` in trait adaptation".into()));
                            }
                            self.expect_semicolon()?;
                        }
                        self.expect(&Token::RBrace)?;
                    } else {
                        self.expect_semicolon()?;
                    }
                    members.push(ClassMember::TraitUse { traits, adaptations });
                }
                Token::Const => {
                    self.advance();
                    let (name, value) = self.parse_const_def()?;
                    self.expect_semicolon()?;
                    members.push(ClassMember::Constant(ConstantDef { name, value }));
                }
                Token::Fn => {
                    let mut func = self.parse_function()?;
                    func.is_static = is_static;
                    func.is_abstract = is_abstract;
                    func.visibility = visibility;
                    func.has_override_attribute = has_override_attribute;
                    members.push(ClassMember::Method(func));
                }
                Token::Identifier(_) => {
                    if has_override_attribute {
                        return Err(self.error("#[Override] can only be used on methods".into()));
                    }
                    // Property with type
                    let ty = self.parse_type()?;
                    let props = self.parse_property_list(ty, visibility, is_static, is_readonly)?;
                    members.extend(props);
                    self.expect_semicolon()?;
                }
                Token::Variable(_) => {
                    if has_override_attribute {
                        return Err(self.error("#[Override] can only be used on methods".into()));
                    }
                    // Property without type hint
                    let name = match self.advance().token.clone() {
                        Token::Variable(n) => n,
                        _ => unreachable!(),
                    };
                    let default = if self.at(&Token::Eq) {
                        self.advance();
                        Some(self.parse_expression(0)?)
                    } else {
                        None
                    };
                    self.expect_semicolon()?;
                    members.push(ClassMember::Property(PropertyDef {
                        name,
                        ty: None,
                        default,
                        visibility,
                        is_static,
                        is_readonly,
                    }));
                }
                _ => {
                    let tok = self.current();
                    return Err(self.error(format!(
                        "Unexpected token {:?} in class body",
                        tok.token
                    )));
                }
            }
        }
        Ok(members)
    }

    fn parse_property_list(
        &mut self,
        ty: TypeAnnotation,
        visibility: Visibility,
        is_static: bool,
        is_readonly: bool,
    ) -> Result<Vec<ClassMember>, ParseError> {
        let mut props = Vec::new();

        loop {
            let name = self.expect_variable_name()?;
            let default = if self.at(&Token::Eq) {
                self.advance();
                Some(self.parse_expression(0)?)
            } else {
                None
            };
            props.push(ClassMember::Property(PropertyDef {
                name,
                ty: Some(ty.clone()),
                default,
                visibility: visibility.clone(),
                is_static,
                is_readonly,
            }));

            if self.at(&Token::Comma) {
                self.advance();
            } else {
                break;
            }
        }

        Ok(props)
    }

    // ─── Interface ─────────────────────────────────────────────

    fn parse_interface(&mut self) -> Result<InterfaceDef, ParseError> {
        self.expect(&Token::Interface)?;
        let name = self.expect_identifier()?;

        let extends = if self.at(&Token::Extends) {
            self.advance();
            self.parse_ident_list()?
        } else {
            Vec::new()
        };

        self.expect(&Token::LBrace)?;
        let members = self.parse_class_body()?;
        self.expect(&Token::RBrace)?;

        Ok(InterfaceDef {
            name,
            extends,
            members,
        })
    }

    // ─── Trait ─────────────────────────────────────────────────

    fn parse_trait(&mut self) -> Result<TraitDef, ParseError> {
        self.expect(&Token::Trait)?;
        let name = self.expect_identifier()?;
        self.expect(&Token::LBrace)?;
        let members = self.parse_class_body()?;
        self.expect(&Token::RBrace)?;
        Ok(TraitDef { name, members })
    }

    // ─── Enum ──────────────────────────────────────────────────

    fn parse_enum(&mut self) -> Result<EnumDef, ParseError> {
        self.expect(&Token::Enum)?;
        let name = self.expect_identifier()?;

        let backed_type = if self.at(&Token::Colon) {
            self.advance();
            match self.peek().clone() {
                Token::Identifier(t) => {
                    self.advance();
                    Some(t)
                }
                other => return Err(self.error(format!("Expected backed type, got {:?}", other))),
            }
        } else {
            None
        };

        let implements = if self.at(&Token::Implements) {
            self.advance();
            self.parse_ident_list()?.iter().map(|name| self.resolve_name(name)).collect()
        } else {
            Vec::new()
        };

        self.expect(&Token::LBrace)?;

        let mut cases = Vec::new();
        let mut methods = Vec::new();

        while !self.at(&Token::RBrace) && !self.at(&Token::Eof) {
            self.skip_semicolons();

            if self.at(&Token::Case) {
                self.advance();
                let case_name = self.expect_identifier()?;
                let value = if self.at(&Token::Eq) {
                    self.advance();
                    Some(self.parse_expression(0)?)
                } else {
                    None
                };
                self.expect_semicolon()?;
                cases.push(EnumCase {
                    name: case_name,
                    value,
                });
            } else if self.at(&Token::Fn) {
                let mut method = self.parse_function()?;
                // Enum methods are public by default in PHP.
                method.visibility = Visibility::Public;
                methods.push(method);
            } else if matches!(self.peek(), Token::Public | Token::Protected | Token::Private | Token::Static) {
                let mut visibility = Visibility::Public;
                let mut is_static = false;
                loop {
                    match self.peek() {
                        Token::Public => { self.advance(); visibility = Visibility::Public; }
                        Token::Protected => { self.advance(); visibility = Visibility::Protected; }
                        Token::Private => { self.advance(); visibility = Visibility::Private; }
                        Token::Static => { self.advance(); is_static = true; }
                        _ => break,
                    }
                }
                if !self.at(&Token::Fn) {
                    return Err(self.error("enum member modifiers can only precede methods".into()));
                }
                let mut method = self.parse_function()?;
                method.visibility = visibility;
                method.is_static = is_static;
                methods.push(method);
            } else {
                return Err(self.error(format!(
                    "Unexpected token {:?} in enum body",
                    self.peek()
                )));
            }
        }

        self.expect(&Token::RBrace)?;

        Ok(EnumDef {
            name,
            backed_type,
            implements,
            cases,
            methods,
        })
    }

    // ─── Constants ─────────────────────────────────────────────

    fn parse_const_def(&mut self) -> Result<(String, Expression), ParseError> {
        let name = self.expect_identifier()?;
        self.expect(&Token::Eq)?;
        let value = self.parse_expression(0)?;
        Ok((name, value))
    }

    // ─── Block ─────────────────────────────────────────────────

    fn parse_block(&mut self) -> Result<Vec<Statement>, ParseError> {
        self.expect(&Token::LBrace)?;
        let stmts = self.parse_statements()?;
        self.expect(&Token::RBrace)?;
        Ok(stmts)
    }

    fn parse_statements(&mut self) -> Result<Vec<Statement>, ParseError> {
        let mut stmts = Vec::new();
        while !self.at(&Token::RBrace) && !self.at(&Token::Eof) {
            stmts.push(self.parse_statement()?);
        }
        Ok(stmts)
    }

    // ─── Statements ────────────────────────────────────────────

    fn parse_statement(&mut self) -> Result<Statement, ParseError> {
        self.skip_semicolons();

        if let Token::Identifier(name) = self.peek().clone() {
            if matches!(self.tokens.get(self.pos + 1).map(|token| &token.token), Some(Token::Colon)) {
                self.advance();
                self.advance();
                return Ok(Statement::Label(name));
            }
        }

        match self.peek() {
            Token::Return => self.parse_return(),
            Token::If => self.parse_if(),
            Token::While => self.parse_while(),
            Token::Do => self.parse_do_while(),
            Token::For => self.parse_for(),
            Token::ForEach => self.parse_foreach(),
            Token::Switch => self.parse_switch(),
            Token::Break => {
                self.advance();
                let level = self.parse_loop_level()?;
                self.expect_semicolon()?;
                Ok(Statement::Break(level))
            }
            Token::Continue => {
                self.advance();
                let level = self.parse_loop_level()?;
                self.expect_semicolon()?;
                Ok(Statement::Continue(level))
            }
            Token::Goto => {
                self.advance();
                let label = self.expect_identifier()?;
                self.expect_semicolon()?;
                Ok(Statement::Goto(label))
            }
            Token::Declare => {
                self.advance();
                if self.at(&Token::LParen) {
                    self.advance();
                    while !self.at(&Token::RParen) && !self.at(&Token::Eof) {
                        self.advance();
                    }
                    if self.at(&Token::RParen) {
                        self.advance();
                    }
                }
                self.expect_semicolon()?;
                self.parse_statement()
            }
            Token::Throw => {
                self.advance();
                let expr = self.parse_expression(0)?;
                self.expect_semicolon()?;
                Ok(Statement::Throw(expr))
            }
            Token::Try => self.parse_try(),
            Token::Echo => {
                self.advance(); // echo
                let mut args = vec![self.parse_expression(0)?];
                while self.at(&Token::Comma) {
                    self.advance();
                    args.push(self.parse_expression(0)?);
                }
                self.expect_semicolon()?;
                Ok(Statement::Print(args))
            }
            Token::LBrace => {
                let stmts = self.parse_block()?;
                Ok(Statement::Block(stmts))
            }
            _ => {
                // Expression statement
                let expr = self.parse_expression(0)?;
                self.expect_semicolon()?;
                Ok(Statement::Expression(expr))
            }
        }
    }

    fn parse_return(&mut self) -> Result<Statement, ParseError> {
        self.advance(); // return
        if self.at(&Token::Semicolon) || self.at(&Token::RBrace) {
            self.expect_semicolon()?;
            Ok(Statement::Return(None))
        } else {
            let expr = self.parse_expression(0)?;
            self.expect_semicolon()?;
            Ok(Statement::Return(Some(expr)))
        }
    }

    fn parse_if(&mut self) -> Result<Statement, ParseError> {
        self.advance(); // if
        self.expect(&Token::LParen)?;
        let condition = self.parse_expression(0)?;
        self.expect(&Token::RParen)?;

        if self.at(&Token::Colon) {
            self.advance();
            let mut branches = vec![(condition, self.parse_alt_body(&[Token::ElseIf, Token::Else, Token::EndIf])?)];
            while self.at(&Token::ElseIf) {
                self.advance();
                self.expect(&Token::LParen)?;
                let condition = self.parse_expression(0)?;
                self.expect(&Token::RParen)?;
                self.expect(&Token::Colon)?;
                let body = self.parse_alt_body(&[Token::ElseIf, Token::Else, Token::EndIf])?;
                branches.push((condition, body));
            }
            let final_else = if self.at(&Token::Else) {
                self.advance();
                self.expect(&Token::Colon)?;
                Some(self.parse_alt_body(&[Token::EndIf])?)
            } else {
                None
            };
            self.expect(&Token::EndIf)?;
            self.expect_semicolon()?;

            let (first_condition, first_body) = branches.remove(0);
            let mut else_body = final_else;
            for (condition, then_body) in branches.into_iter().rev() {
                else_body = Some(vec![Statement::If {
                    condition,
                    then_body,
                    else_body,
                }]);
            }
            return Ok(Statement::If {
                condition: first_condition,
                then_body: first_body,
                else_body,
            });
        }

        let then_body = if self.at(&Token::LBrace) {
            self.parse_block()?
        } else {
            vec![self.parse_statement()?]
        };

        let else_body = if self.at(&Token::ElseIf) {
            // Convert else-if to nested if
            let if_stmt = self.parse_if()?;
            Some(vec![if_stmt])
        } else if self.at(&Token::Else) {
            self.advance();
            if self.at(&Token::LBrace) {
                Some(self.parse_block()?)
            } else {
                Some(vec![self.parse_statement()?])
            }
        } else {
            None
        };

        Ok(Statement::If {
            condition,
            then_body,
            else_body,
        })
    }

    fn parse_while(&mut self) -> Result<Statement, ParseError> {
        self.advance(); // while
        self.expect(&Token::LParen)?;
        let condition = self.parse_expression(0)?;
        self.expect(&Token::RParen)?;
        self.loop_depth += 1;
        let body_result = if self.at(&Token::Colon) {
            self.advance();
            let body = self.parse_alt_body(&[Token::EndWhile])?;
            self.expect(&Token::EndWhile)?;
            self.expect_semicolon()?;
            Ok(body)
        } else if self.at(&Token::LBrace) {
            self.parse_block()
        } else {
            self.parse_statement().map(|stmt| vec![stmt])
        };
        self.loop_depth -= 1;
        let body = body_result?;
        Ok(Statement::While { condition, body })
    }

    fn parse_do_while(&mut self) -> Result<Statement, ParseError> {
        self.advance(); // do
        self.loop_depth += 1;
        let body_result = if self.at(&Token::LBrace) {
            self.parse_block()
        } else {
            self.parse_statement().map(|stmt| vec![stmt])
        };
        self.loop_depth -= 1;
        let body = body_result?;
        self.expect(&Token::While)?;
        self.expect(&Token::LParen)?;
        let condition = self.parse_expression(0)?;
        self.expect(&Token::RParen)?;
        self.expect_semicolon()?;
        Ok(Statement::DoWhile { body, condition })
    }

    fn parse_for(&mut self) -> Result<Statement, ParseError> {
        self.advance(); // for
        self.expect(&Token::LParen)?;

        let init = if self.at(&Token::Semicolon) {
            None
        } else {
            Some(self.parse_expression(0)?)
        };
        self.expect(&Token::Semicolon)?;

        let condition = if self.at(&Token::Semicolon) {
            None
        } else {
            Some(self.parse_expression(0)?)
        };
        self.expect(&Token::Semicolon)?;

        let step = if self.at(&Token::RParen) {
            None
        } else {
            Some(self.parse_expression(0)?)
        };
        self.expect(&Token::RParen)?;

        self.loop_depth += 1;
        let body_result = if self.at(&Token::Colon) {
            self.advance();
            let body = self.parse_alt_body(&[Token::EndFor])?;
            self.expect(&Token::EndFor)?;
            self.expect_semicolon()?;
            Ok(body)
        } else if self.at(&Token::LBrace) {
            self.parse_block()
        } else {
            self.parse_statement().map(|stmt| vec![stmt])
        };
        self.loop_depth -= 1;
        let body = body_result?;

        Ok(Statement::For {
            init,
            condition,
            step,
            body,
        })
    }

    fn parse_foreach(&mut self) -> Result<Statement, ParseError> {
        self.advance(); // foreach
        self.expect(&Token::LParen)?;
        let iterable = self.parse_expression(0)?;
        self.expect(&Token::As)?;

        // Parse key => value or just value
        let (key, value) = if self.at(&Token::Amp) {
            // &$value by-reference
            self.advance();
            let val = self.parse_variable_expression()?;
            (None, Expression::Reference(Box::new(val)))
        } else {
            let first = self.parse_variable_expression()?;
            if self.at(&Token::DoubleArrow) {
                self.advance();
                let second = self.parse_variable_expression()?;
                (Some(first), second)
            } else {
                (None, first)
            }
        };

        self.expect(&Token::RParen)?;
        self.loop_depth += 1;
        let body_result = if self.at(&Token::Colon) {
            self.advance();
            let body = self.parse_alt_body(&[Token::EndForeach])?;
            self.expect(&Token::EndForeach)?;
            self.expect_semicolon()?;
            Ok(body)
        } else if self.at(&Token::LBrace) {
            self.parse_block()
        } else {
            self.parse_statement().map(|stmt| vec![stmt])
        };
        self.loop_depth -= 1;
        let body = body_result?;

        Ok(Statement::Foreach {
            iterable,
            value,
            key,
            body,
        })
    }

    fn parse_alt_body(&mut self, stops: &[Token]) -> Result<Vec<Statement>, ParseError> {
        let mut body = Vec::new();
        while !stops.iter().any(|stop| self.at(stop)) && !self.at(&Token::Eof) {
            self.skip_semicolons();
            if stops.iter().any(|stop| self.at(stop)) || self.at(&Token::Eof) {
                break;
            }
            body.push(self.parse_statement()?);
        }
        Ok(body)
    }

    fn parse_loop_level(&mut self) -> Result<Option<u32>, ParseError> {
        if let Token::Integer(level) = self.peek().clone() {
            self.advance();
            if level <= 0 {
                return Err(self.error("break/continue level must be a positive integer".into()));
            }
            if level > u32::MAX as i64 {
                return Err(self.error("break/continue level is too large".into()));
            }
            if level as usize > self.loop_depth {
                return Err(self.error(format!(
                    "break/continue level {level} exceeds loop nesting depth {}",
                    self.loop_depth
                )));
            }
            Ok(Some(level as u32))
        } else {
            Ok(None)
        }
    }

    fn parse_variable_expression(&mut self) -> Result<Expression, ParseError> {
        match self.peek().clone() {
            Token::Variable(name) => {
                self.advance();
                Ok(Expression::Variable(name))
            }
            Token::Identifier(name) => {
                self.advance();
                Ok(Expression::Variable(name))
            }
            other => Err(self.error(format!("Expected variable, got {:?}", other))),
        }
    }

    fn parse_switch(&mut self) -> Result<Statement, ParseError> {
        self.advance(); // switch
        self.expect(&Token::LParen)?;
        let scrutinee = self.parse_expression(0)?;
        self.expect(&Token::RParen)?;
        let alternative = self.at(&Token::Colon);
        if alternative {
            self.advance();
        } else {
            self.expect(&Token::LBrace)?;
        }

        let mut cases = Vec::new();
        while !(if alternative { self.at(&Token::EndSwitch) } else { self.at(&Token::RBrace) }) && !self.at(&Token::Eof) {
            if self.at(&Token::Case) {
                self.advance();
                let condition = if self.at(&Token::Default) {
                    None
                } else {
                    Some(self.parse_expression(0)?)
                };
                self.expect(&Token::Colon)?;

                let mut body = Vec::new();
                while !self.at(&Token::Case) && !self.at(&Token::Default)
                    && !(if alternative { self.at(&Token::EndSwitch) } else { self.at(&Token::RBrace) })
                    && !self.at(&Token::Eof) {
                    body.push(self.parse_statement()?);
                }
                cases.push(SwitchCase { condition, body });
            } else if self.at(&Token::Default) {
                self.advance();
                self.expect(&Token::Colon)?;

                let mut body = Vec::new();
                while !self.at(&Token::Case) && !self.at(&Token::Default)
                    && !(if alternative { self.at(&Token::EndSwitch) } else { self.at(&Token::RBrace) })
                    && !self.at(&Token::Eof) {
                    body.push(self.parse_statement()?);
                }
                cases.push(SwitchCase {
                    condition: None,
                    body,
                });
            } else {
                break;
            }
        }

        if alternative {
            self.expect(&Token::EndSwitch)?;
            self.expect_semicolon()?;
        } else {
            self.expect(&Token::RBrace)?;
        }
        Ok(Statement::Switch { scrutinee, cases })
    }

    fn parse_try(&mut self) -> Result<Statement, ParseError> {
        self.advance(); // try
        let body = self.parse_block()?;

        let mut catches = Vec::new();
        while self.at(&Token::Catch) {
            self.advance();
            self.expect(&Token::LParen)?;
            let mut types = vec![self.expect_identifier()?];
            while self.at(&Token::Pipe) {
                self.advance();
                types.push(self.expect_identifier()?);
            }
            let variable = if matches!(self.peek(), Token::Variable(_)) {
                Some(self.expect_variable_name()?)
            } else {
                None
            };
            self.expect(&Token::RParen)?;
            let catch_body = self.parse_block()?;
            catches.push(CatchClause {
                types,
                variable,
                body: catch_body,
            });
        }

        let finally_body = if self.at(&Token::Finally) {
            self.advance();
            Some(self.parse_block()?)
        } else {
            None
        };

        Ok(Statement::Try {
            body,
            catches,
            finally_body,
        })
    }

    // ─── Expressions (Pratt parser) ───────────────────────────

    fn parse_expression(&mut self, min_bp: u8) -> Result<Expression, ParseError> {
        let mut left = self.parse_prefix()?;

        loop {
            let op = self.peek().clone();
            let bp = self.infix_bp(&op);

            if bp.is_none() || bp.unwrap() < min_bp {
                break;
            }

            left = self.parse_infix(left, bp.unwrap())?;
        }

        Ok(left)
    }

    fn parse_prefix(&mut self) -> Result<Expression, ParseError> {
        match self.peek().clone() {
            Token::Identifier(name) => {
                self.advance();
                let resolved = if self.at(&Token::LParen) { name } else { self.resolve_name(&name) };
                Ok(Expression::Variable(resolved))
            }
            Token::Variable(name) => {
                self.advance();
                Ok(Expression::Variable(name))
            }
            Token::Integer(n) => {
                self.advance();
                Ok(Expression::IntLiteral(n))
            }
            Token::Float(f) => {
                self.advance();
                Ok(Expression::FloatLiteral(f))
            }
            Token::String(s) => {
                self.advance();
                Ok(Expression::StringLiteral(s))
            }
            Token::Bool(b) => {
                self.advance();
                Ok(Expression::BoolLiteral(b))
            }
            Token::Null => {
                self.advance();
                Ok(Expression::NullLiteral)
            }
            Token::LParen => {
                // Check for cast: (int) $x, (float), (string), (bool), (array), (object), etc.
                // Cast has form '(' cast_type ')' prefix — cast_type is one of int/integer/float/double/real/string/bool/boolean/array/object/unset
                let is_cast = if let Some(tok) = self.tokens.get(self.pos + 1) {
                    if let Token::Identifier(name) = &tok.token {
                        let lower = name.to_ascii_lowercase();
                        let is_cast_name = matches!(lower.as_str(), "int" | "integer" | "float" | "double" | "real" | "string" | "bool" | "boolean" | "array" | "object" | "unset");
                        if is_cast_name {
                            if let Some(tok2) = self.tokens.get(self.pos + 2) {
                                tok2.token == Token::RParen
                            } else { false }
                        } else { false }
                    } else { false }
                } else { false };
                if is_cast {
                    self.advance(); // '('
                    let ty_name = if let Token::Identifier(n) = self.peek().clone() { n } else { unreachable!() };
                    self.advance(); // type
                    self.expect(&Token::RParen)?;
                    let inner = self.parse_prefix()?;
                    let cast_ty = match ty_name.to_ascii_lowercase().as_str() {
                        "int" | "integer" => CastType::Int,
                        "float" | "double" | "real" => CastType::Float,
                        "string" => CastType::String,
                        "bool" | "boolean" => CastType::Bool,
                        "array" => CastType::Array,
                        "object" => CastType::Object,
                        _ => CastType::Int,
                    };
                    return Ok(Expression::Cast { ty: cast_ty, expr: Box::new(inner) });
                }
                self.advance();
                let expr = self.parse_expression(0)?;
                self.expect(&Token::RParen)?;
                Ok(expr)
            }
            Token::LBracket => self.parse_array(),
            Token::Minus => {
                self.advance();
                // Operand includes postfix call/access (`!f()`, `-$o->p`).
                let expr = self.parse_expression(15)?;
                Ok(Expression::UnaryOp {
                    op: UnaryOperator::Neg,
                    expr: Box::new(expr),
                })
            }
            Token::Not => {
                self.advance();
                // Operand includes postfix call/access (`!f()`, `-$o->p`).
                let expr = self.parse_expression(15)?;
                Ok(Expression::UnaryOp {
                    op: UnaryOperator::Not,
                    expr: Box::new(expr),
                })
            }
            Token::Tilde => {
                self.advance();
                // Operand includes postfix call/access (`!f()`, `-$o->p`).
                let expr = self.parse_expression(15)?;
                Ok(Expression::UnaryOp {
                    op: UnaryOperator::BitNot,
                    expr: Box::new(expr),
                })
            }
            Token::Increment => {
                self.advance();
                // A prefix increment binds as tightly as postfix access so
                // `++$object->property` and `++$array[$index]` parse as an
                // increment of the complete lvalue.
                let expr = self.parse_expression(15)?;
                Ok(Expression::UnaryOp {
                    op: UnaryOperator::PreInc,
                    expr: Box::new(expr),
                })
            }
            Token::Decrement => {
                self.advance();
                // Keep pre-decrement aligned with pre-increment and postfix
                // access precedence.
                let expr = self.parse_expression(15)?;
                Ok(Expression::UnaryOp {
                    op: UnaryOperator::PreDec,
                    expr: Box::new(expr),
                })
            }
            Token::Fn => self.parse_closure(),
            Token::Static if self.tokens.get(self.pos + 1).map(|t| &t.token) == Some(&Token::Fn) => self.parse_closure(),
            Token::New => {
                self.advance();
                let name = self.expect_qualified_name()?;
                let class = self.resolve_name(&name);
                self.expect(&Token::LParen)?;
                let args = self.parse_args()?;
                self.expect(&Token::RParen)?;
                Ok(Expression::New {
                    class,
                    args,
                })
            }
            Token::Instanceof => {
                self.advance();
                let expr = self.parse_prefix()?;
                let name = self.expect_qualified_name()?;
                let class = self.resolve_name(&name);
                Ok(Expression::InstanceOf {
                    expr: Box::new(expr),
                    class,
                })
            }
            Token::At => {
                self.advance();
                let expr = self.parse_prefix()?;
                Ok(Expression::Reference(Box::new(expr)))
            }
            Token::Match => self.parse_match(),
            other => Err(self.error(format!("Unexpected token in expression: {:?}", other))),
        }
    }

    fn parse_infix(&mut self, left: Expression, bp: u8) -> Result<Expression, ParseError> {
        match self.peek().clone() {
            // Binary operators
            Token::Plus | Token::Minus | Token::Star | Token::Slash | Token::Percent
            | Token::StarStar | Token::Amp | Token::Pipe | Token::Caret
            | Token::LShift | Token::RShift
            | Token::EqEq | Token::NotEq | Token::Identical | Token::NotIdentical
            | Token::Lt | Token::Gt | Token::Le | Token::Ge | Token::Spaceship
            | Token::And | Token::Or | Token::Xor
            | Token::Dot | Token::NullCoalesce => {
                let op = self.token_to_binop(self.peek());
                self.advance();
                // PHP's null coalescing operator is right-associative:
                // `$a ?? $b ?? $c` means `$a ?? ($b ?? $c)`.
                let right_bp = if matches!(&op, BinaryOperator::NullCoalesce) {
                    bp
                } else {
                    bp + 1
                };
                let right = self.parse_expression(right_bp)?;
                Ok(Expression::BinaryOp {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                })
            }

            // Assignment operators
            Token::Eq => {
                self.advance();
                let right = self.parse_expression(1)?;
                Ok(Expression::Assign {
                    target: Box::new(left),
                    value: Box::new(right),
                })
            }
            Token::PlusAssign | Token::MinusAssign | Token::StarAssign
            | Token::SlashAssign | Token::PercentAssign | Token::StarStarAssign
            | Token::AmpAssign | Token::PipeAssign | Token::CaretAssign
            | Token::LShiftAssign | Token::RShiftAssign
            | Token::DotAssign | Token::NullCoalesceAssign => {
                // Compound assignment: a += b → a = a + b
                let binop = self.compound_to_binop(self.peek());
                let op = self.token_to_binop(&binop);
                self.advance();
                let right = self.parse_expression(1)?;
                let rhs = Expression::BinaryOp {
                    op,
                    left: Box::new(left.clone()),
                    right: Box::new(right),
                };
                Ok(Expression::Assign {
                    target: Box::new(left),
                    value: Box::new(rhs),
                })
            }

            // Ternary
            Token::Question => {
                self.advance();
                let then_expr = self.parse_expression(0)?;
                self.expect(&Token::Colon)?;
                let else_expr = self.parse_expression(0)?;
                Ok(Expression::Ternary {
                    condition: Box::new(left),
                    then_expr: Box::new(then_expr),
                    else_expr: Box::new(else_expr),
                })
            }

            // Null coalesce assignment (?=)
            // Already handled above

            // Postfix ++/-- : $x++, $x--
            Token::Increment => {
                self.advance();
                Ok(Expression::UnaryOp {
                    op: UnaryOperator::PostInc,
                    expr: Box::new(left),
                })
            }
            Token::Decrement => {
                self.advance();
                Ok(Expression::UnaryOp {
                    op: UnaryOperator::PostDec,
                    expr: Box::new(left),
                })
            }

            // Function call: fn(args)
            Token::LParen if matches!(left, Expression::Variable(_) | Expression::PropertyAccess { .. }) => {
                self.advance();
                if self.at_first_class_callable_marker() {
                    self.advance();
                    self.expect(&Token::RParen)?;
                    let target = match left {
                        Expression::Variable(ref name) if !name.starts_with('$') => {
                            Expression::Variable(self.resolve_function_name(name))
                        }
                        other => other,
                    };
                    return Ok(Expression::FirstClassCallable { target: Box::new(target) });
                }
                let args = self.parse_args()?;
                self.expect(&Token::RParen)?;
                let name = match left {
                    Expression::Variable(ref name) if !name.starts_with('$') => {
                        Expression::Variable(self.resolve_function_name(name))
                    }
                    _ => left,
                };
                Ok(Expression::FunctionCall {
                    name: Box::new(name),
                    args,
                })
            }

            // Array access: expr[index]
            Token::LBracket => {
                self.advance();
                let index = self.parse_expression(0)?;
                self.expect(&Token::RBracket)?;
                Ok(Expression::ArrayAccess {
                    array: Box::new(left),
                    index: Box::new(index),
                })
            }

            // Method call or property access: ->method(args) or ->property
            Token::Arrow => {
                self.advance();
            let name = self.expect_variable_name()?;
                if self.at(&Token::LParen) {
                    self.advance();
                    if self.at_first_class_callable_marker() {
                        self.advance();
                        self.expect(&Token::RParen)?;
                        return Ok(Expression::FirstClassCallable {
                            target: Box::new(Expression::MethodCall {
                                object: Box::new(left), method: name, args: Vec::new(),
                            }),
                        });
                    }
                    let args = self.parse_args()?;
                    self.expect(&Token::RParen)?;
                    Ok(Expression::MethodCall {
                        object: Box::new(left),
                        method: name,
                        args,
                    })
                } else {
                    Ok(Expression::PropertyAccess {
                        object: Box::new(left),
                        property: name,
                    })
                }
            }

            // Static method: ClassName::method()  or  static property: ClassName::$prop
            Token::DoubleColon => {
                self.advance();
                if let Token::Variable(prop) = self.peek() {
                    // Static property access: ClassName::$prop
                    let prop = prop.clone();
                    self.advance();
                    Ok(Expression::PropertyAccess {
                        object: Box::new(left),
                        property: prop,
                    })
                } else {
                    let method = self.expect_identifier()?;
                    if !self.at(&Token::LParen) {
                        // `Enum::Case` is a case fetch (and ordinary class
                        // constants use the same surface syntax). The builder
                        // resolves enum cases statically and diagnoses other
                        // unsupported constant accesses.
                        return Ok(Expression::PropertyAccess {
                            object: Box::new(left),
                            property: method,
                        });
                    }
                    self.expect(&Token::LParen)?;
                    if self.at_first_class_callable_marker() {
                        self.advance();
                        self.expect(&Token::RParen)?;
                        return Ok(Expression::FirstClassCallable {
                            target: Box::new(Expression::MethodCall {
                                object: Box::new(left), method, args: Vec::new(),
                            }),
                        });
                    }
                    let args = self.parse_args()?;
                    self.expect(&Token::RParen)?;
                    Ok(Expression::MethodCall {
                        object: Box::new(left),
                        method,
                        args,
                    })
                }
            }

            _ => Err(self.error(format!(
                "Unexpected token in infix position: {:?}",
                self.peek()
            ))),
        }
    }

    fn parse_array(&mut self) -> Result<Expression, ParseError> {
        self.advance(); // [
        let mut elements = Vec::new();

        while !self.at(&Token::RBracket) && !self.at(&Token::Eof) {
            let key = if self.at(&Token::Ellipsis) {
                // Spread
                self.advance();
                let expr = self.parse_expression(0)?;
                elements.push(ArrayElement {
                    key: None,
                    value: Expression::UnaryOp {
                        op: UnaryOperator::Neg, // misuse as spread marker for now
                        expr: Box::new(expr),
                    },
                });
                if self.at(&Token::Comma) {
                    self.advance();
                }
                continue;
            } else {
                let expr = self.parse_expression(0)?;
                if self.at(&Token::DoubleArrow) {
                    self.advance();
                    Some(expr)
                } else {
                    elements.push(ArrayElement {
                        key: None,
                        value: expr,
                    });
                    if self.at(&Token::Comma) {
                        self.advance();
                    }
                    continue;
                }
            };

            let value = self.parse_expression(0)?;
            elements.push(ArrayElement { key, value });
            if self.at(&Token::Comma) {
                self.advance();
            }
        }

        self.expect(&Token::RBracket)?;
        Ok(Expression::ArrayLiteral(elements))
    }

    fn parse_closure(&mut self) -> Result<Expression, ParseError> {
        let mut is_static = false;
        if self.at(&Token::Static) {
            self.advance();
            is_static = true;
        }

        if !self.at(&Token::Fn) { return Err(self.error(format!("Expected 'fn', got {:?}", self.peek()))); }
        self.advance();

        self.expect(&Token::LParen)?;
        let params = self.parse_params()?;
        self.expect(&Token::RParen)?;

        // use ($var, ...) clause
        let uses = if self.at(&Token::Use) {
            self.advance();
            self.expect(&Token::LParen)?;
            let mut closure_uses = Vec::new();
            while !self.at(&Token::RParen) && !self.at(&Token::Eof) {
                let mut by_ref = false;
                if self.at(&Token::Amp) {
                    self.advance();
                    by_ref = true;
                }
            let name = self.expect_variable_name()?;
                closure_uses.push(ClosureUse { name, by_ref });
                if self.at(&Token::Comma) {
                    self.advance();
                }
            }
            self.expect(&Token::RParen)?;
            closure_uses
        } else {
            Vec::new()
        };

        let return_type = if self.at(&Token::Colon) {
            self.advance();
            Some(self.parse_type()?)
        } else {
            None
        };

        if self.at(&Token::LBrace) {
            let body = self.parse_block()?;
            Ok(Expression::Closure {
                params,
                return_type,
                body,
                uses,
                is_static,
            })
        } else {
            // Arrow function: fn(params) => expr
            self.expect(&Token::DoubleArrow)?;
            let body = self.parse_expression(0)?;
            Ok(Expression::ArrowFunction {
                params,
                return_type,
                body: Box::new(body),
                is_static,
            })
        }
    }

    fn parse_match(&mut self) -> Result<Expression, ParseError> {
        self.advance(); // match
        self.expect(&Token::LParen)?;
        let scrutinee = self.parse_expression(0)?;
        self.expect(&Token::RParen)?;
        self.expect(&Token::LBrace)?;

        let mut arms = Vec::new();
        let mut seen_default = false;
        while !self.at(&Token::RBrace) && !self.at(&Token::Eof) {
            if self.at(&Token::Default) {
                if seen_default {
                    return Err(self.error("match expression may contain only one default arm".into()));
                }
                seen_default = true;
                self.advance();
                self.expect(&Token::DoubleArrow)?;
                let body = self.parse_expression(0)?;
                self.skip_semicolons();
                self.skip_commas();
                arms.push(MatchArm { conditions: vec![], body });
                continue;
            }
            let mut conditions = vec![self.parse_expression(0)?];
            while self.at(&Token::Comma) {
                self.advance();
                if self.at(&Token::DoubleArrow) || self.at(&Token::Colon) {
                    break;
                }
                conditions.push(self.parse_expression(0)?);
            }

            self.expect(&Token::DoubleArrow)?;
            let body = self.parse_expression(0)?;
            self.skip_semicolons();
            self.skip_commas();

            arms.push(MatchArm { conditions, body });
        }

        self.expect(&Token::RBrace)?;
        if arms.is_empty() {
            return Err(self.error("match expression must contain at least one arm".into()));
        }
        Ok(Expression::Match {
            scrutinee: Box::new(scrutinee),
            arms,
        })
    }

    fn parse_args(&mut self) -> Result<Vec<Expression>, ParseError> {
        let mut args = Vec::new();
        if self.at(&Token::RParen) {
            return Ok(args);
        }
        loop {
            if self.at(&Token::Ellipsis) {
                self.advance();
                args.push(Expression::UnpackArgument { value: Box::new(self.parse_expression(0)?) });
            } else {
            let named = matches!(self.peek(), Token::Identifier(_))
                && matches!(self.tokens.get(self.pos + 1).map(|t| &t.token), Some(Token::Colon));
            if named {
                let name = self.expect_identifier()?;
                self.expect(&Token::Colon)?;
                let value = self.parse_expression(0)?;
                args.push(Expression::NamedArgument { name, value: Box::new(value) });
            } else {
                args.push(self.parse_expression(0)?);
            }
            }
            if self.at(&Token::Comma) {
                self.advance();
            } else {
                break;
            }
        }
        Ok(args)
    }

    // ─── Precedence ────────────────────────────────────────────

    fn infix_bp(&self, tok: &Token) -> Option<u8> {
        match tok {
            // Assignment (right-assoc, lowest)
            Token::Eq | Token::PlusAssign | Token::MinusAssign | Token::StarAssign
            | Token::SlashAssign | Token::PercentAssign | Token::StarStarAssign
            | Token::AmpAssign | Token::PipeAssign | Token::CaretAssign
            | Token::LShiftAssign | Token::RShiftAssign
            | Token::DotAssign | Token::NullCoalesceAssign => Some(1),

            // Ternary
            Token::Question => Some(2),

            // Logical OR / Xor (PHP: and < xor < or — all low)
            Token::Or | Token::PipePipe | Token::Xor => Some(3),

            // Logical AND
            Token::And => Some(4),

            // Bitwise OR
            Token::Pipe => Some(5),

            // Bitwise XOR
            Token::Caret => Some(6),

            // Bitwise AND
            Token::Amp => Some(7),

            // Equality
            Token::EqEq | Token::NotEq | Token::Identical | Token::NotIdentical => Some(8),

            // Comparison
            Token::Lt | Token::Gt | Token::Le | Token::Ge | Token::Spaceship => Some(9),

            // Shift
            Token::LShift | Token::RShift => Some(10),

            // Concat
            Token::Dot => Some(11),

            // Additive
            Token::Plus | Token::Minus => Some(12),

            // Multiplicative
            Token::Star | Token::Slash | Token::Percent => Some(13),

            // Power
            Token::StarStar => Some(14),

            // Null coalesce
            Token::NullCoalesce => Some(3),

            // Postfix: function call, method call, property access, array access
            Token::LParen | Token::Arrow | Token::DoubleColon | Token::LBracket => Some(15),

            // Postfix ++/-- — same tier, so `$obj->prop++` chains correctly
            // (property access binds first, then the increment applies to
            // the whole `$obj->prop`).
            Token::Increment | Token::Decrement => Some(15),

            _ => None,
        }
    }

    fn token_to_binop(&self, tok: &Token) -> BinaryOperator {
        match tok {
            Token::Plus => BinaryOperator::Add,
            Token::Minus => BinaryOperator::Sub,
            Token::Star => BinaryOperator::Mul,
            Token::Slash => BinaryOperator::Div,
            Token::Percent => BinaryOperator::Mod,
            Token::StarStar => BinaryOperator::Pow,
            Token::Amp => BinaryOperator::BitAnd,
            Token::Pipe => BinaryOperator::BitOr,
            Token::Caret => BinaryOperator::BitXor,
            Token::LShift => BinaryOperator::ShiftLeft,
            Token::RShift => BinaryOperator::ShiftRight,
            Token::EqEq => BinaryOperator::Eq,
            Token::NotEq => BinaryOperator::NotEq,
            Token::Identical => BinaryOperator::Identical,
            Token::NotIdentical => BinaryOperator::NotIdentical,
            Token::Lt => BinaryOperator::Lt,
            Token::Gt => BinaryOperator::Gt,
            Token::Le => BinaryOperator::Le,
            Token::Ge => BinaryOperator::Ge,
            Token::Spaceship => BinaryOperator::Spaceship,
            Token::And => BinaryOperator::And,
            Token::Or => BinaryOperator::Or,
            Token::Xor => BinaryOperator::Xor,
            Token::Dot => BinaryOperator::Concat,
            Token::NullCoalesce => BinaryOperator::NullCoalesce,
            _ => unreachable!("not a binary op: {:?}", tok),
        }
    }

    fn compound_to_binop(&self, tok: &Token) -> Token {
        match tok {
            Token::PlusAssign => Token::Plus,
            Token::MinusAssign => Token::Minus,
            Token::StarAssign => Token::Star,
            Token::SlashAssign => Token::Slash,
            Token::PercentAssign => Token::Percent,
            Token::StarStarAssign => Token::StarStar,
            Token::AmpAssign => Token::Amp,
            Token::PipeAssign => Token::Pipe,
            Token::CaretAssign => Token::Caret,
            Token::LShiftAssign => Token::LShift,
            Token::RShiftAssign => Token::RShift,
            Token::DotAssign => Token::Dot,
            Token::NullCoalesceAssign => Token::NullCoalesce,
            _ => unreachable!("not a compound assignment: {:?}", tok),
        }
    }
}

// ─── Tests ─────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_expr(input: &str) -> Expression {
        let mut lexer = crate::lexer::Lexer::new(input);
        let tokens = lexer.lex_all().unwrap();
        let mut parser = Parser::new(tokens);
        parser.parse_expression(0).unwrap()
    }

    fn parse_stmt(input: &str) -> Statement {
        let source = format!("<?php {}", input);
        let mut lexer = crate::lexer::Lexer::new(&source);
        let tokens = lexer.lex_all().unwrap();
        let mut parser = Parser::new(tokens);
        // Skip php open
        if parser.at(&Token::PhpOpen) {
            parser.advance();
        }
        parser.parse_statement().unwrap()
    }

    fn parse_program(input: &str) -> AstNode {
        Parser::parse(input).unwrap()
    }

    #[test]
    fn test_int_literal() {
        let expr = parse_expr("42");
        assert!(matches!(expr, Expression::IntLiteral(42)));
    }

    #[test]
    fn test_string_literal() {
        let expr = parse_expr("'hello'");
        assert!(matches!(expr, Expression::StringLiteral(ref s) if s == "hello"));
    }

    #[test]
    fn test_binary_op() {
        let expr = parse_expr("1 + 2");
        assert!(matches!(
            expr,
            Expression::BinaryOp {
                op: BinaryOperator::Add,
                ..
            }
        ));
    }

    #[test]
    fn test_null_coalesce_is_right_associative() {
        let expr = parse_expr("$a ?? $b ?? $c");
        match expr {
            Expression::BinaryOp { op: BinaryOperator::NullCoalesce, left, right } => {
                assert!(matches!(*left, Expression::Variable(ref name) if name == "$a"));
                assert!(matches!(
                    *right,
                    Expression::BinaryOp {
                        op: BinaryOperator::NullCoalesce,
                        ..
                    }
                ));
            }
            _ => panic!("Expected a right-associated null coalesce"),
        }
    }

    #[test]
    fn test_null_coalesce_groups_on_right_without_swallowing_addition() {
        let expr = parse_expr("$a ?? $b + 1");
        match expr {
            Expression::BinaryOp { op: BinaryOperator::NullCoalesce, right, .. } => {
                assert!(matches!(
                    *right,
                    Expression::BinaryOp { op: BinaryOperator::Add, .. }
                ));
            }
            _ => panic!("Expected null coalesce with an additive fallback"),
        }
    }

    #[test]
    fn test_precedence() {
        // 1 + 2 * 3 should parse as 1 + (2 * 3)
        let expr = parse_expr("1 + 2 * 3");
        match expr {
            Expression::BinaryOp {
                op: BinaryOperator::Add,
                left,
                right,
            } => {
                assert!(matches!(*left, Expression::IntLiteral(1)));
                assert!(matches!(
                    *right,
                    Expression::BinaryOp {
                        op: BinaryOperator::Mul,
                        ..
                    }
                ));
            }
            _ => panic!("Expected Add"),
        }
    }

    #[test]
    fn test_parenthesized() {
        let expr = parse_expr("(1 + 2) * 3");
        match expr {
            Expression::BinaryOp {
                op: BinaryOperator::Mul,
                left,
                ..
            } => {
                assert!(matches!(
                    *left,
                    Expression::BinaryOp {
                        op: BinaryOperator::Add,
                        ..
                    }
                ));
            }
            _ => panic!("Expected Mul"),
        }
    }

    #[test]
    fn test_variable() {
        let expr = parse_expr("$x");
        assert!(matches!(expr, Expression::Variable(ref s) if s == "$x"));
    }

    #[test]
    fn test_assignment() {
        let expr = parse_expr("$x = 5");
        assert!(matches!(expr, Expression::Assign { .. }));
    }

    #[test]
    fn test_if_statement() {
        let stmt = parse_stmt("if ($x) { return 1; }");
        assert!(matches!(stmt, Statement::If { .. }));
    }

    #[test]
    fn test_elseif_chain_parses_as_nested_if() {
        let stmt = parse_stmt("if ($a) { return 1; } elseif ($b) { return 2; } else { return 3; }");
        match stmt {
            Statement::If { else_body: Some(body), .. } => {
                assert!(matches!(body.as_slice(), [Statement::If { .. }]));
            }
            _ => panic!("Expected if with nested elseif"),
        }
    }

    #[test]
    fn test_if_alternative_syntax() {
        let stmt = parse_stmt("if ($a): echo 1; elseif ($b): echo 2; else: echo 3; endif;");
        match stmt {
            Statement::If { then_body, else_body, .. } => {
                assert_eq!(then_body.len(), 1);
                assert!(matches!(else_body, Some(body) if matches!(body.as_slice(), [Statement::If { .. }])));
            }
            _ => panic!("Expected alternative if statement"),
        }
    }

    #[test]
    fn test_loop_alternative_syntax() {
        assert!(matches!(parse_stmt("while ($x): $x = 0; endwhile;"), Statement::While { .. }));
        assert!(matches!(parse_stmt("for ($i = 0; $i < 1; $i++): echo $i; endfor;"), Statement::For { .. }));
        assert!(matches!(parse_stmt("foreach ($xs as $x): echo $x; endforeach;"), Statement::Foreach { .. }));
    }

    #[test]
    fn test_switch_alternative_syntax() {
        let stmt = parse_stmt("switch ($x): case 1: break; default: break; endswitch;");
        assert!(matches!(stmt, Statement::Switch { cases, .. } if cases.len() == 2));
    }

    #[test]
    fn test_break_and_continue_numeric_levels() {
        let stmt = parse_stmt("while ($a) { while ($b) { break 2; continue 1; } }");
        match stmt {
            Statement::While { body, .. } => match &body[0] {
                Statement::While { body, .. } => {
                    assert!(matches!(body[0], Statement::Break(Some(2))));
                    assert!(matches!(body[1], Statement::Continue(Some(1))));
                }
                _ => panic!("Expected nested loop"),
            },
            _ => panic!("Expected while loop"),
        }
    }

    #[test]
    fn test_break_continue_reject_nonpositive_or_excessive_level() {
        for source in [
            "<?php while (true) { break 0; }",
            "<?php while (true) { continue -1; }",
            "<?php while (true) { break 2; }",
            "<?php continue 1;",
        ] {
            assert!(Parser::parse(source).is_err(), "expected rejection for {source}");
        }
    }

    #[test]
    fn test_do_while_statement() {
        let stmt = parse_stmt("do { $x = $x + 1; } while ($x < 3);");
        assert!(matches!(stmt, Statement::DoWhile { .. }));
    }

    #[test]
    fn test_return_statement() {
        let stmt = parse_stmt("return 42;");
        assert!(matches!(stmt, Statement::Return(Some(Expression::IntLiteral(42)))));
    }

    #[test]
    fn test_array_literal() {
        let expr = parse_expr("[1, 2, 3]");
        assert!(matches!(expr, Expression::ArrayLiteral(ref e) if e.len() == 3));
    }

    #[test]
    fn test_function_call() {
        let expr = parse_expr("foo(1, 2)");
        assert!(matches!(expr, Expression::FunctionCall { .. }));
    }

    #[test]
    fn test_named_function_call_argument() {
        match parse_expr("foo(second: 2, first: 1)") {
            Expression::FunctionCall { args, .. } => {
                assert!(matches!(&args[0], Expression::NamedArgument { name, .. } if name == "second"));
                assert!(matches!(&args[1], Expression::NamedArgument { name, .. } if name == "first"));
            }
            _ => panic!("Expected function call"),
        }
    }

    #[test]
    fn test_first_class_callable_syntax() {
        assert!(matches!(parse_expr("strlen(...)"), Expression::FirstClassCallable { .. }));
    }

    #[test]
    fn test_argument_unpack_syntax() {
        match parse_expr("target(...[1, 2])") {
            Expression::FunctionCall { args, .. } => {
                assert!(matches!(&args[0], Expression::UnpackArgument { .. }));
            }
            _ => panic!("Expected function call"),
        }
    }

    #[test]
    fn test_method_call() {
        let expr = parse_expr("$obj->method()");
        assert!(matches!(expr, Expression::MethodCall { .. }));
    }

    #[test]
    fn test_property_access() {
        let expr = parse_expr("$obj->prop");
        assert!(matches!(expr, Expression::PropertyAccess { .. }));
    }

    #[test]
    fn test_simple_function() {
        let ast = parse_program("<?php fn add(int $a, int $b): int { return $a + $b; }");
        let AstNode::File { items, .. } = ast;
        assert_eq!(items.len(), 1);
        match &items[0] {
            TopLevelItem::Function(f) => {
                assert_eq!(f.name, "add");
                assert_eq!(f.params.len(), 2);
                assert!(f.return_type.is_some());
                assert_eq!(f.body.len(), 1);
            }
            _ => panic!("Expected function"),
        }
    }

    #[test]
    fn test_braced_namespaces_and_class_aliases() {
        let ast = parse_program(r#"<?php
namespace App { use Vendor\Thing as Imported; class Child extends Imported {} }
namespace Other { class Standalone {} }
"#);
        let AstNode::File { items, .. } = ast;
        let classes: Vec<_> = items.iter().filter_map(|item| match item {
            TopLevelItem::Class(class) => Some(class),
            _ => None,
        }).collect();
        assert_eq!(classes.len(), 2);
        assert_eq!(classes[0].name, "App\\Child");
        assert_eq!(classes[0].extends.as_deref(), Some("Vendor\\Thing"));
        assert_eq!(classes[1].name, "Other\\Standalone");
    }

    #[test]
    fn test_grouped_imports_preserve_class_function_and_constant_kinds() {
        let ast = parse_program(r#"<?php
namespace App;
use Vendor\{Thing as T, Other};
use function Vendor\{format_value as formatValue};
use const Vendor\{DEFAULT_VALUE as DEFAULT};
"#);
        let AstNode::File { uses, .. } = ast;
        assert_eq!(uses.len(), 4);
        assert_eq!(uses[0].path, "Vendor\\Thing");
        assert_eq!(uses[0].alias.as_deref(), Some("T"));
        assert_eq!(uses[1].path, "Vendor\\Other");
        assert_eq!(uses[1].kind, UseKind::Class);
        assert_eq!(uses[2].kind, UseKind::Function);
        assert_eq!(uses[2].alias.as_deref(), Some("formatValue"));
        assert_eq!(uses[3].kind, UseKind::Constant);
        assert_eq!(uses[3].alias.as_deref(), Some("DEFAULT"));
    }

    #[test]
    fn test_class_definition() {
        let ast = parse_program("<?php class Foo extends Bar implements Baz { public int $x; public function getX(): int { return $this->x; } }");
        let AstNode::File { items, .. } = ast;
        assert_eq!(items.len(), 1);
        match &items[0] {
            TopLevelItem::Class(c) => {
                assert_eq!(c.name, "Foo");
                assert_eq!(c.extends.as_deref(), Some("Bar"));
                assert_eq!(c.implements, vec!["Baz"]);
                assert_eq!(c.members.len(), 2);
            }
            _ => panic!("Expected class"),
        }
    }

    #[test]
    fn test_foreach() {
        let stmt = parse_stmt("foreach ($arr as $val) { $val; }");
        assert!(matches!(stmt, Statement::Foreach { .. }));
    }

    #[test]
    fn test_foreach_with_key() {
        let stmt = parse_stmt("foreach ($arr as $key => $val) { $key; }");
        match stmt {
            Statement::Foreach { key, value, .. } => {
                assert!(key.is_some());
                assert!(matches!(value, Expression::Variable(_)));
            }
            _ => panic!("Expected Foreach"),
        }
    }

    #[test]
    fn test_switch() {
        let stmt = parse_stmt("switch ($x) { case 1: break; case 2: break; default: break; }");
        match stmt {
            Statement::Switch { scrutinee, cases } => {
                assert!(matches!(scrutinee, Expression::Variable(_)));
                assert_eq!(cases.len(), 3);
                assert!(cases[2].condition.is_none()); // default
            }
            _ => panic!("Expected Switch"),
        }
    }
}
