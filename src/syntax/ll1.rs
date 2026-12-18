use std::sync::LazyLock;

use super::lexer::Token;

/// Terminal symbols for the LL(1) parse table (1-to-1 with `Token` variants).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Terminal {
    Identifier = 0,
    Integer,
    String,
    Symbol,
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
    PlusEqual,
    MinusEqual,
    StarEqual,
    SlashEqual,
    Equal,
    EqualEqual,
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
    Pipe,
    At,
    Bang,
    DotDotDot,
    FatArrow,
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
    Or,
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

impl Terminal {
    pub const COUNT: usize = Terminal::Eof as usize + 1;

    pub fn from_token(token: &Token) -> Self {
        match token {
            Token::Identifier(_) => Terminal::Identifier,
            Token::Integer(_) => Terminal::Integer,
            Token::String(_) => Terminal::String,
            Token::Symbol(_) => Terminal::Symbol,
            Token::LParen => Terminal::LParen,
            Token::RParen => Terminal::RParen,
            Token::LBracket => Terminal::LBracket,
            Token::RBracket => Terminal::RBracket,
            Token::LBrace => Terminal::LBrace,
            Token::RBrace => Terminal::RBrace,
            Token::Comma => Terminal::Comma,
            Token::Dot => Terminal::Dot,
            Token::Colon => Terminal::Colon,
            Token::ColonColon => Terminal::ColonColon,
            Token::PlusEqual => Terminal::PlusEqual,
            Token::MinusEqual => Terminal::MinusEqual,
            Token::StarEqual => Terminal::StarEqual,
            Token::SlashEqual => Terminal::SlashEqual,
            Token::Equal => Terminal::Equal,
            Token::EqualEqual => Terminal::EqualEqual,
            Token::NotEqual => Terminal::NotEqual,
            Token::Less => Terminal::Less,
            Token::LessEqual => Terminal::LessEqual,
            Token::Greater => Terminal::Greater,
            Token::GreaterEqual => Terminal::GreaterEqual,
            Token::Plus => Terminal::Plus,
            Token::Minus => Terminal::Minus,
            Token::Star => Terminal::Star,
            Token::Slash => Terminal::Slash,
            Token::Percent => Terminal::Percent,
            Token::Ampersand => Terminal::Ampersand,
            Token::Pipe => Terminal::Pipe,
            Token::At => Terminal::At,
            Token::Bang => Terminal::Bang,
            Token::DotDotDot => Terminal::DotDotDot,
            Token::FatArrow => Terminal::FatArrow,
            Token::Pub => Terminal::Pub,
            Token::Func => Terminal::Func,
            Token::TypeKeyword => Terminal::TypeKeyword,
            Token::Const => Terminal::Const,
            Token::From => Terminal::From,
            Token::If => Terminal::If,
            Token::Else => Terminal::Else,
            Token::Match => Terminal::Match,
            Token::Using => Terminal::Using,
            Token::In => Terminal::In,
            Token::Defer => Terminal::Defer,
            Token::Return => Terminal::Return,
            Token::Yield => Terminal::Yield,
            Token::Break => Terminal::Break,
            Token::Continue => Terminal::Continue,
            Token::As => Terminal::As,
            Token::Or => Terminal::Or,
            Token::Repeat => Terminal::Repeat,
            Token::While => Terminal::While,
            Token::Until => Terminal::Until,
            Token::For => Terminal::For,
            Token::Mut => Terminal::Mut,
            Token::Mod => Terminal::Mod,
            Token::Use => Terminal::Use,
            Token::TypeOpaque => Terminal::TypeOpaque,
            Token::Never => Terminal::Never,
            Token::TypeS8 => Terminal::TypeS8,
            Token::TypeS16 => Terminal::TypeS16,
            Token::TypeS32 => Terminal::TypeS32,
            Token::TypeS64 => Terminal::TypeS64,
            Token::TypeU8 => Terminal::TypeU8,
            Token::TypeU16 => Terminal::TypeU16,
            Token::TypeU32 => Terminal::TypeU32,
            Token::TypeU64 => Terminal::TypeU64,
            Token::TypeUSize => Terminal::TypeUSize,
            Token::TypeSSize => Terminal::TypeSSize,
            Token::Newline => Terminal::Newline,
            Token::Eof => Terminal::Eof,
        }
    }

