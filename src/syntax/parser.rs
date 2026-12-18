use super::ast::*;
use super::lexer::Token;
use super::ll1::{Action, CompoundOp, GrammarSymbol, InfixKind, NonTerminal, Terminal, LL1_TABLE};

struct FileParseState {
    file_path: String,
    module_name: Option<String>,
    uses: Vec<UseDirective>,
    extern_functions: Vec<ExternalFunction>,
    definitions: Vec<Definition>,
    type_aliases: Vec<TypeAlias>,
    is_pub: bool,
    decl_span: Span,
    pub_exports: Vec<(String, Span)>,
}

impl Default for FileParseState {
    fn default() -> Self {
        Self::new("")
    }
}

impl FileParseState {
    fn new(file_path: &str) -> Self {
        Self {
            file_path: file_path.to_string(),
            module_name: None,
            uses: Vec::new(),
            extern_functions: Vec::new(),
            definitions: Vec::new(),
            type_aliases: Vec::new(),
            is_pub: false,
            decl_span: Span {
                file: file_path.to_string(),
                line: 1,
                col: 1,
            },
            pub_exports: Vec::new(),
        }
    }
}

struct ParserCheckpoint {
    cursor: usize,
    expr_len: usize,
    type_len: usize,
    union_len: usize,
    infix_len: usize,
    ident_len: usize,
}

pub struct Parser {
    tokens: Vec<Token>,
    spans: Vec<Span>,
    cursor: usize,
    expr_stack: Vec<Expression>,
    type_stack: Vec<Type>,
    union_stack: Vec<Vec<Type>>,
    infix_op_stack: Vec<Option<InfixKind>>,
    ident_stack: Vec<(String, Span)>,
    file_state: FileParseState,
}

impl Parser {
    pub fn new(tokens: Vec<Token>) -> Self {
        let spans = vec![
            Span {
                file: "<input>".to_string(),
                line: 1,
                col: 1,
            };
            tokens.len()
        ];
        Self {
            tokens,
            spans,
            cursor: 0,
            expr_stack: Vec::new(),
            type_stack: Vec::new(),
            union_stack: Vec::new(),
            infix_op_stack: Vec::new(),
            ident_stack: Vec::new(),
            file_state: FileParseState::default(),
        }
    }

    pub fn new_with_spans(tokens: Vec<Token>, spans: Vec<Span>) -> Self {
        debug_assert_eq!(tokens.len(), spans.len());
        Self {
            tokens,
            spans,
            cursor: 0,
            expr_stack: Vec::new(),
            type_stack: Vec::new(),
            union_stack: Vec::new(),
            infix_op_stack: Vec::new(),
            ident_stack: Vec::new(),
            file_state: FileParseState::default(),
        }
    }

    fn checkpoint(&self) -> ParserCheckpoint {
        ParserCheckpoint {
            cursor: self.cursor,
            expr_len: self.expr_stack.len(),
            type_len: self.type_stack.len(),
            union_len: self.union_stack.len(),
            infix_len: self.infix_op_stack.len(),
            ident_len: self.ident_stack.len(),
        }
    }

    fn restore(&mut self, cp: ParserCheckpoint) {
        self.cursor = cp.cursor;
        self.expr_stack.truncate(cp.expr_len);
        self.type_stack.truncate(cp.type_len);
        self.union_stack.truncate(cp.union_len);
        self.infix_op_stack.truncate(cp.infix_len);
        self.ident_stack.truncate(cp.ident_len);
    }

    pub fn current_span(&self) -> &Span {
        self.spans
            .get(self.cursor)
            .or_else(|| self.spans.last())
            .expect("parser requires an EOF token")
    }

    fn peek(&self) -> &Token {
        self.tokens.get(self.cursor).unwrap_or(&Token::Eof)
    }

    fn peek_non_newline(&self) -> &Token {
        let mut idx = self.cursor;
        while idx < self.tokens.len() {
            if self.tokens[idx] != Token::Newline {
                return &self.tokens[idx];
            }
            idx += 1;
        }
        &Token::Eof
    }

    fn advance(&mut self) -> &Token {
        if self.cursor < self.tokens.len() {
            self.cursor += 1;
        }
        self.tokens.get(self.cursor - 1).unwrap_or(&Token::Eof)
    }

    fn is(&self, token: Token) -> bool {
        self.peek() == &token
    }

    fn expect(&mut self, expected: Token) -> Result<(), String> {
        self.skip_newlines();
        let current = self.peek().clone();
        if current == expected {
            self.advance();
            Ok(())
        } else {
            Err(format!("expected {}, found {}", expected, current))
        }
    }

    fn expect_identifier(&mut self) -> Result<String, String> {
        self.skip_newlines();
        match self.peek().clone() {
            Token::Identifier(name) => {
                self.advance();
                Ok(name)
            }
            Token::Mut => {
                self.advance();
                Ok("mut".to_string())
            }
            token => Err(format!("expected identifier, found {}", token)),
        }
    }

    fn expect_field_name(&mut self) -> Result<String, String> {
        self.skip_newlines();
        match self.peek().clone() {
            Token::Identifier(name) => {
                self.advance();
                Ok(name)
            }
            Token::Mut => {
                self.advance();
                Ok("mut".to_string())
            }
            Token::If => {
                self.advance();
                Ok("if".to_string())
            }
            Token::Else => {
                self.advance();
                Ok("else".to_string())
            }
            Token::Match => {
                self.advance();
                Ok("match".to_string())
            }
            Token::Never => {
                self.advance();
                Ok("never".to_string())
            }
            Token::Using => {
                self.advance();
                Ok("using".to_string())
            }
            Token::Defer => {
                self.advance();
                Ok("defer".to_string())
            }
            Token::Return => {
                self.advance();
                Ok("return".to_string())
            }
            Token::Yield => {
                self.advance();
                Ok("yield".to_string())
            }
            Token::Break => {
                self.advance();
                Ok("break".to_string())
            }
            Token::Continue => {
                self.advance();
                Ok("continue".to_string())
            }
            Token::As => {
                self.advance();
                Ok("as".to_string())
            }
            Token::TypeS8 => {
                self.advance();
                Ok("s8".to_string())
            }
            Token::TypeS16 => {
                self.advance();
                Ok("s16".to_string())
            }
            Token::TypeS32 => {
                self.advance();
                Ok("s32".to_string())
            }
            Token::TypeS64 => {
                self.advance();
                Ok("s64".to_string())
            }
            Token::TypeU8 => {
                self.advance();
                Ok("u8".to_string())
            }
            Token::TypeU16 => {
                self.advance();
                Ok("u16".to_string())
            }
            Token::TypeU32 => {
                self.advance();
                Ok("u32".to_string())
            }
            Token::TypeU64 => {
                self.advance();
                Ok("u64".to_string())
            }
            Token::TypeUSize => {
                self.advance();
                Ok("usize".to_string())
            }
            Token::TypeSSize => {
                self.advance();
                Ok("ssize".to_string())
            }
            Token::Repeat => {
                self.advance();
                Ok("repeat".to_string())
            }
            Token::While => {
                self.advance();
                Ok("while".to_string())
            }
            Token::Until => {
                self.advance();
                Ok("until".to_string())
            }
            Token::For => {
                self.advance();
                Ok("for".to_string())
            }
            Token::Mod => {
                self.advance();
                Ok("mod".to_string())
            }
            Token::TypeOpaque => {
                self.advance();
                Ok("opaque".to_string())
            }
            token => Err(format!("expected field name identifier, found {}", token)),
        }
    }

    fn skip_newlines(&mut self) {
        while self.is(Token::Newline) {
            self.advance();
        }
    }

    fn consume_optional_newline(&mut self) {
        if self.is(Token::Newline) {
            self.advance();
        }
    }

    pub fn parse_block(&mut self) -> Result<Expression, String> {
        self.expect(Token::LBrace)?;
        self.skip_newlines();
        self.parse_block_body()
    }

    pub fn parse_block_body(&mut self) -> Result<Expression, String> {
        self.run_ll1(NonTerminal::BlockBody)?;
        self.expr_stack
            .pop()
            .ok_or_else(|| "internal parser error: empty expression stack after block".to_string())
    }

