use crate::api::FlowUsApi;
use crate::cache::{cache_dir, now_secs};
use serde_json::{json, Map, Value};
use std::env;
use std::fs;
use std::process::Command;

#[derive(Clone, Copy, Default)]
struct Anno {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
}

fn rt_text(content: &str, a: Anno, link: Option<&str>) -> Value {
    let mut text = Map::new();
    text.insert("content".to_string(), json!(content));
    if let Some(url) = link {
        text.insert("link".to_string(), json!({ "url": url }));
    }
    let mut annotations = Map::new();
    annotations.insert("bold".to_string(), json!(a.bold));
    annotations.insert("italic".to_string(), json!(a.italic));
    annotations.insert("strikethrough".to_string(), json!(a.strike));
    annotations.insert("underline".to_string(), json!(false));
    annotations.insert("code".to_string(), json!(a.code));
    let mut obj = Map::new();
    obj.insert("type".to_string(), json!("text"));
    obj.insert("text".to_string(), Value::Object(text));
    obj.insert("annotations".to_string(), Value::Object(annotations));
    Value::Object(obj)
}

fn parse_inline(text: &str, a: Anno) -> Vec<Value> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<Value> = Vec::new();
    let mut buf = String::new();
    let mut i = 0usize;

    let flush = |out: &mut Vec<Value>, buf: &mut String, a: Anno| {
        if !buf.is_empty() {
            out.push(rt_text(&std::mem::take(buf), a, None));
        }
    };

    while i < chars.len() {
        if chars[i] == '`' {
            if let Some(end) = find_char(&chars, i + 1, '`') {
                flush(&mut out, &mut buf, a);
                let inner: String = chars[i + 1..end].iter().collect();
                let mut ca = a;
                ca.code = true;
                out.push(rt_text(&inner, ca, None));
                i = end + 1;
                continue;
            }
        }
        if i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '*' {
            if let Some(end) = find_seq(&chars, i + 2, '*', '*') {
                flush(&mut out, &mut buf, a);
                let inner: String = chars[i + 2..end].iter().collect();
                let mut na = a;
                na.bold = true;
                let mut sub = parse_inline(&inner, na);
                out.append(&mut sub);
                i = end + 2;
                continue;
            }
        }
        if i + 1 < chars.len() && chars[i] == '~' && chars[i + 1] == '~' {
            if let Some(end) = find_seq(&chars, i + 2, '~', '~') {
                flush(&mut out, &mut buf, a);
                let inner: String = chars[i + 2..end].iter().collect();
                let mut na = a;
                na.strike = true;
                let mut sub = parse_inline(&inner, na);
                out.append(&mut sub);
                i = end + 2;
                continue;
            }
        }
        if chars[i] == '*' && !(i + 1 < chars.len() && chars[i + 1] == '*') {
            if let Some(end) = find_char(&chars, i + 1, '*') {
                if end > i + 1 {
                    flush(&mut out, &mut buf, a);
                    let inner: String = chars[i + 1..end].iter().collect();
                    let mut na = a;
                    na.italic = true;
                    let mut sub = parse_inline(&inner, na);
                    out.append(&mut sub);
                    i = end + 1;
                    continue;
                }
            }
        }
        if chars[i] == '[' {
            if let Some(close) = find_char(&chars, i + 1, ']') {
                if close + 1 < chars.len() && chars[close + 1] == '(' {
                    if let Some(paren) = find_char(&chars, close + 2, ')') {
                        let label: String = chars[i + 1..close].iter().collect();
                        let url: String = chars[close + 2..paren].iter().collect();
                        let url_ok = url.starts_with("http://")
                            || url.starts_with("https://")
                            || url.starts_with("mailto:");
                        if url_ok {
                            flush(&mut out, &mut buf, a);
                            out.push(rt_text(&label, a, Some(&url)));
                            i = paren + 1;
                            continue;
                        }
                    }
                }
            }
        }
        buf.push(chars[i]);
        i += 1;
    }
    flush(&mut out, &mut buf, a);
    out
}

fn find_char(chars: &[char], start: usize, target: char) -> Option<usize> {
    (start..chars.len()).find(|&i| chars[i] == target)
}

fn find_seq(chars: &[char], start: usize, a: char, b: char) -> Option<usize> {
    if start + 1 >= chars.len() {
        return None;
    }
    (start..chars.len() - 1).find(|&i| chars[i] == a && chars[i + 1] == b)
}