    pub const ALL: &'static [Terminal] = &[
        Terminal::Identifier,
        Terminal::Integer,
        Terminal::String,
        Terminal::Symbol,
        Terminal::LParen,
        Terminal::RParen,
        Terminal::LBracket,
        Terminal::RBracket,
        Terminal::LBrace,
        Terminal::RBrace,
        Terminal::Comma,
        Terminal::Dot,
        Terminal::Colon,
        Terminal::ColonColon,
        Terminal::PlusEqual,
        Terminal::MinusEqual,
        Terminal::StarEqual,
        Terminal::SlashEqual,
        Terminal::Equal,
        Terminal::EqualEqual,
        Terminal::NotEqual,
        Terminal::Less,
        Terminal::LessEqual,
        Terminal::Greater,
        Terminal::GreaterEqual,
        Terminal::Plus,
        Terminal::Minus,
        Terminal::Star,
        Terminal::Slash,
        Terminal::Percent,
        Terminal::Ampersand,
        Terminal::Pipe,
        Terminal::At,
        Terminal::Bang,
        Terminal::DotDotDot,
        Terminal::FatArrow,
        Terminal::Pub,
        Terminal::Func,
        Terminal::TypeKeyword,
        Terminal::Const,
        Terminal::From,
        Terminal::If,
        Terminal::Else,
        Terminal::Match,
        Terminal::Using,
        Terminal::In,
        Terminal::Defer,
        Terminal::Return,
        Terminal::Yield,
        Terminal::Break,
        Terminal::Continue,
        Terminal::As,
        Terminal::Or,
        Terminal::Repeat,
        Terminal::While,
        Terminal::Until,
        Terminal::For,
        Terminal::Mut,
        Terminal::Mod,
        Terminal::Use,
        Terminal::TypeOpaque,
        Terminal::Never,
        Terminal::TypeS8,
        Terminal::TypeS16,
        Terminal::TypeS32,
        Terminal::TypeS64,
        Terminal::TypeU8,
        Terminal::TypeU16,
        Terminal::TypeU32,
        Terminal::TypeU64,
        Terminal::TypeUSize,
        Terminal::TypeSSize,
        Terminal::Newline,
        Terminal::Eof,
    ];
}

/// Grammar nonterminals for the LL(1) table-driven parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum NonTerminal {
    Program = 0,
    TopDeclList,
    PubExportList,
    TopDecl,
    TopDeclKind,
    ModDecl,
    UseDecl,
    TypeDecl,
    ConstDecl,
    FunDecl,
    BlockBody,
    Expr,
    AssignExpr,
    AssignTail,
    InfixExpr,
    InfixTail,
    UnaryExpr,
    PostfixList,
    PostfixOp,
    PrimaryExpr,
    DotPrimaryTail,
    IdentPrimaryTail,
    Type,
    TypeUnionTail,
    SingleType,
    TypePtrTail,
}

impl NonTerminal {
    pub const COUNT: usize = NonTerminal::TypePtrTail as usize + 1;
}