    fn parse_block_body_impl(&mut self) -> Result<Expression, String> {
        let mut expressions = Vec::new();

        while !self.is(Token::RBrace) && !self.is(Token::Eof) {
            let expr = self.parse_expression()?;

            if self.is(Token::RBrace) {
                // No trailing newline before '}' -> automatically return
                let ret_expr = match unspanned_expression(&expr) {
                    Expression::Return(_) | Expression::Yield(_) | Expression::Break | Expression::Continue | Expression::Defer(_) => expr,
                    _ => Expression::Return(Box::new(expr)),
                };
                expressions.push(ret_expr);
                break;
            } else if self.is(Token::Newline) {
                // Trailing newline present -> evaluate, discard value, continue
                self.skip_newlines();
                match unspanned_expression(&expr) {
                    Expression::Return(_) | Expression::Yield(_) | Expression::Break | Expression::Continue | Expression::Defer(_) => {
                        expressions.push(expr);
                    }
                    _ if block_contains_yield(&expr) => {
                        expressions.push(expr);
                    }
                    _ => {
                        expressions.push(Expression::Discard(Box::new(expr)));
                    }
                }
            } else {
                return Err(format!(
                    "expected newline or '}}' after expression, found {}",
                    self.peek()
                ));
            }
        }

        self.expect(Token::RBrace)?;

        Ok(Expression::Block(expressions))
    }

    pub fn parse_namespace_path(&mut self) -> Result<NamespacePath, String> {
        self.skip_newlines();
        if self.is_identifier_like() {
            let name = self.expect_field_name()?;
            Ok(NamespacePath::from_segments(vec![name]))
        } else {
            Err(format!(
                "expected namespace, found {}",
                self.peek()
            ))
        }
    }

    pub fn parse_use_directive(&mut self, is_pub: bool) -> Result<UseDirective, String> {
        let span = self.current_span().clone();
        self.advance(); // consume 'Use' or '_use'
        self.skip_newlines();

        let mut path = vec![self.expect_field_name()?];
        let mut is_glob = false;

        while self.is(Token::ColonColon) {
            self.advance();
            self.skip_newlines();
            if self.is(Token::Star) {
                self.advance();
                is_glob = true;
                break;
            }
            path.push(self.expect_field_name()?);
        }

        for (idx, seg) in path.iter().enumerate() {
            if is_glob || idx + 1 < path.len() {
                check_snake_case(&span, "module name", seg)?;
            } else if !is_snake_case(seg) && !is_pascal_case(seg) {
                return Err(format_error(
                    &span,
                    &format!("imported symbol '{}' must be snake_case or PascalCase", seg),
                ));
            }
        }

        self.consume_optional_newline();
        Ok(UseDirective {
            path,
            is_glob,
            is_pub,
            span,
        })
    }

    pub fn parse_file_declarations(&mut self, file_path: &str) -> Result<ParsedFile, String> {
        self.file_state = FileParseState::new(file_path);
        self.run_ll1(NonTerminal::Program)?;
        let mut state = std::mem::take(&mut self.file_state);
        for (export_name, export_span) in &state.pub_exports {
            let mut found = false;
            for def in &mut state.definitions {
                if def.name == *export_name {
                    def.is_pub = true;
                    found = true;
                }
            }
            for ext in &mut state.extern_functions {
                if ext.name == *export_name {
                    ext.is_pub = true;
                    found = true;
                }
            }
            for alias in &mut state.type_aliases {
                if alias.name == *export_name {
                    alias.is_pub = true;
                    found = true;
                }
            }
            if !found {
                return Err(format_error(
                    export_span,
                    &format!("cannot export undefined symbol '{}' in 'pub' block", export_name),
                ));
            }
        }
        Ok(ParsedFile {
            module_name: state.module_name,
            uses: state.uses,
            source_file: SourceFile {
                file_path: state.file_path,
                extern_functions: state.extern_functions,
                definitions: state.definitions,
                type_aliases: state.type_aliases,
            },
        })
    }

    fn parse_mod_decl(&mut self) -> Result<(), String> {
        let is_pub = self.file_state.is_pub;
        let declaration_span = self.file_state.decl_span.clone();
        if is_pub {
            return Err(format_error(
                &declaration_span,
                "'pub' cannot be used on 'mod' declarations",
            ));
        }
        if self.file_state.module_name.is_some() {
            return Err(format!(
                "{}: error: file cannot declare more than one module declaration",
                self.file_state.file_path
            ));
        }
        self.advance(); // consume 'mod'
        self.skip_newlines();
        let first_seg = self.expect_field_name()?;
        check_snake_case(&declaration_span, "module name", &first_seg)?;
        let mut segments = vec![first_seg];
        while self.is(Token::ColonColon) {
            self.advance();
            self.skip_newlines();
            let seg = self.expect_field_name()?;
            check_snake_case(&declaration_span, "module name", &seg)?;
            segments.push(seg);
        }
        self.consume_optional_newline();
        self.file_state.module_name = Some(segments.join("::"));
        Ok(())
    }

    fn parse_type_decl(&mut self) -> Result<(), String> {
        let is_pub = self.file_state.is_pub;
        let declaration_span = self.file_state.decl_span.clone();
        self.advance(); // consume 'type'
        self.skip_newlines();
        let name = self.expect_identifier()?;
        check_pascal_case(&declaration_span, "type name", &name)?;
        self.skip_newlines();
        let mut type_parameters = Vec::new();
        if self.is(Token::LBracket) {
            self.advance();
            self.skip_newlines();
            while !self.is(Token::RBracket) && !self.is(Token::Eof) {
                let tp = self.expect_identifier()?;
                type_parameters.push(tp);
                self.skip_newlines();
                if self.is(Token::Comma) {
                    self.advance();
                    self.skip_newlines();
                }
            }
            self.expect(Token::RBracket)?;
            self.skip_newlines();
        }
        let target = self.parse_type()?;
        self.consume_optional_newline();
        self.file_state.type_aliases.push(TypeAlias {
            name,
            type_parameters,
            target,
            span: declaration_span,
            is_pub,
        });
        Ok(())
    }

    fn parse_const_decl(&mut self) -> Result<(), String> {
        let is_pub = self.file_state.is_pub;
        let declaration_span = self.file_state.decl_span.clone();
        self.advance(); // consume 'const'
        self.skip_newlines();
        let name = self.expect_identifier()?;
        check_snake_case(&declaration_span, "constant name", &name)?;
        self.skip_newlines();
        let cp = self.checkpoint();
        let const_ty = if let Ok(ty) = self.parse_type() {
            if !self.is(Token::Newline)
                && !self.is(Token::Eof)
                && !self.is(Token::RBrace)
                && !(matches!(ty, Type::Alias(_)) && self.is(Token::LParen))
            {
                self.skip_newlines();
                Some(ty)
            } else {
                self.restore(cp);
                None
            }
        } else {
            self.restore(cp);
            None
        };
        let value = self.parse_expression()?;
        self.consume_optional_newline();
        self.file_state.definitions.push(Definition {
            name,
            signature: None,
            const_type: const_ty,
            value,
            is_polymorphic: false,
            type_parameters: Vec::new(),
            is_pub,
        });
        Ok(())
    }

    fn parse_fun_decl(&mut self) -> Result<(), String> {
        let is_pub = self.file_state.is_pub;
        let fn_span = self.current_span().clone();
        self.advance(); // consume 'func'
        self.skip_newlines();
        let name = self.expect_identifier()?;
        check_pascal_case(&fn_span, "function name", &name)?;
        self.skip_newlines();
        let mut type_params = Vec::new();
        if self.is(Token::LBracket) {
            self.advance();
            self.skip_newlines();
            while !self.is(Token::RBracket) && !self.is(Token::Eof) {
                let tp = self.expect_identifier()?;
                type_params.push(tp);
                self.skip_newlines();
                if self.is(Token::Comma) {
                    self.advance();
                    self.skip_newlines();
                }
            }
            self.expect(Token::RBracket)?;
            self.skip_newlines();
        }
        match self.parse_fn_or_extern_named(name, is_pub, fn_span)? {
            ParsedFn::Definition(mut def) => {
                if !type_params.is_empty() {
                    def.is_polymorphic = true;
                    def.type_parameters = type_params;
                }
                self.file_state.definitions.push(def);
            }
            ParsedFn::External(ext) => self.file_state.extern_functions.push(ext),
        }
        Ok(())
    }

