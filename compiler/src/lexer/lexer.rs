use crate::lexer::token::{SpannedToken, Token};
use std::fmt;

/// A lexer error with position information.
#[derive(Debug, Clone)]
pub struct LexError {
    pub message: String,
    pub line: usize,
    pub column: usize,
}

impl fmt::Display for LexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Lex error at {}:{}: {}", self.line, self.column, self.message)
    }
}

impl std::error::Error for LexError {}

/// The aPHP lexer.
///
/// Takes a source string and produces a stream of `SpannedToken`s.
pub struct Lexer<'a> {
    source: &'a [u8],
    pos: usize,
    line: usize,
    column: usize,
    in_php: bool,
    // Saved position at start of current token (for span reporting)
    token_line: usize,
    token_column: usize,
}

impl<'a> Lexer<'a> {
    /// Create a new lexer for the given source string.
    pub fn new(source: &'a str) -> Self {
        Self {
            source: source.as_bytes(),
            pos: 0,
            line: 1,
            column: 1,
            in_php: false,
            token_line: 1,
            token_column: 1,
        }
    }

    /// Lex all tokens from the source.
    pub fn lex_all(&mut self) -> Result<Vec<SpannedToken>, LexError> {
        let mut tokens = Vec::new();
        loop {
            let tok = self.next_token()?;
            let is_eof = tok.token == Token::Eof;
            tokens.push(tok);
            if is_eof {
                break;
            }
        }
        Ok(tokens)
    }

    // ─── Core helpers ───────────────────────────────────────────────

    fn peek(&self) -> Option<u8> {
        self.source.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.source.get(self.pos + offset).copied()
    }

    fn advance(&mut self) -> Option<u8> {
        let ch = self.source.get(self.pos).copied()?;
        self.pos += 1;
        if ch == b'\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        Some(ch)
    }

    /// Consume one UTF-8 source character inside a string token. The lexer
    /// otherwise works bytewise so ASCII token recognition stays simple, but
    /// casting each byte of a non-ASCII character to `char` corrupts UTF-8
    /// string literals (for example, `é` becomes the text `Ã©`).
    fn advance_utf8_char(&mut self) -> Option<char> {
        let tail = std::str::from_utf8(self.source.get(self.pos..)?).ok()?;
        let ch = tail.chars().next()?;
        self.pos += ch.len_utf8();
        if ch == '\n' {
            self.line += 1;
            self.column = 1;
        } else {
            self.column += 1;
        }
        Some(ch)
    }

    fn skip_whitespace(&mut self) {
        while let Some(ch) = self.peek() {
            if ch == b' ' || ch == b'\t' || ch == b'\r' || ch == b'\n' {
                self.advance();
            } else {
                break;
            }
        }
    }

    fn error(&self, message: impl Into<String>) -> LexError {
        LexError {
            message: message.into(),
            line: self.line,
            column: self.column,
        }
    }

    fn make_token(&self, token: Token) -> SpannedToken {
        SpannedToken {
            token,
            line: self.token_line,
            column: self.token_column,
        }
    }

    // ─── Main token dispatch ───────────────────────────────────────

    pub fn next_token(&mut self) -> Result<SpannedToken, LexError> {
        self.skip_whitespace();

        let Some(ch) = self.peek() else {
            return Ok(self.make_token(Token::Eof));
        };

        // Save position at start of this token
        self.token_line = self.line;
        self.token_column = self.column;

        // PHP tags
        if ch == b'<' {
            if self.peek_at(1) == Some(b'?') {
                // Could be <?php, <?=, or <?
                return self.php_open();
            }
        }

        // Comments
        if ch == b'/' {
            if self.peek_at(1) == Some(b'/') {
                self.skip_line_comment();
                return self.next_token();
            }
            if self.peek_at(1) == Some(b'*') {
                self.skip_block_comment()?;
                return self.next_token();
            }
        }

        // Attribute start `#[` vs. hash line comment `# ...`
        if ch == b'#' {
            if self.peek_at(1) == Some(b'[') {
                self.advance();
                self.advance();
                return Ok(self.make_token(Token::AttributeStart));
            }
            self.skip_line_comment();
            return self.next_token();
        }

        // Strings
        if ch == b'\'' {
            return self.single_quoted_string();
        }
        if ch == b'"' {
            return self.double_quoted_string();
        }

        // Heredoc / Nowdoc
        if ch == b'<' && self.peek_at(1) == Some(b'<') && self.peek_at(2) == Some(b'<') {
            return self.heredoc_or_nowdoc();
        }

        // Numbers
        if ch.is_ascii_digit() {
            return self.number();
        }
        // Float starting with .
        if ch == b'.' && self.peek_at(1).map_or(false, |c| c.is_ascii_digit()) {
            return self.number();
        }

        // Identifiers & keywords
        if ch.is_ascii_alphabetic() || ch == b'_' {
            return self.identifier();
        }

        // Operators and delimiters
        self.operator_or_delimiter()
    }

