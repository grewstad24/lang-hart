use std::fmt;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Span {
    pub file: String,
    pub line: usize,
    pub col: usize,
}

pub fn format_error(span: &Span, message: &str) -> String {
    let contextual_message = if let Some(stripped) = message.strip_prefix(&format!("{}: error: ", span.file)) {
        stripped
    } else if let Some(stripped) = message.strip_prefix(&format!("in '{}': ", span.file)) {
        stripped
    } else if message.starts_with(&format!("{}:", span.file)) {
        return message.to_string();
    } else {
        message
    };
    format!(
        "{}:{}:{}: error: {}",
        span.file, span.line, span.col, contextual_message
    )
}

pub(super) fn is_pascal_case(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase() && chars.all(|c| c.is_ascii_alphanumeric())
}

pub(super) fn is_snake_case(name: &str) -> bool {
    if name.is_empty() || name.starts_with('_') || name.ends_with('_') || name.contains("__") {
        return false;
    }
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_lowercase()
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

pub(super) fn check_pascal_case(span: &Span, kind: &str, name: &str) -> Result<(), String> {
    if !is_pascal_case(name) {
        return Err(format_error(
            span,
            &format!("{} '{}' must be PascalCase", kind, name),
        ));
    }
    Ok(())
}

pub(super) fn check_snake_case(span: &Span, kind: &str, name: &str) -> Result<(), String> {
    if !is_snake_case(name) {
        return Err(format_error(
            span,
            &format!("{} '{}' must be snake_case", kind, name),
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NamespacePath {
    pub segments: Vec<String>,
}

impl NamespacePath {
    pub fn root() -> Self {
        Self {
            segments: Vec::new(),
        }
    }

    pub fn from_segments(segments: Vec<String>) -> Self {
        Self { segments }
    }

    pub fn is_root(&self) -> bool {
        self.segments.is_empty()
    }

    pub fn last_segment(&self) -> Option<&str> {
        self.segments.last().map(|s| s.as_str())
    }

    pub fn join(&self, name: &str) -> Self {
        let mut segments = self.segments.clone();
        segments.push(name.to_string());
        Self { segments }
    }
}

impl fmt::Display for NamespacePath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.segments.is_empty() {
            write!(f, ".")
        } else {
            for segment in &self.segments {
                write!(f, ".{}", segment)?;
            }
            Ok(())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StructFieldType {
    pub name: String,
    pub ty: Type,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StructFieldInit {
    pub name: Option<String>,
    pub value: Expression,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Type {
    Opaque,
    Never,
    S8,
    S16,
    S32,
    S64,
    U8,
    U16,
    U32,
    U64,
    USize,
    SSize,
    Symbol(String),
    Alias(String),
    Generic {
        name: String,
        type_arguments: Vec<Type>,
    },
    Struct(Vec<StructFieldType>),
    Tuple(Vec<Type>),
    Inferred,
    SelfType,
    Pointer {
        element: Box<Type>,
        is_mut: bool,
    },
    Array {
        element: Box<Type>,
        size: usize,
    },
    Function {
        captured: Vec<Parameter>,
        parameters: Vec<Type>,
        return_type: Box<Type>,
        is_variadic: bool,
    },
    Union(Vec<Type>),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Parameter {
    pub name: String,
    pub ty: Type,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallOverride {
    pub name: String,
    pub value: Expression,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Signature {
    pub captured: Vec<Parameter>,
    pub parameters: Vec<Parameter>,
    pub return_type: Box<Type>,
    pub is_variadic: bool,
}

pub type FunctionSignature = Signature;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum BinaryOperator {
    Add,
    Subtract,
    Multiply,
    Divide,
    Modulo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ComparisonOperator {
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Opaque => write!(f, "opaque"),
            Type::Never => write!(f, "never"),
            Type::S8 => write!(f, "s8"),
            Type::S16 => write!(f, "s16"),
            Type::S32 => write!(f, "s32"),
            Type::S64 => write!(f, "s64"),
            Type::U8 => write!(f, "u8"),
            Type::U16 => write!(f, "u16"),
            Type::U32 => write!(f, "u32"),
            Type::U64 => write!(f, "u64"),
            Type::USize => write!(f, "usize"),
            Type::SSize => write!(f, "ssize"),
            Type::Symbol(name) => write!(f, ":{}", name),
            Type::Alias(name) => {
                if let Some((base, args)) = name.split_once("__") {
                    let arg_list = args.replace("__", ", ");
                    write!(f, "{}[{}]", base, arg_list)
                } else {
                    write!(f, "{}", name)
                }
            }
            Type::Generic { name, type_arguments } => {
                write!(f, "{}[", name)?;
                for (i, arg) in type_arguments.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}", arg)?;
                }
                write!(f, "]")
            }
            Type::Struct(fields) => {
                write!(f, "{{ ")?;
                for (i, field) in fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{} {}", field.name, field.ty)?;
                }
                write!(f, " }}")
            }
            Type::Tuple(elements) => {
                if elements.is_empty() {
                    write!(f, "()")
                } else if elements.len() == 1 {
                    write!(f, "({},)", elements[0])
                } else {
                    write!(f, "(")?;
                    for (i, elem) in elements.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{}", elem)?;
                    }
                    write!(f, ")")
                }
            }
            Type::Inferred => write!(f, "_"),
            Type::SelfType => write!(f, "Self"),
            Type::Pointer { element, is_mut } => {
                if *is_mut {
                    write!(f, "{}.&mut", element)
                } else {
                    write!(f, "{}.&", element)
                }
            }
            Type::Array { element, size } => write!(f, "[{}]{}", size, element),
            Type::Function { captured, parameters, return_type, is_variadic } => {
                write!(f, "fun(")?;
                let mut wrote_any = false;
                for cap in captured {
                    if wrote_any {
                        write!(f, ", ")?;
                    }
                    write!(f, "{} {}", cap.name, cap.ty)?;
                    wrote_any = true;
                }
                for param in parameters {
                    if wrote_any {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}", param)?;
                    wrote_any = true;
                }
                if *is_variadic {
                    if wrote_any {
                        write!(f, ", ")?;
                    }
                    write!(f, "...")?;
                }
                write!(f, ") {}", return_type)
            }
            Type::Union(variants) => {
                for (i, variant) in variants.iter().enumerate() {
                    if i > 0 {
                        write!(f, " or ")?;
                    }
                    write!(f, "{}", variant)?;
                }
                Ok(())
            }
        }
    }
}

impl fmt::Display for Expression {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Expression::Spanned { expression, .. } => write!(f, "{}", expression),
            Expression::Integer(n) => write!(f, "{}", n),
            Expression::String(bytes) => {
                if let Ok(s) = std::str::from_utf8(bytes) {
                    write!(f, "\"{}\"", s)
                } else {
                    write!(f, "\"{}\"", String::from_utf8_lossy(bytes))
                }
            }
            Expression::Symbol(name) => write!(f, ":{}", name),
            Expression::Identifier(name) => write!(f, "{}", name),
            Expression::Array(elements) => {
                write!(f, "[")?;
                for (i, elem) in elements.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}", elem)?;
                }
                write!(f, "]")
            }
            Expression::Spread(expr) => write!(f, "...{}", expr),
            Expression::Struct(fields) => {
                write!(f, ".{{ ")?;
                for (i, field) in fields.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    if let Some(name) = &field.name {
                        write!(f, "{} {}", name, field.value)?;
                    } else {
                        write!(f, "...{}", field.value)?;
                    }
                }
                write!(f, " }}")
            }
            Expression::Tuple(elements) => {
                if elements.is_empty() {
                    write!(f, ".()")
                } else if elements.len() == 1 {
                    write!(f, ".({},)", elements[0])
                } else {
                    write!(f, ".(")?;
                    for (i, elem) in elements.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{}", elem)?;
                    }
                    write!(f, ")")
                }
            }
            Expression::Member { expression, field } => {
                write!(f, "{}.{}", expression, field)
            }
            Expression::Index { expression, index } => {
                write!(f, "{}[{}]", expression, index)
            }
            Expression::AddressOf { expression, is_mut } => {
                if *is_mut {
                    write!(f, "{}.&mut", expression)
                } else {
                    write!(f, "{}.&", expression)
                }
            }
            Expression::Dereference(expression) => {
                write!(f, "{}.*", expression)
            }
            Expression::Cast { expression, ty, .. } => {
                write!(f, "Cast!({})[{}]", expression, ty)
            }
            Expression::CastCall { expression, target, source, is_ufcs } => {
                if *is_ufcs {
                    if let Some(src) = source {
                        write!(f, "{}.Cast!()[{}, {}]", expression, target, src)
                    } else {
                        write!(f, "{}.Cast!()[{}]", expression, target)
                    }
                } else if let Some(src) = source {
                    write!(f, "Cast!({})[{}, {}]", expression, target, src)
                } else {
                    write!(f, "Cast!({})[{}]", expression, target)
                }
            }
            Expression::Call { target, arguments, overrides, .. } => {
                write!(f, "{}(", target)?;
                let mut first = true;
                for ov in overrides {
                    if !first {
                        write!(f, ", ")?;
                    }
                    write!(f, "{} {}", ov.name, ov.value)?;
                    first = false;
                }
                for arg in arguments {
                    if !first {
                        write!(f, ", ")?;
                    }
                    write!(f, "{}", arg)?;
                    first = false;
                }
                write!(f, ")")
            }
            Expression::Binary { left, operator, right } => {
                write!(f, "{} {} {}", left, operator, right)
            }
            Expression::Comparison { left, operator, right } => {
                write!(f, "{} {} {}", left, operator, right)
            }
            Expression::Block(_) => write!(f, "{{ ... }}"),
            Expression::Defer(expr) => write!(f, "defer {}", expr),
            Expression::Discard(expr) => write!(f, "_{}", expr),
            Expression::Return(expr) => write!(f, "return {}", expr),
            Expression::Yield(expr) => write!(f, "yield {}", expr),
            Expression::Break => write!(f, "break"),
            Expression::Continue => write!(f, "continue"),
            Expression::If { .. } => write!(f, "if ..."),
            Expression::Match { target, .. } => write!(f, "match {}", target),
            Expression::Let { name, value } => write!(f, "{} = {}", name, value),
            Expression::Var { name, value, .. } => {
                write!(f, "mut {}", name)?;
                if let Some(v) = value {
                    write!(f, " = {}", v)?;
                }
                Ok(())
            }
            Expression::Assign { target, value } => write!(f, "{} = {}", target, value),
            Expression::Repeat { count, binder, .. } => {
                if let Some(b) = binder {
                    write!(f, "repeat {} using {}", count, b)
                } else {
                    write!(f, "repeat {}", count)
                }
            }
            Expression::RepeatWhile { condition, binder, .. } => {
                if let Some(b) = binder {
                    write!(f, "while {} using {}", condition, b)
                } else {
                    write!(f, "while {}", condition)
                }
            }
            Expression::RepeatUntil { condition, binder, .. } => {
                if let Some(b) = binder {
                    write!(f, "until {} using {}", condition, b)
                } else {
                    write!(f, "until {}", condition)
                }
            }
            Expression::For { iterable, binder, .. } => {
                if let Some(b) = binder {
                    write!(f, "for {} using {}", iterable, b)
                } else {
                    write!(f, "for {}", iterable)
                }
            }
            Expression::LayoutOf(ty) => write!(f, "LayoutOf!()[{}]", ty),
            Expression::TypeInfo(ty) => write!(f, "TypeInfo!()[{}]", ty),
            Expression::AsTypeOf { expression, target } => write!(f, "AsTypeOf!({}, {})", expression, target),
            Expression::Slice(expr) => write!(f, "({} as Slice)", expr),
            Expression::Src { .. } => write!(f, "Src!()"),
            Expression::Function { .. } => write!(f, "fun(...) {{ ... }}"),
        }
    }
}