    fn parse_fn_or_extern_named(
        &mut self,
        name: String,
        is_pub: bool,
        declaration_span: Span,
    ) -> Result<ParsedFn, String> {
        let fn_span = self.current_span().clone();
        if self.is(Token::Func) {
            self.advance();
            self.skip_newlines();
        }

        self.expect(Token::LParen)?;
        self.skip_newlines();
        let mut parameters = Vec::new();
        let mut captured = Vec::new();
        let is_polymorphic = false;
        let mut is_variadic = false;
        while !self.is(Token::RParen) && !self.is(Token::Eof) {
            if self.is(Token::DotDotDot) {
                self.advance();
                is_variadic = true;
                self.skip_newlines();
                break;
            }
            if self.is(Token::At) {
                self.advance();
                let raw_name = self.expect_identifier()?;
                check_snake_case(&self.current_span(), "captured variable name", &raw_name)?;
                let cap_name = format!("@{}", raw_name);
                if captured.iter().any(|p: &Parameter| p.name == cap_name) {
                    return Err(format_error(
                        self.current_span(),
                        &format!("duplicate '{}' in function signature", cap_name),
                    ));
                }
                self.skip_newlines();
                let ty = self.parse_type()?;
                captured.push(Parameter { name: cap_name, ty });
            } else {
                let param_name = self.expect_field_name()?;
                check_snake_case(&self.current_span(), "parameter name", &param_name)?;
                self.skip_newlines();
                let ty = self.parse_type()?;
                parameters.push(Parameter {
                    name: param_name,
                    ty,
                });
            }
            self.skip_newlines();
            while self.is(Token::Comma) {
                self.advance();
                self.skip_newlines();
            }
        }
        self.expect(Token::RParen)?;

        self.skip_newlines();
        let return_type = if !self.is(Token::From) {
            self.parse_type()?
        } else {
            return Err(format_error(
                self.current_span(),
                "expected return type",
            ));
        };

        // is_polymorphic may have been set by inferred parameters

        self.skip_newlines();
        if self.is(Token::From) {
            self.advance();
            self.skip_newlines();
            let link_name = match self.peek().clone() {
                Token::String(bytes) => {
                    self.advance();
                    let s = String::from_utf8(bytes).map_err(|_| {
                        format_error(self.current_span(), "external linker symbol must be valid UTF-8")
                    })?;
                    if s.is_empty() {
                        return Err(format_error(
                            self.current_span(),
                            "external linker symbol cannot be empty",
                        ));
                    }
                    s
                }
                token => {
                    return Err(format_error(
                        self.current_span(),
                        &format!("expected string literal linker symbol after 'from', found {}", token),
                    ));
                }
            };
            self.consume_optional_newline();
            if is_polymorphic || !captured.is_empty() {
                return Err(format_error(
                    &fn_span,
                    "external 'from' functions cannot take captured '@' variables or type parameters",
                ));
            }
            let signature = Signature {
                captured: Vec::new(),
                parameters,
                return_type: Box::new(return_type),
                is_variadic,
            };
            return Ok(ParsedFn::External(ExternalFunction {
                name,
                link_name,
                signature,
                span: declaration_span,
                is_pub,
            }));
        }

        if is_variadic {
            return Err(format_error(
                &fn_span,
                "variadic parameters '...' are only supported on external 'from' functions",
            ));
        }

        if name == "Main" && (is_polymorphic || !captured.is_empty()) {
            return Err(format_error(
                self.current_span(),
                "entry point 'Main' must have explicit parameter and return types, no type parameters, and cannot capture '@' variables",
            ));
        }

        let body = self.parse_block()?;

        let signature = Signature {
            captured,
            parameters,
            return_type: Box::new(return_type),
            is_variadic: false,
        };

        Ok(ParsedFn::Definition(Definition {
            name,
            signature: Some(signature),
            const_type: None,
            value: body,
            is_polymorphic,
            type_parameters: Vec::new(),
            is_pub,
        }))
    }

    pub fn parse_expression(&mut self) -> Result<Expression, String> {
        let span = self.current_span().clone();
        self.run_ll1(NonTerminal::Expr)?;
        let expression = self
            .expr_stack
            .pop()
            .ok_or_else(|| "internal parser error: empty expression stack".to_string())?;
        Ok(Expression::Spanned {
            expression: Box::new(expression),
            span,
        })
    }

    fn parse_bracket_suffix(&mut self, expression: Expression) -> Result<Expression, String> {
        let cp = self.checkpoint();
        let mut parsed_generic_call = None;
        self.advance();
        self.skip_newlines();
        let mut type_args = Vec::new();
        let mut ok = true;
        while !self.is(Token::RBracket) && !self.is(Token::Eof) {
            match self.parse_type() {
                Ok(ty) => type_args.push(ty),
                Err(_) => {
                    ok = false;
                    break;
                }
            }
            self.skip_newlines();
            if self.is(Token::Comma) {
                self.advance();
                self.skip_newlines();
            }
        }
        if ok && !type_args.is_empty() && self.is(Token::RBracket) {
            self.advance();
            if self.is(Token::LParen) {
                self.advance();
                let (arguments, overrides) = self.parse_call_arguments(Token::RParen)?;
                if matches!(&expression, Expression::Identifier(n) if n == "TypeInfo!") {
                    if type_args.len() != 1 || !arguments.is_empty() || !overrides.is_empty() {
                        return Err(format_error(
                            self.current_span(),
                            "TypeInfo! requires exactly 1 type argument and no runtime arguments: TypeInfo![T]()",
                        ));
                    }
                    parsed_generic_call = Some(Expression::TypeInfo(type_args.into_iter().next().unwrap()));
                } else {
                    parsed_generic_call = Some(Expression::Call {
                        target: Box::new(expression.clone()),
                        type_arguments: type_args,
                        arguments,
                        overrides,
                    });
                }
            }
        }
        if let Some(call_expr) = parsed_generic_call {
            Ok(call_expr)
        } else {
            self.restore(cp);
            self.advance();
            self.skip_newlines();
            let index = self.parse_expression()?;
            self.skip_newlines();
            self.expect(Token::RBracket)?;
            Ok(Expression::Index {
                expression: Box::new(expression),
                index: Box::new(index),
            })
        }
    }

    fn parse_dot_suffix(&mut self, expression: Expression) -> Result<Expression, String> {
        self.advance();
        if self.is(Token::Star) {
            self.advance();
            Ok(Expression::Dereference(Box::new(expression)))
        } else if self.is(Token::Ampersand) {
            self.advance();
            let is_mut = if self.is(Token::Mut) {
                self.advance();
                true
            } else {
                false
            };
            Ok(Expression::AddressOf {
                expression: Box::new(expression),
                is_mut,
            })
        } else if self.is(Token::At) {
            self.advance();
            let tag = self.expect_identifier()?;
            Ok(Expression::Member {
                expression: Box::new(expression),
                field: format!("@{}", tag),
            })
        } else if let Token::Integer(value) = self.peek() {
            let field = value.to_string();
            self.advance();
            Ok(Expression::Member {
                expression: Box::new(expression),
                field,
            })
        } else {
            let mut field = self.expect_field_name()?;
            if self.is(Token::Bang) {
                self.advance();
                field.push('!');
            }
            Ok(Expression::Member {
                expression: Box::new(expression),
                field,
            })
        }
    }
    fn parse_call_arguments(
        &mut self,
        closing_token: Token,
    ) -> Result<(Vec<Expression>, Vec<CallOverride>), String> {
        let mut arguments = Vec::new();
        let mut overrides = Vec::new();
        self.skip_newlines();

        while !self.is(closing_token.clone()) && !self.is(Token::Eof) {
            let is_override = if self.is(Token::At)
                && matches!(self.tokens.get(self.cursor + 1), Some(Token::Identifier(_)))
            {
                let after = self.tokens.get(self.cursor + 2);
                !matches!(
                    after,
                    None
                        | Some(Token::Comma)
                        | Some(Token::RParen)
                        | Some(Token::RBracket)
                        | Some(Token::Newline)
                        | Some(Token::Eof)
                        | Some(Token::Dot)
                        | Some(Token::LBracket)
                        | Some(Token::LParen)
                        | Some(Token::Equal)
                        | Some(Token::EqualEqual)
                        | Some(Token::NotEqual)
                        | Some(Token::Less)
                        | Some(Token::LessEqual)
                        | Some(Token::Greater)
                        | Some(Token::GreaterEqual)
                        | Some(Token::Plus)
                        | Some(Token::Minus)
                        | Some(Token::Star)
                        | Some(Token::Slash)
                        | Some(Token::Percent)
                        | Some(Token::PlusEqual)
                        | Some(Token::MinusEqual)
                        | Some(Token::StarEqual)
                        | Some(Token::SlashEqual)
                        | Some(Token::As)
                )
            } else {
                false
            };

            if is_override {
                self.advance(); // consume '@'
                let raw_name = self.expect_identifier()?;
                check_snake_case(self.current_span(), "captured variable name", &raw_name)?;
                self.skip_newlines();
                let value = self.parse_expression()?;
                overrides.push(CallOverride {
                    name: format!("@{}", raw_name),
                    value,
                });
            } else {
                arguments.push(self.parse_expression()?);
            }

            while self.is(Token::Comma) || self.is(Token::Newline) {
                self.advance();
            }
            self.skip_newlines();

            if self.is(closing_token.clone()) {
                break;
            }
        }

        self.expect(closing_token)?;
        Ok((arguments, overrides))
    }