    // ─── PHP tags ──────────────────────────────────────────────────

    fn php_open(&mut self) -> Result<SpannedToken, LexError> {
        self.advance(); // <
        self.advance(); // ?

        if self.peek() == Some(b'=') {
            // <?= short echo tag
            self.advance();
            self.in_php = true;
            Ok(self.make_token(Token::PhpOpen))
        } else if self.peek() == Some(b'p')
            && self.peek_at(1) == Some(b'h')
            && self.peek_at(2) == Some(b'p')
        {
            // <?php
            self.advance(); // p
            self.advance(); // h
            self.advance(); // p
            self.in_php = true;
            Ok(self.make_token(Token::PhpOpen))
        } else {
            // <? (short open tag)
            self.in_php = true;
            Ok(self.make_token(Token::PhpOpen))
        }
    }

    // ─── Comments ──────────────────────────────────────────────────

    fn skip_line_comment(&mut self) {
        while let Some(ch) = self.peek() {
            if ch == b'\n' {
                break;
            }
            self.advance();
        }
    }

    fn skip_block_comment(&mut self) -> Result<(), LexError> {
        self.advance(); // /
        self.advance(); // *

        loop {
            match self.peek() {
                None => return Err(self.error("Unterminated block comment")),
                Some(b'*') => {
                    self.advance();
                    if self.peek() == Some(b'/') {
                        self.advance();
                        return Ok(());
                    }
                }
                _ => {
                    self.advance();
                }
            }
        }
    }

    // ─── Strings ───────────────────────────────────────────────────

    fn single_quoted_string(&mut self) -> Result<SpannedToken, LexError> {
        self.advance(); // opening '
        let mut value = String::new();

        loop {
            match self.peek() {
                None => return Err(self.error("Unterminated string")),
                Some(b'\'') => {
                    // Check for escaped single quote ''
                    if self.peek_at(1) == Some(b'\'') {
                        value.push('\'');
                        self.advance();
                        self.advance();
                    } else {
                        self.advance(); // closing '
                        return Ok(self.make_token(Token::String(value)));
                    }
                }
                Some(b'\\') => {
                    self.advance(); // backslash
                    match self.peek() {
                        Some(b'\\') => { self.advance(); value.push('\\'); }
                        Some(b'\'') => { self.advance(); value.push('\''); }
                        Some(b'0') => { self.advance(); value.push('\0'); }
                        Some(ch) if ch >= 0x80 => {
                            value.push('\\');
                            value.push(self.advance_utf8_char().unwrap());
                        }
                        Some(ch) => {
                            self.advance();
                            value.push('\\');
                            value.push(ch as char);
                        }
                        None => return Err(self.error("Unterminated string")),
                    }
                }
                Some(ch) if ch >= 0x80 => {
                    value.push(self.advance_utf8_char().unwrap());
                }
                Some(ch) => {
                    value.push(ch as char);
                    self.advance();
                }
            }
        }
    }

    fn double_quoted_string(&mut self) -> Result<SpannedToken, LexError> {
        self.advance(); // opening "
        let mut value = String::new();

        loop {
            match self.peek() {
                None => return Err(self.error("Unterminated string")),
                Some(b'"') => {
                    self.advance(); // closing "
                    return Ok(self.make_token(Token::String(value)));
                }
                Some(b'\\') => {
                    self.advance();
                    match self.peek() {
                        Some(b'n') => { self.advance(); value.push('\n'); }
                        Some(b'r') => { self.advance(); value.push('\r'); }
                        Some(b't') => { self.advance(); value.push('\t'); }
                        Some(b'\\') => { self.advance(); value.push('\\'); }
                        Some(b'"') => { self.advance(); value.push('"'); }
                        Some(b'$') => { self.advance(); value.push('$'); }
                        Some(b'0') => { self.advance(); value.push('\0'); }
                        Some(ch) if ch >= 0x80 => {
                            value.push('\\');
                            value.push(self.advance_utf8_char().unwrap());
                        }
                        Some(ch) => {
                            self.advance();
                            value.push('\\');
                            value.push(ch as char);
                        }
                        None => return Err(self.error("Unterminated string")),
                    }
                }
                Some(ch) if ch >= 0x80 => {
                    value.push(self.advance_utf8_char().unwrap());
                }
                Some(b'$') => {
                    // Variable interpolation — we lex the raw text for now.
                    // A full implementation would emit interpolation tokens.
                    value.push('$');
                    self.advance();
                    // Consume the variable name
                    if self.peek() == Some(b'{') {
                        // ${expr} form
                        value.push('{');
                        self.advance();
                        let mut depth = 1;
                        while depth > 0 {
                            match self.peek() {
                                None => return Err(self.error("Unterminated string interpolation")),
                                Some(b'{') => {
                                    depth += 1;
                                    value.push('{');
                                    self.advance();
                                }
                                Some(b'}') => {
                                    value.push('}');
                                    depth -= 1;
                                    self.advance();
                                }
                                Some(b'"') => {
                                    // Embedded string inside interpolation
                                    value.push('"');
                                    self.advance();
                                    loop {
                                        match self.peek() {
                                            None => {
                                                return Err(self.error("Unterminated string"))
                                            }
                                            Some(b'"') => {
                                                value.push('"');
                                                self.advance();
                                                break;
                                            }
                                            Some(ch) if ch >= 0x80 => {
                                                value.push(self.advance_utf8_char().unwrap());
                                            }
                                            Some(ch) => {
                                                value.push(ch as char);
                                                self.advance();
                                            }
                                        }
                                    }
                                }
                                Some(ch) if ch >= 0x80 => {
                                    value.push(self.advance_utf8_char().unwrap());
                                }
                                Some(ch) => {
                                    value.push(ch as char);
                                    self.advance();
                                }
                            }
                        }
                    } else if self.peek().map_or(false, |c| c.is_ascii_alphabetic() || c == b'_')
                    {
                        // $var form
                        while self.peek().map_or(false, |c| {
                            c.is_ascii_alphanumeric() || c == b'_'
                        }) {
                            value.push(self.advance().unwrap() as char);
                        }
                    }
                }
                Some(ch) => {
                    value.push(ch as char);
                    self.advance();
                }
            }
        }
    }

