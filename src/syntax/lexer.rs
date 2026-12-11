use std::fmt;
use super::ast::*;

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Identifier(String),
    Integer(i64),
    String(Vec<u8>),
    Symbol(String),
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Dot,
    Colon,
    ColonColon,
    ColonEqual,
    PlusEqual,
    MinusEqual,
    StarEqual,
    SlashEqual,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Ampersand,
    Caret,
    Pipe,
    At,
    Bang,
    DotDot,
    DotDotDot,
    FatArrow,
    Arrow,
    Pub,
    Func,
    TypeKeyword,
    Const,
    From,
    If,
    Else,
    Match,
    Using,
    In,
    Defer,
    Return,
    Yield,
    Break,
    Continue,
    As,
    Repeat,
    While,
    Until,
    For,
    Mut,
    Mod,
    Use,
    TypeOpaque,
    Never,
    TypeS8,
    TypeS16,
    TypeS32,
    TypeS64,
    TypeU8,
    TypeU16,
    TypeU32,
    TypeU64,
    TypeUSize,
    TypeSSize,
    Newline,
    Eof,
}

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Token::Identifier(s) => write!(f, "'{}'", s),
            Token::Integer(n) => write!(f, "{}", n),
            Token::String(bytes) => {
                if let Ok(s) = std::str::from_utf8(bytes) {
                    write!(f, "\"{}\"", s)
                } else {
                    write!(f, "string literal")
                }
            }
            Token::Symbol(s) => write!(f, ":{}", s),
            Token::LParen => write!(f, "'('"),
            Token::RParen => write!(f, "')'"),
            Token::LBracket => write!(f, "'['"),
            Token::RBracket => write!(f, "']'"),
            Token::LBrace => write!(f, "'{{'"),
            Token::RBrace => write!(f, "'}}'"),
            Token::Colon => write!(f, "':'"),
            Token::ColonColon => write!(f, "'::'"),
            Token::ColonEqual => write!(f, "':='"),
            Token::PlusEqual => write!(f, "'+='"),
            Token::MinusEqual => write!(f, "'-='"),
            Token::StarEqual => write!(f, "'*='"),
            Token::SlashEqual => write!(f, "'/='"),
            Token::Comma => write!(f, "','"),
            Token::Dot => write!(f, "'.'"),
            Token::Plus => write!(f, "'+'"),
            Token::Minus => write!(f, "'-'"),
            Token::Star => write!(f, "'*'"),
            Token::Slash => write!(f, "'/'"),
            Token::Percent => write!(f, "'%'"),
            Token::Ampersand => write!(f, "'&'"),
            Token::Caret => write!(f, "'^'"),
            Token::Pipe => write!(f, "'|'"),
            Token::At => write!(f, "'@'"),
            Token::Equal => write!(f, "'='"),
            Token::NotEqual => write!(f, "'!='"),
            Token::Bang => write!(f, "'!'"),
            Token::Less => write!(f, "'<'"),
            Token::LessEqual => write!(f, "'<='"),
            Token::Greater => write!(f, "'>'"),
            Token::GreaterEqual => write!(f, "'>='"),
            Token::FatArrow => write!(f, "'=>'"),
            Token::Arrow => write!(f, "'->'"),
            Token::DotDot => write!(f, "'..'"),
            Token::DotDotDot => write!(f, "'...'"),
            Token::Pub => write!(f, "'pub'"),
            Token::Func => write!(f, "'func'"),
            Token::TypeKeyword => write!(f, "'type'"),
            Token::Const => write!(f, "'const'"),
            Token::From => write!(f, "'from'"),
            Token::If => write!(f, "'if'"),
            Token::Else => write!(f, "'else'"),
            Token::Match => write!(f, "'match'"),
            Token::Using => write!(f, "'using'"),
            Token::In => write!(f, "'in'"),
            Token::Defer => write!(f, "'defer'"),
            Token::Return => write!(f, "'return'"),
            Token::Yield => write!(f, "'yield'"),
            Token::Break => write!(f, "'break'"),
            Token::Continue => write!(f, "'continue'"),
            Token::As => write!(f, "'as'"),
            Token::Repeat => write!(f, "'repeat'"),
            Token::While => write!(f, "'while'"),
            Token::Until => write!(f, "'until'"),
            Token::For => write!(f, "'for'"),
            Token::Mut => write!(f, "'mut'"),
            Token::Mod => write!(f, "'mod'"),
            Token::Use => write!(f, "'use'"),
            Token::TypeOpaque => write!(f, "'opaque'"),
            Token::Never => write!(f, "'never'"),
            Token::TypeS8 => write!(f, "'s8'"),
            Token::TypeS16 => write!(f, "'s16'"),
            Token::TypeS32 => write!(f, "'s32'"),
            Token::TypeS64 => write!(f, "'s64'"),
            Token::TypeU8 => write!(f, "'u8'"),
            Token::TypeU16 => write!(f, "'u16'"),
            Token::TypeU32 => write!(f, "'u32'"),
            Token::TypeU64 => write!(f, "'u64'"),
            Token::TypeUSize => write!(f, "'usize'"),
            Token::TypeSSize => write!(f, "'ssize'"),
            Token::Newline => write!(f, "newline"),
            Token::Eof => write!(f, "end of file"),
        }
    }
}