    fn parse_argument_list(&mut self, closing_token: Token) -> Result<Vec<Expression>, String> {
        let mut arguments = Vec::new();
        self.skip_newlines();

        while !self.is(closing_token.clone()) && !self.is(Token::Eof) {
            arguments.push(self.parse_expression()?);

            while self.is(Token::Comma) || self.is(Token::Newline) {
                self.advance();
            }
            self.skip_newlines();

            if self.is(closing_token.clone()) {
                break;
            }
        }

        self.expect(closing_token)?;
        Ok(arguments)
    }

    pub fn is_identifier_like_at(&self, idx: usize) -> bool {
        if idx >= self.tokens.len() {
            return false;
        }
        matches!(
            &self.tokens[idx],
            Token::Identifier(_)
                | Token::Mut
                | Token::If
                | Token::Else
                | Token::Match
                | Token::Using
                | Token::Defer
                | Token::Return
                | Token::Yield
                | Token::Break
                | Token::Continue
                | Token::As
                | Token::Repeat
                | Token::While
                | Token::Until
                | Token::For
                | Token::Mod
                | Token::TypeOpaque
                | Token::TypeS8
                | Token::TypeS16
                | Token::TypeS32
                | Token::TypeS64
                | Token::TypeU8
                | Token::TypeU16
                | Token::TypeU32
                | Token::TypeU64
                | Token::TypeUSize
                | Token::TypeSSize
        )
    }

    pub fn is_identifier_like(&self) -> bool {
        self.is_identifier_like_at(self.cursor)
    }

    fn parse_tuple_literal(&mut self) -> Result<Expression, String> {
        self.advance();
        self.skip_newlines();
        let mut elements = Vec::new();
        while !self.is(Token::RParen) && !self.is(Token::Eof) {
            elements.push(self.parse_expression()?);
            let had_sep = self.is(Token::Comma) || self.is(Token::Newline);
            while self.is(Token::Comma) || self.is(Token::Newline) {
                self.advance();
            }
            if !had_sep {
                break;
            }
        }
        self.expect(Token::RParen)?;
        Ok(Expression::Tuple(elements))
    }

    fn parse_intrinsic_with_name(&mut self, name: String, span: Span) -> Result<Expression, String> {
        self.advance(); // consume '!'
        if name == "SizeOf" {
            self.skip_newlines();
            self.expect(Token::LParen)?;
            self.skip_newlines();
            let operand = self.parse_expression()?;
            self.skip_newlines();
            self.expect(Token::RParen)?;
            Ok(Expression::SizeOf(Box::new(operand)))
        } else if name == "AsTypeOf" {
            self.skip_newlines();
            self.expect(Token::LParen)?;
            let expr = self.parse_expression()?;
            self.expect(Token::Comma)?;
            let target = self.parse_expression()?;
            self.expect(Token::RParen)?;
            Ok(Expression::AsTypeOf {
                expression: Box::new(expr),
                target: Box::new(target),
            })
        } else if name == "TypeInfo" {
            self.skip_newlines();
            self.expect(Token::LBracket)?;
            self.skip_newlines();
            let ty = self.parse_type()?;
            self.skip_newlines();
            self.expect(Token::RBracket)?;
            self.skip_newlines();
            self.expect(Token::LParen)?;
            self.skip_newlines();
            self.expect(Token::RParen)?;
            Ok(Expression::TypeInfo(ty))
        } else if name == "Src" {
            self.skip_newlines();
            self.expect(Token::LParen)?;
            self.skip_newlines();
            self.expect(Token::RParen)?;
            Ok(Expression::Src {
                line: span.line as u64,
                file: span.file,
            })
        } else {
            Err(format!(
                "unknown intrinsic function '{}!', expected 'AsTypeOf!', 'SizeOf!', or 'Src!'",
                name
            ))
        }
    }

    fn parse_mut_expr(&mut self) -> Result<Expression, String> {
        let mut_span = self.current_span().clone();
        self.advance();
        let name = if self.is(Token::At) {
            self.advance();
            let raw_name = self.expect_identifier()?;
            check_snake_case(&mut_span, "captured variable name", &raw_name)?;
            format!("@{}", raw_name)
        } else {
            let n = self.expect_identifier()?;
            check_snake_case(&mut_span, "variable name", &n)?;
            n
        };
        if self.is(Token::Colon) {
            return Err(format_error(
                self.current_span(),
                "explicit type annotations are not allowed on variables; use type inference with '='",
            ));
        }
        self.expect(Token::Equal)?;
        self.skip_newlines();
        let value = self.parse_expression()?;
        Ok(Expression::Var {
            name,
            ty: None,
            value: Some(Box::new(value)),
        })
    }

    fn parse_repeat_expr(&mut self) -> Result<Expression, String> {
        self.advance();
        self.skip_newlines();
        let count = self.parse_expression()?;
        self.skip_newlines();
        let binder = if self.is(Token::Using) {
            self.advance();
            self.skip_newlines();
            let name = self.expect_identifier()?;
            check_snake_case(&self.current_span(), "binding name", &name)?;
            Some(name)
        } else {
            None
        };
        self.skip_newlines();
        let body = self.parse_block()?;
        Ok(Expression::Repeat {
            count: Box::new(count),
            binder,
            body: Box::new(body),
        })
    }

    fn parse_while_expr(&mut self) -> Result<Expression, String> {
        self.advance();
        self.skip_newlines();
        let condition = self.parse_expression()?;
        self.skip_newlines();
        let binder = if self.is(Token::Using) {
            self.advance();
            self.skip_newlines();
            let name = self.expect_identifier()?;
            check_snake_case(&self.current_span(), "binding name", &name)?;
            Some(name)
        } else {
            None
        };
        self.skip_newlines();
        let body = self.parse_block()?;
        Ok(Expression::RepeatWhile {
            condition: Box::new(condition),
            binder,
            body: Box::new(body),
        })
    }

    fn parse_until_expr(&mut self) -> Result<Expression, String> {
        self.advance();
        self.skip_newlines();
        let condition = self.parse_expression()?;
        self.skip_newlines();
        let binder = if self.is(Token::Using) {
            self.advance();
            self.skip_newlines();
            let name = self.expect_identifier()?;
            check_snake_case(&self.current_span(), "binding name", &name)?;
            Some(name)
        } else {
            None
        };
        self.skip_newlines();
        let body = self.parse_block()?;
        Ok(Expression::RepeatUntil {
            condition: Box::new(condition),
            binder,
            body: Box::new(body),
        })
    }

    pub fn parse_struct_fields(
        &mut self,
        closing_token: Token,
    ) -> Result<Vec<StructFieldInit>, String> {
        let mut fields = Vec::new();
        self.skip_newlines();

        while !self.is(closing_token.clone()) && !self.is(Token::Eof) {
            self.skip_newlines();
            if self.is(closing_token.clone()) {
                break;
            }

            if self.is(Token::DotDotDot) {
                self.advance();
                let value = self.parse_expression()?;
                fields.push(StructFieldInit { name: None, value });
            } else {
                let name = self.expect_field_name()?;
                check_snake_case(&self.current_span(), "field name", &name)?;
                self.skip_newlines();
                let value = self.parse_expression()?;
                fields.push(StructFieldInit {
                    name: Some(name),
                    value,
                });
            }

            self.skip_newlines();
            while self.is(Token::Comma) {
                self.advance();
                self.skip_newlines();
            }
        }

        if closing_token != Token::Eof {
            self.expect(closing_token)?;
        }
        Ok(fields)
    }

