//! Canonical code formatter engine (`arcafmt`) for Arca source code.

use arca_lexer::{Lexer, Token, TokenKind};

pub struct ArcaFormatter {
    indent_size: usize,
}

impl Default for ArcaFormatter {
    fn default() -> Self {
        Self::new()
    }
}

impl ArcaFormatter {
    pub fn new() -> Self {
        Self { indent_size: 4 }
    }

    pub fn format_source<S: AsRef<str>>(&self, source: S) -> String {
        self.format_source_for_path(source, false)
    }

    /// Format `.arca` or `.arcax` (JSX-preserving) source code idempotently.
    pub fn format_source_for_path<S: AsRef<str>>(&self, source: S, is_arcax: bool) -> String {
        let src = source.as_ref();
        if is_arcax {
            return self.format_arcax_source(src);
        }
        let tokens: Vec<Token> = Lexer::new(src)
            .tokenize_all()
            .into_iter()
            .filter(|t| t.kind != TokenKind::Eof)
            .collect();

        let lines: Vec<&str> = src.lines().collect();
        if lines.is_empty() {
            return String::new();
        }

        let mut tok_idx = 0usize;
        let mut out = String::new();
        let mut indent_level = 0usize;
        let mut prev_was_blank = false;

        for (zero_line, raw_line) in lines.iter().enumerate() {
            let line_no = zero_line + 1;
            let mut line_tokens: Vec<&Token> = Vec::new();
            while tok_idx < tokens.len() && tokens[tok_idx].span.start_loc.line <= line_no {
                if tokens[tok_idx].span.start_loc.line == line_no {
                    line_tokens.push(&tokens[tok_idx]);
                }
                tok_idx += 1;
            }

            let comment = extract_line_comment(raw_line);
            if line_tokens.is_empty() && comment.is_none() {
                if !out.is_empty() && !prev_was_blank {
                    out.push('\n');
                    prev_was_blank = true;
                }
                continue;
            }
            prev_was_blank = false;

            let leading_closes = line_tokens
                .iter()
                .take_while(|t| matches!(t.kind, TokenKind::CloseBrace))
                .count();
            let line_indent = indent_level.saturating_sub(leading_closes);

            if is_expandable_inline_block(&line_tokens) {
                let mut cur_indent = line_indent;
                let mut seg_start = 0usize;
                for (i, tok) in line_tokens.iter().enumerate() {
                    if matches!(tok.kind, TokenKind::OpenBrace) {
                        let head = self.render_line_tokens(&line_tokens[seg_start..=i]);
                        out.push_str(&" ".repeat(cur_indent * self.indent_size));
                        out.push_str(&head);
                        out.push('\n');
                        cur_indent += 1;
                        seg_start = i + 1;
                    } else if matches!(tok.kind, TokenKind::CloseBrace) {
                        if seg_start < i {
                            let body = self.render_line_tokens(&line_tokens[seg_start..i]);
                            out.push_str(&" ".repeat(cur_indent * self.indent_size));
                            out.push_str(&body);
                            out.push('\n');
                        }
                        cur_indent = cur_indent.saturating_sub(1);
                        out.push_str(&" ".repeat(cur_indent * self.indent_size));
                        out.push('}');
                        if i + 1 == line_tokens.len() {
                            if let Some(c) = comment {
                                out.push(' ');
                                out.push_str(c);
                            }
                        }
                        out.push('\n');
                        seg_start = i + 1;
                    } else if matches!(tok.kind, TokenKind::Semicolon) && seg_start <= i {
                        let stmt_str = self.render_line_tokens(&line_tokens[seg_start..=i]);
                        out.push_str(&" ".repeat(cur_indent * self.indent_size));
                        out.push_str(&stmt_str);
                        out.push('\n');
                        seg_start = i + 1;
                    }
                }
                if seg_start < line_tokens.len() {
                    let tail = self.render_line_tokens(&line_tokens[seg_start..]);
                    out.push_str(&" ".repeat(cur_indent * self.indent_size));
                    out.push_str(&tail);
                    out.push('\n');
                }
                indent_level = cur_indent;
                continue;
            }

            let rendered_tokens = self.render_line_tokens(&line_tokens);
            out.push_str(&" ".repeat(line_indent * self.indent_size));
            out.push_str(&rendered_tokens);
            if let Some(c) = comment {
                if !rendered_tokens.is_empty() {
                    out.push(' ');
                }
                out.push_str(c);
            }
            out.push('\n');

            let opens = line_tokens
                .iter()
                .filter(|t| matches!(t.kind, TokenKind::OpenBrace))
                .count();
            let closes = line_tokens
                .iter()
                .filter(|t| matches!(t.kind, TokenKind::CloseBrace))
                .count();
            indent_level = indent_level.saturating_add(opens).saturating_sub(closes);
        }

        while out.ends_with("\n\n") {
            out.pop();
        }
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out
    }

