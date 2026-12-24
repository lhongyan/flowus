use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub const C_BG: Color = Color::Rgb(40, 40, 40);
pub const C_FG: Color = Color::Rgb(235, 219, 178);
pub const C_GRAY: Color = Color::Rgb(146, 131, 116);
pub const C_YELLOW: Color = Color::Rgb(250, 189, 47);
pub const C_ORANGE: Color = Color::Rgb(254, 128, 25);
pub const C_BLUE: Color = Color::Rgb(131, 165, 152);
pub const C_GREEN: Color = Color::Rgb(184, 187, 38);
pub const C_AQUA: Color = Color::Rgb(142, 192, 124);
pub const C_RED: Color = Color::Rgb(251, 73, 52);
pub const C_PURPLE: Color = Color::Rgb(211, 134, 155);
pub const C_SELECT_BG: Color = Color::Rgb(80, 73, 69);

pub fn display_width(s: &str) -> usize {
    s.width()
}

pub fn truncate_to_width(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if s.width() <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0usize;
    let budget = max.saturating_sub(1);
    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if w + cw > budget {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push('…');
    out
}

fn inline_spans(text: &str, base: Style) -> Vec<(String, Style)> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<(String, Style)> = Vec::new();
    let mut buf = String::new();
    let mut i = 0usize;

    let push_buf = |out: &mut Vec<(String, Style)>, buf: &mut String| {
        if !buf.is_empty() {
            out.push((std::mem::take(buf), base));
        }
    };

    while i < chars.len() {
        // inline code
        if chars[i] == '`' {
            if let Some(end) = find_char(&chars, i + 1, '`') {
                push_buf(&mut out, &mut buf);
                let code: String = chars[i + 1..end].iter().collect();
                out.push((
                    code,
                    base.fg(C_YELLOW).add_modifier(Modifier::BOLD),
                ));
                i = end + 1;
                continue;
            }
        }
        // bold **text**
        if chars[i] == '*' && i + 1 < chars.len() && chars[i + 1] == '*' {
            if let Some(end) = find_seq(&chars, i + 2, &['*', '*']) {
                push_buf(&mut out, &mut buf);
                let inner: String = chars[i + 2..end].iter().collect();
                let sub = inline_spans(&inner, base.add_modifier(Modifier::BOLD));
                out.extend(sub);
                i = end + 2;
                continue;
            }
        }
        // italic *text*
        if chars[i] == '*' && !(i + 1 < chars.len() && chars[i + 1] == '*') {
            if let Some(end) = find_char(&chars, i + 1, '*') {
                if end > i + 1 {
                    push_buf(&mut out, &mut buf);
                    let inner: String = chars[i + 1..end].iter().collect();
                    let sub = inline_spans(&inner, base.add_modifier(Modifier::ITALIC));
                    out.extend(sub);
                    i = end + 1;
                    continue;
                }
            }
        }
        // image ![alt](url)
        if chars[i] == '!' && i + 1 < chars.len() && chars[i + 1] == '[' {
            if let Some(close_rel) = find_char(&chars, i + 2, ']') {
                if close_rel + 1 < chars.len() && chars[close_rel + 1] == '(' {
                    if let Some(paren) = find_char(&chars, close_rel + 2, ')') {
                        push_buf(&mut out, &mut buf);
                        let label: String = chars[i + 2..close_rel].iter().collect();
                        let url: String = chars[close_rel + 2..paren].iter().collect();
                        out.push((
                            format!("🖼 {}", if label.is_empty() { "图片" } else { &label }),
                            base.fg(C_PURPLE).add_modifier(Modifier::BOLD),
                        ));
                        if !url.is_empty() {
                            out.push((format!(" ({})", url), base.fg(C_GRAY)));
                        }
                        i = paren + 1;
                        continue;
                    }
                }
            }
        }
        // link [label](url)
        if chars[i] == '[' {
            if let Some(close) = find_char(&chars, i + 1, ']') {
                if close + 1 < chars.len() && chars[close + 1] == '(' {
                    if let Some(paren) = find_char(&chars, close + 2, ')') {
                        push_buf(&mut out, &mut buf);
                        let label: String = chars[i + 1..close].iter().collect();
                        let url: String = chars[close + 2..paren].iter().collect();
                        out.push((
                            label,
                            base.fg(C_BLUE).add_modifier(Modifier::UNDERLINED),
                        ));
                        if !url.is_empty() && !url.starts_with('#') {
                            out.push((format!(" ({})", url), base.fg(C_GRAY)));
                        }
                        i = paren + 1;
                        continue;
                    }
                }
            }
        }
        // strikethrough ~~text~~
        if chars[i] == '~' && i + 1 < chars.len() && chars[i + 1] == '~' {
            if let Some(end) = find_seq(&chars, i + 2, &['~', '~']) {
                push_buf(&mut out, &mut buf);
                let inner: String = chars[i + 2..end].iter().collect();
                let sub = inline_spans(
                    &inner,
                    base.add_modifier(Modifier::CROSSED_OUT),
                );
                out.extend(sub);
                i = end + 2;
                continue;
            }
        }
        buf.push(chars[i]);
        i += 1;
    }
    push_buf(&mut out, &mut buf);
    out
}