    fn parse_match_expression(&mut self) -> Result<Expression, String> {
        self.expect(Token::Match)?;
        self.skip_newlines();

        let target = self.parse_expression()?;
        self.skip_newlines();

        let binding_name = if self.is(Token::Using) {
            self.advance();
            self.skip_newlines();
            let name = self.expect_identifier()?;
            check_snake_case(&self.current_span(), "binding name", &name)?;
            self.skip_newlines();
            name
        } else if let Expression::Identifier(name) = unspanned_expression(&target) {
            name.clone()
        } else {
            "_".to_string()
        };

        self.expect(Token::LBrace)?;
        self.skip_newlines();

        let mut arms = Vec::new();

        while !self.is(Token::RBrace) && !self.is(Token::Eof) {
            let variant_type = if self.is(Token::Else) {
                self.advance();
                None
            } else {
                Some(self.parse_type()?)
            };

            self.expect(Token::FatArrow)?;
            self.skip_newlines();

            let body = Box::new(self.parse_expression()?);
            arms.push(MatchArm { variant_type, body });
            self.skip_newlines();
            while self.is(Token::Comma) {
                self.advance();
                self.skip_newlines();
            }
        }

        self.expect(Token::RBrace)?;

        Ok(Expression::Match {
            target: Box::new(target),
            binding_name,
            arms,
        })
    }

    fn parse_if_expression(&mut self) -> Result<Expression, String> {
        self.expect(Token::If)?;
        self.skip_newlines();
        self.expect(Token::LBrace)?;
        self.skip_newlines();

        let mut arms = Vec::new();
        let mut has_else = false;

        while !self.is(Token::RBrace) && !self.is(Token::Eof) {
            let condition = if self.is(Token::Else) {
                self.advance();
                has_else = true;
                IfCondition::Else
            } else {
                IfCondition::Expression(self.parse_expression()?)
            };

            self.expect(Token::FatArrow)?;
            self.skip_newlines();

            let body = Box::new(self.parse_expression()?);
            arms.push(IfArm { condition, body });
            self.skip_newlines();

            while self.is(Token::Comma) {
                self.advance();
                self.skip_newlines();
            }

            if has_else {
                break;
            }
        }

        self.expect(Token::RBrace)?;

        if arms.is_empty() {
            return Err("if block must contain at least one arm".to_string());
        }

        if !has_else {
            arms.push(IfArm {
                condition: IfCondition::Else,
                body: Box::new(Expression::Symbol("none".to_string())),
            });
        }

        Ok(Expression::If { arms })
    }

    fn parse_for_expression(&mut self) -> Result<Expression, String> {
        self.expect(Token::For)?;
        self.skip_newlines();

        let first_span = self.current_span().clone();
        let first = self.parse_expression()?;
        self.skip_newlines();

        let (binder, iterable) = if self.is(Token::In) {
            let name = match crate::syntax::unspanned_expression(&first) {
                Expression::Identifier(name) => name.clone(),
                _ => {
                    return Err(format_error(
                        &first_span,
                        "expected identifier before 'in' in 'for' loop",
                    ));
                }
            };
            check_snake_case(&first_span, "binding name", &name)?;
            self.advance();
            self.skip_newlines();
            (Some(name), self.parse_expression()?)
        } else {
            (None, first)
        };
        self.skip_newlines();

        let body = self.parse_block()?;
        Ok(Expression::For {
            iterable: Box::new(iterable),
            binder,
            body: Box::new(body),
        })
    }

    pub fn parse_type(&mut self) -> Result<Type, String> {
        self.run_ll1(NonTerminal::Type)?;
        self.type_stack
            .pop()
            .ok_or_else(|| "internal parser error: empty type stack".to_string())
    }

    fn parse_paren_or_tuple_type(&mut self) -> Result<Type, String> {
        self.advance();
        self.skip_newlines();
        if self.is(Token::RParen) {
            self.advance();
            return Ok(Type::Tuple(Vec::new()));
        }
        let first = self.parse_type()?;
        let has_comma = self.is(Token::Comma);
        let has_newline = self.is(Token::Newline);
        if has_comma || has_newline {
            while self.is(Token::Comma) || self.is(Token::Newline) {
                self.advance();
            }
            if self.is(Token::RParen) {
                self.advance();
                if has_comma {
                    return Ok(Type::Tuple(vec![first]));
                } else {
                    return Ok(first);
                }
            }
            let mut types = vec![first];
            while !self.is(Token::RParen) && !self.is(Token::Eof) {
                types.push(self.parse_type()?);
                let had_sep = self.is(Token::Comma) || self.is(Token::Newline);
                while self.is(Token::Comma) || self.is(Token::Newline) {
                    self.advance();
                }
                if !had_sep {
                    break;
                }
            }
            self.expect(Token::RParen)?;
            Ok(Type::Tuple(types))
        } else {
            self.expect(Token::RParen)?;
            Ok(first)
        }
    }

    fn parse_struct_type(&mut self) -> Result<Type, String> {
        self.advance();
        self.skip_newlines();

        let mut fields = Vec::new();
        while !self.is(Token::RBrace) && !self.is(Token::Eof) {
            let field_name = self.expect_field_name()?;
            check_snake_case(&self.current_span(), "field name", &field_name)?;
            self.skip_newlines();
            let ty = self.parse_type()?;
            fields.push(StructFieldType {
                name: field_name,
                ty,
            });
            self.skip_newlines();
            while self.is(Token::Comma) {
                self.advance();
                self.skip_newlines();
            }
        }
        self.expect(Token::RBrace)?;
        Ok(Type::Struct(fields))
    }

    fn parse_func_type(&mut self) -> Result<Type, String> {
        self.advance();
        self.expect(Token::LParen)?;
        self.skip_newlines();
        let mut captured = Vec::new();
        let mut parameters = Vec::new();
        let mut is_variadic = false;
        while !self.is(Token::RParen) && !self.is(Token::Eof) {
            if self.is(Token::DotDotDot) {
                self.advance();
                is_variadic = true;
                self.skip_newlines();
                break;
            }
            if self.is(Token::At) {
                self.advance();
                let raw_name = self.expect_identifier()?;
                check_snake_case(self.current_span(), "captured variable name", &raw_name)?;
                let cap_name = format!("@{}", raw_name);
                if captured.iter().any(|p: &Parameter| p.name == cap_name) {
                    return Err(format_error(
                        self.current_span(),
                        &format!("duplicate '{}' in function type", cap_name),
                    ));
                }
                self.skip_newlines();
                let ty = self.parse_type()?;
                captured.push(Parameter { name: cap_name, ty });
                self.skip_newlines();
                while self.is(Token::Comma) {
                    self.advance();
                    self.skip_newlines();
                }
                continue;
            }
            let ty = self.parse_type()?;
            parameters.push(ty);
            self.skip_newlines();
            while self.is(Token::Comma) {
                self.advance();
                self.skip_newlines();
            }
        }
        self.expect(Token::RParen)?;
        self.skip_newlines();
        let return_type = if !self.is(Token::Comma)
            && !self.is(Token::RParen)
            && !self.is(Token::RBrace)
            && !self.is(Token::Newline)
        {
            self.parse_type()?
        } else {
            Type::Symbol("none".to_string())
        };
        Ok(Type::Function {
            captured,
            parameters,
            return_type: Box::new(return_type),
            is_variadic,
        })
    }

    fn run_ll1(&mut self, start: NonTerminal) -> Result<(), String> {
        let mut stack = vec![GrammarSymbol::NonTerm(start)];
        while let Some(sym) = stack.pop() {
            match sym {
                GrammarSymbol::Term(expected) => {
                    let actual = Terminal::from_token(self.peek());
                    if actual != expected {
                        return Err(format!(
                            "expected {}, found {}",
                            expected_terminal_name(expected),
                            self.peek()
                        ));
                    }
                    self.advance();
                }
                GrammarSymbol::NonTerm(nt) => {
                    let lookahead = Terminal::from_token(self.peek());
                    let prod_id = LL1_TABLE
                        .lookup(nt, lookahead)
                        .ok_or_else(|| self.ll1_syntax_error(nt))?;
                    let rhs = LL1_TABLE.production(prod_id).rhs;
                    for &s in rhs.iter().rev() {
                        stack.push(s);
                    }
                }
                GrammarSymbol::Action(action) => {
                    self.execute_action(action)?;
                }
            }
        }
        Ok(())
    }

