//! Fast single-pass TypeScript type-stripping, JSX/TSX lowering, and JS minifier.

/// Strip TypeScript-only syntax (`interface`, `type` aliases, `import type`, param/return annotations, `as T`).
pub fn strip_typescript(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut in_block_skip = false;
    let mut brace_depth: i32 = 0;

    for raw_line in src.lines() {
        let trimmed = raw_line.trim();
        if in_block_skip {
            for ch in trimmed.chars() {
                if ch == '{' { brace_depth += 1; }
                if ch == '}' { brace_depth -= 1; }
            }
            if brace_depth <= 0 {
                in_block_skip = false;
                brace_depth = 0;
            }
            out.push('\n');
            continue;
        }
        if trimmed.starts_with("import type ") || trimmed.starts_with("export type ") && trimmed.contains('=') {
            out.push('\n');
            continue;
        }
        if trimmed.starts_with("interface ") || trimmed.starts_with("export interface ") {
            for ch in trimmed.chars() {
                if ch == '{' { brace_depth += 1; }
                if ch == '}' { brace_depth -= 1; }
            }
            if brace_depth > 0 {
                in_block_skip = true;
            }
            out.push('\n');
            continue;
        }
        if trimmed.starts_with("type ") && trimmed.contains('=') && !trimmed.contains("typeof ") {
            out.push('\n');
            continue;
        }

        let cleaned = strip_inline_ts_annotations(raw_line);
        out.push_str(&cleaned);
        out.push('\n');
    }
    out
}

fn strip_inline_ts_annotations(line: &str) -> String {
    let bytes = line.as_bytes();
    let n = bytes.len();
    let mut out = String::with_capacity(n);
    let mut i = 0;
    let mut in_str: Option<u8> = None;
    let mut paren_depth = 0i32;

    while i < n {
        let b = bytes[i];
        if let Some(q) = in_str {
            out.push(b as char);
            if b == b'\\' && i + 1 < n {
                i += 1;
                out.push(bytes[i] as char);
            } else if b == q {
                in_str = None;
            }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' || b == b'`' {
            in_str = Some(b);
            out.push(b as char);
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
            out.push_str(&line[i..]);
            break;
        }
        if b == b'(' {
            paren_depth += 1;
            out.push('(');
            i += 1;
            continue;
        }
        if b == b')' {
            paren_depth = (paren_depth - 1).max(0);
            out.push(')');
            i += 1;
            // Strip function return type `): RetType {` or `): RetType =>`
            let rest = line[i..].trim_start();
            if rest.starts_with(':') {
                let ws_len = line[i..].len() - rest.len();
                let mut j = i + ws_len + 1;
                while j < n {
                    let c = bytes[j];
                    if c == b'{' || c == b';' || (c == b'=' && j + 1 < n && bytes[j + 1] == b'>') {
                        break;
                    }
                    j += 1;
                }
                i = j;
                out.push(' ');
            }
            continue;
        }
        // Strip parameter type annotation `name: Type` inside parens
        if paren_depth > 0 && b == b':' {
            let prev_trim = out.trim_end();
            let prev_is_ident = prev_trim
                .chars()
                .last()
                .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '?');
            if prev_is_ident && !prev_trim.ends_with("case") {
                if out.ends_with('?') {
                    out.pop();
                }
                let mut j = i + 1;
                let mut angle = 0i32;
                while j < n {
                    let c = bytes[j];
                    if c == b'<' { angle += 1; }
                    else if c == b'>' { angle = (angle - 1).max(0); }
                    else if angle == 0 && (c == b',' || c == b')' || c == b'=') {
                        break;
                    }
                    j += 1;
                }
                i = j;
                continue;
            }
        }
        // Strip variable type annotation `let/const x: Type = ...`
        if paren_depth == 0 && b == b':' {
            let trimmed = out.trim_start();
            if (trimmed.starts_with("let ") || trimmed.starts_with("const ") || trimmed.starts_with("var "))
                && !out.contains('?')
                && !out.contains('{')
            {
                let mut j = i + 1;
                let mut angle = 0i32;
                while j < n {
                    let c = bytes[j];
                    if c == b'<' { angle += 1; }
                    else if c == b'>' { angle = (angle - 1).max(0); }
                    else if angle == 0 && (c == b'=' || c == b';') {
                        break;
                    }
                    j += 1;
                }
                if j < n && (bytes[j] == b'=' || bytes[j] == b';') {
                    out.push(' ');
                    i = j;
                    continue;
                }
            }
        }
        // Strip ` as Type`
        if b == b' ' && line[i..].starts_with(" as ") {
            let after = &line[i + 4..];
            let mut take = 0usize;
            for ch in after.chars() {
                if ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' || ch == '[' || ch == ']' {
                    take += ch.len_utf8();
                } else {
                    break;
                }
            }
            if take > 0 {
                i += 4 + take;
                continue;
            }
        }
        out.push(b as char);
        i += 1;
    }
    out
}

/// Transform basic JSX/TSX elements (`<Tag attr="v" x={expr}>children</Tag>`, `<Tag />`, `<>...</>`)
/// into `h(tag, props, ...children)` calls.
pub fn transform_jsx(src: &str, factory: &str) -> String {
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut out = String::with_capacity(n + 64);
    let mut i = 0;
    let mut in_str: Option<u8> = None;

    while i < n {
        let b = bytes[i];
        if let Some(q) = in_str {
            out.push(b as char);
            if b == b'\\' && i + 1 < n {
                i += 1;
                out.push(bytes[i] as char);
            } else if b == q {
                in_str = None;
            }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' || b == b'`' {
            in_str = Some(b);
            out.push(b as char);
            i += 1;
            continue;
        }
        if b == b'<' && looks_like_jsx_start(bytes, i, &out) {
            if let Some((rendered, next_i)) = parse_jsx_element(src, i, factory) {
                out.push_str(&rendered);
                i = next_i;
                continue;
            }
        }
        out.push(b as char);
        i += 1;
    }
    out
}