pub struct Lexer {
    chars: Vec<char>,
    locations: Vec<(usize, usize)>,
    position: usize,
    file_path: String,
}

impl Lexer {
    pub fn new(source: String) -> Self {
        Self::new_with_file(source, "<input>")
    }

    pub fn new_with_file(source: String, file_path: impl Into<String>) -> Self {
        let chars: Vec<char> = source.chars().collect();
        let mut line = 1;
        let mut col = 1;
        let mut locations = Vec::with_capacity(chars.len() + 1);
        for character in &chars {
            locations.push((line, col));
            if *character == '\n' {
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
        }
        locations.push((line, col));
        Self {
            chars,
            locations,
            position: 0,
            file_path: file_path.into(),
        }
    }

    pub fn tokenize(self) -> Result<Vec<Token>, String> {
        self.tokenize_with_spans().map(|(tokens, _)| tokens)
    }

    pub fn tokenize_with_spans(mut self) -> Result<(Vec<Token>, Vec<Span>), String> {
        let file_path = self.file_path.clone();
        self.tokenize_inner()
            .map_err(|message| format_error(&self.span_at(self.position), &message))
            .map(|(tokens, spans)| {
                debug_assert!(spans.iter().all(|span| span.file == file_path));
                (tokens, spans)
            })
    }

    fn tokenize_inner(&mut self) -> Result<(Vec<Token>, Vec<Span>), String> {
        let mut tokens = Vec::new();
        let mut spans = Vec::new();

        while self.position < self.chars.len() {
            let token_start = self.position;
            let character = self.chars[self.position];

            match character {
                ' ' | '\t' | '\r' => {
                    self.position += 1;
                }
                '\n' => {
                    self.position += 1;
                    tokens.push(Token::Newline);
                }
                '@' => {
                    self.position += 1;
                    tokens.push(Token::At);
                }
                '{' => {
                    self.position += 1;
                    tokens.push(Token::LBrace);
                }
                '}' => {
                    self.position += 1;
                    tokens.push(Token::RBrace);
                }
                '0'..='9' => {
                    tokens.push(self.lex_integer()?);
                }
                'a'..='z' | 'A'..='Z' | '_' => {
                    tokens.push(self.lex_identifier());
                }
                '"' => {
                    tokens.push(self.lex_string()?);
                }
                '+' => {
                    if self.peek_char(1) == Some('=') {
                        self.position += 2;
                        tokens.push(Token::PlusEqual);
                    } else {
                        self.position += 1;
                        tokens.push(Token::Plus);
                    }
                }
                '-' => {
                    if self.peek_char(1) == Some('>') {
                        self.position += 2;
                        tokens.push(Token::Arrow);
                    } else if self.peek_char(1) == Some('=') {
                        self.position += 2;
                        tokens.push(Token::MinusEqual);
                    } else if matches!(self.peek_char(1), Some('0'..='9'))
                        && !tokens.last().map_or(false, |tok| {
                            matches!(
                                tok,
                                Token::Identifier(_)
                                    | Token::Integer(_)
                                    | Token::String(_)
                                    | Token::Symbol(_)
                                    | Token::RParen
                                    | Token::RBracket
                                    | Token::RBrace
                                    | Token::Star
                            )
                        })
                    {
                        tokens.push(self.lex_integer()?);
                    } else {
                        self.position += 1;
                        tokens.push(Token::Minus);
                    }
                }
                '*' => {
                    if self.peek_char(1) == Some('=') {
                        self.position += 2;
                        tokens.push(Token::StarEqual);
                    } else {
                        self.position += 1;
                        tokens.push(Token::Star);
                    }
                }
                '/' => {
                    if self.peek_char(1) == Some('=') {
                        self.position += 2;
                        tokens.push(Token::SlashEqual);
                    } else {
                        self.position += 1;
                        tokens.push(Token::Slash);
                    }
                }
                '%' => {
                    self.position += 1;
                    tokens.push(Token::Percent);
                }
                '&' => {
                    self.position += 1;
                    tokens.push(Token::Ampersand);
                }
                '^' => {
                    self.position += 1;
                    tokens.push(Token::Caret);
                }
                '#' => {
                    self.skip_comment(&mut tokens);
                }
                '.' => {
                    if self.peek_char(1) == Some('.') && self.peek_char(2) == Some('.') {
                        self.position += 3;
                        tokens.push(Token::DotDotDot);
                    } else if self.peek_char(1) == Some('.') {
                        self.position += 2;
                        tokens.push(Token::DotDot);
                    } else {
                        self.position += 1;
                        tokens.push(Token::Dot);
                    }
                }
                '|' => {
                    self.position += 1;
                    tokens.push(Token::Pipe);
                }
                '=' => {
                    if self.peek_char(1) == Some('>') {
                        self.position += 2;
                        tokens.push(Token::FatArrow);
                    } else {
                        self.position += 1;
                        tokens.push(Token::Equal);
                    }
                }
                '!' => {
                    if self.peek_char(1) == Some('=') {
                        self.position += 2;
                        tokens.push(Token::NotEqual);
                    } else {
                        self.position += 1;
                        tokens.push(Token::Bang);
                    }
                }
                '<' => {
                    if self.peek_char(1) == Some('=') {
                        self.position += 2;
                        tokens.push(Token::LessEqual);
                    } else {
                        self.position += 1;
                        tokens.push(Token::Less);
                    }
                }
                '>' => {
                    if self.peek_char(1) == Some('=') {
                        self.position += 2;
                        tokens.push(Token::GreaterEqual);
                    } else {
                        self.position += 1;
                        tokens.push(Token::Greater);
                    }
                }
                ':' => {
                    if self.peek_char(1) == Some(':') {
                        self.position += 2;
                        tokens.push(Token::ColonColon);
                    } else if self.peek_char(1) == Some('=') {
                        self.position += 2;
                        tokens.push(Token::ColonEqual);
                    } else {
                        let is_atom = if let Some(c) = self.peek_char(1) {
                            if c.is_alphabetic() || c == '_' {
                                let prev_is_identifier = tokens.last().map_or(false, |tok| {
                                    if tokens.len() >= 2 && matches!(tokens[tokens.len() - 2], Token::At) {
                                        return false;
                                    }
                                    matches!(
                                        tok,
                                        Token::Identifier(_)
                                            | Token::RParen
                                            | Token::RBracket
                                    )
                                });
                                !prev_is_identifier
                            } else {
                                false
                            }
                        } else {
                            false
                        };

                        if is_atom {
                            tokens.push(self.lex_atom()?);
                        } else {
                            self.position += 1;
                            tokens.push(Token::Colon);
                        }
                    }
                }
                ',' => {
                    self.position += 1;
                    tokens.push(Token::Comma);
                }
                '(' => {
                    self.position += 1;
                    tokens.push(Token::LParen);
                }
                ')' => {
                    self.position += 1;
                    tokens.push(Token::RParen);
                }
                '[' => {
                    self.position += 1;
                    tokens.push(Token::LBracket);
                }
                ']' => {
                    self.position += 1;
                    tokens.push(Token::RBracket);
                }
                other => {
                    return Err(format!(
                        "unexpected character '{}' at position {}",
                        other, self.position
                    ));
                }
            }

            while spans.len() < tokens.len() {
                spans.push(self.span_at(token_start));
            }
        }

        spans.push(self.span_at(self.position));
        tokens.push(Token::Eof);
        Ok((tokens, spans))
    }

    fn span_at(&self, position: usize) -> Span {
        let (line, col) = self.locations[position.min(self.locations.len() - 1)];
        Span {
            file: self.file_path.clone(),
            line,
            col,
        }
    }

    fn skip_comment(&mut self, tokens: &mut Vec<Token>) {
        debug_assert_eq!(self.chars[self.position], '#');
        self.position += 1;

        while self.position < self.chars.len() {
            match self.chars[self.position] {
                '\n' => {
                    self.position += 1;
                    tokens.push(Token::Newline);
                    return;
                }
                '#' => {
                    self.position += 1;
                    return;
                }
                _ => {
                    self.position += 1;
                }
            }
        }
    }

    fn lex_integer(&mut self) -> Result<Token, String> {
        let start = self.position;
        if self.chars[self.position] == '-' {
            self.position += 1;
        }

        while self.position < self.chars.len() {
            match self.chars[self.position] {
                '0'..='9' => self.position += 1,
                _ => break,
            }
        }

        let text: String = self.chars[start..self.position].iter().collect();

        let value = text
            .parse::<i64>()
            .map_err(|_| format!("invalid integer '{}'", text))?;

        Ok(Token::Integer(value))
    }

    fn lex_atom(&mut self) -> Result<Token, String> {
        debug_assert_eq!(self.chars[self.position], ':');
        self.position += 1;

        let start = self.position;
        while self.position < self.chars.len() {
            match self.chars[self.position] {
                'a'..='z' | 'A'..='Z' | '0'..='9' | '_' => {
                    self.position += 1;
                }
                _ => break,
            }
        }

        let name: String = self.chars[start..self.position].iter().collect();
        if name.is_empty() {
            return Err("symbol identifier cannot be empty".to_string());
        }
        if !is_snake_case(&name) {
            return Err(format!("atom name ':{}' must be snake_case", name));
        }

        Ok(Token::Symbol(name))
    }

    fn lex_identifier(&mut self) -> Token {
        let start = self.position;

        while self.position < self.chars.len() {
            match self.chars[self.position] {
                'a'..='z' | 'A'..='Z' | '0'..='9' | '_' => {
                    self.position += 1;
                }
                _ => break,
            }
        }

        let text: String = self.chars[start..self.position].iter().collect();

        match text.as_str() {
            "pub" => Token::Pub,
            "const" => Token::Const,
            "type" => Token::TypeKeyword,
            "func" => Token::Func,
            "use" => Token::Use,
            "from" => Token::From,
            "if" => Token::If,
            "else" => Token::Else,
            "match" => Token::Match,
            "using" => Token::Using,
            "in" => Token::In,
            "defer" => Token::Defer,
            "return" => Token::Return,
            "yield" => Token::Yield,
            "break" => Token::Break,
            "continue" => Token::Continue,
            "as" => Token::As,
            "s8" => Token::TypeS8,
            "s16" => Token::TypeS16,
            "s32" => Token::TypeS32,
            "s64" => Token::TypeS64,
            "u8" => Token::TypeU8,
            "u16" => Token::TypeU16,
            "u32" => Token::TypeU32,
            "u64" => Token::TypeU64,
            "usize" => Token::TypeUSize,
            "ssize" => Token::TypeSSize,
            "repeat" => Token::Repeat,
            "while" => Token::While,
            "until" => Token::Until,
            "for" => Token::For,
            "mut" => Token::Mut,
            "mod" => Token::Mod,
            "opaque" => Token::TypeOpaque,
            "never" => Token::Never,
            _ => Token::Identifier(text),
        }
    }

    fn lex_string(&mut self) -> Result<Token, String> {
        self.position += 1;

        let mut bytes = Vec::new();

        while self.position < self.chars.len() {
            let character = self.chars[self.position];

            match character {
                '"' => {
                    self.position += 1;
                    return Ok(Token::String(bytes));
                }
                '\\' => {
                    self.position += 1;

                    if self.position >= self.chars.len() {
                        return Err("unterminated string escape".to_string());
                    }

                    let escaped = self.chars[self.position];

                    match escaped {
                        '0' => {
                            bytes.push(0);
                            self.position += 1;
                        }
                        'n' => {
                            bytes.push(b'\n');
                            self.position += 1;
                        }
                        'r' => {
                            bytes.push(b'\r');
                            self.position += 1;
                        }
                        't' => {
                            bytes.push(b'\t');
                            self.position += 1;
                        }
                        '\\' => {
                            bytes.push(b'\\');
                            self.position += 1;
                        }
                        '"' => {
                            bytes.push(b'"');
                            self.position += 1;
                        }
                        'u' => {
                            self.position += 1;
                            if self.position >= self.chars.len() || self.chars[self.position] != '{' {
                                return Err("expected '{' after '\\u'".to_string());
                            }
                            self.position += 1;

                            let start = self.position;
                            while self.position < self.chars.len()
                                && self.chars[self.position] != '}'
                                && self.chars[self.position] != '"'
                                && self.chars[self.position] != '\n'
                            {
                                self.position += 1;
                            }

                            if self.position >= self.chars.len() || self.chars[self.position] != '}' {
                                return Err("unterminated unicode escape sequence, expected '}'".to_string());
                            }

                            let hex_str: String = self.chars[start..self.position].iter().collect();
                            self.position += 1; // consume '}'

                            if hex_str.is_empty() {
                                return Err("empty unicode escape sequence '\\u{}'".to_string());
                            }
                            if hex_str.len() > 6 {
                                return Err(format!("unicode escape sequence too long: '\\u{{{}}}'", hex_str));
                            }

                            let code_point = u32::from_str_radix(&hex_str, 16)
                                .map_err(|_| format!("invalid hex in unicode escape sequence: '\\u{{{}}}'", hex_str))?;

                            let ch = char::from_u32(code_point)
                                .ok_or_else(|| format!("invalid unicode code point: '\\u{{{}}}'", hex_str))?;

                            let mut buf = [0u8; 4];
                            let encoded = ch.encode_utf8(&mut buf);
                            bytes.extend_from_slice(encoded.as_bytes());
                        }
                        other => {
                            return Err(format!("unknown string escape '\\{}'", other));
                        }
                    }
                }
                '\n' => {
                    return Err("unterminated string literal".to_string());
                }
                other => {
                    let mut buf = [0u8; 4];
                    let encoded = other.encode_utf8(&mut buf);
                    bytes.extend_from_slice(encoded.as_bytes());
                    self.position += 1;
                }
            }
        }

        Err("unterminated string literal".to_string())
    }

    fn peek_char(&self, offset: usize) -> Option<char> {
        self.chars.get(self.position + offset).copied()
    }
}