    fn heredoc_or_nowdoc(&mut self) -> Result<SpannedToken, LexError> {
        self.advance(); // <
        self.advance(); // <
        self.advance(); // <

        // Check for nowdoc <<<'
        let nowdoc = if self.peek() == Some(b'\'') {
            self.advance();
            true
        } else {
            false
        };

        // Read identifier
        let mut marker = String::new();
        loop {
            match self.peek() {
                Some(ch) if ch.is_ascii_alphanumeric() || ch == b'_' => {
                    marker.push(ch as char);
                    self.advance();
                }
                _ => break,
            }
        }

        if marker.is_empty() {
            return Err(self.error("Expected identifier after <<<"));
        }

        // Skip to end of line
        while let Some(ch) = self.peek() {
            if ch == b'\n' {
                self.advance();
                break;
            }
            self.advance();
        }

        // Nowdoc: read until marker on its own line
        if nowdoc {
            let mut value = String::new();
            loop {
                // Read line
                let mut line = String::new();
                loop {
                    match self.peek() {
                        None => {
                            if line.trim_end() == marker {
                                if value.ends_with('\n') { value.pop(); }
                                return Ok(self.make_token(Token::String(value)));
                            }
                            return Err(self.error("Unterminated nowdoc"));
                        }
                        Some(b'\n') => {
                            self.advance();
                            break;
                        }
                        Some(ch) if ch >= 0x80 => {
                            line.push(self.advance_utf8_char().unwrap());
                        }
                        Some(ch) => {
                            line.push(ch as char);
                            self.advance();
                        }
                    }
                }

                if line.trim_end() == marker {
                    break;
                }
                value.push_str(&line);
                value.push('\n');
            }
            // PHP excludes the line break immediately preceding the closing
            // nowdoc marker from the resulting string.
            if value.ends_with('\n') { value.pop(); }
            return Ok(self.make_token(Token::String(value)));
        }

        // Heredoc: same but with escape processing
        let mut value = String::new();
        loop {
            let mut line = String::new();
            loop {
                match self.peek() {
                    None => {
                        if line.trim_end() == marker {
                            if value.ends_with('\n') { value.pop(); }
                            return Ok(self.make_token(Token::String(value)));
                        }
                        return Err(self.error("Unterminated heredoc"));
                    }
                    Some(b'\n') => {
                        self.advance();
                        break;
                    }
                    Some(b'\\') => {
                        self.advance();
                        match self.peek() {
                            Some(b'n') => {
                                line.push('\n');
                                self.advance();
                            }
                            Some(b'r') => {
                                line.push('\r');
                                self.advance();
                            }
                            Some(b't') => {
                                line.push('\t');
                                self.advance();
                            }
                            Some(b'\\') => {
                                line.push('\\');
                                self.advance();
                            }
                            Some(ch) if ch >= 0x80 => {
                                line.push('\\');
                                line.push(self.advance_utf8_char().unwrap());
                            }
                            Some(ch) => {
                                self.advance();
                                line.push('\\');
                                line.push(ch as char);
                            }
                            None => return Err(self.error("Unterminated heredoc")),
                        }
                    }
                    Some(ch) if ch >= 0x80 => {
                        line.push(self.advance_utf8_char().unwrap());
                    }
                    Some(ch) => {
                        line.push(ch as char);
                        self.advance();
                    }
                }
            }

            if line.trim_end() == marker {
                break;
            }
            value.push_str(&line);
            value.push('\n');
        }

        // PHP excludes the line break immediately preceding the closing
        // heredoc marker from the resulting string.
        if value.ends_with('\n') { value.pop(); }

        Ok(self.make_token(Token::String(value)))
    }

