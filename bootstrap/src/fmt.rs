#[derive(Debug, Clone, PartialEq, Eq)]
enum TokKind {
    Ident,
    Number,
    String,
    Symbol, // :foo
    Op,     // ==, !=, <=, >=, +=, -=, *=, /=, %=, =>, ::, .&, .&mut, .*, ..., +, -, *, /, %, <, >, =, &, |, @
    Punct,  // (, ), [, ], {, }, ,, ., :
    Comment,
    Newline,
}

#[derive(Debug, Clone)]
struct Tok {
    kind: TokKind,
    text: String,
}

fn tokenize_for_fmt(source: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let chars: Vec<char> = source.chars().collect();
    let n = chars.len();
    let mut i = 0;

    while i < n {
        let ch = chars[i];
        if ch == '\r' {
            i += 1;
            continue;
        }
        if ch == '\n' {
            out.push(Tok {
                kind: TokKind::Newline,
                text: "\n".to_string(),
            });
            i += 1;
            continue;
        }
        if ch == ' ' || ch == '\t' {
            i += 1;
            continue;
        }
        if ch == '#' {
            let start = i;
            while i < n && chars[i] != '\n' {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            out.push(Tok {
                kind: TokKind::Comment,
                text: text.trim_end().to_string(),
            });
            continue;
        }
        if ch == '"' {
            let start = i;
            i += 1;
            while i < n {
                if chars[i] == '\\' && i + 1 < n {
                    i += 2;
                    continue;
                }
                if chars[i] == '"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push(Tok {
                kind: TokKind::String,
                text: chars[start..i].iter().collect(),
            });
            continue;
        }
        if ch == ':' {
            if i + 1 < n && chars[i + 1] == ':' {
                out.push(Tok {
                    kind: TokKind::Op,
                    text: "::".to_string(),
                });
                i += 2;
                continue;
            }
            if i + 1 < n && (chars[i + 1].is_ascii_alphanumeric() || chars[i + 1] == '_') {
                let start = i;
                i += 1;
                while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                out.push(Tok {
                    kind: TokKind::Symbol,
                    text: chars[start..i].iter().collect(),
                });
                continue;
            }
            out.push(Tok {
                kind: TokKind::Punct,
                text: ":".to_string(),
            });
            i += 1;
            continue;
        }
        if ch == '.' {
            if i + 2 < n && chars[i + 1] == '.' && chars[i + 2] == '.' {
                out.push(Tok {
                    kind: TokKind::Op,
                    text: "...".to_string(),
                });
                i += 3;
                continue;
            }
            if i + 1 < n && chars[i + 1] == '&' {
                if i + 4 < n
                    && chars[i + 2] == 'm'
                    && chars[i + 3] == 'u'
                    && chars[i + 4] == 't'
                    && !(i + 5 < n && (chars[i + 5].is_ascii_alphanumeric() || chars[i + 5] == '_'))
                {
                    out.push(Tok {
                        kind: TokKind::Op,
                        text: ".&mut".to_string(),
                    });
                    i += 5;
                    continue;
                }
                out.push(Tok {
                    kind: TokKind::Op,
                    text: ".&".to_string(),
                });
                i += 2;
                continue;
            }
            if i + 1 < n && chars[i + 1] == '*' {
                out.push(Tok {
                    kind: TokKind::Op,
                    text: ".*".to_string(),
                });
                i += 2;
                continue;
            }
            out.push(Tok {
                kind: TokKind::Punct,
                text: ".".to_string(),
            });
            i += 1;
            continue;
        }
        if ch.is_ascii_digit() {
            let start = i;
            if ch == '0' && i + 1 < n && (chars[i + 1] == 'x' || chars[i + 1] == 'X') {
                i += 2;
                while i < n && (chars[i].is_ascii_hexdigit() || chars[i] == '_') {
                    i += 1;
                }
            } else if ch == '0' && i + 1 < n && (chars[i + 1] == 'b' || chars[i + 1] == 'B') {
                i += 2;
                while i < n && (chars[i] == '0' || chars[i] == '1' || chars[i] == '_') {
                    i += 1;
                }
            } else {
                while i < n && (chars[i].is_ascii_digit() || chars[i] == '_') {
                    i += 1;
                }
            }
            out.push(Tok {
                kind: TokKind::Number,
                text: chars[start..i].iter().collect(),
            });
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            let start = i;
            i += 1;
            while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            if i < n && chars[i] == '!' {
                i += 1;
            }
            out.push(Tok {
                kind: TokKind::Ident,
                text: chars[start..i].iter().collect(),
            });
            continue;
        }
        if matches!(ch, '(' | ')' | '[' | ']' | '{' | '}' | ',') {
            out.push(Tok {
                kind: TokKind::Punct,
                text: ch.to_string(),
            });
            i += 1;
            continue;
        }
        if i + 1 < n {
            let two: String = chars[i..i + 2].iter().collect();
            if matches!(
                two.as_str(),
                "==" | "!=" | "<=" | ">=" | "+=" | "-=" | "*=" | "/=" | "%=" | "=>"
            ) {
                out.push(Tok {
                    kind: TokKind::Op,
                    text: two,
                });
                i += 2;
                continue;
            }
        }
        out.push(Tok {
            kind: TokKind::Op,
            text: ch.to_string(),
        });
        i += 1;
    }

    out
}