/// Semantic actions executed by the LL(1) stack machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    SkipNewlines,
    ConsumeOptionalNewline,
    // Top-level declarations
    MarkDeclStart,
    MarkPub(bool),
    PushPubExport,
    ParseModDecl,
    ParseUseDecl,
    ParseTypeDecl,
    ParseConstDecl,
    ParseFunDecl,
    // Block
    ParseBlockBody,
    // Expressions
    InitInfixState,
    PopInfixState,
    SkipNewlinesIfInfixOp,
    CheckAssignTargetSnakeCase,
    BuildAssign,
    BuildCompoundAssign(CompoundOp),
    CombineInfix(InfixKind),
    // Postfix
    ParseCallSuffix,
    ParseBracketSuffix,
    ParseDotSuffix,
    BuildCast,
    // Primaries
    PushInt,
    PushString,
    BuildSpread,
    PushSymbol,
    PushCapturedIdent,
    ParseParenExpr,
    ParseArrayLiteral,
    ParseBlockExpr,
    ParseIfExpr,
    ParseMatchExpr,
    ParseMutExpr,
    BuildDefer,
    BuildReturn,
    ParseYieldExpr,
    PushBreak,
    PushContinue,
    ParseRepeatExpr,
    ParseWhileExpr,
    ParseUntilExpr,
    ParseForExpr,
    // Dot primary tails
    ParseStructLiteral,
    ParseTupleLiteral,
    PushDotSymbol,
    // Identifier primary tails
    CaptureIdent,
    ParseIntrinsic,
    ParseQualifiedIdent,
    PushPlainIdent,
    // Types
    InitUnionType,
    SkipNewlinesIfOr,
    UnionPushType,
    FinishUnionType,
    ParseNeverType,
    ParseIdentOrGenericType,
    ParseDotSymbolType,
    ParseSymbolType,
    ParsePrimType,
    ParseArrayType,
    ParseParenOrTupleType,
    ParseStructType,
    ParseFuncType,
    WrapPtrType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompoundOp {
    Add,
    Sub,
    Mul,
    Div,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InfixKind {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Neq,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrammarSymbol {
    Term(Terminal),
    NonTerm(NonTerminal),
    Action(Action),
}

use Action as A;
use GrammarSymbol::{Action as Act, NonTerm as NT, Term as T};
use NonTerminal as N;
use Terminal as K;

#[derive(Debug, Clone, Copy)]
pub struct Production {
    pub lhs: NonTerminal,
    pub rhs: &'static [GrammarSymbol],
}

pub struct LL1Table {
    pub productions: Vec<Production>,
    table: [[Option<u16>; Terminal::COUNT]; NonTerminal::COUNT],
}

impl LL1Table {
    pub fn lookup(&self, nt: NonTerminal, term: Terminal) -> Option<u16> {
        self.table[nt as usize][term as usize]
    }

    pub fn production(&self, id: u16) -> &Production {
        &self.productions[id as usize]
    }

    fn build() -> Self {
        let mut productions = Vec::new();
        let mut table = [[None; Terminal::COUNT]; NonTerminal::COUNT];

        let mut add = |lhs: NonTerminal, lookaheads: &[Terminal], rhs: &'static [GrammarSymbol]| {
            let id = productions.len() as u16;
            productions.push(Production { lhs, rhs });
            for &term in lookaheads {
                if let Some(existing) = table[lhs as usize][term as usize] {
                    panic!(
                        "LL(1) table conflict for ({:?}, {:?}): productions {} and {}",
                        lhs, term, existing, id
                    );
                }
                table[lhs as usize][term as usize] = Some(id);
            }
        };

        // Program & Top-level
        add(
            N::Program,
            Terminal::ALL,
            &[Act(A::SkipNewlines), NT(N::TopDeclList)],
        );
        add(N::TopDeclList, &[K::Eof], &[]);
        add(
            N::TopDeclList,
            &[K::Pub, K::Mod, K::Use, K::TypeKeyword, K::Const, K::Func],
            &[NT(N::TopDecl), Act(A::SkipNewlines), NT(N::TopDeclList)],
        );

        add(
            N::TopDecl,
            &[K::Pub],
            &[
                Act(A::MarkDeclStart),
                T(K::Pub),
                Act(A::SkipNewlines),
                T(K::LBrace),
                Act(A::SkipNewlines),
                NT(N::PubExportList),
                T(K::RBrace),
            ],
        );
        add(N::PubExportList, &[K::RBrace], &[]);
        add(
            N::PubExportList,
            &[K::Comma],
            &[T(K::Comma), Act(A::SkipNewlines), NT(N::PubExportList)],
        );
        add(
            N::PubExportList,
            &[K::Use],
            &[
                Act(A::MarkDeclStart),
                Act(A::MarkPub(true)),
                NT(N::UseDecl),
                Act(A::MarkPub(false)),
                Act(A::SkipNewlines),
                NT(N::PubExportList),
            ],
        );
        add(
            N::PubExportList,
            &[K::Identifier],
            &[
                Act(A::PushPubExport),
                Act(A::SkipNewlines),
                NT(N::PubExportList),
            ],
        );
        add(
            N::TopDecl,
            &[K::Mod, K::Use, K::TypeKeyword, K::Const, K::Func],
            &[Act(A::MarkDeclStart), Act(A::MarkPub(false)), NT(N::TopDeclKind)],
        );

        add(N::TopDeclKind, &[K::Mod], &[NT(N::ModDecl)]);
        add(N::TopDeclKind, &[K::Use], &[NT(N::UseDecl)]);
        add(N::TopDeclKind, &[K::TypeKeyword], &[NT(N::TypeDecl)]);
        add(N::TopDeclKind, &[K::Const], &[NT(N::ConstDecl)]);
        add(N::TopDeclKind, &[K::Func], &[NT(N::FunDecl)]);

        add(N::ModDecl, &[K::Mod], &[Act(A::ParseModDecl)]);
        add(N::UseDecl, &[K::Use], &[Act(A::ParseUseDecl)]);
        add(N::TypeDecl, &[K::TypeKeyword], &[Act(A::ParseTypeDecl)]);
        add(N::ConstDecl, &[K::Const], &[Act(A::ParseConstDecl)]);
        add(N::FunDecl, &[K::Func], &[Act(A::ParseFunDecl)]);

        // BlockBody
        add(N::BlockBody, Terminal::ALL, &[Act(A::ParseBlockBody)]);

        // Expressions
        add(N::Expr, Terminal::ALL, &[NT(N::AssignExpr)]);
        add(N::AssignExpr, Terminal::ALL, &[NT(N::InfixExpr), NT(N::AssignTail)]);

        // AssignTail: '=', '+=', '-=', '*=', '/=' or epsilon on any other token
        add(
            N::AssignTail,
            &[K::Equal],
            &[
                Act(A::CheckAssignTargetSnakeCase),
                T(K::Equal),
                Act(A::SkipNewlines),
                NT(N::AssignExpr),
                Act(A::BuildAssign),
            ],
        );
        add(
            N::AssignTail,
            &[K::PlusEqual],
            &[
                T(K::PlusEqual),
                Act(A::SkipNewlines),
                NT(N::AssignExpr),
                Act(A::BuildCompoundAssign(CompoundOp::Add)),
            ],
        );
        add(
            N::AssignTail,
            &[K::MinusEqual],
            &[
                T(K::MinusEqual),
                Act(A::SkipNewlines),
                NT(N::AssignExpr),
                Act(A::BuildCompoundAssign(CompoundOp::Sub)),
            ],
        );
        add(
            N::AssignTail,
            &[K::StarEqual],
            &[
                T(K::StarEqual),
                Act(A::SkipNewlines),
                NT(N::AssignExpr),
                Act(A::BuildCompoundAssign(CompoundOp::Mul)),
            ],
        );
        add(
            N::AssignTail,
            &[K::SlashEqual],
            &[
                T(K::SlashEqual),
                Act(A::SkipNewlines),
                NT(N::AssignExpr),
                Act(A::BuildCompoundAssign(CompoundOp::Div)),
            ],
        );
        // All other tokens follow AssignTail (epsilon)
        let assign_follow: Vec<Terminal> = Terminal::ALL
            .iter()
            .copied()
            .filter(|t| {
                !matches!(
                    t,
                    K::Equal
                        | K::PlusEqual
                        | K::MinusEqual
                        | K::StarEqual
                        | K::SlashEqual
                )
            })
            .collect();
        add(N::AssignTail, &assign_follow, &[]);

        // InfixExpr & InfixTail
        add(
            N::InfixExpr,
            Terminal::ALL,
            &[
                Act(A::InitInfixState),
                NT(N::UnaryExpr),
                Act(A::SkipNewlinesIfInfixOp),
                NT(N::InfixTail),
                Act(A::PopInfixState),
            ],
        );
        add(
            N::InfixTail,
            &[K::Plus],
            &[
                T(K::Plus),
                Act(A::SkipNewlines),
                NT(N::UnaryExpr),
                Act(A::CombineInfix(InfixKind::Add)),
                Act(A::SkipNewlinesIfInfixOp),
                NT(N::InfixTail),
            ],
        );
        add(
            N::InfixTail,
            &[K::Minus],
            &[
                T(K::Minus),
                Act(A::SkipNewlines),
                NT(N::UnaryExpr),
                Act(A::CombineInfix(InfixKind::Sub)),
                Act(A::SkipNewlinesIfInfixOp),
                NT(N::InfixTail),
            ],
        );
        add(
            N::InfixTail,
            &[K::Star],
            &[
                T(K::Star),
                Act(A::SkipNewlines),
                NT(N::UnaryExpr),
                Act(A::CombineInfix(InfixKind::Mul)),
                Act(A::SkipNewlinesIfInfixOp),
                NT(N::InfixTail),
            ],
        );
        add(
            N::InfixTail,
            &[K::Slash],
            &[
                T(K::Slash),
                Act(A::SkipNewlines),
                NT(N::UnaryExpr),
                Act(A::CombineInfix(InfixKind::Div)),
                Act(A::SkipNewlinesIfInfixOp),
                NT(N::InfixTail),
            ],
        );
        add(
            N::InfixTail,
            &[K::Percent],
            &[
                T(K::Percent),
                Act(A::SkipNewlines),
                NT(N::UnaryExpr),
                Act(A::CombineInfix(InfixKind::Mod)),
                Act(A::SkipNewlinesIfInfixOp),
                NT(N::InfixTail),
            ],
        );
        add(
            N::InfixTail,
            &[K::EqualEqual],
            &[
                T(K::EqualEqual),
                Act(A::SkipNewlines),
                NT(N::UnaryExpr),
                Act(A::CombineInfix(InfixKind::Eq)),
                Act(A::SkipNewlinesIfInfixOp),
                NT(N::InfixTail),
            ],
        );
        add(
            N::InfixTail,
            &[K::NotEqual],
            &[
                T(K::NotEqual),
                Act(A::SkipNewlines),
                NT(N::UnaryExpr),
                Act(A::CombineInfix(InfixKind::Neq)),
                Act(A::SkipNewlinesIfInfixOp),
                NT(N::InfixTail),
            ],
        );
        add(
            N::InfixTail,
            &[K::Less],
            &[
                T(K::Less),
                Act(A::SkipNewlines),
                NT(N::UnaryExpr),
                Act(A::CombineInfix(InfixKind::Lt)),
                Act(A::SkipNewlinesIfInfixOp),
                NT(N::InfixTail),
            ],
        );
        add(
            N::InfixTail,
            &[K::LessEqual],
            &[
                T(K::LessEqual),
                Act(A::SkipNewlines),
                NT(N::UnaryExpr),
                Act(A::CombineInfix(InfixKind::Le)),
                Act(A::SkipNewlinesIfInfixOp),
                NT(N::InfixTail),
            ],
        );
        add(
            N::InfixTail,
            &[K::Greater],
            &[
                T(K::Greater),
                Act(A::SkipNewlines),
                NT(N::UnaryExpr),
                Act(A::CombineInfix(InfixKind::Gt)),
                Act(A::SkipNewlinesIfInfixOp),
                NT(N::InfixTail),
            ],
        );
        add(
            N::InfixTail,
            &[K::GreaterEqual],
            &[
                T(K::GreaterEqual),
                Act(A::SkipNewlines),
                NT(N::UnaryExpr),
                Act(A::CombineInfix(InfixKind::Ge)),
                Act(A::SkipNewlinesIfInfixOp),
                NT(N::InfixTail),
            ],
        );
        let infix_follow: Vec<Terminal> = Terminal::ALL
            .iter()
            .copied()
            .filter(|t| {
                !matches!(
                    t,
                    K::Plus
                        | K::Minus
                        | K::Star
                        | K::Slash
                        | K::Percent
                        | K::EqualEqual
                        | K::NotEqual
                        | K::Less
                        | K::LessEqual
                        | K::Greater
                        | K::GreaterEqual
                )
            })
            .collect();
        add(N::InfixTail, &infix_follow, &[]);

        // UnaryExpr & PostfixList
        add(N::UnaryExpr, Terminal::ALL, &[NT(N::PrimaryExpr), NT(N::PostfixList)]);

        add(N::PostfixList, &[K::LParen, K::LBracket, K::Dot, K::As], &[NT(N::PostfixOp), NT(N::PostfixList)]);
        let postfix_follow: Vec<Terminal> = Terminal::ALL
            .iter()
            .copied()
            .filter(|t| !matches!(t, K::LParen | K::LBracket | K::Dot | K::As))
            .collect();
        add(N::PostfixList, &postfix_follow, &[]);

        add(N::PostfixOp, &[K::LParen], &[Act(A::ParseCallSuffix)]);
        add(N::PostfixOp, &[K::LBracket], &[Act(A::ParseBracketSuffix)]);
        add(N::PostfixOp, &[K::Dot], &[Act(A::ParseDotSuffix)]);
        add(
            N::PostfixOp,
            &[K::As],
            &[T(K::As), Act(A::SkipNewlines), NT(N::Type), Act(A::BuildCast)],
        );

        // PrimaryExpr
        add(N::PrimaryExpr, &[K::Integer], &[Act(A::PushInt)]);
        add(N::PrimaryExpr, &[K::String], &[Act(A::PushString)]);
        add(
            N::PrimaryExpr,
            &[K::DotDotDot],
            &[T(K::DotDotDot), NT(N::UnaryExpr), Act(A::BuildSpread)],
        );
        add(N::PrimaryExpr, &[K::Dot], &[T(K::Dot), Act(A::SkipNewlines), NT(N::DotPrimaryTail)]);
        add(N::PrimaryExpr, &[K::Symbol], &[Act(A::PushSymbol)]);
        add(N::PrimaryExpr, &[K::Identifier], &[Act(A::CaptureIdent), NT(N::IdentPrimaryTail)]);
        add(N::PrimaryExpr, &[K::At], &[Act(A::PushCapturedIdent)]);
        add(N::PrimaryExpr, &[K::LParen], &[Act(A::ParseParenExpr)]);
        add(N::PrimaryExpr, &[K::LBracket], &[Act(A::ParseArrayLiteral)]);
        add(N::PrimaryExpr, &[K::LBrace], &[Act(A::ParseBlockExpr)]);
        add(N::PrimaryExpr, &[K::If], &[Act(A::ParseIfExpr)]);
        add(N::PrimaryExpr, &[K::Match], &[Act(A::ParseMatchExpr)]);
        add(N::PrimaryExpr, &[K::Mut], &[Act(A::ParseMutExpr)]);
        add(
            N::PrimaryExpr,
            &[K::Defer],
            &[T(K::Defer), Act(A::SkipNewlines), NT(N::Expr), Act(A::BuildDefer)],
        );
        add(
            N::PrimaryExpr,
            &[K::Return],
            &[T(K::Return), Act(A::SkipNewlines), NT(N::Expr), Act(A::BuildReturn)],
        );
        add(N::PrimaryExpr, &[K::Yield], &[Act(A::ParseYieldExpr)]);
        add(N::PrimaryExpr, &[K::Break], &[T(K::Break), Act(A::PushBreak)]);
        add(N::PrimaryExpr, &[K::Continue], &[T(K::Continue), Act(A::PushContinue)]);
        add(N::PrimaryExpr, &[K::Repeat], &[Act(A::ParseRepeatExpr)]);
        add(N::PrimaryExpr, &[K::While], &[Act(A::ParseWhileExpr)]);
        add(N::PrimaryExpr, &[K::Until], &[Act(A::ParseUntilExpr)]);
        add(N::PrimaryExpr, &[K::For], &[Act(A::ParseForExpr)]);

        // DotPrimaryTail
        add(N::DotPrimaryTail, &[K::LBrace], &[Act(A::ParseStructLiteral)]);
        add(N::DotPrimaryTail, &[K::LParen], &[Act(A::ParseTupleLiteral)]);
        let dot_sym_terms: Vec<Terminal> = Terminal::ALL
            .iter()
            .copied()
            .filter(|t| !matches!(t, K::LBrace | K::LParen))
            .collect();
        add(N::DotPrimaryTail, &dot_sym_terms, &[Act(A::PushDotSymbol)]);

        // IdentPrimaryTail (dispatched via 1-token lookahead after Identifier)
        add(N::IdentPrimaryTail, &[K::Bang], &[Act(A::ParseIntrinsic)]);
        add(N::IdentPrimaryTail, &[K::ColonColon], &[Act(A::ParseQualifiedIdent)]);
        let ident_plain_follow: Vec<Terminal> = Terminal::ALL
            .iter()
            .copied()
            .filter(|t| !matches!(t, K::Bang | K::ColonColon))
            .collect();
        add(N::IdentPrimaryTail, &ident_plain_follow, &[Act(A::PushPlainIdent)]);

        // Types
        add(
            N::Type,
            Terminal::ALL,
            &[
                Act(A::InitUnionType),
                Act(A::SkipNewlines),
                NT(N::SingleType),
                Act(A::SkipNewlinesIfOr),
                NT(N::TypeUnionTail),
                Act(A::FinishUnionType),
            ],
        );
        add(
            N::TypeUnionTail,
            &[K::Or],
            &[
                T(K::Or),
                Act(A::SkipNewlines),
                NT(N::SingleType),
                Act(A::UnionPushType),
                Act(A::SkipNewlinesIfOr),
                NT(N::TypeUnionTail),
            ],
        );
        let type_union_follow: Vec<Terminal> = Terminal::ALL
            .iter()
            .copied()
            .filter(|t| *t != K::Or)
            .collect();
        add(N::TypeUnionTail, &type_union_follow, &[]);

        add(N::SingleType, &[K::Never], &[Act(A::ParseNeverType), NT(N::TypePtrTail)]);
        add(N::SingleType, &[K::Identifier], &[Act(A::ParseIdentOrGenericType), NT(N::TypePtrTail)]);
        add(N::SingleType, &[K::Dot], &[Act(A::ParseDotSymbolType), NT(N::TypePtrTail)]);
        add(N::SingleType, &[K::Symbol], &[Act(A::ParseSymbolType), NT(N::TypePtrTail)]);
        add(
            N::SingleType,
            &[
                K::TypeS8,
                K::TypeS16,
                K::TypeS32,
                K::TypeS64,
                K::TypeU8,
                K::TypeU16,
                K::TypeU32,
                K::TypeU64,
                K::TypeUSize,
                K::TypeSSize,
                K::TypeOpaque,
            ],
            &[Act(A::ParsePrimType), NT(N::TypePtrTail)],
        );
        add(N::SingleType, &[K::LBracket], &[Act(A::ParseArrayType), NT(N::TypePtrTail)]);
        add(N::SingleType, &[K::LParen], &[Act(A::ParseParenOrTupleType), NT(N::TypePtrTail)]);
        add(N::SingleType, &[K::LBrace], &[Act(A::ParseStructType), NT(N::TypePtrTail)]);
        add(N::SingleType, &[K::Func], &[Act(A::ParseFuncType), NT(N::TypePtrTail)]);

        add(N::TypePtrTail, &[K::Dot], &[Act(A::WrapPtrType)]);
        let type_ptr_follow: Vec<Terminal> = Terminal::ALL
            .iter()
            .copied()
            .filter(|t| *t != K::Dot)
            .collect();
        add(N::TypePtrTail, &type_ptr_follow, &[]);

        LL1Table { productions, table }
    }
}

pub static LL1_TABLE: LazyLock<LL1Table> = LazyLock::new(LL1Table::build);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ll1_table_has_no_conflicts() {
        assert!(!LL1_TABLE.productions.is_empty());
    }
}