fn text_block(block_type: &str, text: &str) -> Option<Value> {
    let rich = parse_inline(text, Anno::default());
    if rich.is_empty() && block_type != "paragraph" {
        return None;
    }
    let mut content = Map::new();
    content.insert("rich_text".to_string(), Value::Array(rich));
    let mut obj = Map::new();
    obj.insert("object".to_string(), json!("block"));
    obj.insert("type".to_string(), json!(block_type));
    obj.insert(block_type.to_string(), Value::Object(content));
    Some(Value::Object(obj))
}

fn to_do_block(text: &str, checked: bool) -> Option<Value> {
    let rich = parse_inline(text, Anno::default());
    if rich.is_empty() {
        return None;
    }
    let mut content = Map::new();
    content.insert("rich_text".to_string(), Value::Array(rich));
    content.insert("checked".to_string(), json!(checked));
    let mut obj = Map::new();
    obj.insert("object".to_string(), json!("block"));
    obj.insert("type".to_string(), json!("to_do"));
    obj.insert("to_do".to_string(), Value::Object(content));
    Some(Value::Object(obj))
}

fn code_block(code: &str, language: &str) -> Value {
    let rich = vec![rt_text(code, Anno::default(), None)];
    let lang = if language.trim().is_empty() {
        "plain text"
    } else {
        language.trim()
    };
    let mut content = Map::new();
    content.insert("rich_text".to_string(), Value::Array(rich));
    content.insert("language".to_string(), json!(lang));
    let mut obj = Map::new();
    obj.insert("object".to_string(), json!("block"));
    obj.insert("type".to_string(), json!("code"));
    obj.insert("code".to_string(), Value::Object(content));
    Value::Object(obj)
}

fn divider_block() -> Value {
    json!({"object":"block","type":"divider","divider":{}})
}

fn flush_paragraph(out: &mut Vec<Value>, para: &mut Vec<String>) {
    if !para.is_empty() {
        let text = para.join("\n");
        para.clear();
        if let Some(b) = text_block("paragraph", &text) {
            out.push(b);
        }
    }
}

pub fn markdown_to_blocks(md: &str) -> Result<Vec<Value>, String> {
    let lines: Vec<&str> = md.lines().map(|l| l.trim_end_matches('\r')).collect();
    let mut out: Vec<Value> = Vec::new();
    let mut para: Vec<String> = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let raw = lines[i];
        let trimmed_start = raw.trim_start();

        if trimmed_start.starts_with("```") {
            flush_paragraph(&mut out, &mut para);
            let lang = trimmed_start.trim_start_matches('`').trim().to_string();
            i += 1;
            let mut code_lines: Vec<String> = Vec::new();
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                code_lines.push(lines[i].to_string());
                i += 1;
            }
            if i < lines.len() {
                i += 1;
            }
            out.push(code_block(&code_lines.join("\n"), &lang));
            continue;
        }

        let trimmed = trimmed_start;
        if trimmed.is_empty() {
            flush_paragraph(&mut out, &mut para);
            i += 1;
            continue;
        }

        if trimmed.starts_with('#') {
            let hashes = trimmed.chars().take_while(|c| *c == '#').count();
            let after_slice = &trimmed[hashes..];
            let valid_heading = trimmed.len() == hashes
                || after_slice.starts_with(' ')
                || after_slice.starts_with('\t');
            if valid_heading {
                flush_paragraph(&mut out, &mut para);
                let level = hashes.clamp(1, 4);
                let bt = format!("heading_{}", level);
                let text = trimmed[hashes..].trim();
                if let Some(b) = text_block(&bt, text) {
                    out.push(b);
                }
                i += 1;
                continue;
            }
        }

        let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.len() >= 3
            && (compact.chars().all(|c| c == '-')
                || compact.chars().all(|c| c == '*')
                || compact.chars().all(|c| c == '_'))
        {
            flush_paragraph(&mut out, &mut para);
            out.push(divider_block());
            i += 1;
            continue;
        }

        if trimmed.starts_with('>') {
            flush_paragraph(&mut out, &mut para);
            let mut quote_lines: Vec<String> = Vec::new();
            while i < lines.len() {
                let t = lines[i].trim_start();
                if let Some(rest) = t.strip_prefix('>') {
                    quote_lines.push(rest.trim_start().to_string());
                    i += 1;
                } else {
                    break;
                }
            }
            let text = quote_lines.join("\n");
            if let Some(b) = text_block("quote", &text) {
                out.push(b);
            }
            continue;
        }

        let mut handled = false;
        if let Some(rest) = trimmed.strip_prefix("- [ ] ") {
            flush_paragraph(&mut out, &mut para);
            if let Some(b) = to_do_block(rest, false) {
                out.push(b);
            }
            i += 1;
            handled = true;
        } else if let Some(rest) = trimmed
            .strip_prefix("- [x] ")
            .or_else(|| trimmed.strip_prefix("- [X] "))
        {
            flush_paragraph(&mut out, &mut para);
            if let Some(b) = to_do_block(rest, true) {
                out.push(b);
            }
            i += 1;
            handled = true;
        }
        if handled {
            continue;
        }

        let mut is_bullet = false;
        for marker in ["- ", "* ", "+ "] {
            if let Some(rest) = trimmed.strip_prefix(marker) {
                flush_paragraph(&mut out, &mut para);
                if let Some(b) = text_block("bulleted_list_item", rest) {
                    out.push(b);
                }
                is_bullet = true;
                break;
            }
        }
        if is_bullet {
            i += 1;
            continue;
        }

        let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && trimmed[digits..].starts_with(". ") {
            flush_paragraph(&mut out, &mut para);
            let rest = &trimmed[digits + 2..];
            if let Some(b) = text_block("numbered_list_item", rest) {
                out.push(b);
            }
            i += 1;
            continue;
        }

        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            return Err("编辑内容包含 Markdown 表格，当前暂不支持回写表格，请改为普通文本或使用 FlowUs 界面编辑".into());
        }
        if trimmed.starts_with("![") {
            return Err("编辑内容包含 Markdown 图片，图片上传/回写暂不支持，请使用 FlowUs 界面编辑".into());
        }

        para.push(trimmed.to_string());
        i += 1;
    }
    flush_paragraph(&mut out, &mut para);
    Ok(out)
}