fn is_keyword_for_space(text: &str) -> bool {
    matches!(
        text,
        "mod"
            | "use"
            | "pub"
            | "fun"
            | "type"
            | "const"
            | "mut"
            | "if"
            | "else"
            | "match"
            | "using"
            | "return"
            | "yield"
            | "defer"
            | "repeat"
            | "while"
            | "until"
            | "for"
            | "or"
            | "from"
    )
}

fn is_binary_or_assign_op(text: &str) -> bool {
    matches!(
        text,
        "+" | "-"
            | "*"
            | "/"
            | "%"
            | "=="
            | "!="
            | "<"
            | "<="
            | ">"
            | ">="
            | "="
            | "+="
            | "-="
            | "*="
            | "/="
            | "%="
            | "=>"
    )
}

fn strip_redundant_if_else_none(toks: Vec<Tok>) -> Vec<Tok> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum BraceKind {
        If,
        Other,
    }

    let mut brace_stack: Vec<BraceKind> = Vec::new();
    let mut out: Vec<Tok> = Vec::with_capacity(toks.len());
    let mut i = 0;

    while i < toks.len() {
        let t = &toks[i];
        if t.kind == TokKind::Punct && t.text == "{" {
            let prev_non_nl = out
                .iter()
                .rev()
                .find(|x| x.kind != TokKind::Newline && x.kind != TokKind::Comment);
            let is_if = prev_non_nl.is_some_and(|x| x.kind == TokKind::Ident && x.text == "if");
            brace_stack.push(if is_if {
                BraceKind::If
            } else {
                BraceKind::Other
            });
            out.push(t.clone());
            i += 1;
            continue;
        }
        if t.kind == TokKind::Punct && t.text == "}" {
            brace_stack.pop();
            out.push(t.clone());
            i += 1;
            continue;
        }

        if brace_stack.last() == Some(&BraceKind::If)
            && t.kind == TokKind::Ident
            && t.text == "else"
        {
            // Match: else => :none (possibly followed by optional comma / newline / '}')
            let mut j = i + 1;
            while j < toks.len() && toks[j].kind == TokKind::Newline {
                j += 1;
            }
            if j < toks.len()
                && toks[j].kind == TokKind::Op
                && toks[j].text == "=>"
                && j + 1 < toks.len()
            {
                let mut k = j + 1;
                while k < toks.len() && toks[k].kind == TokKind::Newline {
                    k += 1;
                }
                if k < toks.len() && toks[k].kind == TokKind::Symbol && toks[k].text == ":none" {
                    let mut after = k + 1;
                    while after < toks.len()
                        && (toks[after].kind == TokKind::Newline
                            || (toks[after].kind == TokKind::Punct && toks[after].text == ","))
                    {
                        after += 1;
                    }
                    if after < toks.len()
                        && toks[after].kind == TokKind::Punct
                        && toks[after].text == "}"
                    {
                        // Remove trailing comma or newline right before `else`
                        while out.last().is_some_and(|x| {
                            x.kind == TokKind::Newline
                                || (x.kind == TokKind::Punct && x.text == ",")
                        }) {
                            out.pop();
                        }
                        // If multi-line `if` (an earlier newline exists in this `if`), keep one newline before `}`
                        let has_nl_in_if = out
                            .iter()
                            .rev()
                            .take_while(|x| !(x.kind == TokKind::Punct && x.text == "{"))
                            .any(|x| x.kind == TokKind::Newline);
                        if has_nl_in_if {
                            out.push(Tok {
                                kind: TokKind::Newline,
                                text: "\n".to_string(),
                            });
                        }
                        i = after;
                        continue;
                    }
                }
            }
        }

        out.push(t.clone());
        i += 1;
    }

    out
}