fn looks_like_jsx_start(bytes: &[u8], i: usize, emitted: &str) -> bool {
    if i + 1 >= bytes.len() { return false; }
    let next = bytes[i + 1];
    if !(next.is_ascii_alphabetic() || next == b'>') {
        return false;
    }
    let prev = emitted.trim_end().chars().last();
    matches!(prev, None | Some('(' | '[' | '{' | ',' | ':' | '=' | '?' | ';' | 'n' | '!' | '&' | '|' | '>'))
}

fn parse_jsx_element(src: &str, start: usize, factory: &str) -> Option<(String, usize)> {
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut i = start + 1;

    // Fragment `<>...</>`
    if i < n && bytes[i] == b'>' {
        let (children, end_i) = parse_jsx_children(src, i + 1, "", factory)?;
        let args = if children.is_empty() {
            "null".to_string()
        } else {
            format!("null, {}", children.join(", "))
        };
        return Some((format!("{factory}(Fragment, {args})"), end_i));
    }

    let tag_start = i;
    while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.' || bytes[i] == b'-') {
        i += 1;
    }
    let tag = &src[tag_start..i];
    if tag.is_empty() { return None; }
    let is_component = tag.chars().next().is_some_and(|c| c.is_ascii_uppercase());
    let tag_expr = if is_component { tag.to_string() } else { format!("\"{tag}\"") };

    // Parse attributes
    let mut props: Vec<String> = Vec::new();
    while i < n {
        while i < n && bytes[i].is_ascii_whitespace() { i += 1; }
        if i >= n { return None; }
        if bytes[i] == b'/' && i + 1 < n && bytes[i + 1] == b'>' {
            let pstr = if props.is_empty() { "null".to_string() } else { format!("{{ {} }}", props.join(", ")) };
            return Some((format!("{factory}({tag_expr}, {pstr})"), i + 2));
        }
        if bytes[i] == b'>' {
            i += 1;
            break;
        }
        let a_start = i;
        while i < n && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'-') {
            i += 1;
        }
        let aname = &src[a_start..i];
        if aname.is_empty() { return None; }
        while i < n && bytes[i].is_ascii_whitespace() { i += 1; }
        if i < n && bytes[i] == b'=' {
            i += 1;
            while i < n && bytes[i].is_ascii_whitespace() { i += 1; }
            let val = if i < n && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let q = bytes[i];
                let vs = i;
                i += 1;
                while i < n && bytes[i] != q { i += 1; }
                if i < n { i += 1; }
                src[vs..i].to_string()
            } else if i < n && bytes[i] == b'{' {
                let (expr, ni) = read_balanced_braces(src, i)?;
                i = ni;
                expr
            } else {
                return None;
            };
            let key = if aname.contains('-') { format!("\"{aname}\"") } else { aname.to_string() };
            props.push(format!("{key}: {val}"));
        } else {
            let key = if aname.contains('-') { format!("\"{aname}\"") } else { aname.to_string() };
            props.push(format!("{key}: true"));
        }
    }

    let (children, end_i) = parse_jsx_children(src, i, tag, factory)?;
    let pstr = if props.is_empty() { "null".to_string() } else { format!("{{ {} }}", props.join(", ")) };
    if children.is_empty() {
        Some((format!("{factory}({tag_expr}, {pstr})"), end_i))
    } else {
        Some((format!("{factory}({tag_expr}, {pstr}, {})", children.join(", ")), end_i))
    }
}