    fn render_line_tokens(&self, tokens: &[&Token]) -> String {
        let mut out = String::new();
        let mut prev: Option<&TokenKind> = None;
        for (idx, tok) in tokens.iter().enumerate() {
            if let Some(p) = prev {
                if self.should_insert_space(p, &tok.kind, tokens.get(idx + 1).map(|t| &t.kind)) {
                    out.push(' ');
                }
            }
            out.push_str(&self.token_text(&tok.kind));
            prev = Some(&tok.kind);
        }
        out
    }

    fn token_text(&self, kind: &TokenKind) -> String {
        match kind {
            TokenKind::Identifier(id) => id.clone(),
            TokenKind::IntLiteral(n) => n.to_string(),
            TokenKind::FloatLiteral(f) => f.to_string(),
            TokenKind::StringLiteral(s) => format!("\"{}\"", escape_str(s)),
            TokenKind::TemplateString(parts) => {
                let mut out = String::from("`");
                for p in parts {
                    match p {
                        arca_lexer::TemplatePart::Lit(s) => {
                            out.push_str(&escape_template(s));
                        }
                        arca_lexer::TemplatePart::ExprSrc(e) => {
                            out.push_str("${");
                            out.push_str(e);
                            out.push('}');
                        }
                    }
                }
                out.push('`');
                out
            }
            TokenKind::CharLiteral(c) => format!("'{}'", escape_char(*c)),
            _ => format!("{}", kind),
        }
    }

    fn should_insert_space(
        &self,
        prev: &TokenKind,
        curr: &TokenKind,
        _next: Option<&TokenKind>,
    ) -> bool {
        if matches!(
            curr,
            TokenKind::Comma
                | TokenKind::Semicolon
                | TokenKind::Colon
                | TokenKind::CloseParen
                | TokenKind::CloseBracket
                | TokenKind::Dot
                | TokenKind::ColonColon
                | TokenKind::Question
        ) {
            return false;
        }
        if matches!(curr, TokenKind::PlusPlus | TokenKind::MinusMinus)
            && matches!(prev, TokenKind::Identifier(_))
        {
            return false;
        }
        if matches!(prev, TokenKind::PlusPlus | TokenKind::MinusMinus)
            && matches!(curr, TokenKind::Identifier(_))
        {
            return false;
        }
        if matches!(prev, TokenKind::This) && matches!(curr, TokenKind::Dot) {
            return false;
        }
        if matches!(prev, TokenKind::At) && matches!(curr, TokenKind::Identifier(_)) {
            return false;
        }
        if matches!(curr, TokenKind::OpenParen) {
            return !matches!(
                prev,
                TokenKind::Identifier(_) | TokenKind::OpenParen | TokenKind::OpenBracket | TokenKind::Dot
            );
        }
        if matches!(curr, TokenKind::OpenBracket)
            && matches!(prev, TokenKind::Identifier(_) | TokenKind::CloseBracket)
        {
            return false;
        }
        if matches!(
            prev,
            TokenKind::OpenParen | TokenKind::OpenBracket | TokenKind::Dot | TokenKind::ColonColon
        ) {
            return false;
        }
        if matches!(prev, TokenKind::CloseBrace) && matches!(curr, TokenKind::Semicolon | TokenKind::Comma) {
            return false;
        }
        if matches!(prev, TokenKind::Not) && !matches!(curr, TokenKind::If | TokenKind::Else) {
            // Keep unary `!x` compact unless `!` precedes a type in `T ! E`.
            return matches!(
                curr,
                TokenKind::Identifier(id) if id.chars().next().map_or(false, |c| c.is_uppercase())
            );
        }
        true
    }