fn find_matching(toks: &[Tok], open_idx: usize, open: &str, close: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, t) in toks.iter().enumerate().skip(open_idx) {
        if t.text == open {
            depth += 1;
        } else if t.text == close {
            depth -= 1;
            if depth == 0 {
                return Some(idx);
            }
        }
    }
    None
}

fn split_first_arg(toks: &[Tok], open_paren: usize, close_paren: usize) -> Option<(usize, usize)> {
    if open_paren + 1 >= close_paren {
        return None;
    }
    let mut depth = 0usize;
    for idx in (open_paren + 1)..close_paren {
        match toks[idx].text.as_str() {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            "," if depth == 0 => return Some((open_paren + 1, idx)),
            _ => {}
        }
    }
    Some((open_paren + 1, close_paren))
}

fn is_complex_first_arg(arg: &[Tok]) -> bool {
    if arg.is_empty() {
        return false;
    }
    let non_nl: Vec<&Tok> = arg.iter().filter(|t| t.kind != TokKind::Newline).collect();
    if non_nl.is_empty() {
        return false;
    }
    // Struct / tuple / array literals stay prefix: Cast!(.{ ... })[T]
    if non_nl.len() >= 2 && non_nl[0].text == "." && matches!(non_nl[1].text.as_str(), "{" | "(" | "[")
    {
        return false;
    }
    // Trailing .&, .&mut, .*
    if matches!(non_nl.last().unwrap().text.as_str(), ".&" | ".&mut" | ".*") {
        return true;
    }
    // Contains a call `(...)`, or top-level binary operator, or member chain `a.b`
    let mut depth = 0usize;
    for (idx, t) in non_nl.iter().enumerate() {
        match t.text.as_str() {
            "(" | "[" | "{" => {
                if t.text == "(" && idx > 0 && non_nl[idx - 1].kind == TokKind::Ident {
                    return true;
                }
                depth += 1;
            }
            ")" | "]" | "}" => depth = depth.saturating_sub(1),
            op if depth == 0 && is_binary_or_assign_op(op) && !(op == "-" && idx == 0) => {
                return true;
            }
            _ => {}
        }
    }
    false
}