fn find_char(chars: &[char], start: usize, target: char) -> Option<usize> {
    (start..chars.len()).find(|&i| chars[i] == target)
}

fn find_seq(chars: &[char], start: usize, seq: &[char]) -> Option<usize> {
    if seq.len() != 2 || start + 1 >= chars.len() {
        return None;
    }
    (start..chars.len() - 1).find(|&i| chars[i] == seq[0] && chars[i + 1] == seq[1])
}

fn chars_to_line(prefix: &[Span<'static>], chars: &[(char, Style)]) -> Line<'static> {
    let mut spans: Vec<Span<'static>> = prefix.to_vec();
    let mut buf = String::new();
    let mut cur_style: Option<Style> = None;
    for (ch, style) in chars {
        if cur_style != Some(*style) {
            if let Some(st) = cur_style {
                spans.push(Span::styled(std::mem::take(&mut buf), st));
            }
            cur_style = Some(*style);
        }
        buf.push(*ch);
    }
    if let Some(st) = cur_style {
        spans.push(Span::styled(buf, st));
    }
    Line::from(spans)
}

fn wrap_spans_to_lines(
    spans: &[(String, Style)],
    width: usize,
    first_prefix: Vec<Span<'static>>,
    cont_prefix: Vec<Span<'static>>,
) -> Vec<Line<'static>> {
    let width = width.max(12);
    let mut lines: Vec<Line<'static>> = Vec::new();

    let mut cur: Vec<(char, Style)> = Vec::new();
    let mut cur_width = 0usize;
    let mut prefix = first_prefix;
    let mut prefix_width = spans_width(&prefix);

    let flush = |lines: &mut Vec<Line<'static>>,
                     cur: &mut Vec<(char, Style)>,
                     prefix: &[Span<'static>],
                     cont_prefix: &[Span<'static>],
                     cur_width: &mut usize,
                     prefix_width: &mut usize| {
        while matches!(cur.last(), Some((c, _)) if c.is_whitespace()) {
            cur.pop();
        }
        lines.push(chars_to_line(prefix, cur));
        cur.clear();
        *cur_width = *prefix_width;
        let _ = cont_prefix;
    };

    for (text, style) in spans {
        for ch in text.chars() {
            if ch == '\n' {
                flush(
                    &mut lines,
                    &mut cur,
                    &prefix,
                    &cont_prefix,
                    &mut cur_width,
                    &mut prefix_width,
                );
                prefix = cont_prefix.clone();
                prefix_width = spans_width(&prefix);
                cur_width = prefix_width;
                continue;
            }
            let cw = ch.width().unwrap_or(0);
            if cur_width + cw > width && !cur.is_empty() {
                // Try to break at the last whitespace in current line
                if ch.is_whitespace() {
                    flush(
                        &mut lines,
                        &mut cur,
                        &prefix,
                        &cont_prefix,
                        &mut cur_width,
                        &mut prefix_width,
                    );
                    prefix = cont_prefix.clone();
                    prefix_width = spans_width(&prefix);
                    cur_width = prefix_width;
                    continue;
                }
                if let Some(pos) = cur.iter().rposition(|(c, _)| c.is_whitespace()) {
                    if pos > 0 {
                        let tail: Vec<(char, Style)> = cur.split_off(pos + 1);
                        while matches!(cur.last(), Some((c, _)) if c.is_whitespace()) {
                            cur.pop();
                        }
                        lines.push(chars_to_line(&prefix, &cur));
                        cur = tail;
                        while matches!(cur.first(), Some((c, _)) if c.is_whitespace()) {
                            cur.remove(0);
                        }
                        prefix = cont_prefix.clone();
                        prefix_width = spans_width(&prefix);
                        cur_width = prefix_width + chars_width(&cur);
                    } else {
                        flush(
                            &mut lines,
                            &mut cur,
                            &prefix,
                            &cont_prefix,
                            &mut cur_width,
                            &mut prefix_width,
                        );
                        prefix = cont_prefix.clone();
                        prefix_width = spans_width(&prefix);
                        cur_width = prefix_width;
                    }
                } else {
                    flush(
                        &mut lines,
                        &mut cur,
                        &prefix,
                        &cont_prefix,
                        &mut cur_width,
                        &mut prefix_width,
                    );
                    prefix = cont_prefix.clone();
                    prefix_width = spans_width(&prefix);
                    cur_width = prefix_width;
                }
            }
            if ch.is_control() {
                continue;
            }
            cur.push((ch, *style));
            cur_width += cw;
        }
    }
    if !cur.is_empty() || lines.is_empty() {
        while matches!(cur.last(), Some((c, _)) if c.is_whitespace()) {
            cur.pop();
        }
        lines.push(chars_to_line(&prefix, &cur));
    }
    lines
}

fn spans_width(spans: &[Span<'static>]) -> usize {
    spans.iter().map(|s| s.content.width()).sum()
}

fn chars_width(chars: &[(char, Style)]) -> usize {
    chars.iter().map(|(c, _)| c.width().unwrap_or(0)).sum()
}

fn prefixed_span(text: &str, style: Style) -> Span<'static> {
    Span::styled(text.to_string(), style)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TableAlign {
    Left,
    Center,
    Right,
}

fn split_table_row(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = t.strip_suffix('|').unwrap_or(t);
    t.split('|')
        .map(|c| c.trim().replace("\\|", "|"))
        .collect()
}

fn is_table_separator(line: &str) -> bool {
    let trimmed = line.trim();
    if !trimmed.contains('|') || !trimmed.contains('-') {
        return false;
    }
    let cells = split_table_row(trimmed);
    if cells.is_empty() {
        return false;
    }
    cells.iter().all(|c| {
        let c = c.trim();
        !c.is_empty() && c.contains('-') && c.chars().all(|ch| ch == '-' || ch == ':')
    })
}

fn table_alignments(sep_cells: &[String]) -> Vec<TableAlign> {
    sep_cells
        .iter()
        .map(|c| {
            let c = c.trim();
            let left = c.starts_with(':');
            let right = c.ends_with(':');
            match (left, right) {
                (true, true) => TableAlign::Center,
                (false, true) => TableAlign::Right,
                _ => TableAlign::Left,
            }
        })
        .collect()
}

fn pad_table_cell(text: &str, width: usize, align: TableAlign) -> String {
    let truncated = truncate_to_width(text, width.max(1));
    let tw = display_width(&truncated);
    let pad = width.saturating_sub(tw);
    match align {
        TableAlign::Left => format!("{}{}", truncated, " ".repeat(pad)),
        TableAlign::Right => format!("{}{}", " ".repeat(pad), truncated),
        TableAlign::Center => {
            let left = pad / 2;
            let right = pad - left;
            format!("{}{}{}", " ".repeat(left), truncated, " ".repeat(right))
        }
    }
}

fn table_border(left: &str, mid: &str, right: &str, widths: &[usize]) -> Line<'static> {
    let mut s = String::new();
    s.push_str(left);
    for (i, w) in widths.iter().enumerate() {
        if i > 0 {
            s.push_str(mid);
        }
        s.push_str(&"─".repeat(w + 2));
    }
    s.push_str(right);
    Line::from(Span::styled(s, Style::default().fg(C_GRAY)))
}

fn render_table(rows: &[Vec<String>], aligns: &[TableAlign], width: usize) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = Vec::new();
    if rows.is_empty() {
        return out;
    }
    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(0).max(1);
    let mut widths = vec![1usize; cols];
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            if i < cols {
                widths[i] = widths[i].max(display_width(cell).max(1));
            }
        }
    }
    let overhead = 3 * cols + 1;
    let avail = width.saturating_sub(overhead).max(cols);
    while widths.iter().sum::<usize>() > avail {
        let Some((idx, _)) = widths.iter().enumerate().max_by_key(|(_, w)| **w) else {
            break;
        };
        if widths[idx] <= 1 {
            break;
        }
        widths[idx] -= 1;
    }
    out.push(table_border("┌", "┬", "┐", &widths));
    for (ri, row) in rows.iter().enumerate() {
        let cell_style = if ri == 0 {
            Style::default()
                .fg(C_BLUE)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_FG)
        };
        let mut spans: Vec<Span<'static>> = Vec::new();
        spans.push(Span::styled("│", Style::default().fg(C_GRAY)));
        for ci in 0..cols {
            let cell = row.get(ci).map(|s| s.as_str()).unwrap_or("");
            let align = aligns.get(ci).copied().unwrap_or(TableAlign::Left);
            let padded = pad_table_cell(cell, widths[ci], align);
            spans.push(Span::raw(" "));
            spans.push(Span::styled(padded, cell_style));
            spans.push(Span::raw(" "));
            spans.push(Span::styled("│", Style::default().fg(C_GRAY)));
        }
        out.push(Line::from(spans));
        if ri == 0 {
            out.push(table_border("├", "┼", "┤", &widths));
        }
    }
    out.push(table_border("└", "┴", "┘", &widths));
    out
}