impl fmt::Display for BinaryOperator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BinaryOperator::Add => write!(f, "+"),
            BinaryOperator::Subtract => write!(f, "-"),
            BinaryOperator::Multiply => write!(f, "*"),
            BinaryOperator::Divide => write!(f, "/"),
            BinaryOperator::Modulo => write!(f, "%"),
        }
    }
}

impl fmt::Display for ComparisonOperator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ComparisonOperator::Equal => write!(f, "="),
            ComparisonOperator::NotEqual => write!(f, "!="),
            ComparisonOperator::Less => write!(f, "<"),
            ComparisonOperator::LessEqual => write!(f, "<="),
            ComparisonOperator::Greater => write!(f, ">"),
            ComparisonOperator::GreaterEqual => write!(f, ">="),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FunctionDecl {
    pub name: String,
    pub params: Vec<Parameter>,
    pub return_type: Type,
    pub body: Expression,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum IfCondition {
    Expression(Expression),
    Else,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IfArm {
    pub condition: IfCondition,
    pub body: Box<Expression>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MatchArm {
    pub variant_type: Option<Type>,
    pub body: Box<Expression>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Expression {
    Spanned {
        expression: Box<Expression>,
        span: Span,
    },

    // Primary Literals & Access
    Integer(i64),
    String(Vec<u8>),
    Symbol(String),
    Identifier(String),
    Array(Vec<Expression>),
    Struct(Vec<StructFieldInit>),
    Spread(Box<Expression>),
    Tuple(Vec<Expression>),
    Member {
        expression: Box<Expression>,
        field: String,
    },
    Index {
        expression: Box<Expression>,
        index: Box<Expression>,
    },
    AddressOf {
        expression: Box<Expression>,
        is_mut: bool,
    },
    Dereference(Box<Expression>),
    Cast {
        expression: Box<Expression>,
        ty: Type,
        #[serde(default)]
        is_explicit: bool,
    },
    CastCall {
        expression: Box<Expression>,
        target: Type,
        source: Option<Type>,
        is_ufcs: bool,
    },
    Call {
        target: Box<Expression>,
        type_arguments: Vec<Type>,
        arguments: Vec<Expression>,
        overrides: Vec<CallOverride>,
    },

    // Operators
    Binary {
        left: Box<Expression>,
        operator: BinaryOperator,
        right: Box<Expression>,
    },
    Comparison {
        left: Box<Expression>,
        operator: ComparisonOperator,
        right: Box<Expression>,
    },

    // Block & Value Control Flow
    Block(Vec<Expression>),
    Defer(Box<Expression>),
    Discard(Box<Expression>),
    Return(Box<Expression>),
    Yield(Box<Expression>),
    Break,
    Continue,
    If {
        arms: Vec<IfArm>,
    },
    Match {
        target: Box<Expression>,
        binding_name: String,
        arms: Vec<MatchArm>,
    },

    // Binding & Mutation Expressions (evaluate to Type::none())
    Let {
        name: String,
        value: Box<Expression>,
    },
    Var {
        name: String,
        ty: Option<Type>,
        value: Option<Box<Expression>>,
    },
    Assign {
        target: Box<Expression>,
        value: Box<Expression>,
    },
    Repeat {
        count: Box<Expression>,
        binder: Option<String>,
        body: Box<Expression>,
    },
    RepeatWhile {
        condition: Box<Expression>,
        binder: Option<String>,
        body: Box<Expression>,
    },
    RepeatUntil {
        condition: Box<Expression>,
        binder: Option<String>,
        body: Box<Expression>,
    },
    For {
        iterable: Box<Expression>,
        binder: Option<String>,
        body: Box<Expression>,
    },
    AsTypeOf {
        expression: Box<Expression>,
        target: Box<Expression>,
    },
    LayoutOf(Type),
    TypeInfo(Type),
    Slice(Box<Expression>),
    Src { line: u64, file: String },
    Function {
        signature: Signature,
        body: Box<Expression>,
    },
}

pub fn is_intrinsic_function(name: &str) -> bool {
    matches!(
        name,
        "Cast!"
            | "AsTypeOf!"
            | "LayoutOf!"
            | "TypeInfo!"
            | "Src!"
    )
}

pub fn unspanned_expression(mut expression: &Expression) -> &Expression {
    while let Expression::Spanned {
        expression: inner, ..
    } = expression
    {
        expression = inner;
    }
    expression
}

pub fn unspanned_expression_mut(mut expression: &mut Expression) -> &mut Expression {
    while let Expression::Spanned {
        expression: inner, ..
    } = expression
    {
        expression = inner;
    }
    expression
}

pub fn block_contains_yield(expr: &Expression) -> bool {
    match unspanned_expression(expr) {
        Expression::Yield(_) => true,
        Expression::Block(_) => false,
        Expression::If { arms } => arms.iter().any(|arm| {
            if let IfCondition::Expression(e) = &arm.condition {
                block_contains_yield(e) || block_contains_yield(&arm.body)
            } else {
                block_contains_yield(&arm.body)
            }
        }),
        Expression::Match { arms, .. } => arms.iter().any(|arm| block_contains_yield(&arm.body)),
        Expression::Repeat { body, .. }
        | Expression::RepeatWhile { body, .. }
        | Expression::RepeatUntil { body, .. }
        | Expression::For { body, .. } => block_contains_yield(body),
        Expression::Discard(e) | Expression::Defer(e) => block_contains_yield(e),
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Definition {
    pub name: String,
    pub signature: Option<Signature>,
    pub const_type: Option<Type>,
    pub value: Expression,
    pub is_polymorphic: bool,
    pub type_parameters: Vec<String>,
    pub is_pub: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExternalFunction {
    pub name: String,
    pub link_name: String,
    pub signature: Signature,
    pub span: Span,
    pub is_pub: bool,
}

pub(super) enum ParsedFn {
    Definition(Definition),
    External(ExternalFunction),
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypeAlias {
    pub name: String,
    pub type_parameters: Vec<String>,
    pub target: Type,
    pub span: Span,
    pub is_pub: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Variable {
    pub name: String,
    pub ty: Type,
    pub initializer: Option<Expression>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceFile {
    pub file_path: String,
    pub extern_functions: Vec<ExternalFunction>,
    pub definitions: Vec<Definition>,
    pub type_aliases: Vec<TypeAlias>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UseDirective {
    pub path: Vec<String>,
    pub is_glob: bool,
    pub is_pub: bool,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LogicalModule {
    pub name: Option<String>,
    pub dir_path: String,
    pub source_files: Vec<SourceFile>,
    pub uses: Vec<UseDirective>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedFile {
    pub module_name: Option<String>,
    pub uses: Vec<UseDirective>,
    pub source_file: SourceFile,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub variables: Vec<Variable>,
    pub extern_functions: Vec<ExternalFunction>,
    pub definitions: Vec<Definition>,
    pub type_aliases: Vec<TypeAlias>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompiledModule {
    pub name: Option<String>,
    pub extern_functions: Vec<ExternalFunction>,
    pub definitions: Vec<Definition>,
    pub type_aliases: Vec<TypeAlias>,
    pub symbol_origins: std::collections::HashMap<String, (Option<String>, String)>,
}

