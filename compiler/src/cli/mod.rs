use std::collections::HashSet;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use miette::{IntoDiagnostic, Result};

fn eval_string_expr(
    tokens: &[crate::lexer::SpannedToken],
    start: usize,
    constants: &HashMap<String, String>,
    stop_at_paren: bool,
) -> Option<(String, usize)> {
    use crate::lexer::Token;
    let mut i = start;
    let mut result = String::new();
    let mut need_value = true;
    loop {
        let token = tokens.get(i).map(|t| &t.token)?;
        if (!need_value && matches!(token, Token::Semicolon | Token::RParen))
            || (need_value && stop_at_paren && matches!(token, Token::RParen))
        {
            if need_value { return None; }
            return Some((result, i));
        }
        if need_value {
            let value = match token {
                Token::String(s) if !s.contains('$') => s.clone(),
                Token::Identifier(name) => constants.get(name)?.clone(),
                _ => return None,
            };
            result.push_str(&value);
            need_value = false;
        } else if matches!(token, Token::Dot) {
            need_value = true;
        } else {
            return None;
        }
        i += 1;
    }
}

fn collect_string_constants(tokens: &[crate::lexer::SpannedToken]) -> HashMap<String, String> {
    use crate::lexer::Token;
    let mut constants = HashMap::new();
    let mut i = 0;
    while i + 2 < tokens.len() {
        if matches!(tokens[i].token, Token::Const)
            && matches!(tokens[i + 1].token, Token::Identifier(_))
            && matches!(tokens[i + 2].token, Token::Eq)
        {
            if let Token::Identifier(name) = &tokens[i + 1].token {
                if let Some((value, end)) = eval_string_expr(tokens, i + 3, &constants, false) {
                    if matches!(tokens.get(end).map(|t| &t.token), Some(Token::Semicolon)) {
                        constants.insert(name.clone(), value);
                        i = end + 1;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    constants
}

fn include_result_token(path: &Path) -> Result<crate::lexer::SpannedToken> {
    use crate::lexer::{SpannedToken, Token};
    let source = std::fs::read_to_string(path)
        .into_diagnostic()
        .map_err(|e| miette::miette!("Failed to read included expression file {:?}: {}", path, e))?;
    let tokens = crate::lexer::Lexer::new(&source)
        .lex_all()
        .map_err(|e| miette::miette!("Lexer error in {:?} at {}:{}: {}", path, e.line, e.column, e.message))?;
    validate_strict_types(&tokens)?;
    let mut i = usize::from(matches!(tokens.first().map(|t| &t.token), Some(Token::PhpOpen)));
    if matches!(tokens.get(i).map(|t| &t.token), Some(Token::Declare)) {
        while i < tokens.len() && !matches!(tokens[i].token, Token::Semicolon | Token::Eof) { i += 1; }
        if matches!(tokens.get(i).map(|t| &t.token), Some(Token::Semicolon)) { i += 1; }
    }
    while matches!(tokens.get(i).map(|t| &t.token), Some(Token::PhpClose)) { i += 1; }
    let (token, line, column) = match tokens.get(i) {
        None | Some(SpannedToken { token: Token::Eof | Token::PhpClose, .. }) => (Token::Integer(1), 1, 1),
        Some(SpannedToken { token: Token::Return, line, column }) => {
            let result = tokens.get(i + 1).ok_or_else(|| miette::miette!("missing return value in included expression file {:?}", path))?;
            let value = match &result.token {
                Token::String(s) => Token::String(s.clone()),
                Token::Integer(n) => Token::Integer(*n),
                Token::Float(n) => Token::Float(*n),
                Token::Bool(b) => Token::Bool(*b),
                Token::Null => Token::Null,
                _ => return Err(miette::miette!("include expression {:?} must return a scalar literal", path)),
            };
            if !matches!(tokens.get(i + 2).map(|t| &t.token), Some(Token::Semicolon))
                || !matches!(tokens.get(i + 3).map(|t| &t.token), Some(Token::PhpClose | Token::Eof))
            {
                return Err(miette::miette!("include expression {:?} may contain only a scalar return", path));
            }
            (value, *line, *column)
        }
        Some(other) => return Err(miette::miette!("include expression {:?} may contain only a scalar return (found {:?})", path, other.token)),
    };
    Ok(SpannedToken { token, line, column })
}

fn strip_included_top_level_returns(tokens: Vec<crate::lexer::SpannedToken>) -> Vec<crate::lexer::SpannedToken> {
    use crate::lexer::Token;
    let mut result = Vec::with_capacity(tokens.len());
    let mut i = 0;
    let mut brace_depth = 0usize;
    while i < tokens.len() {
        match tokens[i].token {
            Token::LBrace => { brace_depth += 1; result.push(tokens[i].clone()); i += 1; }
            Token::RBrace => { brace_depth = brace_depth.saturating_sub(1); result.push(tokens[i].clone()); i += 1; }
            Token::Return if brace_depth == 0 => {
                i += 1;
                while i < tokens.len() && !matches!(tokens[i].token, Token::Semicolon | Token::Eof) { i += 1; }
                if i < tokens.len() && matches!(tokens[i].token, Token::Semicolon) { i += 1; }
            }
            _ => { result.push(tokens[i].clone()); i += 1; }
        }
    }
    result
}

fn is_include_statement_position(tokens: &[crate::lexer::SpannedToken], index: usize) -> bool {
    use crate::lexer::Token;
    let Some(previous) = index.checked_sub(1).and_then(|i| tokens.get(i)) else { return true; };
    if matches!(previous.token,
        Token::PhpOpen | Token::Semicolon | Token::LBrace | Token::RBrace
            | Token::Else | Token::Do | Token::Finally
    ) {
        return true;
    }
    if matches!(previous.token, Token::RParen) {
        let mut depth = 1usize;
        let mut cursor = index - 1;
        while cursor > 0 {
            cursor -= 1;
            match tokens[cursor].token {
                Token::RParen => depth += 1,
                Token::LParen => {
                    depth -= 1;
                    if depth == 0 {
                        return cursor > 0 && matches!(tokens[cursor - 1].token,
                            Token::If | Token::ElseIf | Token::While | Token::For | Token::ForEach | Token::Switch
                        );
                    }
                }
                _ => {}
            }
        }
    }
    false
}

fn read_expanded_php(path: &Path, search_roots: &[PathBuf]) -> Result<Vec<crate::lexer::SpannedToken>> {
    fn expand(
        path: &Path,
        search_roots: &[PathBuf],
        path_constants: &mut HashMap<String, String>,
        once_seen: &mut HashSet<PathBuf>,
        stack: &mut Vec<PathBuf>,
        is_root: bool,
    ) -> Result<Vec<crate::lexer::SpannedToken>> {
        let canonical = std::fs::canonicalize(path)
            .into_diagnostic()
            .map_err(|e| miette::miette!("Failed to resolve PHP source {:?}: {}", path, e))?;
        if stack.contains(&canonical) {
            return Err(miette::miette!("recursive compile-time include: {:?}", canonical));
        }
        let source = std::fs::read_to_string(&canonical)
            .into_diagnostic()
            .map_err(|e| miette::miette!("Failed to read {:?}: {}", canonical, e))?;
        let tokens = crate::lexer::Lexer::new(&source)
            .lex_all()
            .map_err(|e| miette::miette!("Lexer error in {:?} at {}:{}: {}", canonical, e.line, e.column, e.message))?;
        validate_strict_types(&tokens).map_err(|e| {
            miette::miette!("Included PHP file {:?} is invalid: {}", canonical, e)
        })?;
        path_constants.extend(collect_string_constants(&tokens));

        stack.push(canonical.clone());
        let mut expanded = Vec::new();
        let mut i = 0;
        while i < tokens.len() {
            let directive = match tokens.get(i).map(|t| &t.token) {
                Some(crate::lexer::Token::Identifier(name)) => match name.to_ascii_lowercase().as_str() {
                    "include" => Some(false),
                    "require" => Some(false),
                    "include_once" | "require_once" => Some(true),
                    _ => None,
                },
                _ => None,
            };
            if let Some(once) = directive {
                let is_expression = !is_include_statement_position(&tokens, i);
                let word = match &tokens[i].token {
                    crate::lexer::Token::Identifier(s) => s.to_ascii_lowercase(),
                    _ => unreachable!(),
                };
                i += 1;
                let parenthesized = matches!(tokens.get(i).map(|t| &t.token), Some(crate::lexer::Token::LParen));
                if parenthesized { i += 1; }
                let (path_value, path_end) = eval_string_expr(&tokens, i, path_constants, parenthesized)
                    .ok_or_else(|| miette::miette!("{} requires a compile-time string path", word))?;
                let relative = PathBuf::from(path_value);
                i = path_end;
                if parenthesized {
                    if !matches!(tokens.get(i).map(|t| &t.token), Some(crate::lexer::Token::RParen)) {
                        return Err(miette::miette!("{} accepts only a literal path", word));
                    }
                    i += 1;
                }
                if !matches!(tokens.get(i).map(|t| &t.token), Some(crate::lexer::Token::Semicolon)) {
                    return Err(miette::miette!("{} must be a standalone statement", word));
                }
                let semicolon = tokens[i].clone();
                i += 1;
                let local_candidate = canonical.parent().unwrap_or(Path::new(".")).join(&relative);
                let included_canonical = std::iter::once(local_candidate.clone())
                    .chain(search_roots.iter().map(|root| root.join(&relative)))
                    .find_map(|candidate| std::fs::canonicalize(candidate).ok())
                    .ok_or_else(|| miette::miette!("Failed to resolve {} path {:?} from {:?} or source roots", word, relative, canonical.parent()))?;
                if once && once_seen.contains(&included_canonical) {
                    if is_expression {
                        expanded.push(crate::lexer::SpannedToken {
                            token: crate::lexer::Token::Integer(1),
                            line: tokens[i.saturating_sub(1)].line,
                            column: tokens[i.saturating_sub(1)].column,
                        });
                        expanded.push(semicolon);
                    }
                    continue;
                }
                once_seen.insert(included_canonical.clone());
                if is_expression {
                    expanded.push(include_result_token(&included_canonical)?);
                    expanded.push(semicolon);
                    continue;
                }
                let child = expand(&included_canonical, search_roots, path_constants, once_seen, stack, false)?;
                expanded.extend(strip_included_top_level_returns(child.into_iter().filter(|t| !matches!(t.token,
                    crate::lexer::Token::PhpOpen | crate::lexer::Token::PhpClose | crate::lexer::Token::Eof
                )).collect()));
                continue;
            }

            let token = &tokens[i];
            if matches!(token.token, crate::lexer::Token::Eof)
                || (!is_root && matches!(token.token, crate::lexer::Token::PhpOpen | crate::lexer::Token::PhpClose))
            {
                i += 1;
                continue;
            }
            expanded.push(token.clone());
            i += 1;
        }
        stack.pop();
        Ok(expanded)
    }

    let root = std::fs::canonicalize(path)
        .into_diagnostic()
        .map_err(|e| miette::miette!("Failed to resolve PHP source {:?}: {}", path, e))?;
    let mut once_seen = HashSet::new();
    once_seen.insert(root.clone());
    expand(&root, search_roots, &mut HashMap::new(), &mut once_seen, &mut Vec::new(), true)
}

fn validate_strict_types(tokens: &[crate::lexer::SpannedToken]) -> Result<()> {
    use crate::lexer::Token;

    let mut i = 0;
    if matches!(tokens.get(i).map(|t| &t.token), Some(Token::PhpOpen)) {
        i += 1;
    }
    let valid = matches!(tokens.get(i).map(|t| &t.token), Some(Token::Declare))
        && matches!(tokens.get(i + 1).map(|t| &t.token), Some(Token::LParen))
        && matches!(tokens.get(i + 2).map(|t| &t.token), Some(Token::Identifier(name)) if name.eq_ignore_ascii_case("strict_types"))
        && matches!(tokens.get(i + 3).map(|t| &t.token), Some(Token::Eq))
        && matches!(tokens.get(i + 4).map(|t| &t.token), Some(Token::Integer(1)))
        && matches!(tokens.get(i + 5).map(|t| &t.token), Some(Token::RParen))
        && matches!(tokens.get(i + 6).map(|t| &t.token), Some(Token::Semicolon));

    if valid {
        Ok(())
    } else {
        Err(miette::miette!(
            "Every PHP file must begin with `declare(strict_types=1);`"
        ))
    }
}

#[derive(Parser)]
#[command(
    name = "aphp",
    about = "aPHP — AOT compiler for PHP",
    version,
    propagate_version = true
)]
pub struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Compile PHP source to native binary
    Compile {
        /// Input PHP file
        #[arg(value_name = "INPUT", required_unless_present = "entry", conflicts_with = "entry")]
        input: Option<PathBuf>,

        /// Project entry point (use with --src)
        #[arg(long, requires = "src")]
        entry: Option<PathBuf>,

        /// Source root used to resolve compile-time include paths
        #[arg(long)]
        src: Option<PathBuf>,

        /// Output binary path
        #[arg(short, long)]
        output: Option<PathBuf>,

        /// Optimization level (0-3)
        #[arg(short = 'O', long, default_value = "2")]
        opt_level: u8,

        /// Target architecture
        #[arg(long, default_value = "native")]
        target: String,

        /// Dump LLVM IR to file
        #[arg(long)]
        dump_llvm: Option<PathBuf>,

        /// Emit assembly to file
        #[arg(long)]
        emit_asm: bool,

        /// Disable PIE/ASLR on the output binary (static relocation model, -no-pie).
        /// Tighter codegen for global/stdlib-heavy code, but the binary loses
        /// address-space layout randomization. Off by default.
        #[arg(long)]
        danger: bool,

        /// Emit a freestanding kernel-mode object file: no libc/libm/pthread,
        /// no PHP runtime (rc_alloc/echo need a heap/stdout neither exist),
        /// SSE/MMX/x87 disabled at codegen level (the CPU boots with them off
        /// and nothing turns them on), -mcmodel=kernel equivalent, static
        /// relocation. Stops after writing the object — no linking, since a
        /// kernel needs its own linker script and entry point.
        #[arg(long)]
        freestanding: bool,

        /// Verbose output
        #[arg(short, long)]
        verbose: bool,
    },

    /// Type-check PHP source without compiling
    Check {
        /// Input PHP file
        input: PathBuf,

        /// Source root used to resolve compile-time include paths
        #[arg(long)]
        src: Option<PathBuf>,
    },

    /// Show information about the compiler
    Info,
}

impl Cli {
    pub fn execute(self) -> Result<()> {
        match self.command {
            Commands::Compile {
                input,
                entry,
                src,
                output,
                opt_level,
                target,
                dump_llvm,
                emit_asm: _,
                danger,
                freestanding,
                verbose,
            } => {
                let input = entry.or(input).ok_or_else(|| miette::miette!("provide INPUT or --entry"))?;
                let source_roots = src.into_iter().collect::<Vec<_>>();
                if verbose {
                    tracing::info!(
                        "Compiling {:?} with -O{}{}",
                        input,
                        opt_level,
                        if danger {
                            " (danger: non-PIE, ASLR off)"
                        } else {
                            ""
                        }
                    );
                }

                let output = output.unwrap_or_else(|| {
                    let mut out = input.clone();
                    out.set_extension("");
                    out
                });

                tracing::info!("Target: {}", target);
                tracing::info!("Output: {:?}", output);

                // Expand compile-time includes before parsing so declarations
                // from statically-known files participate in normal name
                // resolution and code generation.
                let tokens = read_expanded_php(&input, &source_roots)?;

                if verbose {
                    eprintln!("  Lexed {} tokens", tokens.len());
                }

                // Parse
                let ast = crate::parser::Parser::new(tokens)
                    .parse_file()
                    .map_err(|e| {
                        miette::miette!("Parse error at {}:{}: {}", e.line, e.column, e.message)
                    })?;
                crate::semantics::check_file(&ast)
                    .map_err(|e| miette::miette!("Type error: {}", e))?;

                if verbose {
                    eprintln!("  Parsed successfully");
                }

                // Print AST summary
                match &ast {
                    crate::parser::ast::AstNode::File {
                        namespace,
                        uses,
                        items,
                    } => {
                        if let Some(ns) = namespace {
                            eprintln!("  Namespace: {}", ns);
                        }
                        if !uses.is_empty() {
                            eprintln!("  Use statements: {}", uses.len());
                        }
                        eprintln!("  Top-level items: {}", items.len());
                    }
                }

                // Generate IR
                let ir = crate::ir::builder::generate_ir_with_options(&ast, freestanding)
                    .map_err(|e| miette::miette!("Compile error: {}", e))?;
                if verbose {
                    eprintln!("  IR:\n{}", ir);
                }

                // Generate native code
                let opt = match opt_level {
                    0 => inkwell::OptimizationLevel::None,
                    1 => inkwell::OptimizationLevel::Less,
                    2 => inkwell::OptimizationLevel::Default,
                    _ => inkwell::OptimizationLevel::Aggressive,
                };
                crate::codegen::compile_to_native(
                    &ir,
                    &output,
                    opt,
                    dump_llvm.as_deref(),
                    danger,
                    freestanding,
                )
                .map_err(|e| miette::miette!("Codegen error: {}", e))?;

                eprintln!("Compiled to {:?}", output);
                Ok(())
            }
            Commands::Check { input, src } => {
                tracing::info!("Checking {:?}", input);

                let source_roots = src.into_iter().collect::<Vec<_>>();
                let tokens = read_expanded_php(&input, &source_roots)?;

                let ast = crate::parser::Parser::new(tokens)
                    .parse_file()
                    .map_err(|e| {
                        miette::miette!("Parse error at {}:{}: {}", e.line, e.column, e.message)
                    })?;
                crate::semantics::check_file(&ast)
                    .map_err(|e| miette::miette!("Type error: {}", e))?;

                println!("aphp check: {:?} — syntax and types OK", input);

                Ok(())
            }
            Commands::Info => {
                println!("aPHP — AOT compiler for PHP");
                println!("Version: {}", env!("CARGO_PKG_VERSION"));
                println!("Edition: 2024");
                println!();

                // Show LLVM version
                let (major, minor, patch) = inkwell::support::get_llvm_version();
                println!("LLVM version: {}.{}.{}", major, minor, patch);

                // Show supported targets
                println!("Supported targets:");
                println!("  x86_64-unknown-linux-gnu");
                println!("  aarch64-unknown-linux-gnu");
                println!("  riscv64gc-unknown-linux-gnu (stretch)");
                println!();
                println!("PHP subset: 8.4+ (strict AOT subset)");
                println!("See aPHP_AOT Subset.md for full specification.");

                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::validate_strict_types;
    use crate::lexer::Lexer;

    fn validate(source: &str) -> bool {
        let tokens = Lexer::new(source).lex_all().unwrap();
        validate_strict_types(&tokens).is_ok()
    }

    #[test]
    fn accepts_strict_types_header_with_php_tag_and_spacing() {
        assert!(validate(
            "<?php // strict file\ndeclare ( strict_types = 1 ) ; echo 1;"
        ));
    }

    #[test]
    fn rejects_missing_or_disabled_strict_types() {
        assert!(!validate("<?php echo 1;"));
        assert!(!validate("<?php declare(strict_types=0); echo 1;"));
        assert!(!validate(
            "<?php declare(ticks=1); declare(strict_types=1);"
        ));
    }
}