    /// JSX-aware idempotent formatter for `.arcax` files:
    /// - Splits multi-statement `;` lines outside strings/templates/JSX
    /// - Indents `{ ... }`, `( ... )`, and JSX `<Tag> ... </Tag>` / `<> ... </>` by 4 spaces
    /// - Preserves JSX attributes, text nodes, `className="..."`, and comments verbatim
    /// - Strips trailing whitespace and collapses consecutive blank lines
    fn format_arcax_source(&self, src: &str) -> String {
        let mut expanded_lines: Vec<String> = Vec::new();
        for raw in src.lines() {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                expanded_lines.push(String::new());
                continue;
            }
            if !trimmed.starts_with("//") && !trimmed.starts_with("for ") && !trimmed.starts_with('<') {
                let parts = split_top_level_semis(trimmed);
                if parts.len() > 1 {
                    for p in parts {
                        let pt = p.trim();
                        if !pt.is_empty() {
                            expanded_lines.push(pt.to_string());
                        }
                    }
                    continue;
                }
            }
            expanded_lines.push(trimmed.to_string());
        }

        let mut out = String::new();
        let mut indent: usize = 0;
        let mut prev_blank = false;

        for line in expanded_lines {
            if line.is_empty() {
                if !out.is_empty() && !prev_blank {
                    out.push('\n');
                    prev_blank = true;
                }
                continue;
            }
            prev_blank = false;

            let leading_dedent = count_leading_dedents(&line);
            let line_indent = indent.saturating_sub(leading_dedent);
            out.push_str(&" ".repeat(line_indent * self.indent_size));
            out.push_str(&line);
            out.push('\n');

            let (opens, closes) = count_arcax_delims(&line);
            indent = indent.saturating_add(opens).saturating_sub(closes);
        }

        while out.ends_with("\n\n") {
            out.pop();
        }
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out
    }

    /// Migrate legacy Arca syntax (`fn ... ->`, `let mut`, immutable `let`, `none`)
    /// to canonical TS-native Arca syntax (`function ... :`, `let` / `const`, `null`).
    pub fn migrate_to_ts_syntax<S: AsRef<str>>(&self, source: S) -> String {
        let src = source.as_ref();
        let tokens: Vec<Token> = Lexer::new(src)
            .tokenize_all()
            .into_iter()
            .filter(|t| t.kind != TokenKind::Eof)
            .collect();

        // Collect names that are reassigned anywhere so we only convert never-reassigned `let` to `const`.
        let mut reassigned = std::collections::HashSet::new();
        for w in tokens.windows(2) {
            if let TokenKind::Identifier(name) = &w[0].kind {
                if matches!(
                    w[1].kind,
                    TokenKind::Assign
                        | TokenKind::PlusAssign
                        | TokenKind::MinusAssign
                        | TokenKind::StarAssign
                        | TokenKind::SlashAssign
                        | TokenKind::PlusPlus
                        | TokenKind::MinusMinus
                ) {
                    // Only count plain reassignment, not `let name = ...`
                    reassigned.insert(name.clone());
                }
            }
        }
        // Refine: exclude identifiers that ONLY appear after `let`/`const` with `=` and never again on LHS.
        reassigned.clear();
        for i in 0..tokens.len() {
            if let TokenKind::Identifier(name) = &tokens[i].kind {
                let prev_is_decl = i > 0
                    && matches!(
                        tokens[i - 1].kind,
                        TokenKind::Let | TokenKind::Const | TokenKind::Mut | TokenKind::Dot | TokenKind::Colon
                    );
                let next_is_assign = tokens.get(i + 1).map_or(false, |t| {
                    matches!(
                        t.kind,
                        TokenKind::Assign
                            | TokenKind::PlusAssign
                            | TokenKind::MinusAssign
                            | TokenKind::StarAssign
                            | TokenKind::SlashAssign
                            | TokenKind::PlusPlus
                            | TokenKind::MinusMinus
                    )
                });
                if !prev_is_decl && next_is_assign {
                    reassigned.insert(name.clone());
                }
            }
        }

        // Compute byte-level replacements so comments, blank lines, and layout stay intact.
        let mut edits: Vec<(usize, usize, String)> = Vec::new();
        let mut i = 0usize;
        while i < tokens.len() {
            match &tokens[i].kind {
                TokenKind::Fn => {
                    // Replace `fn name(...) -> Ret` with `function name(...): Ret`
                    if matches!(tokens.get(i + 1).map(|t| &t.kind), Some(TokenKind::Identifier(_) | TokenKind::Null)) {
                        edits.push((tokens[i].span.start, tokens[i].span.end, "function".into()));
                        // Scan ahead to matching `)` of parameter list and replace `->` with `:`
                        let mut j = i + 2;
                        if matches!(tokens.get(j).map(|t| &t.kind), Some(TokenKind::Less)) {
                            let mut angle = 0usize;
                            while j < tokens.len() {
                                match tokens[j].kind {
                                    TokenKind::Less => angle += 1,
                                    TokenKind::Greater => {
                                        angle = angle.saturating_sub(1);
                                        if angle == 0 { j += 1; break; }
                                    }
                                    TokenKind::Shr => {
                                        angle = angle.saturating_sub(2);
                                        if angle == 0 { j += 1; break; }
                                    }
                                    _ => {}
                                }
                                j += 1;
                            }
                        }
                        if matches!(tokens.get(j).map(|t| &t.kind), Some(TokenKind::OpenParen)) {
                            let mut depth = 0usize;
                            while j < tokens.len() {
                                match tokens[j].kind {
                                    TokenKind::OpenParen => depth += 1,
                                    TokenKind::CloseParen => {
                                        depth = depth.saturating_sub(1);
                                        if depth == 0 { j += 1; break; }
                                    }
                                    _ => {}
                                }
                                j += 1;
                            }
                            if let Some(arrow) = tokens.get(j) {
                                if arrow.kind == TokenKind::Arrow {
                                    // Replace ` -> ` (or `->`) cleanly with `: `
                                    let start = if arrow.span.start > 0 && src.as_bytes()[arrow.span.start - 1] == b' ' {
                                        arrow.span.start - 1
                                    } else {
                                        arrow.span.start
                                    };
                                    edits.push((start, arrow.span.end, ":".into()));
                                }
                            }
                        }
                    }
                }
                TokenKind::Let => {
                    if let Some(next) = tokens.get(i + 1) {
                        if next.kind == TokenKind::Mut {
                            // `let mut` -> `let`
                            edits.push((tokens[i].span.start, next.span.end, "let".into()));
                            i += 1;
                        } else if let TokenKind::Identifier(var_name) = &next.kind {
                            let is_for_init = i > 0
                                && matches!(tokens[i - 1].kind, TokenKind::For | TokenKind::OpenParen);
                            if !is_for_init && !reassigned.contains(var_name) {
                                edits.push((tokens[i].span.start, tokens[i].span.end, "const".into()));
                            }
                        }
                    }
                }
                TokenKind::NoneKw => {
                    edits.push((tokens[i].span.start, tokens[i].span.end, "null".into()));
                }
                _ => {}
            }
            i += 1;
        }

        edits.sort_by_key(|e| e.0);
        let mut out = String::with_capacity(src.len() + 64);
        let mut cursor = 0usize;
        for (start, end, repl) in edits {
            if start < cursor || end > src.len() {
                continue;
            }
            out.push_str(&src[cursor..start]);
            out.push_str(&repl);
            cursor = end;
        }
        out.push_str(&src[cursor..]);
        out
    }
}