fn normalize_ufcs(mut toks: Vec<Tok>) -> Vec<Tok> {
    // 1. Simple receiver UFCS -> prefix: <simple>.Fn(args...) -> Fn(<simple>, args...)
    let mut changed = true;
    while changed {
        changed = false;
        let mut out: Vec<Tok> = Vec::with_capacity(toks.len());
        let mut i = 0;
        let mut in_sig_or_decl = false;
        while i < toks.len() {
            if toks[i].kind == TokKind::Ident
                && matches!(toks[i].text.as_str(), "fun" | "type" | "mod" | "use")
            {
                in_sig_or_decl = true;
            }
            if toks[i].kind == TokKind::Punct && toks[i].text == "{" || toks[i].kind == TokKind::Newline {
                in_sig_or_decl = false;
            }

            if !in_sig_or_decl
                && i + 3 < toks.len()
                && matches!(
                    toks[i].kind,
                    TokKind::Ident | TokKind::Number | TokKind::String | TokKind::Symbol
                )
                && toks[i + 1].kind == TokKind::Punct
                && toks[i + 1].text == "."
                && toks[i + 2].kind == TokKind::Ident
                && toks[i + 3].kind == TokKind::Punct
                && toks[i + 3].text == "("
            {
                let prev_is_dot_or_close = out.last().is_some_and(|p| {
                    matches!(
                        p.text.as_str(),
                        "." | "::" | ")" | "]" | ".&" | ".&mut" | ".*"
                    )
                });
                if !prev_is_dot_or_close {
                    if let Some(close_p) = find_matching(&toks, i + 3, "(", ")") {
                        out.push(toks[i + 2].clone()); // Fn
                        out.push(toks[i + 3].clone()); // (
                        out.push(toks[i].clone()); // simple receiver
                        if close_p > i + 4 {
                            out.push(Tok {
                                kind: TokKind::Punct,
                                text: ",".to_string(),
                            });
                            out.extend_from_slice(&toks[i + 4..=close_p]);
                        } else {
                            out.push(toks[close_p].clone());
                        }
                        i = close_p + 1;
                        changed = true;
                        continue;
                    }
                }
            }

            // 2. Prefix call on a complex first arg -> UFCS: Fn(ComplexExpr, rest...) -> ComplexExpr.Fn(rest...)
            if !in_sig_or_decl
                && i + 2 < toks.len()
                && toks[i].kind == TokKind::Ident
                && !is_keyword_for_space(&toks[i].text)
                && toks[i + 1].kind == TokKind::Punct
                && toks[i + 1].text == "("
            {
                let prev_is_dot_or_kw = out.last().is_some_and(|p| {
                    p.text == "." || p.text == "::" || p.text == "fun" || p.text == ".{" || p.text == "{"
                });
                if !prev_is_dot_or_kw {
                    if let Some(close_p) = find_matching(&toks, i + 1, "(", ")") {
                        if let Some((arg_start, arg_end)) = split_first_arg(&toks, i + 1, close_p) {
                            let first_arg = &toks[arg_start..arg_end];
                            if is_complex_first_arg(first_arg) {
                                let has_bin = first_arg.iter().any(|t| is_binary_or_assign_op(&t.text));
                                let already_paren = first_arg.first().is_some_and(|t| t.text == "(")
                                    && first_arg.last().is_some_and(|t| t.text == ")");
                                if has_bin && !already_paren {
                                    out.push(Tok {
                                        kind: TokKind::Punct,
                                        text: "(".to_string(),
                                    });
                                    out.extend_from_slice(first_arg);
                                    out.push(Tok {
                                        kind: TokKind::Punct,
                                        text: ")".to_string(),
                                    });
                                } else {
                                    out.extend_from_slice(first_arg);
                                }
                                out.push(Tok {
                                    kind: TokKind::Punct,
                                    text: ".".to_string(),
                                });
                                out.push(toks[i].clone());
                                out.push(toks[i + 1].clone());
                                if arg_end < close_p {
                                    // skip comma right after first_arg
                                    out.extend_from_slice(&toks[arg_end + 1..=close_p]);
                                } else {
                                    out.push(toks[close_p].clone());
                                }
                                i = close_p + 1;
                                changed = true;
                                continue;
                            }
                        }
                    }
                }
            }

            out.push(toks[i].clone());
            i += 1;
        }
        toks = out;
    }
    toks
}