    // ─── Numbers ───────────────────────────────────────────────────

    fn number(&mut self) -> Result<SpannedToken, LexError> {
        let start_col = self.column;

        // Check for hex, octal, binary
        if self.peek() == Some(b'0') {
            match self.peek_at(1) {
                Some(b'x') | Some(b'X') => return self.hex_number(),
                Some(b'o') | Some(b'O') => return self.octal_number(),
                Some(b'b') | Some(b'B') => return self.binary_number(),
                _ => {}
            }
        }

        // Float starting with .
        if self.peek() == Some(b'.') && self.peek_at(1).map_or(false, |c| c.is_ascii_digit()) {
            let mut num_str = String::from(".");
            self.advance(); // .
            while self.peek().map_or(false, |c| c.is_ascii_digit() || c == b'_') {
                num_str.push(self.advance().unwrap() as char);
            }
            // Scientific notation
            if self.peek() == Some(b'e') || self.peek() == Some(b'E') {
                num_str.push(self.advance().unwrap() as char);
                if self.peek() == Some(b'+') || self.peek() == Some(b'-') {
                    num_str.push(self.advance().unwrap() as char);
                }
                while self.peek().map_or(false, |c| c.is_ascii_digit()) {
                    num_str.push(self.advance().unwrap() as char);
                }
            }
            return self.finish_float(num_str, self.token_column);
        }

        // Integer part
        let mut num_str = String::new();
        while self.peek().map_or(false, |c| c.is_ascii_digit() || c == b'_') {
            num_str.push(self.advance().unwrap() as char);
        }

        // Float?
        if self.peek() == Some(b'.') {
            num_str.push('.');
            self.advance();
            while self.peek().map_or(false, |c| c.is_ascii_digit() || c == b'_') {
                num_str.push(self.advance().unwrap() as char);
            }
            // Scientific notation after decimal
            if self.peek() == Some(b'e') || self.peek() == Some(b'E') {
                num_str.push(self.advance().unwrap() as char);
                if self.peek() == Some(b'+') || self.peek() == Some(b'-') {
                    num_str.push(self.advance().unwrap() as char);
                }
                while self.peek().map_or(false, |c| c.is_ascii_digit()) {
                    num_str.push(self.advance().unwrap() as char);
                }
            }
            return self.finish_float(num_str, start_col);
        }

        // Scientific notation?
        if self.peek() == Some(b'e') || self.peek() == Some(b'E') {
            num_str.push(self.advance().unwrap() as char);
            if self.peek() == Some(b'+') || self.peek() == Some(b'-') {
                num_str.push(self.advance().unwrap() as char);
            }
            while self.peek().map_or(false, |c| c.is_ascii_digit()) {
                num_str.push(self.advance().unwrap() as char);
            }
            return self.finish_float(num_str, start_col);
        }

        let clean: String = num_str.chars().filter(|c| *c != '_').collect();
        let value: i64 = clean.parse().map_err(|_| {
            self.error(format!("Invalid integer literal: {}", num_str))
        })?;

        Ok(self.make_token(Token::Integer(value)))
    }

    fn hex_number(&mut self) -> Result<SpannedToken, LexError> {
        self.advance(); // 0
        self.advance(); // x
        let mut num_str = String::new();
        while self.peek().map_or(false, |c| c.is_ascii_hexdigit() || c == b'_') {
            num_str.push(self.advance().unwrap() as char);
        }
        let clean: String = num_str.chars().filter(|c| *c != '_').collect();
        let value = u64::from_str_radix(&clean, 16)
            .map_err(|_| self.error(format!("Invalid hex literal: 0x{}", num_str)))?;
        Ok(self.make_token(Token::Integer(value as i64)))
    }

    fn octal_number(&mut self) -> Result<SpannedToken, LexError> {
        self.advance(); // 0
        self.advance(); // o
        let mut num_str = String::new();
        while self.peek().map_or(false, |c| ('0'..='7').contains(&(c as char)) || c == b'_') {
            num_str.push(self.advance().unwrap() as char);
        }
        let clean: String = num_str.chars().filter(|c| *c != '_').collect();
        let value = u64::from_str_radix(&clean, 8)
            .map_err(|_| self.error(format!("Invalid octal literal: 0o{}", num_str)))?;
        Ok(self.make_token(Token::Integer(value as i64)))
    }