    fn ll1_syntax_error(&self, nt: NonTerminal) -> String {
        match nt {
            NonTerminal::TopDeclList => format_error(
                self.current_span(),
                &format!(
                    "unexpected token at top level: {}. Declarations must start with 'mod', 'use', 'fun', 'type', or 'const' (optionally preceded by 'pub')",
                    self.peek()
                ),
            ),
            NonTerminal::PubExportList => match self.peek() {
                Token::Mod => format_error(
                    self.current_span(),
                    "'pub' cannot be used on 'mod' declarations",
                ),
                Token::Pub => format_error(
                    self.current_span(),
                    "'pub' blocks cannot be nested",
                ),
                tok => format_error(
                    self.current_span(),
                    &format!(
                        "unexpected token inside 'pub' block: {}. Expected an exported symbol name or 'use' directive",
                        tok
                    ),
                ),
            },
            NonTerminal::TopDeclKind => format_error(
                self.current_span(),
                &format!(
                    "unexpected token in declaration: {}. Declarations must start with 'mod', 'use', 'fun', 'type', or 'const'",
                    self.peek()
                ),
            ),
            NonTerminal::PrimaryExpr => match self.peek() {
                Token::TypeS8
                | Token::TypeS16
                | Token::TypeS32
                | Token::TypeS64
                | Token::TypeU8
                | Token::TypeU16
                | Token::TypeU32
                | Token::TypeU64
                | Token::TypeUSize
                | Token::TypeSSize
                | Token::TypeOpaque => {
                    format!("unexpected type token {} in expression position", self.peek())
                }
                tok => format!("unexpected token in expression: {}", tok),
            },
            NonTerminal::SingleType => format!("expected type, found {}", self.peek()),
            _ => format!("unexpected token {} while parsing {:?}", self.peek(), nt),
        }
    }