fn needs_space(prev: &Tok, curr: &Tok, prev_prev: Option<&Tok>) -> bool {
    if prev.kind == TokKind::Newline || curr.kind == TokKind::Newline {
        return false;
    }
    if curr.kind == TokKind::Comment {
        return true;
    }
    if prev.text == "@" || prev.text == "::" || curr.text == "::" {
        return false;
    }
    if curr.text == "," || curr.text == ")" || curr.text == "]" {
        return false;
    }
    if prev.text == "(" || prev.text == "[" {
        return false;
    }
    if prev.text == "." || curr.text == "." || curr.text == ".&" || curr.text == ".&mut" || curr.text == ".*" {
        return false;
    }
    if prev.text == ".&" || prev.text == ".&mut" || prev.text == ".*" {
        return !matches!(curr.text.as_str(), "(" | "[" | "," | ")" | "]");
    }
    // Cast!(x)[T] or fn()[T] or arr[i] (keep space in `fun Name (`)
    if curr.text == "("
        && prev.kind == TokKind::Ident
        && !is_keyword_for_space(&prev.text)
        && prev_prev.map_or(true, |pp| pp.text != "fun")
    {
        return false;
    }
    if curr.text == "[" && (prev.text == ")" || prev.kind == TokKind::Ident && !is_keyword_for_space(&prev.text)) {
        return false;
    }
    // Unary minus: `-x`, `(-1)`, `return -1`, `= -1`, `=> -1`
    if prev.text == "-" {
        let unary = prev_prev.map_or(true, |pp| {
            pp.kind == TokKind::Newline
                || matches!(
                    pp.text.as_str(),
                    "(" | "[" | "{" | "," | "=>" | "=" | "==" | "!=" | "<" | "<=" | ">" | ">="
                        | "+" | "-" | "*" | "/" | "%" | "return" | "yield"
                )
        });
        if unary {
            return false;
        }
    }
    if curr.text == "{" && prev.text == "." {
        return false;
    }
    if is_binary_or_assign_op(&prev.text) || is_binary_or_assign_op(&curr.text) {
        return true;
    }
    if prev.text == "," || prev.text == ":" {
        return true;
    }
    if prev.text == "{" || curr.text == "}" || curr.text == "{" {
        return true;
    }
    true
}

fn normalize_compound_assign(toks: Vec<Tok>) -> Vec<Tok> {
    let mut out = Vec::with_capacity(toks.len());
    let n = toks.len();
    let mut i = 0;

    while i < n {
        // Process one statement/line slice up to Newline, {, }, or =>
        let start = i;
        let mut depth = 0usize;
        while i < n {
            let t = &toks[i];
            if depth == 0
                && (t.kind == TokKind::Newline
                    || t.text == "{"
                    || t.text == "}"
                    || t.text == "=>")
            {
                break;
            }
            if t.text == "(" || t.text == "[" || t.text == "{" {
                depth += 1;
            } else if t.text == ")" || t.text == "]" || t.text == "}" {
                depth = depth.saturating_sub(1);
            }
            i += 1;
        }
        let end = i;

        // Exclude trailing comment from statement matching
        let mut stmt_end = end;
        if stmt_end > start && toks[stmt_end - 1].kind == TokKind::Comment {
            stmt_end -= 1;
        }

        let stmt = &toks[start..stmt_end];
        let mut rewritten = false;

        // Find top-level '='
        let mut eq_idx = None;
        let mut d = 0usize;
        for (idx, t) in stmt.iter().enumerate() {
            if t.text == "(" || t.text == "[" || t.text == "{" {
                d += 1;
            } else if t.text == ")" || t.text == "]" || t.text == "}" {
                d = d.saturating_sub(1);
            } else if d == 0 && t.kind == TokKind::Op && t.text == "=" {
                eq_idx = Some(idx);
                break;
            }
        }

        if let Some(eq) = eq_idx {
            let prefix_len = if stmt.first().is_some_and(|t| t.kind == TokKind::Ident && t.text == "defer") {
                1
            } else {
                0
            };
            let lhs = &stmt[prefix_len..eq];
            let rhs = &stmt[eq + 1..];
            let lhs_valid = !lhs.is_empty()
                && !lhs.iter().any(|t| {
                    t.text == "mut" || t.text == "(" || t.text == "=" || t.text == "const"
                });
            if lhs_valid
                && rhs.len() > lhs.len() + 1
                && rhs[..lhs.len()]
                    .iter()
                    .zip(lhs.iter())
                    .all(|(a, b)| a.kind == b.kind && a.text == b.text)
            {
                let op = &rhs[lhs.len()];
                if op.kind == TokKind::Op
                    && matches!(op.text.as_str(), "+" | "-" | "*" | "/")
                {
                    let tail = &rhs[lhs.len() + 1..];
                    let mut td = 0usize;
                    let mut tail_safe = !tail.is_empty();
                    for t in tail {
                        if t.text == "(" || t.text == "[" || t.text == "{" {
                            td += 1;
                        } else if t.text == ")" || t.text == "]" || t.text == "}" {
                            td = td.saturating_sub(1);
                        } else if td == 0 && t.kind == TokKind::Op {
                            let is_cmp_or_assign = matches!(
                                t.text.as_str(),
                                "==" | "!=" | "<" | "<=" | ">" | ">=" | "=" | "+=" | "-=" | "*=" | "/="
                            );
                            let is_add_sub = matches!(t.text.as_str(), "+" | "-");
                            let is_mul_div = matches!(t.text.as_str(), "*" | "/" | "%");
                            if is_cmp_or_assign
                                || is_add_sub
                                || (matches!(op.text.as_str(), "*" | "/") && is_mul_div)
                            {
                                tail_safe = false;
                                break;
                            }
                        }
                    }
                    if tail_safe {
                        out.extend_from_slice(&stmt[..prefix_len]);
                        out.extend_from_slice(lhs);
                        out.push(Tok {
                            kind: TokKind::Op,
                            text: format!("{}=", op.text),
                        });
                        out.extend_from_slice(tail);
                        if stmt_end < end {
                            out.push(toks[stmt_end].clone());
                        }
                        rewritten = true;
                    }
                }
            }
        }

        if !rewritten {
            out.extend_from_slice(&toks[start..end]);
        }

        if i < n {
            out.push(toks[i].clone());
            i += 1;
        }
    }
    out
}