fn parse_jsx_children(src: &str, start: usize, close_tag: &str, factory: &str) -> Option<(Vec<String>, usize)> {
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut i = start;
    let mut children = Vec::new();
    let closing = format!("</{close_tag}>");

    while i < n {
        if src[i..].starts_with(&closing) {
            return Some((children, i + closing.len()));
        }
        if bytes[i] == b'{' {
            let (expr, ni) = read_balanced_braces(src, i)?;
            let ex = expr.trim();
            if !ex.is_empty() {
                children.push(transform_jsx(ex, factory));
            }
            i = ni;
            continue;
        }
        if bytes[i] == b'<' {
            let (nested, ni) = parse_jsx_element(src, i, factory)?;
            children.push(nested);
            i = ni;
            continue;
        }
        let ts = i;
        while i < n && bytes[i] != b'<' && bytes[i] != b'{' {
            i += 1;
        }
        let raw = src[ts..i].replace('\n', " ");
        let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        if !collapsed.is_empty() {
            let esc = collapsed.replace('\\', "\\\\").replace('"', "\\\"");
            children.push(format!("\"{esc}\""));
        }
    }
    None
}

fn read_balanced_braces(src: &str, start: usize) -> Option<(String, usize)> {
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut i = start + 1;
    let mut depth = 1i32;
    let mut in_str: Option<u8> = None;
    let inner_start = i;

    while i < n {
        let b = bytes[i];
        if let Some(q) = in_str {
            if b == b'\\' && i + 1 < n { i += 2; continue; }
            if b == q { in_str = None; }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' || b == b'`' {
            in_str = Some(b);
        } else if b == b'{' {
            depth += 1;
        } else if b == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some((src[inner_start..i].to_string(), i + 1));
            }
        }
        i += 1;
    }
    None
}

/// Fast JS comment & whitespace minifier preserving string/template literals.
pub fn minify_js(src: &str) -> String {
    let bytes = src.as_bytes();
    let n = bytes.len();
    let mut out = String::with_capacity(n);
    let mut i = 0;
    let mut in_str: Option<u8> = None;
    let mut pending_space = false;

    while i < n {
        let b = bytes[i];
        if let Some(q) = in_str {
            out.push(b as char);
            if b == b'\\' && i + 1 < n {
                i += 1;
                out.push(bytes[i] as char);
            } else if b == q {
                in_str = None;
            }
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'/' {
            while i < n && bytes[i] != b'\n' { i += 1; }
            continue;
        }
        if b == b'/' && i + 1 < n && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < n && !(bytes[i] == b'*' && bytes[i + 1] == b'/') { i += 1; }
            i = (i + 2).min(n);
            continue;
        }
        if b.is_ascii_whitespace() {
            pending_space = true;
            i += 1;
            continue;
        }
        if pending_space {
            let prev = out.bytes().last();
            let need = match (prev, Some(b)) {
                (Some(p), Some(c)) => {
                    (p.is_ascii_alphanumeric() || p == b'_' || p == b'$')
                        && (c.is_ascii_alphanumeric() || c == b'_' || c == b'$')
                }
                _ => false,
            };
            if need {
                out.push(' ');
            }
            pending_space = false;
        }
        if b == b'"' || b == b'\'' || b == b'`' {
            in_str = Some(b);
        }
        out.push(b as char);
        i += 1;
    }
    out
}