    fn execute_action(&mut self, action: Action) -> Result<(), String> {
        match action {
            Action::SkipNewlines => {
                self.skip_newlines();
            }
            Action::ConsumeOptionalNewline => {
                self.consume_optional_newline();
            }
            Action::SkipNewlinesIfInfixOp => {
                if self.is(Token::Newline) {
                    if matches!(
                        self.peek_non_newline(),
                        Token::Plus
                            | Token::Minus
                            | Token::Slash
                            | Token::Percent
                            | Token::EqualEqual
                            | Token::NotEqual
                            | Token::Less
                            | Token::LessEqual
                            | Token::Greater
                            | Token::GreaterEqual
                    ) {
                        self.skip_newlines();
                    }
                }
            }
            Action::SkipNewlinesIfOr => {
                if self.is(Token::Newline) && *self.peek_non_newline() == Token::Or {
                    self.skip_newlines();
                }
            }
            Action::MarkDeclStart => {
                self.file_state.decl_span = self.current_span().clone();
            }
            Action::MarkPub(is_pub) => {
                self.file_state.is_pub = is_pub;
            }
            Action::PushPubExport => {
                let span = self.current_span().clone();
                let name = self.expect_identifier()?;
                self.file_state.pub_exports.push((name, span));
            }
            Action::ParseModDecl => {
                self.parse_mod_decl()?;
            }
            Action::ParseUseDecl => {
                let directive = self.parse_use_directive(self.file_state.is_pub)?;
                self.file_state.uses.push(directive);
            }
            Action::ParseTypeDecl => {
                self.parse_type_decl()?;
            }
            Action::ParseConstDecl => {
                self.parse_const_decl()?;
            }
            Action::ParseFunDecl => {
                self.parse_fun_decl()?;
            }
            Action::ParseBlockBody => {
                let block = self.parse_block_body_impl()?;
                self.expr_stack.push(block);
            }
            Action::InitInfixState => {
                self.infix_op_stack.push(None);
            }
            Action::PopInfixState => {
                self.infix_op_stack.pop();
            }
            Action::CheckAssignTargetSnakeCase => {
                let assign_span = self.current_span().clone();
                if let Some(expr) = self.expr_stack.last() {
                    if let Expression::Identifier(name) = unspanned_expression(expr) {
                        let raw = name.strip_prefix('@').unwrap_or(name);
                        check_snake_case(&assign_span, "variable name", raw)?;
                    }
                }
            }
            Action::BuildAssign => {
                let value = self
                    .expr_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing assign rhs".to_string())?;
                let target = self
                    .expr_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing assign lhs".to_string())?;
                self.expr_stack.push(Expression::Assign {
                    target: Box::new(target),
                    value: Box::new(value),
                });
            }
            Action::BuildCompoundAssign(op) => {
                let value = self
                    .expr_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing compound assign rhs".to_string())?;
                let target = self
                    .expr_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing compound assign lhs".to_string())?;
                let bin_op = match op {
                    CompoundOp::Add => BinaryOperator::Add,
                    CompoundOp::Sub => BinaryOperator::Subtract,
                    CompoundOp::Mul => BinaryOperator::Multiply,
                    CompoundOp::Div => BinaryOperator::Divide,
                };
                self.expr_stack.push(Expression::Assign {
                    target: Box::new(target.clone()),
                    value: Box::new(Expression::Binary {
                        left: Box::new(target),
                        operator: bin_op,
                        right: Box::new(value),
                    }),
                });
            }
            Action::CombineInfix(kind) => {
                fn op_symbol(op: InfixKind) -> &'static str {
                    match op {
                        InfixKind::Add => "+",
                        InfixKind::Sub => "-",
                        InfixKind::Mul => "*",
                        InfixKind::Div => "/",
                        InfixKind::Mod => "%",
                        InfixKind::Eq => "=",
                        InfixKind::Neq => "!=",
                        InfixKind::Lt => "<",
                        InfixKind::Le => "<=",
                        InfixKind::Gt => ">",
                        InfixKind::Ge => ">=",
                    }
                }
                if let Some(slot) = self.infix_op_stack.last_mut() {
                    if let Some(prev) = *slot {
                        if prev != kind {
                            return Err(format_error(
                                self.current_span(),
                                &format!(
                                    "ambiguous operator chaining without parentheses: cannot mix '{}' and '{}'; add parentheses to clarify grouping",
                                    op_symbol(prev),
                                    op_symbol(kind)
                                ),
                            ));
                        }
                    }
                    *slot = Some(kind);
                }
                let right = self
                    .expr_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing infix rhs".to_string())?;
                let left = self
                    .expr_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing infix lhs".to_string())?;
                let combined = match kind {
                    InfixKind::Add => Expression::Binary {
                        left: Box::new(left),
                        operator: BinaryOperator::Add,
                        right: Box::new(right),
                    },
                    InfixKind::Sub => Expression::Binary {
                        left: Box::new(left),
                        operator: BinaryOperator::Subtract,
                        right: Box::new(right),
                    },
                    InfixKind::Mul => Expression::Binary {
                        left: Box::new(left),
                        operator: BinaryOperator::Multiply,
                        right: Box::new(right),
                    },
                    InfixKind::Div => Expression::Binary {
                        left: Box::new(left),
                        operator: BinaryOperator::Divide,
                        right: Box::new(right),
                    },
                    InfixKind::Mod => Expression::Binary {
                        left: Box::new(left),
                        operator: BinaryOperator::Modulo,
                        right: Box::new(right),
                    },
                    InfixKind::Eq => Expression::Comparison {
                        left: Box::new(left),
                        operator: ComparisonOperator::Equal,
                        right: Box::new(right),
                    },
                    InfixKind::Neq => Expression::Comparison {
                        left: Box::new(left),
                        operator: ComparisonOperator::NotEqual,
                        right: Box::new(right),
                    },
                    InfixKind::Lt => Expression::Comparison {
                        left: Box::new(left),
                        operator: ComparisonOperator::Less,
                        right: Box::new(right),
                    },
                    InfixKind::Le => Expression::Comparison {
                        left: Box::new(left),
                        operator: ComparisonOperator::LessEqual,
                        right: Box::new(right),
                    },
                    InfixKind::Gt => Expression::Comparison {
                        left: Box::new(left),
                        operator: ComparisonOperator::Greater,
                        right: Box::new(right),
                    },
                    InfixKind::Ge => Expression::Comparison {
                        left: Box::new(left),
                        operator: ComparisonOperator::GreaterEqual,
                        right: Box::new(right),
                    },
                };
                self.expr_stack.push(combined);
            }
            Action::ParseCallSuffix => {
                let target = self
                    .expr_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing call target".to_string())?;
                self.advance();
                let (arguments, overrides) = self.parse_call_arguments(Token::RParen)?;
                self.expr_stack.push(Expression::Call {
                    target: Box::new(target),
                    type_arguments: Vec::new(),
                    arguments,
                    overrides,
                });
            }
            Action::ParseBracketSuffix => {
                let target = self
                    .expr_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing bracket target".to_string())?;
                let res = self.parse_bracket_suffix(target)?;
                self.expr_stack.push(res);
            }
            Action::ParseDotSuffix => {
                let target = self
                    .expr_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing dot target".to_string())?;
                let res = self.parse_dot_suffix(target)?;
                self.expr_stack.push(res);
            }
            Action::BuildCast => {
                let ty = self
                    .type_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing cast type".to_string())?;
                let expr = self
                    .expr_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing cast expression".to_string())?;
                self.expr_stack.push(Expression::Cast {
                    expression: Box::new(expr),
                    ty,
                });
            }
            Action::PushInt => {
                if let Token::Integer(value) = *self.peek() {
                    self.advance();
                    self.expr_stack.push(Expression::Integer(value));
                } else {
                    return Err(format!("expected integer, found {}", self.peek()));
                }
            }
            Action::PushString => {
                if let Token::String(value) = self.peek().clone() {
                    self.advance();
                    self.expr_stack.push(Expression::String(value));
                } else {
                    return Err(format!("expected string, found {}", self.peek()));
                }
            }
            Action::BuildSpread => {
                let operand = self
                    .expr_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing spread operand".to_string())?;
                self.expr_stack.push(Expression::Spread(Box::new(operand)));
            }
            Action::PushSymbol => {
                if let Token::Symbol(name) = self.peek().clone() {
                    self.advance();
                    self.expr_stack.push(Expression::Symbol(name));
                } else {
                    return Err(format!("expected symbol, found {}", self.peek()));
                }
            }
            Action::PushCapturedIdent => {
                self.advance(); // consume '@'
                let raw_name = self.expect_identifier()?;
                check_snake_case(self.current_span(), "captured variable name", &raw_name)?;
                self.expr_stack
                    .push(Expression::Identifier(format!("@{}", raw_name)));
            }
            Action::ParseParenExpr => {
                self.advance();
                self.skip_newlines();
                let inner = self.parse_expression()?;
                self.skip_newlines();
                self.expect(Token::RParen)?;
                self.expr_stack.push(inner);
            }
            Action::ParseArrayLiteral => {
                self.advance();
                let elements = self.parse_argument_list(Token::RBracket)?;
                self.expr_stack.push(Expression::Array(elements));
            }
            Action::ParseBlockExpr => {
                self.advance();
                self.skip_newlines();
                let block = self.parse_block_body()?;
                self.expr_stack.push(block);
            }
            Action::ParseIfExpr => {
                let expr = self.parse_if_expression()?;
                self.expr_stack.push(expr);
            }
            Action::ParseMatchExpr => {
                let expr = self.parse_match_expression()?;
                self.expr_stack.push(expr);
            }
            Action::ParseMutExpr => {
                let expr = self.parse_mut_expr()?;
                self.expr_stack.push(expr);
            }
            Action::BuildDefer => {
                let expr = self
                    .expr_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing defer expr".to_string())?;
                self.expr_stack.push(Expression::Defer(Box::new(expr)));
            }
            Action::BuildReturn => {
                let expr = self
                    .expr_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing return expr".to_string())?;
                self.expr_stack.push(Expression::Return(Box::new(expr)));
            }
            Action::ParseYieldExpr => {
                self.advance();
                let expr = if self.is(Token::Newline) || self.is(Token::RBrace) {
                    Expression::Yield(Box::new(Expression::Symbol("none".to_string())))
                } else {
                    self.skip_newlines();
                    Expression::Yield(Box::new(self.parse_expression()?))
                };
                self.expr_stack.push(expr);
            }
            Action::PushBreak => {
                self.expr_stack.push(Expression::Break);
            }
            Action::PushContinue => {
                self.expr_stack.push(Expression::Continue);
            }
            Action::ParseRepeatExpr => {
                let expr = self.parse_repeat_expr()?;
                self.expr_stack.push(expr);
            }
            Action::ParseWhileExpr => {
                let expr = self.parse_while_expr()?;
                self.expr_stack.push(expr);
            }
            Action::ParseUntilExpr => {
                let expr = self.parse_until_expr()?;
                self.expr_stack.push(expr);
            }
            Action::ParseForExpr => {
                let expr = self.parse_for_expression()?;
                self.expr_stack.push(expr);
            }
            Action::ParseStructLiteral => {
                self.advance();
                self.skip_newlines();
                let fields = self.parse_struct_fields(Token::RBrace)?;
                self.expr_stack.push(Expression::Struct(fields));
            }
            Action::ParseTupleLiteral => {
                let expr = self.parse_tuple_literal()?;
                self.expr_stack.push(expr);
            }
            Action::PushDotSymbol => {
                let name = self.expect_field_name()?;
                self.expr_stack.push(Expression::Symbol(name));
            }
            Action::CaptureIdent => {
                let span = self.current_span().clone();
                if let Token::Identifier(name) = self.peek().clone() {
                    self.advance();
                    self.ident_stack.push((name, span));
                } else {
                    return Err(format!("expected identifier, found {}", self.peek()));
                }
            }
            Action::ParseIntrinsic => {
                let (name, span) = self
                    .ident_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing captured identifier".to_string())?;
                let expr = self.parse_intrinsic_with_name(name, span)?;
                self.expr_stack.push(expr);
            }
            Action::ParseQualifiedIdent => {
                let (name, _span) = self
                    .ident_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing captured identifier".to_string())?;
                let mut segments = vec![name];
                while self.is(Token::ColonColon) {
                    self.advance();
                    self.skip_newlines();
                    segments.push(self.expect_field_name()?);
                }
                self.expr_stack
                    .push(Expression::Identifier(segments.join("::")));
            }
            Action::PushPlainIdent => {
                let (name, _span) = self
                    .ident_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing captured identifier".to_string())?;
                self.expr_stack.push(Expression::Identifier(name));
            }
            Action::InitUnionType => {
                self.union_stack.push(Vec::new());
            }
            Action::UnionPushType => {
                let ty = self
                    .type_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing union variant type".to_string())?;
                if let Some(variants) = self.union_stack.last_mut() {
                    variants.push(ty);
                }
            }
            Action::FinishUnionType => {
                let tail = self
                    .union_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing union stack".to_string())?;
                if !tail.is_empty() {
                    let first = self
                        .type_stack
                        .pop()
                        .ok_or_else(|| "internal parser error: missing union first type".to_string())?;
                    let mut all = Vec::with_capacity(1 + tail.len());
                    all.push(first);
                    all.extend(tail);
                    self.type_stack.push(Type::Union(all));
                }
            }
            Action::ParseNeverType => {
                self.advance();
                self.type_stack.push(Type::Never);
            }
            Action::ParseIdentOrGenericType => {
                if let Token::Identifier(first) = self.peek().clone() {
                    self.advance();
                    if first == "_" {
                        self.type_stack.push(Type::Inferred);
                    } else {
                        let name = if self.is(Token::ColonColon) {
                            let mut segments = vec![first];
                            while self.is(Token::ColonColon) {
                                self.advance();
                                self.skip_newlines();
                                segments.push(self.expect_field_name()?);
                            }
                            segments.join("::")
                        } else {
                            first
                        };
                        if self.is(Token::LBracket) {
                            self.advance();
                            self.skip_newlines();
                            let mut type_arguments = Vec::new();
                            while !self.is(Token::RBracket) && !self.is(Token::Eof) {
                                type_arguments.push(self.parse_type()?);
                                self.skip_newlines();
                                if self.is(Token::Comma) {
                                    self.advance();
                                    self.skip_newlines();
                                }
                            }
                            self.expect(Token::RBracket)?;
                            self.type_stack.push(Type::Generic {
                                name,
                                type_arguments,
                            });
                        } else {
                            self.type_stack.push(Type::Alias(name));
                        }
                    }
                } else {
                    return Err(format!("expected type identifier, found {}", self.peek()));
                }
            }
            Action::ParseDotSymbolType => {
                self.advance();
                self.skip_newlines();
                let name = self.expect_field_name()?;
                self.type_stack.push(Type::Symbol(name));
            }
            Action::ParseSymbolType => {
                if let Token::Symbol(name) = self.peek().clone() {
                    self.advance();
                    self.type_stack.push(Type::Symbol(name));
                } else {
                    return Err(format!("expected symbol type, found {}", self.peek()));
                }
            }
            Action::ParsePrimType => {
                let ty = match self.peek() {
                    Token::TypeS8 => Type::S8,
                    Token::TypeS16 => Type::S16,
                    Token::TypeS32 => Type::S32,
                    Token::TypeS64 => Type::S64,
                    Token::TypeU8 => Type::U8,
                    Token::TypeU16 => Type::U16,
                    Token::TypeU32 => Type::U32,
                    Token::TypeU64 => Type::U64,
                    Token::TypeUSize => Type::USize,
                    Token::TypeSSize => Type::SSize,
                    Token::TypeOpaque => Type::Opaque,
                    tok => return Err(format!("expected primitive type, found {}", tok)),
                };
                self.advance();
                self.type_stack.push(ty);
            }
            Action::ParseArrayType => {
                self.advance();
                self.skip_newlines();
                let size = match self.peek().clone() {
                    Token::Integer(value) if value >= 0 => {
                        self.advance();
                        value as usize
                    }
                    token => return Err(format!("expected array size, found {}", token)),
                };
                self.expect(Token::RBracket)?;
                self.skip_newlines();
                self.run_ll1(NonTerminal::SingleType)?;
                let inner = self
                    .type_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing array element type".to_string())?;
                self.type_stack.push(Type::Array {
                    element: Box::new(inner),
                    size,
                });
            }
            Action::ParseParenOrTupleType => {
                let ty = self.parse_paren_or_tuple_type()?;
                self.type_stack.push(ty);
            }
            Action::ParseStructType => {
                let ty = self.parse_struct_type()?;
                self.type_stack.push(ty);
            }
            Action::ParseFuncType => {
                let ty = self.parse_func_type()?;
                self.type_stack.push(ty);
            }
            Action::WrapPtrType => {
                let mut ty = self
                    .type_stack
                    .pop()
                    .ok_or_else(|| "internal parser error: missing pointer base type".to_string())?;
                while self.is(Token::Dot)
                    && self.tokens.get(self.cursor + 1) == Some(&Token::Ampersand)
                {
                    self.advance();
                    self.expect(Token::Ampersand)?;
                    let is_mut = if self.is(Token::Mut) {
                        self.advance();
                        true
                    } else {
                        false
                    };
                    ty = Type::Pointer {
                        element: Box::new(ty),
                        is_mut,
                    };
                }
                self.type_stack.push(ty);
            }
        }
        Ok(())
    }
}

