//! Allocation-free lexical scanning for editors.
//!
//! [`Scanner`] reports the same token boundaries as [`crate::lexer::Lexer`]
//! without building word parts, so an editor can inspect a line on every
//! keystroke. It only scans: nested command substitutions are skipped, not
//! parsed, so input whose substitution content the parser would reject still
//! scans. Offsets are byte offsets into the scanned string.

/// One scanned token and its byte range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lexeme {
    pub kind: LexemeKind,
    pub start: usize,
    pub end: usize,
}

/// The kind of a scanned token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LexemeKind {
    Word(WordShape),
    Operator(Operator),
    Newline,
}

/// What a word contains, as far as an editor needs to know.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WordShape {
    /// Any quoting or backslash escape is present.
    pub quoted: bool,
    /// A parameter, command, or arithmetic expansion is present outside single quotes.
    pub expands: bool,
    /// The word begins `NAME=`, which the lexer reads as an assignment.
    pub assignment: bool,
}

/// A control or redirection operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operator {
    Semi,
    SemiSemi,
    Amp,
    And,
    Pipe,
    Or,
    LParen,
    RParen,
    Less,
    Great,
    DLess,
    DGreat,
    LessAnd,
    GreatAnd,
    LessGreat,
    DLessDash,
    Clobber,
}

/// A word the parser reads as a reserved word when it starts a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReservedWord {
    If,
    Then,
    Else,
    Elif,
    Fi,
    Do,
    Done,
    Case,
    Esac,
    While,
    Until,
    For,
    In,
    LBrace,
    RBrace,
    Bang,
}

impl ReservedWord {
    /// The reserved word spelled `word`, if any.
    pub fn parse(word: &str) -> Option<Self> {
        Some(match word {
            "if" => Self::If,
            "then" => Self::Then,
            "else" => Self::Else,
            "elif" => Self::Elif,
            "fi" => Self::Fi,
            "do" => Self::Do,
            "done" => Self::Done,
            "case" => Self::Case,
            "esac" => Self::Esac,
            "while" => Self::While,
            "until" => Self::Until,
            "for" => Self::For,
            "in" => Self::In,
            "{" => Self::LBrace,
            "}" => Self::RBrace,
            "!" => Self::Bang,
            _ => return None,
        })
    }
}

impl Operator {
    pub fn is_redirection(self) -> bool {
        matches!(
            self,
            Operator::Less
                | Operator::Great
                | Operator::DLess
                | Operator::DGreat
                | Operator::LessAnd
                | Operator::GreatAnd
                | Operator::LessGreat
                | Operator::DLessDash
                | Operator::Clobber
        )
    }
}

/// A token starting at `start` does not end before the input does, such as
/// an unterminated quote or substitution. Scanning stops there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Incomplete {
    pub start: usize,
}

impl std::fmt::Display for Incomplete {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "token at byte {} is incomplete", self.start)
    }
}

impl std::error::Error for Incomplete {}

/// Iterates the lexemes of a string. After an [`Incomplete`] it yields nothing.
#[derive(Clone, Debug)]
pub struct Scanner<'a> {
    src: &'a str,
    pos: usize,
    stopped: bool,
}

type Scan<T = ()> = Result<T, ()>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Context {
    Word,
    Brace,
}

impl<'a> Scanner<'a> {
    pub fn new(src: &'a str) -> Self {
        Self { src, pos: 0, stopped: false }
    }

    fn raw(&self, offset: usize) -> Option<char> {
        self.src[self.pos..].chars().nth(offset)
    }

    fn peek_raw(&self) -> Option<char> {
        match *self.src.as_bytes().get(self.pos)? {
            byte if byte.is_ascii() => Some(char::from(byte)),
            _ => self.src[self.pos..].chars().next(),
        }
    }