pub fn format_hart_source(source: &str) -> String {
    let toks = tokenize_for_fmt(source);
    let toks = strip_redundant_if_else_none(toks);
    let toks = normalize_ufcs(toks);
    let toks = normalize_compound_assign(toks);

    let mut lines: Vec<String> = Vec::new();
    let mut indent: usize = 0;
    let mut line_toks: Vec<Tok> = Vec::new();

    let flush_line = |line_toks: &mut Vec<Tok>, indent: &mut usize, lines: &mut Vec<String>| {
        if line_toks.is_empty() {
            lines.push(String::new());
            return;
        }
        let starts_with_close = line_toks.first().is_some_and(|t| t.text == "}");
        let effective_indent = if starts_with_close {
            indent.saturating_sub(1)
        } else {
            *indent
        };

        let mut buf = " ".repeat(effective_indent * 4);
        for idx in 0..line_toks.len() {
            if idx > 0 {
                let pp = if idx >= 2 { Some(&line_toks[idx - 2]) } else { None };
                if needs_space(&line_toks[idx - 1], &line_toks[idx], pp) {
                    buf.push(' ');
                }
            }
            buf.push_str(&line_toks[idx].text);
        }
        lines.push(buf.trim_end().to_string());

        for t in line_toks.iter() {
            if t.kind == TokKind::Punct {
                if t.text == "{" {
                    *indent += 1;
                } else if t.text == "}" {
                    *indent = indent.saturating_sub(1);
                }
            }
        }
        line_toks.clear();
    };

    for t in toks {
        if t.kind == TokKind::Newline {
            flush_line(&mut line_toks, &mut indent, &mut lines);
        } else {
            line_toks.push(t);
        }
    }
    if !line_toks.is_empty() {
        flush_line(&mut line_toks, &mut indent, &mut lines);
    }

    // Collapse consecutive blank lines to at most 1, trim leading/trailing blank lines
    let mut final_lines: Vec<String> = Vec::with_capacity(lines.len());
    let mut prev_blank = true;
    for l in lines {
        let is_blank = l.is_empty();
        if is_blank && prev_blank {
            continue;
        }
        final_lines.push(l);
        prev_blank = is_blank;
    }
    while final_lines.last().is_some_and(|l| l.is_empty()) {
        final_lines.pop();
    }

    if final_lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", final_lines.join("\n"))
    }
}