fn expected_terminal_name(term: Terminal) -> &'static str {
    match term {
        Terminal::Identifier => "identifier",
        Terminal::Integer => "integer",
        Terminal::String => "string",
        Terminal::Symbol => "symbol",
        Terminal::LParen => "'('",
        Terminal::RParen => "')'",
        Terminal::LBracket => "'['",
        Terminal::RBracket => "']'",
        Terminal::LBrace => "'{'",
        Terminal::RBrace => "'}'",
        Terminal::Comma => "','",
        Terminal::Dot => "'.'",
        Terminal::Colon => "':'",
        Terminal::ColonColon => "'::'",
        Terminal::PlusEqual => "'+='",
        Terminal::MinusEqual => "'-='",
        Terminal::StarEqual => "'*='",
        Terminal::SlashEqual => "'/='",
        Terminal::Equal => "'='",
        Terminal::EqualEqual => "'=='",
        Terminal::NotEqual => "'!='",
        Terminal::Less => "'<'",
        Terminal::LessEqual => "'<='",
        Terminal::Greater => "'>'",
        Terminal::GreaterEqual => "'>='",
        Terminal::Plus => "'+'",
        Terminal::Minus => "'-'",
        Terminal::Star => "'*'",
        Terminal::Slash => "'/'",
        Terminal::Percent => "'%'",
        Terminal::Ampersand => "'&'",
        Terminal::Pipe => "'|'",
        Terminal::At => "'@'",
        Terminal::Bang => "'!'",
        Terminal::DotDotDot => "'...'",
        Terminal::FatArrow => "'=>'",
        Terminal::Pub => "'pub'",
        Terminal::Func => "'fun'",
        Terminal::TypeKeyword => "'type'",
        Terminal::Const => "'const'",
        Terminal::From => "'from'",
        Terminal::If => "'if'",
        Terminal::Else => "'else'",
        Terminal::Match => "'match'",
        Terminal::Using => "'using'",
        Terminal::In => "'in'",
        Terminal::Defer => "'defer'",
        Terminal::Return => "'return'",
        Terminal::Yield => "'yield'",
        Terminal::Break => "'break'",
        Terminal::Continue => "'continue'",
        Terminal::As => "'as'",
        Terminal::Or => "'or'",
        Terminal::Repeat => "'repeat'",
        Terminal::While => "'while'",
        Terminal::Until => "'until'",
        Terminal::For => "'for'",
        Terminal::Mut => "'mut'",
        Terminal::Mod => "'mod'",
        Terminal::Use => "'use'",
        Terminal::TypeOpaque => "'opaque'",
        Terminal::Never => "'never'",
        Terminal::TypeS8 => "'s8'",
        Terminal::TypeS16 => "'s16'",
        Terminal::TypeS32 => "'s32'",
        Terminal::TypeS64 => "'s64'",
        Terminal::TypeU8 => "'u8'",
        Terminal::TypeU16 => "'u16'",
        Terminal::TypeU32 => "'u32'",
        Terminal::TypeU64 => "'u64'",
        Terminal::TypeUSize => "'usize'",
        Terminal::TypeSSize => "'ssize'",
        Terminal::Newline => "newline",
        Terminal::Eof => "end of file",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::syntax::lexer::Lexer;

    fn parse_str(src: &str) -> Result<ParsedFile, String> {
        let tokens = Lexer::new(src.to_string()).tokenize()?;
        let mut parser = Parser::new(tokens);
        parser.parse_file_declarations("unit_test.hart")
    }

    #[test]
    fn ll1_parses_all_top_level_decls_and_types() {
        let src = r#"
mod my_app::core
use std::*
const typed_k s32 42
type PtrPair [T] {
    ptr T.&mut
    ro T.&.&
    arr [4]u8
    tup (s32, String)
    unit ()
    single (s64,)
    cb fun(@impl opaque.&, s32, ...) :none or s32
}
const inferred_k 99
fun ExternalFn (x s32, ...) s32 from "ext_fn"
pub {
    use std::libc::Malloc
    PtrPair
    inferred_k
    ExternalFn
}
"#;
        let parsed = parse_str(src).expect("expected top-level declarations to parse");
        assert_eq!(parsed.module_name.as_deref(), Some("my_app::core"));
        assert_eq!(parsed.uses.len(), 2);
        assert_eq!(parsed.source_file.type_aliases.len(), 1);
        assert_eq!(parsed.source_file.definitions.len(), 2);
        assert_eq!(parsed.source_file.extern_functions.len(), 1);
    }

    #[test]
    fn ll1_parses_expressions_postfix_and_intrinsics() {
        let src = r#"
fun Demo (@impl opaque.&) s32 {
    mut x = 1
    x += 2
    x -= 1
    x *= 3
    x /= 2
    s = SizeOf!(x)
    t = TypeInfo![s32 or :none]()
    loc = Src!()
    c = (x as s64).SizeOf!()
    arr = [1, 2, 3]
    idx = arr[0]
    tup = .(1, :ok)
    first = tup.0
    m = match tup.1 {
        :ok => 10
        else => 0
    }
    defer {
        :none
    }
    repeat 2 {
        continue
    }
    while x < 0 {
        break
    }
    until x > 0 {
        break
    }
    for item in arr {
        yield
    }
    return m
}
"#;
        let parsed = parse_str(src).expect("expected expressions and statements to parse");
        assert_eq!(parsed.source_file.definitions.len(), 1);
    }

    #[test]
    fn ll1_reports_expected_parse_errors() {
        assert!(parse_str("pub { mod foo }")
            .unwrap_err()
            .contains("'pub' cannot be used on 'mod' declarations"));
        assert!(parse_str("pub { Missing }")
            .unwrap_err()
            .contains("cannot export undefined symbol 'Missing'"));
        assert!(parse_str("mod a\nmod b")
            .unwrap_err()
            .contains("more than one module declaration"));
        assert!(parse_str("123")
            .unwrap_err()
            .contains("unexpected token at top level"));
        assert!(parse_str("pub 123")
            .unwrap_err()
            .contains("expected '{', found 123"));
        assert!(parse_str("fun Main () s32 { return s32 }")
            .unwrap_err()
            .contains("unexpected type token 's32' in expression position"));
        assert!(parse_str("fun Main () s32 { return Unknown!(1) }")
            .unwrap_err()
            .contains("unknown intrinsic function 'Unknown!'"));
    }
}