fn split_top_level_semis(line: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_str = false;
    let mut in_tpl = false;
    let mut esc = false;
    let mut depth = 0i32;
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if esc {
            cur.push(ch);
            esc = false;
            i += 1;
            continue;
        }
        if !in_str && !in_tpl && ch == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            for &rest in &chars[i..] {
                cur.push(rest);
            }
            break;
        }
        if ch == '\\' && (in_str || in_tpl) {
            cur.push(ch);
            esc = true;
            i += 1;
            continue;
        }
        if ch == '"' && !in_tpl {
            in_str = !in_str;
            cur.push(ch);
        } else if ch == '`' && !in_str {
            in_tpl = !in_tpl;
            cur.push(ch);
        } else if !in_str && !in_tpl {
            match ch {
                '(' | '{' | '[' => { depth += 1; cur.push(ch); }
                ')' | '}' | ']' => { depth -= 1; cur.push(ch); }
                ';' if depth == 0 => {
                    parts.push(std::mem::take(&mut cur));
                }
                _ => cur.push(ch),
            }
        } else {
            cur.push(ch);
        }
        i += 1;
    }
    if !cur.trim().is_empty() {
        parts.push(cur);
    }
    parts
}

fn count_leading_dedents(line: &str) -> usize {
    if line.starts_with("</") || line.starts_with("/>") || line == ">" {
        return 1;
    }
    let mut n = 0usize;
    for ch in line.chars() {
        if matches!(ch, '}' | ')' | ']') {
            n += 1;
        } else {
            break;
        }
    }
    n
}