fn validate_editable(blocks: &[Value]) -> Result<Vec<String>, String> {
    const ALLOWED: &[&str] = &[
        "paragraph",
        "heading_1",
        "heading_2",
        "heading_3",
        "heading_4",
        "bulleted_list_item",
        "numbered_list_item",
        "to_do",
        "quote",
        "code",
        "divider",
    ];
    let mut ids = Vec::new();
    for b in blocks {
        if b.get("in_trash").and_then(|x| x.as_bool()).unwrap_or(false) {
            continue;
        }
        let ty = b.get("type").and_then(|x| x.as_str()).unwrap_or("unknown");
        if !ALLOWED.contains(&ty) {
            return Err(format!(
                "页面包含复杂块类型 `{}`，为避免丢失内容已取消回写（仅支持段落/标题/列表/待办/引用/代码/分割线）",
                ty
            ));
        }
        if b.get("has_children").and_then(|x| x.as_bool()).unwrap_or(false) {
            return Err(format!(
                "页面包含嵌套子块（`{}`），为避免丢失内容已取消回写",
                ty
            ));
        }
        if let Some(id) = b.get("id").and_then(|x| x.as_str()) {
            ids.push(id.to_string());
        }
    }
    Ok(ids)
}

pub struct EditResult {
    pub markdown: String,
    pub last_edited_time: String,
    pub backup_path: String,
    pub edited_path: String,
    pub old_blocks: usize,
    pub new_blocks: usize,
}

pub fn writeback(
    api: &FlowUsApi,
    page_id: &str,
    base_markdown: &str,
    new_markdown: &str,
) -> Result<EditResult, String> {
    let (latest_md, _) = api
        .page_markdown(page_id)
        .map_err(|e| format!("回写前获取远端内容失败: {}", e))?;
    writeback_with_remote(api, page_id, base_markdown, new_markdown, &latest_md)
}