    fn advance_raw(&mut self) -> Option<char> {
        let ch = self.peek_raw()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn peek(&mut self) -> Option<char> {
        while self.src.as_bytes()[self.pos..].starts_with(b"\\\n") {
            self.pos += 2;
        }
        self.peek_raw()
    }

    fn advance(&mut self) -> Option<char> {
        self.peek()?;
        self.advance_raw()
    }

    fn skip_blanks(&mut self) {
        while let Some(ch) = self.peek() {
            match ch {
                ' ' | '\t' => {
                    self.advance();
                }
                '#' => {
                    while self.peek_raw().is_some_and(|ch| ch != '\n') {
                        self.advance_raw();
                    }
                }
                _ => break,
            }
        }
    }

    fn operator(&mut self) -> Option<Operator> {
        let first = self.peek()?;
        let operator = match first {
            ';' => {
                self.advance();
                self.follow(';', Operator::SemiSemi, Operator::Semi)
            }
            '&' => {
                self.advance();
                self.follow('&', Operator::And, Operator::Amp)
            }
            '|' => {
                self.advance();
                self.follow('|', Operator::Or, Operator::Pipe)
            }
            '(' => {
                self.advance();
                Operator::LParen
            }
            ')' => {
                self.advance();
                Operator::RParen
            }
            '<' => {
                self.advance();
                match self.peek() {
                    Some('<') => {
                        self.advance();
                        self.follow('-', Operator::DLessDash, Operator::DLess)
                    }
                    Some('&') => {
                        self.advance();
                        Operator::LessAnd
                    }
                    Some('>') => {
                        self.advance();
                        Operator::LessGreat
                    }
                    _ => Operator::Less,
                }
            }
            '>' => {
                self.advance();
                match self.peek() {
                    Some('>') => {
                        self.advance();
                        Operator::DGreat
                    }
                    Some('&') => {
                        self.advance();
                        Operator::GreatAnd
                    }
                    Some('|') => {
                        self.advance();
                        Operator::Clobber
                    }
                    _ => Operator::Great,
                }
            }
            _ => return None,
        };
        Some(operator)
    }

    fn follow(&mut self, next: char, double: Operator, single: Operator) -> Operator {
        if self.peek() == Some(next) {
            self.advance();
            double
        } else {
            single
        }
    }

    fn word(&mut self) -> Scan<WordShape> {
        let start = self.pos;
        let mut shape = WordShape::default();
        let literal_end = self.word_parts(Context::Word, false, &mut shape)?;
        if self.pos == start {
            return Err(());
        }
        shape.assignment = is_assignment(&self.src[start..literal_end]);
        Ok(shape)
    }

    /// Mirrors `Lexer::read_word_parts`. Returns where the leading literal
    /// run ends, which decides whether the word is an assignment.
    fn word_parts(&mut self, context: Context, in_dquote: bool, shape: &mut WordShape) -> Scan<usize> {
        let start = self.pos;
        let mut literal_end = None;
        if in_dquote {
            shape.quoted = true;
        }
        loop {
            let Some(ch) = self.peek() else {
                if context == Context::Brace {
                    return Err(());
                }
                break;
            };
            if context == Context::Word {
                if !in_dquote {
                    match ch {
                        ' ' | '\t' | '\n' | ';' | '&' | '(' | ')' | '|' | '<' | '>' => break,
                        '#' if self.pos == start => break,
                        _ => {}
                    }
                } else if ch == '"' {
                    break;
                }
            } else if ch == '}' {
                self.advance();
                break;
            }
            let part_start = self.pos;
            match ch {
                '"' if !in_dquote => {
                    self.advance();
                    self.dquote_parts(shape)?;
                    shape.quoted = true;
                }
                '"' if context == Context::Brace => {
                    self.advance();
                    self.brace_dquote_toggle(shape)?;
                }
                '\'' if !in_dquote => {
                    self.advance_raw();
                    loop {
                        match self.advance_raw() {
                            None => return Err(()),
                            Some('\'') => break,
                            Some(_) => {}
                        }
                    }
                    shape.quoted = true;
                }
                '\\' => {
                    shape.quoted = true;
                    self.advance();
                    self.advance();
                }
                '$' => {
                    self.advance();
                    if self.dollar(in_dquote)? {
                        shape.expands = true;
                    } else {
                        continue;
                    }
                }
                '`' => {
                    self.advance();
                    self.backtick()?;
                    shape.expands = true;
                }
                '~' if context == Context::Word && !in_dquote && self.pos == start => {
                    self.advance();
                    while let Some(ch) = self.peek() {
                        if ch == '/' || ch == ':' || ch.is_whitespace() || matches!(ch, ';' | '&' | '|' | '<' | '>' | '(' | ')') {
                            break;
                        }
                        self.advance();
                    }
                }
                _ => {
                    self.advance();
                    continue;
                }
            }
            literal_end.get_or_insert(part_start);
        }
        Ok(literal_end.unwrap_or(self.pos))
    }

    fn dquote_parts(&mut self, shape: &mut WordShape) -> Scan {
        self.word_parts(Context::Word, true, shape)?;
        match self.peek() {
            Some('"') => {
                self.advance();
                Ok(())
            }
            _ => Err(()),
        }
    }

    /// Mirrors `Lexer::read_dollar`; `false` means a literal `$`.
    fn dollar(&mut self, in_dquote: bool) -> Scan<bool> {
        match self.peek() {
            Some('{') => {
                self.advance();
                self.brace_param(in_dquote)?;
            }
            Some('(') => {
                self.advance();
                if self.peek() == Some('(') {
                    self.advance();
                    self.arithmetic()?;
                } else {
                    self.command_substitution_raw(false)?;
                }
            }
            Some('@' | '*' | '#' | '?' | '-' | '$' | '!' | '0'..='9') => {
                self.advance();
            }
            Some(ch) if ch == '_' || ch.is_ascii_alphabetic() => {
                self.advance();
                while self.peek().is_some_and(|ch| ch == '_' || ch.is_ascii_alphanumeric()) {
                    self.advance();
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Mirrors `Lexer::read_brace_param`. Quoting inside the braces does not
    /// make the enclosing word quoted, as in the lexer.
    fn brace_param(&mut self, in_dquote: bool) -> Scan {
        let shape = &mut WordShape::default();
        let mut length = false;
        if self.peek() == Some('#') {
            length = match self.raw(1) {
                Some(next) if next == '_' || next.is_ascii_alphabetic() || next.is_ascii_digit() => true,
                Some('#' | '?' | '-' | '!' | '$' | '@' | '*') => self.raw(2) == Some('}'),
                _ => false,
            };
        }
        if length {
            self.advance();
        }
        self.param_name();
        if length {
            return self.skip_to_close_brace();
        }
        let operator = match self.peek() {
            Some('}') => {
                self.advance();
                return Ok(());
            }
            None => return Err(()),
            Some(operator) => operator,
        };
        self.advance();
        match operator {
            ':' => match self.peek() {
                Some('-' | '=' | '?' | '+') => {
                    self.advance();
                    self.word_parts(Context::Brace, in_dquote, shape)?;
                }
                _ => self.skip_to_close_brace()?,
            },
            '-' | '=' | '?' | '+' => {
                self.word_parts(Context::Brace, in_dquote, shape)?;
            }
            '%' | '#' => {
                if self.peek() == Some(operator) {
                    self.advance();
                }
                self.word_parts(Context::Brace, false, shape)?;
            }
            _ => self.skip_to_close_brace()?,
        }
        Ok(())
    }

    fn param_name(&mut self) {
        match self.peek() {
            Some('@' | '*' | '#' | '?' | '-' | '$' | '!') => {
                self.advance();
            }
            Some(ch) if ch.is_ascii_digit() => {
                while self.peek().is_some_and(|ch| ch.is_ascii_digit()) {
                    self.advance();
                }
            }
            _ => {
                while self.peek().is_some_and(|ch| ch == '_' || ch.is_ascii_alphanumeric()) {
                    self.advance();
                }
            }
        }
    }

    fn skip_to_close_brace(&mut self) -> Scan {
        loop {
            match self.advance() {
                Some('}') => return Ok(()),
                None => return Err(()),
                Some(_) => {}
            }
        }
    }

    fn brace_dquote_toggle(&mut self, shape: &mut WordShape) -> Scan {
        loop {
            match self.peek() {
                None => return Err(()),
                Some('"') => {
                    self.advance();
                    return Ok(());
                }
                Some('$') => {
                    self.advance();
                    if self.dollar(false)? {
                        shape.expands = true;
                    }
                }
                Some('\\') => {
                    self.advance();
                    self.advance();
                }
                Some('`') => {
                    self.advance();
                    self.backtick()?;
                    shape.expands = true;
                }
                Some(_) => {
                    self.advance();
                }
            }
        }
    }

    /// Mirrors `Lexer::read_arith_expansion`.
    fn arithmetic(&mut self) -> Scan {
        let mut depth = 1u32;
        loop {
            match self.advance() {
                None => return Err(()),
                Some(')') if depth == 1 && self.peek() == Some(')') => {
                    self.advance();
                    return Ok(());
                }
                Some(')') => depth = depth.checked_sub(1).ok_or(())?,
                Some('(') => depth += 1,
                Some('$') => self.dollar_raw()?,
                Some(_) => {}
            }
        }
    }

    /// Mirrors `Lexer::read_cmd_subst_raw` and `read_cmd_subst_nested_raw`,
    /// which differ only in whether a comment honors line continuations.
    fn command_substitution_raw(&mut self, nested: bool) -> Scan {
        let mut depth = 1u32;
        loop {
            match self.advance() {
                None => return Err(()),
                Some(')') => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(());
                    }
                }
                Some('(') => depth += 1,
                Some('\'') => loop {
                    match self.advance() {
                        None => return Err(()),
                        Some('\'') => break,
                        Some(_) => {}
                    }
                },
                Some('"') => self.double_quoted_raw()?,
                Some('\\') => {
                    self.advance();
                }
                Some('$') => self.dollar_raw()?,
                Some('`') => self.backtick()?,
                Some('#') if nested => {
                    while self.peek().is_some_and(|ch| ch != '\n') {
                        self.advance();
                    }
                }
                Some('#') => {
                    while self.peek_raw().is_some_and(|ch| ch != '\n') {
                        self.advance_raw();
                    }
                }
                Some(_) => {}
            }
        }
    }

    fn double_quoted_raw(&mut self) -> Scan {
        loop {
            match self.advance() {
                None => return Err(()),
                Some('"') => return Ok(()),
                Some('\\') => {
                    self.advance();
                }
                Some('$') => self.dollar_raw()?,
                Some('`') => self.backtick()?,
                Some(_) => {}
            }
        }
    }

    fn dollar_raw(&mut self) -> Scan {
        match self.peek() {
            Some('{') => {
                self.advance();
                self.brace_param_raw()
            }
            Some('(') => {
                self.advance();
                if self.peek() == Some('(') {
                    self.advance();
                    self.arithmetic()
                } else {
                    self.command_substitution_raw(true)
                }
            }
            Some('@' | '*' | '#' | '?' | '-' | '$' | '!' | '0'..='9') => {
                self.advance();
                Ok(())
            }
            Some(ch) if ch == '_' || ch.is_ascii_alphabetic() => {
                self.advance();
                while self.peek().is_some_and(|ch| ch == '_' || ch.is_ascii_alphanumeric()) {
                    self.advance();
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn brace_param_raw(&mut self) -> Scan {
        let mut depth = 1u32;
        loop {
            match self.advance() {
                None => return Err(()),
                Some('}') => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(());
                    }
                }
                Some('$') => self.dollar_raw()?,
                Some('"') => self.double_quoted_raw()?,
                Some('\\') => {
                    self.advance();
                }
                Some('`') => self.backtick()?,
                Some(_) => {}
            }
        }
    }

    fn backtick(&mut self) -> Scan {
        loop {
            match self.advance() {
                None => return Err(()),
                Some('`') => return Ok(()),
                Some('\\') => {
                    self.advance();
                }
                Some(_) => {}
            }
        }
    }
}

impl Iterator for Scanner<'_> {
    type Item = Result<Lexeme, Incomplete>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.stopped {
            return None;
        }
        self.skip_blanks();
        let start = self.pos;
        let kind = match self.peek()? {
            '\n' => {
                self.advance();
                LexemeKind::Newline
            }
            _ => match self.operator() {
                Some(operator) => LexemeKind::Operator(operator),
                None => match self.word() {
                    Ok(shape) => LexemeKind::Word(shape),
                    Err(()) => {
                        self.stopped = true;
                        return Some(Err(Incomplete { start }));
                    }
                },
            },
        };
        Some(Ok(Lexeme { kind, start, end: self.pos }))
    }
}

fn is_assignment(literal: &str) -> bool {
    let Some((name, _)) = literal.split_once('=') else {
        return false;
    };
    let mut bytes = name.bytes();
    bytes.next().is_some_and(|byte| byte == b'_' || byte.is_ascii_alphabetic())
        && bytes.all(|byte| byte == b'_' || byte.is_ascii_alphanumeric())
}