    fn binary_number(&mut self) -> Result<SpannedToken, LexError> {
        self.advance(); // 0
        self.advance(); // b
        let mut num_str = String::new();
        while self.peek().map_or(false, |c| c == b'0' || c == b'1' || c == b'_') {
            num_str.push(self.advance().unwrap() as char);
        }
        let clean: String = num_str.chars().filter(|c| *c != '_').collect();
        let value = u64::from_str_radix(&clean, 2)
            .map_err(|_| self.error(format!("Invalid binary literal: 0b{}", num_str)))?;
        Ok(self.make_token(Token::Integer(value as i64)))
    }

    fn finish_float(&mut self, num_str: String, _start_col: usize) -> Result<SpannedToken, LexError> {
        let clean: String = num_str.chars().filter(|c| *c != '_').collect();
        let value: f64 = clean.parse().map_err(|_| {
            self.error(format!("Invalid float literal: {}", num_str))
        })?;
        Ok(self.make_token(Token::Float(value)))
    }

    // ─── Identifiers & keywords ────────────────────────────────────

    fn identifier(&mut self) -> Result<SpannedToken, LexError> {
        let mut name = String::new();
        while self.peek().map_or(false, |c| c.is_ascii_alphanumeric() || c == b'_') {
            name.push(self.advance().unwrap() as char);
        }

        let token = match name.as_str() {
            // Keywords
            "fn" | "function" => Token::Fn,
            "return" => Token::Return,
            "if" => Token::If,
            "elseif" | "else if" => Token::ElseIf,
            "else" => Token::Else,
            "endif" => Token::EndIf,
            "while" => Token::While,
            "endwhile" => Token::EndWhile,
            "for" => Token::For,
            "endfor" => Token::EndFor,
            "foreach" => Token::ForEach,
            "endforeach" => Token::EndForeach,
            "do" => Token::Do,
            "match" => Token::Match,
            "switch" => Token::Switch,
            "endswitch" => Token::EndSwitch,
            "case" => Token::Case,
            "default" => Token::Default,
            "break" => Token::Break,
            "continue" => Token::Continue,
            "echo" => Token::Echo,
            "class" => Token::Class,
            "interface" => Token::Interface,
            "trait" => Token::Trait,
            "enum" => Token::Enum,
            "extends" => Token::Extends,
            "implements" => Token::Implements,
            "use" => Token::Use,
            "as" => Token::As,
            "insteadof" => Token::InsteadOf,
            "new" => Token::New,
            "clone" => Token::Clone,
            "instanceof" | "instance of" => Token::Instanceof,
            "throw" => Token::Throw,
            "try" => Token::Try,
            "catch" => Token::Catch,
            "finally" => Token::Finally,
            "static" => Token::Static,
            "public" => Token::Public,
            "protected" => Token::Protected,
            "private" => Token::Private,
            "abstract" => Token::Abstract,
            "final" => Token::Final,
            "readonly" => Token::Readonly,
            "const" => Token::Const,
            "declare" => Token::Declare,
            "define" => Token::Define,
            "namespace" => Token::Namespace,
            "goto" => Token::Goto,
            "yield" => Token::Yield,

            // Boolean literals
            "true" => Token::Bool(true),
            "false" => Token::Bool(false),
            "null" => Token::Null,

            // Logical keywords
            "and" => Token::And,
            "or" => Token::Or,
            "xor" => Token::Xor,

            // Everything else is an identifier
            _ => Token::Identifier(name),
        };

        Ok(self.make_token(token))
    }

    // ─── Operators & delimiters ────────────────────────────────────