pub fn writeback_with_remote(
    api: &FlowUsApi,
    page_id: &str,
    base_markdown: &str,
    new_markdown: &str,
    latest_md: &str,
) -> Result<EditResult, String> {
    if new_markdown.trim().is_empty() {
        return Err("编辑后的内容为空，已取消回写（避免清空页面）".into());
    }

    let backup_dir = cache_dir().join("backups");
    fs::create_dir_all(&backup_dir).map_err(|e| format!("创建备份目录失败: {}", e))?;
    let ts = now_secs();
    let backup_path = backup_dir.join(format!("{}-{}-original.md", page_id, ts));
    let edited_path = backup_dir.join(format!("{}-{}-edited.md", page_id, ts));
    fs::write(&backup_path, base_markdown).map_err(|e| format!("保存原文备份失败: {}", e))?;
    fs::write(&edited_path, new_markdown).map_err(|e| format!("保存编辑稿失败: {}", e))?;

    // 1. conflict check against provided latest remote markdown
    if latest_md != base_markdown {
        return Err(format!(
            "远端页面已修改，检测到冲突，已中止回写。你的编辑稿保存在 {}，原文备份在 {}",
            edited_path.display(),
            backup_path.display()
        ));
    }

    // 2. fetch and validate current blocks
    let old_blocks = api
        .block_children(page_id)
        .map_err(|e| format!("获取页面旧块失败: {}", e))?;
    let old_ids = validate_editable(&old_blocks)?;

    // 3. parse new markdown
    let new_blocks = markdown_to_blocks(new_markdown)?;
    if new_blocks.is_empty() {
        return Err("编辑后的内容解析后没有可写入的块，已取消回写".into());
    }

    // 4. append new blocks first (safe ordering: append before deleting old)
    for chunk in new_blocks.chunks(100) {
        api.append_block_children(page_id, chunk).map_err(|e| {
            format!(
                "追加新内容块失败: {}（原文备份: {}，编辑稿: {}）",
                e,
                backup_path.display(),
                edited_path.display()
            )
        })?;
    }

    // 5. delete old blocks
    let mut delete_failures: Vec<String> = Vec::new();
    let mut deleted = 0usize;
    for id in &old_ids {
        match api.delete_block(id) {
            Ok(_) => deleted += 1,
            Err(e) => delete_failures.push(format!("{}: {}", id, e)),
        }
    }
    if !delete_failures.is_empty() {
        return Err(format!(
            "已追加 {} 个新块并删除 {}/{} 个旧块，但有 {} 个旧块删除失败：{}。原文备份: {}，编辑稿: {}",
            new_blocks.len(),
            deleted,
            old_ids.len(),
            delete_failures.len(),
            delete_failures.join("; "),
            backup_path.display(),
            edited_path.display()
        ));
    }

    // 6. refetch normalized markdown
    let (markdown, last_edited_time) = match api.page_markdown(page_id) {
        Ok((md, t)) => (md, t),
        Err(_) => (new_markdown.to_string(), String::new()),
    };

    Ok(EditResult {
        markdown,
        last_edited_time,
        backup_path: backup_path.display().to_string(),
        edited_path: edited_path.display().to_string(),
        old_blocks: old_ids.len(),
        new_blocks: new_blocks.len(),
    })
}


pub fn run_editor(page_id: &str, content: &str, read_only: bool) -> Result<String, String> {
    let safe_id: String = page_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let path = env::temp_dir().join(format!(
        "flowus-{}-{}.md",
        safe_id,
        std::process::id()
    ));
    fs::write(&path, content).map_err(|e| format!("写入临时文件失败: {}", e))?;

    let cfg = crate::config::load_config();
    let editor = crate::config::resolve_editor(&cfg);
    let parts: Vec<&str> = editor.split_whitespace().collect();
    let base = parts.first().copied().unwrap_or("vim").to_string();
    let base_name = std::path::Path::new(&base)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&base)
        .to_string();
    let is_vim = base_name.ends_with("vim") || base_name == "vi";

    let mut cmd = Command::new(&base);
    for arg in parts.iter().skip(1) {
        cmd.arg(arg);
    }
    if is_vim {
        if read_only {
            cmd.arg("-R");
        }
        cmd.arg("--cmd").arg("set clipboard=unnamedplus");
    }
    cmd.arg(&path);
    let status = cmd.status();
    let edited = fs::read_to_string(&path).ok();
    let _ = fs::remove_file(&path);

    match status {
        Ok(_) => Ok(edited.unwrap_or_else(|| content.to_string())),
        Err(e) => Err(format!("启动编辑器 {} 失败: {}", base, e)),
    }
}