fn code_keywords(lang: &str) -> &'static [&'static str] {
    let l = lang.to_lowercase();
    if l.contains("rust") || l == "rs" {
        &[
            "fn", "let", "mut", "pub", "use", "mod", "struct", "enum", "impl", "trait",
            "for", "while", "loop", "if", "else", "match", "return", "self", "Self", "crate",
            "where", "async", "await", "move", "ref", "type", "const", "static", "unsafe",
            "true", "false", "Some", "None", "Ok", "Err",
        ]
    } else if l.contains("python") || l == "py" {
        &[
            "def", "class", "import", "from", "as", "return", "if", "elif", "else", "for",
            "while", "in", "not", "and", "or", "is", "None", "True", "False", "try", "except",
            "finally", "with", "as", "pass", "break", "continue", "lambda", "yield", "async",
            "await", "self",
        ]
    } else if l.contains("sh") || l.contains("bash") || l.contains("zsh") || l.contains("shell") || l == "console" {
        &[
            "if", "then", "else", "elif", "fi", "for", "while", "do", "done", "case", "esac",
            "function", "in", "export", "local", "readonly", "unset", "return", "exit", "source",
            "echo", "printf", "test", "true", "false",
        ]
    } else if l.contains("sql") {
        &[
            "SELECT", "FROM", "WHERE", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE",
            "CREATE", "TABLE", "ALTER", "DROP", "INDEX", "JOIN", "LEFT", "RIGHT", "INNER",
            "OUTER", "ON", "GROUP", "BY", "ORDER", "HAVING", "LIMIT", "OFFSET", "AS", "AND",
            "OR", "NOT", "NULL", "IS", "IN", "LIKE", "CASE", "WHEN", "THEN", "ELSE", "END",
            "DISTINCT", "UNION", "ALL", "COUNT", "SUM", "AVG", "MIN", "MAX",
        ]
    } else if l.contains("java") || l.contains("kotlin") || l.contains("scala") || l.contains("groovy") {
        &[
            "public", "private", "protected", "class", "interface", "enum", "extends",
            "implements", "new", "return", "if", "else", "for", "while", "do", "switch",
            "case", "break", "continue", "try", "catch", "finally", "throw", "throws", "void",
            "int", "long", "short", "byte", "char", "boolean", "float", "double", "String",
            "static", "final", "abstract", "synchronized", "import", "package", "this", "super",
            "null", "true", "false", "fun", "val", "var", "when", "object", "data", "override",
        ]
    } else if l.contains("go") && l != "mongo" {
        &[
            "package", "import", "func", "var", "const", "type", "struct", "interface", "map",
            "chan", "go", "defer", "return", "if", "else", "for", "range", "switch", "case",
            "default", "break", "continue", "select", "fallthrough", "nil", "true", "false",
        ]
    } else if l.contains("javascript") || l.contains("typescript") || l == "js" || l == "ts" || l == "jsx" || l == "tsx" {
        &[
            "function", "const", "let", "var", "return", "if", "else", "for", "while", "do",
            "switch", "case", "break", "continue", "class", "extends", "new", "this", "import",
            "export", "from", "default", "async", "await", "try", "catch", "finally", "throw",
            "typeof", "instanceof", "in", "of", "null", "undefined", "true", "false", "interface",
            "type", "enum", "public", "private", "readonly",
        ]
    } else if l.contains("json") {
        &["true", "false", "null"]
    } else if l.contains("yaml") || l.contains("yml") {
        &["true", "false", "null", "yes", "no"]
    } else {
        &[
            "true", "false", "null", "None", "return", "if", "else", "for", "while",
            "function", "class", "def", "import", "from", "package", "public", "private",
            "static", "void", "int", "string", "const", "let", "var", "struct", "enum",
        ]
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn highlight_code_line(line: &str, lang: &str, in_block_comment: &mut bool) -> Vec<(String, Style)> {
    let lower = lang.to_lowercase();
    let hash_comment = lower.contains("py")
        || lower.contains("sh")
        || lower.contains("zsh")
        || lower.contains("yaml")
        || lower.contains("yml")
        || lower.contains("toml")
        || lower.contains("ruby");
    let dash_comment = lower.contains("sql") || lower.contains("lua");
    let keywords = code_keywords(lang);
    let default_style = Style::default().fg(C_AQUA);
    let keyword_style = Style::default().fg(C_ORANGE).add_modifier(Modifier::BOLD);
    let string_style = Style::default().fg(C_GREEN);
    let comment_style = Style::default().fg(C_GRAY).add_modifier(Modifier::ITALIC);
    let number_style = Style::default().fg(C_PURPLE);
    let var_style = Style::default().fg(C_YELLOW);
    let chars: Vec<char> = line.chars().collect();
    let mut out: Vec<(String, Style)> = Vec::new();
    let push = |out: &mut Vec<(String, Style)>, text: String, style: Style| {
        if text.is_empty() {
            return;
        }
        if let Some((last, st)) = out.last_mut() {
            if *st == style {
                last.push_str(&text);
                return;
            }
        }
        out.push((text, style));
    };
    let mut i = 0usize;
    while i < chars.len() {
        if *in_block_comment {
            let mut start = i;
            let mut found = false;
            while i + 1 < chars.len() {
                if chars[i] == '*' && chars[i + 1] == '/' {
                    i += 2;
                    found = true;
                    break;
                }
                i += 1;
            }
            if !found {
                i = chars.len();
            }
            push(&mut out, chars[start..i].iter().collect(), comment_style);
            start = i;
            let _ = start;
            if found {
                *in_block_comment = false;
            }
            continue;
        }
        if i + 1 < chars.len() && chars[i] == '/' && chars[i + 1] == '/' {
            push(&mut out, chars[i..].iter().collect(), comment_style);
            break;
        }
        if i + 1 < chars.len() && chars[i] == '/' && chars[i + 1] == '*' {
            *in_block_comment = true;
            push(&mut out, "/*".to_string(), comment_style);
            i += 2;
            continue;
        }
        if (hash_comment && chars[i] == '#')
            || (dash_comment && i + 1 < chars.len() && chars[i] == '-' && chars[i + 1] == '-')
        {
            push(&mut out, chars[i..].iter().collect(), comment_style);
            break;
        }
        let c = chars[i];
        if c == '"' || c == '\'' || c == '`' {
            let quote = c;
            let start = i;
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 2;
                    continue;
                }
                if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            push(&mut out, chars[start..i].iter().collect(), string_style);
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric()
                    || chars[i] == '.'
                    || chars[i] == '_'
                    || ((chars[i] == '+' || chars[i] == '-') && i > start && (chars[i - 1] == 'e' || chars[i - 1] == 'E')))
            {
                i += 1;
            }
            push(&mut out, chars[start..i].iter().collect(), number_style);
            continue;
        }
        if is_ident_start(c) {
            let start = i;
            i += 1;
            while i < chars.len() && is_ident_char(chars[i]) {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let style = if keywords.iter().any(|k| k.eq_ignore_ascii_case(&word)) {
                keyword_style
            } else if lower.contains("json") && chars.get(i..).map(|r| r.iter().find(|ch| !ch.is_whitespace()).copied()) == Some(Some(':')) {
                Style::default().fg(C_BLUE).add_modifier(Modifier::BOLD)
            } else {
                default_style
            };
            push(&mut out, word, style);
            continue;
        }
        if hash_comment && c == '$' && i + 1 < chars.len() && is_ident_start(chars[i + 1]) {
            let start = i;
            i += 2;
            while i < chars.len() && is_ident_char(chars[i]) {
                i += 1;
            }
            push(&mut out, chars[start..i].iter().collect(), var_style);
            continue;
        }
        push(&mut out, c.to_string(), default_style);
        i += 1;
    }
    out
}

fn leading_spaces(line: &str) -> usize {
    let mut n = 0usize;
    for ch in line.chars() {
        match ch {
            ' ' => n += 1,
            '\t' => n += 4,
            _ => break,
        }
    }
    n
}

fn list_depth(line: &str) -> usize {
    let spaces = leading_spaces(line);
    if spaces == 0 {
        0
    } else {
        (spaces / 2).clamp(1, 8)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Paragraph,
    Heading,
    Code,
    Quote,
    List,
    Table,
    Rule,
    Blank,
    Other,
}

#[derive(Clone, Copy, Debug)]
pub struct LineMeta {
    pub source_line: Option<usize>,
    pub logical_line: Option<usize>,
    pub kind: BlockKind,
}

impl LineMeta {
    pub fn other() -> Self {
        Self {
            source_line: None,
            logical_line: None,
            kind: BlockKind::Other,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct RenderedDoc {
    pub lines: Vec<Line<'static>>,
    pub meta: Vec<LineMeta>,
    pub logical_plain: Vec<String>,
}

impl RenderedDoc {
    fn push_decoration(&mut self, line: Line<'static>, source_line: Option<usize>, kind: BlockKind) {
        self.lines.push(line);
        self.meta.push(LineMeta {
            source_line,
            logical_line: None,
            kind,
        });
    }

    fn push_logical(
        &mut self,
        lines: Vec<Line<'static>>,
        plain: String,
        source_line: usize,
        kind: BlockKind,
    ) {
        let id = self.logical_plain.len();
        self.logical_plain.push(plain);
        for line in lines {
            self.lines.push(line);
            self.meta.push(LineMeta {
                source_line: Some(source_line),
                logical_line: Some(id),
                kind,
            });
        }
    }
}

fn spans_plain(spans: &[(String, Style)]) -> String {
    let mut out = String::new();
    for (text, _) in spans {
        out.push_str(text);
    }
    out
}

pub fn render_markdown_doc(markdown: &str, width: usize) -> RenderedDoc {
    let base = Style::default().fg(C_FG);
    let mut doc = RenderedDoc::default();
    let mut in_code = false;
    let mut code_lang = String::new();
    let mut in_block_comment = false;
    let width = width.max(12);
    let source_lines: Vec<&str> = markdown.lines().collect();
    let mut i = 0usize;

    while i < source_lines.len() {
        let raw = source_lines[i];
        let line = raw.trim_end_matches('\r');
        if in_code {
            if line.trim_start().starts_with("```") {
                in_code = false;
                code_lang.clear();
                in_block_comment = false;
                i += 1;
                continue;
            }
            let spans = highlight_code_line(line, &code_lang, &mut in_block_comment);
            let prefix = vec![prefixed_span("│ ", Style::default().fg(C_GRAY))];
            let wrapped = wrap_spans_to_lines(&spans, width, prefix.clone(), prefix);
            doc.push_logical(wrapped, line.to_string(), i, BlockKind::Code);
            i += 1;
            continue;
        }

        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_code = true;
            code_lang = trimmed.trim_start_matches('`').trim().to_string();
            in_block_comment = false;
            i += 1;
            continue;
        }

        if trimmed.is_empty() {
            doc.lines.push(Line::default());
            let id = doc.logical_plain.len();
            doc.logical_plain.push(String::new());
            doc.meta.push(LineMeta {
                source_line: Some(i),
                logical_line: Some(id),
                kind: BlockKind::Blank,
            });
            i += 1;
            continue;
        }

        // Table block
        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            if let Some(next_raw) = source_lines.get(i + 1) {
                if is_table_separator(next_raw) {
                    let sep_line = source_lines[i + 1];
                    let sep_cells = split_table_row(sep_line);
                    let aligns = table_alignments(&sep_cells);
                    let mut rows: Vec<Vec<String>> = vec![split_table_row(line)];
                    let mut row_src: Vec<usize> = vec![i];
                    let mut j = i + 2;
                    while j < source_lines.len() {
                        let next_raw = source_lines[j];
                        let t = next_raw.trim();
                        if t.starts_with('|') && t.ends_with('|') && !is_table_separator(next_raw) {
                            rows.push(split_table_row(next_raw));
                            row_src.push(j);
                            j += 1;
                        } else {
                            break;
                        }
                    }
                    let table_lines = render_table(&rows, &aligns, width);
                    let mut specs: Vec<(Option<usize>, Option<String>)> = Vec::new();
                    specs.push((Some(row_src[0]), None));
                    for (ri, cells) in rows.iter().enumerate() {
                        specs.push((Some(row_src[ri]), Some(cells.join(" | "))));
                        if ri == 0 {
                            specs.push((Some(i + 1), None));
                        }
                    }
                    specs.push((row_src.last().copied(), None));
                    for (k, tl) in table_lines.into_iter().enumerate() {
                        let (src, plain) = specs.get(k).cloned().unwrap_or((Some(i), None));
                        match plain {
                            Some(plain) => {
                                let id = doc.logical_plain.len();
                                doc.logical_plain.push(plain);
                                doc.lines.push(tl);
                                doc.meta.push(LineMeta {
                                    source_line: src,
                                    logical_line: Some(id),
                                    kind: BlockKind::Table,
                                });
                            }
                            None => doc.push_decoration(tl, src, BlockKind::Table),
                        }
                    }
                    i = j;
                    continue;
                }
            }
        }

        // Headings
        if trimmed.starts_with('#') {
            let hashes = trimmed.chars().take_while(|c| *c == '#').count();
            let after_slice = &trimmed[hashes..];
            let valid_heading = trimmed.len() == hashes
                || after_slice.starts_with(' ')
                || after_slice.starts_with('\t');
            if valid_heading {
                let level = hashes.min(6);
                let text = trimmed[hashes..].trim().to_string();
                let color = match level {
                    1 => C_ORANGE,
                    2 => C_YELLOW,
                    3 => C_GREEN,
                    4 => C_BLUE,
                    _ => C_PURPLE,
                };
                let mut st = Style::default().fg(color).add_modifier(Modifier::BOLD);
                if level == 1 {
                    st = st.add_modifier(Modifier::UNDERLINED);
                }
                let spans = inline_spans(&text, st);
                let plain = spans_plain(&spans);
                let pstyle = Style::default().fg(color).add_modifier(Modifier::BOLD);
                let wrapped = wrap_spans_to_lines(
                    &spans,
                    width,
                    vec![prefixed_span("▌ ", pstyle)],
                    vec![prefixed_span("  ", pstyle)],
                );
                doc.push_logical(wrapped, plain, i, BlockKind::Heading);
                i += 1;
                continue;
            }
        }

        // Horizontal rule
        let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.len() >= 3
            && (compact.chars().all(|c| c == '-')
                || compact.chars().all(|c| c == '*')
                || compact.chars().all(|c| c == '_'))
        {
            doc.push_logical(
                vec![Line::from(Span::styled(
                    "─".repeat(width),
                    Style::default().fg(C_GRAY),
                ))],
                trimmed.to_string(),
                i,
                BlockKind::Rule,
            );
            i += 1;
            continue;
        }

        // Blockquote
        if let Some(rest) = trimmed.strip_prefix('>') {
            let text = rest.trim_start_matches(' ').to_string();
            let st = base.fg(C_GRAY).add_modifier(Modifier::ITALIC);
            let spans = inline_spans(&text, st);
            let plain = spans_plain(&spans);
            let wrapped = wrap_spans_to_lines(
                &spans,
                width,
                vec![prefixed_span("▎ ", Style::default().fg(C_GRAY))],
                vec![prefixed_span("▎ ", Style::default().fg(C_GRAY))],
            );
            doc.push_logical(wrapped, plain, i, BlockKind::Quote);
            i += 1;
            continue;
        }

        let depth = list_depth(line);
        let mut indent_first: Vec<Span<'static>> = Vec::new();
        let mut indent_cont: Vec<Span<'static>> = Vec::new();
        for _ in 0..depth {
            indent_first.push(Span::styled("│ ", Style::default().fg(C_GRAY)));
            indent_cont.push(Span::styled("│ ", Style::default().fg(C_GRAY)));
        }

        // Task list / bullet
        let mut handled_list = false;
        for marker in ["- ", "* ", "+ "] {
            if let Some(rest) = trimmed.strip_prefix(marker) {
                let mut rest = rest.to_string();
                let mut prefix = "• ".to_string();
                let mut pstyle = Style::default().fg(C_GREEN);
                if rest.starts_with("[ ] ") {
                    rest = rest[4..].to_string();
                    prefix = "☐ ".to_string();
                    pstyle = Style::default().fg(C_YELLOW);
                } else if rest.starts_with("[x] ") || rest.starts_with("[X] ") {
                    rest = rest[4..].to_string();
                    prefix = "☑ ".to_string();
                    pstyle = Style::default().fg(C_GREEN);
                }
                let spans = inline_spans(&rest, base);
                let plain = spans_plain(&spans);
                let cont = " ".repeat(prefix.width());
                let mut first = indent_first.clone();
                first.push(prefixed_span(&prefix, pstyle));
                let mut next = indent_cont.clone();
                next.push(prefixed_span(&cont, pstyle));
                let wrapped = wrap_spans_to_lines(&spans, width, first, next);
                doc.push_logical(wrapped, plain, i, BlockKind::List);
                handled_list = true;
                break;
            }
        }
        if handled_list {
            i += 1;
            continue;
        }

        // Ordered list
        let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && trimmed[digits..].starts_with(". ") {
            let num = &trimmed[..digits];
            let rest = trimmed[digits + 2..].to_string();
            let prefix = format!("{}. ", num);
            let pstyle = Style::default().fg(C_ORANGE);
            let spans = inline_spans(&rest, base);
            let plain = format!("{}. {}", num, spans_plain(&spans));
            let cont = " ".repeat(prefix.width());
            let mut first = indent_first;
            first.push(prefixed_span(&prefix, pstyle));
            let mut next = indent_cont;
            next.push(prefixed_span(&cont, pstyle));
            let wrapped = wrap_spans_to_lines(&spans, width, first, next);
            doc.push_logical(wrapped, plain, i, BlockKind::List);
            i += 1;
            continue;
        }

        // Paragraph
        let spans = inline_spans(trimmed, base);
        let plain = spans_plain(&spans);
        let wrapped = wrap_spans_to_lines(&spans, width, vec![], vec![]);
        doc.push_logical(wrapped, plain, i, BlockKind::Paragraph);
        i += 1;
    }

    doc
}

pub fn line_plain_text(line: &Line<'static>) -> String {
    let mut out = String::new();
    for span in &line.spans {
        out.push_str(&span.content);
    }
    out
}

fn list_prefix_info(plain: &str) -> (usize, usize) {
    let mut rest = plain;
    let mut chars = 0usize;
    let mut width = 0usize;
    while let Some(r) = rest.strip_prefix("│ ") {
        rest = r;
        chars += 2;
        width += 2;
    }
    for marker in ["• ", "☐ ", "☑ "] {
        if let Some(r) = rest.strip_prefix(marker) {
            let _ = r;
            return (chars + 2, width + 2);
        }
    }
    let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        if let Some(_r) = rest[digits..].strip_prefix(". ") {
            return (chars + digits + 2, width + digits + 2);
        }
    }
    let spaces = rest.chars().take_while(|c| *c == ' ').count();
    if spaces > 0 {
        return (chars + spaces, width + spaces);
    }
    (chars, width)
}

fn rendered_prefix_info(plain: &str, kind: BlockKind) -> (usize, usize) {
    match kind {
        BlockKind::Heading => {
            if plain.starts_with("▌ ") || plain.starts_with("  ") {
                (2, 2)
            } else {
                (0, 0)
            }
        }
        BlockKind::Code => {
            if plain.starts_with("│ ") {
                (2, 2)
            } else {
                (0, 0)
            }
        }
        BlockKind::Quote => {
            if plain.starts_with("▎ ") {
                (2, 2)
            } else {
                (0, 0)
            }
        }
        BlockKind::List => list_prefix_info(plain),
        _ => (0, 0),
    }
}

pub fn rendered_line_prefix(line: &Line<'static>, kind: BlockKind) -> (usize, usize) {
    let plain = line_plain_text(line);
    rendered_prefix_info(&plain, kind)
}

pub fn rendered_line_content(line: &Line<'static>, kind: BlockKind) -> String {
    let plain = line_plain_text(line);
    let (chars, _) = rendered_prefix_info(&plain, kind);
    plain.chars().skip(chars).collect()
}

pub fn strip_render_prefix(input: &str) -> String {
    let mut s = input.trim_end();
    loop {
        let mut changed = false;
        for prefix in ["▌ ", "│ ", "▎ ", "• ", "☐ ", "☑ "] {
            if let Some(rest) = s.strip_prefix(prefix) {
                s = rest;
                changed = true;
                break;
            }
        }
        if !changed {
            break;
        }
    }
    s.to_string()
}

pub fn markdown_to_plain(md: &str) -> String {
    let mut out_lines: Vec<String> = Vec::new();
    let mut in_code = false;
    for raw in md.lines() {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            out_lines.push(line.to_string());
            continue;
        }
        if trimmed.is_empty() {
            if !out_lines.last().map(|l| l.is_empty()).unwrap_or(false) {
                out_lines.push(String::new());
            }
            continue;
        }
        let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.len() >= 3
            && (compact.chars().all(|c| c == '-')
                || compact.chars().all(|c| c == '*')
                || compact.chars().all(|c| c == '_'))
        {
            continue;
        }
        let mut text = trimmed.to_string();
        if text.starts_with('#') {
            text = text.trim_start_matches('#').trim().to_string();
        } else if let Some(rest) = text.strip_prefix('>') {
            text = rest.trim_start().to_string();
        } else {
            for marker in ["- [ ] ", "- [x] ", "- [X] ", "- ", "* ", "+ "] {
                if let Some(rest) = text.strip_prefix(marker) {
                    text = rest.to_string();
                    break;
                }
            }
        }
        text = strip_inline_markdown(&text);
        out_lines.push(text);
    }
    while matches!(out_lines.last(), Some(s) if s.is_empty()) {
        out_lines.pop();
    }
    out_lines.join("\n")
}

fn strip_inline_markdown(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        // [label](url) -> label
        if chars[i] == '[' {
            if let Some(close) = (i + 1..chars.len()).find(|&j| chars[j] == ']') {
                if close + 1 < chars.len() && chars[close + 1] == '(' {
                    if let Some(paren) = (close + 2..chars.len()).find(|&j| chars[j] == ')') {
                        let label: String = chars[i + 1..close].iter().collect();
                        out.push_str(&label);
                        i = paren + 1;
                        continue;
                    }
                }
            }
        }
        // skip **, __, ~~, ` markers
        if i + 1 < chars.len()
            && ((chars[i] == '*' && chars[i + 1] == '*')
                || (chars[i] == '_' && chars[i + 1] == '_')
                || (chars[i] == '~' && chars[i + 1] == '~'))
        {
            i += 2;
            continue;
        }
        if matches!(chars[i], '*' | '`' | '~') {
            i += 1;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out.trim().to_string()
}