    fn operator_or_delimiter(&mut self) -> Result<SpannedToken, LexError> {
        let ch = self.advance().ok_or_else(|| self.error("Unexpected end of input"))?;

        match ch {
            // Single-character operators / delimiters
            b'%' => Ok(self.make_token(Token::Percent)),
            b'~' => Ok(self.make_token(Token::Tilde)),
            b'(' => Ok(self.make_token(Token::LParen)),
            b')' => Ok(self.make_token(Token::RParen)),
            b'{' => Ok(self.make_token(Token::LBrace)),
            b'}' => Ok(self.make_token(Token::RBrace)),
            b'[' => Ok(self.make_token(Token::LBracket)),
            b']' => Ok(self.make_token(Token::RBracket)),
            b';' => Ok(self.make_token(Token::Semicolon)),
            b',' => Ok(self.make_token(Token::Comma)),
            b'@' => Ok(self.make_token(Token::At)),

            // Dot or Ellipsis
            b'.' => {
                if self.peek() == Some(b'.') && self.peek_at(1) == Some(b'.') {
                    self.advance();
                    self.advance();
                    Ok(self.make_token(Token::Ellipsis))
                } else {
                    Ok(self.make_token(Token::Dot))
                }
            }

            // Star, **
            b'*' => {
                if self.peek() == Some(b'*') {
                    self.advance();
                    if self.peek() == Some(b'=') {
                        self.advance();
                        Ok(self.make_token(Token::StarStarAssign))
                    } else {
                        Ok(self.make_token(Token::StarStar))
                    }
                } else if self.peek() == Some(b'=') {
                    self.advance();
                    Ok(self.make_token(Token::StarAssign))
                } else {
                    Ok(self.make_token(Token::Star))
                }
            }

            // Slash
            b'/' => {
                if self.peek() == Some(b'=') {
                    self.advance();
                    Ok(self.make_token(Token::SlashAssign))
                } else {
                    Ok(self.make_token(Token::Slash))
                }
            }

            // Ampersand
            b'&' => {
                if self.peek() == Some(b'&') {
                    self.advance();
                    Ok(self.make_token(Token::And))
                } else if self.peek() == Some(b'=') {
                    self.advance();
                    Ok(self.make_token(Token::AmpAssign))
                } else {
                    Ok(self.make_token(Token::Amp))
                }
            }

            // Pipe
            b'|' => {
                if self.peek() == Some(b'|') {
                    self.advance();
                    Ok(self.make_token(Token::Or))
                } else if self.peek() == Some(b'=') {
                    self.advance();
                    Ok(self.make_token(Token::PipeAssign))
                } else {
                    Ok(self.make_token(Token::Pipe))
                }
            }

            // Caret
            b'^' => {
                if self.peek() == Some(b'=') {
                    self.advance();
                    Ok(self.make_token(Token::CaretAssign))
                } else {
                    Ok(self.make_token(Token::Caret))
                }
            }

            // Equals
            b'=' => {
                if self.peek() == Some(b'=') {
                    self.advance();
                    if self.peek() == Some(b'=') {
                        self.advance();
                        Ok(self.make_token(Token::Identical))
                    } else {
                        Ok(self.make_token(Token::EqEq))
                    }
                } else if self.peek() == Some(b'>') {
                    self.advance();
                    Ok(self.make_token(Token::DoubleArrow))
                } else {
                    Ok(self.make_token(Token::Eq))
                }
            }

            // Bang
            b'!' => {
                if self.peek() == Some(b'=') {
                    self.advance();
                    if self.peek() == Some(b'=') {
                        self.advance();
                        Ok(self.make_token(Token::NotIdentical))
                    } else {
                        Ok(self.make_token(Token::NotEq))
                    }
                } else {
                    Ok(self.make_token(Token::Not))
                }
            }

            // Less than
            b'<' => {
                if self.peek() == Some(b'=') {
                    self.advance();
                    if self.peek() == Some(b'>') {
                        self.advance();
                        Ok(self.make_token(Token::Spaceship))
                    } else {
                        Ok(self.make_token(Token::Le))
                    }
                } else if self.peek() == Some(b'<') {
                    self.advance();
                    if self.peek() == Some(b'=') {
                        self.advance();
                        Ok(self.make_token(Token::LShiftAssign))
                    } else {
                        Ok(self.make_token(Token::LShift))
                    }
                } else {
                    Ok(self.make_token(Token::Lt))
                }
            }

            // Greater than
            b'>' => {
                if self.peek() == Some(b'=') {
                    self.advance();
                    Ok(self.make_token(Token::Ge))
                } else if self.peek() == Some(b'>') {
                    self.advance();
                    if self.peek() == Some(b'=') {
                        self.advance();
                        Ok(self.make_token(Token::RShiftAssign))
                    } else {
                        Ok(self.make_token(Token::RShift))
                    }
                } else {
                    Ok(self.make_token(Token::Gt))
                }
            }

            // Question
            b'?' => {
                if self.peek() == Some(b'?') {
                    self.advance();
                    if self.peek() == Some(b'=') {
                        self.advance();
                        Ok(self.make_token(Token::NullCoalesceAssign))
                    } else {
                        Ok(self.make_token(Token::NullCoalesce))
                    }
                } else {
                    Ok(self.make_token(Token::Question))
                }
            }

            // Colon
            b':' => {
                if self.peek() == Some(b':') {
                    self.advance();
                    Ok(self.make_token(Token::DoubleColon))
                } else {
                    Ok(self.make_token(Token::Colon))
                }
            }

            // Plus, ++, +=
            b'+' => {
                if self.peek() == Some(b'+') {
                    self.advance();
                    Ok(self.make_token(Token::Increment))
                } else if self.peek() == Some(b'=') {
                    self.advance();
                    Ok(self.make_token(Token::PlusAssign))
                } else {
                    Ok(self.make_token(Token::Plus))
                }
            }

            // Minus, Arrow (->), --, -=
            b'-' => {
                if self.peek() == Some(b'>') {
                    self.advance();
                    Ok(self.make_token(Token::Arrow))
                } else if self.peek() == Some(b'-') {
                    self.advance();
                    Ok(self.make_token(Token::Decrement))
                } else if self.peek() == Some(b'=') {
                    self.advance();
                    Ok(self.make_token(Token::MinusAssign))
                } else {
                    Ok(self.make_token(Token::Minus))
                }
            }

            // Dollar — variable (treat as identifier for now)
            b'$' => self.variable(),

            // Backslash — namespace separator
            b'\\' => Ok(self.make_token(Token::Backslash)),

            _ => Err(self.error(format!("Unexpected character: '{}'", ch as char))),
        }
    }