fn count_arcax_delims(line: &str) -> (usize, usize) {
    if line.starts_with("//") {
        return (0, 0);
    }
    let mut opens = 0usize;
    let mut closes = 0usize;
    let mut in_str = false;
    let mut in_tpl = false;
    let mut esc = false;
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if esc { esc = false; i += 1; continue; }
        if !in_str && !in_tpl && ch == '/' && i + 1 < chars.len() && chars[i + 1] == '/' {
            break;
        }
        if ch == '\\' && (in_str || in_tpl) { esc = true; i += 1; continue; }
        if ch == '"' && !in_tpl { in_str = !in_str; i += 1; continue; }
        if ch == '`' && !in_str { in_tpl = !in_tpl; i += 1; continue; }
        if !in_str && !in_tpl {
            match ch {
                '{' | '(' | '[' => opens += 1,
                '}' | ')' | ']' => closes += 1,
                '<' => {
                    if i + 1 < chars.len() && chars[i + 1] == '/' {
                        closes += 1;
                        i += 2;
                        continue;
                    }
                    // JSX opening tag `<Tag` or fragment `<>` (not `<=` or `< ` comparison)
                    let is_jsx_open = (i + 1 < chars.len() && chars[i + 1] == '>')
                        || (i + 1 < chars.len() && chars[i + 1].is_ascii_alphabetic()
                            && (i == 0 || matches!(chars[i - 1], ' ' | '(' | '{' | '>' | ',' | ':' | '=' | '?')));
                    if is_jsx_open {
                        opens += 1;
                    }
                }
                '/' if i + 1 < chars.len() && chars[i + 1] == '>' => {
                    closes += 1;
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        i += 1;
    }
    (opens, closes)
}

fn is_expandable_inline_block(tokens: &[&Token]) -> bool {
    let Some(open_pos) = tokens.iter().position(|t| matches!(t.kind, TokenKind::OpenBrace)) else {
        return false;
    };
    if open_pos + 1 >= tokens.len() {
        return false;
    }
    let has_semi = tokens.iter().any(|t| matches!(t.kind, TokenKind::Semicolon));
    let is_decl_or_ctrl = tokens[..open_pos].iter().any(|t| {
        matches!(
            t.kind,
            TokenKind::Fn
                | TokenKind::Struct
                | TokenKind::Enum
                | TokenKind::Extend
                | TokenKind::Interface
                | TokenKind::If
                | TokenKind::Else
                | TokenKind::While
                | TokenKind::For
                | TokenKind::Loop
                | TokenKind::Match
        )
    });
    has_semi || (is_decl_or_ctrl && !matches!(tokens[open_pos + 1].kind, TokenKind::CloseBrace))
}

fn escape_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn escape_char(c: char) -> String {
    match c {
        '\\' => "\\\\".to_string(),
        '\'' => "\\'".to_string(),
        '\n' => "\\n".to_string(),
        '\r' => "\\r".to_string(),
        '\t' => "\\t".to_string(),
        other => other.to_string(),
    }
}

fn escape_template(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('`', "\\`")
        .replace("${", "\\${")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

fn extract_line_comment(line: &str) -> Option<&str> {
    let bytes = line.as_bytes();
    let mut in_str = false;
    let mut in_char = false;
    let mut escaped = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if escaped {
            escaped = false;
            i += 1;
            continue;
        }
        if (in_str || in_char) && b == b'\\' {
            escaped = true;
            i += 1;
            continue;
        }
        if !in_char && b == b'"' {
            in_str = !in_str;
        } else if !in_str && b == b'\'' {
            in_char = !in_char;
        } else if !in_str && !in_char && b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            return Some(line[i..].trim_end());
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::ArcaFormatter;

    #[test]
    fn preserves_comments_and_newlines() {
        let src = "// header comment\nfn main(){\nlet a=1+2 // inline\nlet b = \"x\\ny\"\nprintln(b)\n}\n";
        let fmt = ArcaFormatter::new();
        let once = fmt.format_source(src);
        assert!(once.contains("// header comment"));
        assert!(once.contains("    let a = 1 + 2 // inline"));
        assert!(once.contains("    let b = \"x\\ny\""));
        assert!(once.contains("    println(b)"));
        assert_eq!(fmt.format_source(&once), once);
    }

    #[test]
    fn canonicalizes_indentation_and_blank_lines() {
        let src = "struct Point{\nx:i64,\n\n\ny:i64,\n}\n";
        let fmt = ArcaFormatter::new();
        let out = fmt.format_source(src);
        assert_eq!(out, "struct Point {\n    x: i64,\n\n    y: i64,\n}\n");
    }
}