    fn variable(&mut self) -> Result<SpannedToken, LexError> {
        let mut name = String::from("$");

        // $$var (variable variable)
        if self.peek() == Some(b'$') {
            name.push('$');
            self.advance();
        }

        // Consume the variable name
        match self.peek() {
            Some(b'{') => {
                name.push('{');
                self.advance();
                while self.peek().map_or(false, |c| c != b'}') {
                    name.push(self.advance().unwrap() as char);
                }
                if self.peek() == Some(b'}') {
                    name.push('}');
                    self.advance();
                }
            }
            _ => {
                while self.peek().map_or(false, |c| c.is_ascii_alphanumeric() || c == b'_') {
                    name.push(self.advance().unwrap() as char);
                }
            }
        }

        Ok(self.make_token(Token::Variable(name)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lex(source: &str) -> Vec<Token> {
        let mut lexer = Lexer::new(source);
        let tokens = lexer.lex_all().unwrap();
        tokens.into_iter().map(|t| t.token).collect()
    }

    #[test]
    fn test_empty() {
        assert_eq!(lex(""), vec![Token::Eof]);
    }

    #[test]
    fn test_integer_literals() {
        assert_eq!(lex("42"), vec![Token::Integer(42), Token::Eof]);
        assert_eq!(lex("0xFF"), vec![Token::Integer(255), Token::Eof]);
        assert_eq!(lex("0o755"), vec![Token::Integer(493), Token::Eof]);
        assert_eq!(lex("0b1010"), vec![Token::Integer(10), Token::Eof]);
        assert_eq!(
            lex("1_000_000"),
            vec![Token::Integer(1000000), Token::Eof]
        );
    }

    #[test]
    fn test_float_literals() {
        assert_eq!(lex("3.14"), vec![Token::Float(3.14), Token::Eof]);
        assert_eq!(lex(".5"), vec![Token::Float(0.5), Token::Eof]);
        assert_eq!(lex("1e5"), vec![Token::Float(100000.0), Token::Eof]);
        assert_eq!(lex("1.5e-3"), vec![Token::Float(0.0015), Token::Eof]);
    }

    #[test]
    fn test_string_single_quoted() {
        assert_eq!(
            lex("'hello'"),
            vec![Token::String("hello".to_string()), Token::Eof]
        );
        assert_eq!(
            lex("'it\\'s'"),
            vec![Token::String("it's".to_string()), Token::Eof]
        );
        assert_eq!(
            lex("'back\\\\slash'"),
            vec![Token::String("back\\slash".to_string()), Token::Eof]
        );
    }

    #[test]
    fn test_string_double_quoted() {
        assert_eq!(
            lex("\"hello\""),
            vec![Token::String("hello".to_string()), Token::Eof]
        );
        assert_eq!(
            lex("\"new\\nline\""),
            vec![Token::String("new\nline".to_string()), Token::Eof]
        );
        assert_eq!(
            lex("\"tab\\there\""),
            vec![Token::String("tab\there".to_string()), Token::Eof]
        );
        assert_eq!(
            lex("\"dollar\\$sign\""),
            vec![Token::String("dollar$sign".to_string()), Token::Eof]
        );
    }

    #[test]
    fn test_string_interpolation() {
        assert_eq!(
            lex("\"hello $world\""),
            vec![Token::String("hello $world".to_string()), Token::Eof]
        );
        assert_eq!(
            lex("\"${name}\""),
            vec![Token::String("${name}".to_string()), Token::Eof]
        );
    }

    #[test]
    fn test_identifiers_and_keywords() {
        assert_eq!(
            lex("foo"),
            vec![Token::Identifier("foo".to_string()), Token::Eof]
        );
        assert_eq!(lex("fn"), vec![Token::Fn, Token::Eof]);
        assert_eq!(lex("class"), vec![Token::Class, Token::Eof]);
        assert_eq!(lex("true"), vec![Token::Bool(true), Token::Eof]);
        assert_eq!(lex("null"), vec![Token::Null, Token::Eof]);
        assert_eq!(
            lex("endif endwhile endfor endforeach endswitch"),
            vec![Token::EndIf, Token::EndWhile, Token::EndFor, Token::EndForeach, Token::EndSwitch, Token::Eof]
        );
    }

    #[test]
    fn test_operators() {
        assert_eq!(lex("+"), vec![Token::Plus, Token::Eof]);
        assert_eq!(lex("**"), vec![Token::StarStar, Token::Eof]);
        assert_eq!(lex("**="), vec![Token::StarStarAssign, Token::Eof]);
        assert_eq!(lex("==="), vec![Token::Identical, Token::Eof]);
        assert_eq!(lex("!=="), vec![Token::NotIdentical, Token::Eof]);
        assert_eq!(lex("<=>"), vec![Token::Spaceship, Token::Eof]);
        assert_eq!(lex("??"), vec![Token::NullCoalesce, Token::Eof]);
        assert_eq!(lex("??="), vec![Token::NullCoalesceAssign, Token::Eof]);
        assert_eq!(lex("=>"), vec![Token::DoubleArrow, Token::Eof]);
        assert_eq!(lex("..."), vec![Token::Ellipsis, Token::Eof]);
        assert_eq!(lex("::"), vec![Token::DoubleColon, Token::Eof]);
        assert_eq!(lex("<<"), vec![Token::LShift, Token::Eof]);
        assert_eq!(lex(">>"), vec![Token::RShift, Token::Eof]);
        assert_eq!(lex("<<="), vec![Token::LShiftAssign, Token::Eof]);
        assert_eq!(lex(">>="), vec![Token::RShiftAssign, Token::Eof]);
    }

    #[test]
    fn test_delimiters() {
        assert_eq!(lex("("), vec![Token::LParen, Token::Eof]);
        assert_eq!(lex(")"), vec![Token::RParen, Token::Eof]);
        assert_eq!(lex("{"), vec![Token::LBrace, Token::Eof]);
        assert_eq!(lex("}"), vec![Token::RBrace, Token::Eof]);
        assert_eq!(lex("["), vec![Token::LBracket, Token::Eof]);
        assert_eq!(lex("]"), vec![Token::RBracket, Token::Eof]);
        assert_eq!(lex(";"), vec![Token::Semicolon, Token::Eof]);
        assert_eq!(lex(":"), vec![Token::Colon, Token::Eof]);
        assert_eq!(lex(","), vec![Token::Comma, Token::Eof]);
    }

    #[test]
    fn test_comments() {
        // Single-line comments should be skipped
        assert_eq!(
            lex("42 // this is a comment\n7"),
            vec![Token::Integer(42), Token::Integer(7), Token::Eof]
        );
        // Hash comments
        assert_eq!(
            lex("42 # hash comment\n7"),
            vec![Token::Integer(42), Token::Integer(7), Token::Eof]
        );
        // Block comments
        assert_eq!(
            lex("42 /* block\ncomment */ 7"),
            vec![Token::Integer(42), Token::Integer(7), Token::Eof]
        );
    }

    #[test]
    fn test_complex_expression() {
        let tokens = lex("$x = 42 + 3.14;");
        assert_eq!(
            tokens,
            vec![
                Token::Variable("$x".to_string()),
                Token::Eq,
                Token::Integer(42),
                Token::Plus,
                Token::Float(3.14),
                Token::Semicolon,
                Token::Eof,
            ]
        );
    }

    #[test]
    fn test_function_definition() {
        let source = "function add(int $a, int $b): int { return $a + $b; }";
        let tokens = lex(source);
        assert!(tokens.contains(&Token::Fn));
        assert!(tokens.contains(&Token::Identifier("add".to_string())));
        assert!(tokens.contains(&Token::LParen));
        assert!(tokens.contains(&Token::RParen));
        assert!(tokens.contains(&Token::LBrace));
        assert!(tokens.contains(&Token::Return));
        assert!(tokens.contains(&Token::RBrace));
    }

    #[test]
    fn test_heredoc() {
        let source = "<<<EOT\nhello world\nEOT";
        let tokens = lex(source);
        assert_eq!(
            tokens,
            vec![Token::String("hello world".to_string()), Token::Eof]
        );
    }

    #[test]
    fn test_nowdoc() {
        let source = "<<<'EOT'\n$not_interpolated\nEOT";
        let tokens = lex(source);
        assert_eq!(
            tokens,
            vec![
                Token::String("$not_interpolated".to_string()),
                Token::Eof
            ]
        );
    }

    #[test]
    fn unicode_string_forms_preserve_utf8_bytes() {
        for source in [
            "'é'",
            "\"é\"",
            "<<<EOT\né\nEOT",
            "<<<'EOT'\né\nEOT",
        ] {
            assert_eq!(
                lex(source),
                vec![Token::String("é".to_string()), Token::Eof],
                "source {source:?}",
            );
        }
    }

    #[test]
    fn test_position_tracking() {
        let mut lexer = Lexer::new("42\n7");
        let t1 = lexer.next_token().unwrap();
        assert_eq!(t1.line, 1);
        assert_eq!(t1.column, 1);
        let t2 = lexer.next_token().unwrap();
        assert_eq!(t2.line, 2);
        assert_eq!(t2.column, 1);
    }
}
