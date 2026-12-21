use crate::cache::{cache_dir, Cache};
use crate::model::PageItem;
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct ExportResult {
    pub root_path: PathBuf,
    pub files: usize,
    pub missing: usize,
}

fn sanitize_name(title: &str, fallback: &str) -> String {
    let mut s = String::new();
    for ch in title.chars() {
        if matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || ch.is_control() {
            s.push('_');
        } else {
            s.push(ch);
        }
    }
    let mut t = s.trim().trim_end_matches('.').trim().to_string();
    if t.is_empty() || t == "." || t == ".." {
        t = sanitize_name(fallback, "untitled");
    }
    t.chars().take(120).collect()
}

fn unique_name(used: &mut HashSet<String>, base: &str, ext: &str) -> String {
    let mut n = 1usize;
    loop {
        let candidate = if n == 1 {
            format!("{}{}", base, ext)
        } else {
            format!("{}-{}{}", base, n, ext)
        };
        if used.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
}

fn write_children(
    cache: &Cache,
    parent_id: &str,
    dir: &Path,
    used: &mut HashSet<String>,
    files: &mut usize,
    missing: &mut usize,
) -> Result<(), String> {
    for child in cache.children_of(parent_id) {
        let base = sanitize_name(&child.title, &child.id);
        if child.page_type == "folder" {
            let name = unique_name(used, &base, "");
            let sub = dir.join(&name);
            fs::create_dir_all(&sub)
                .map_err(|e| format!("创建目录 {} 失败: {}", sub.display(), e))?;
            write_children(cache, &child.id, &sub, &mut HashSet::new(), files, missing)?;
        } else if let Some(doc) = cache.markdown.get(&child.id) {
            let name = unique_name(used, &base, ".md");
            let path = dir.join(&name);
            fs::write(&path, &doc.markdown)
                .map_err(|e| format!("写入 {} 失败: {}", path.display(), e))?;
            *files += 1;
        } else {
            *missing += 1;
        }
    }
    Ok(())
}

pub fn export_item(cache: &Cache, item: &PageItem) -> Result<ExportResult, String> {
    let base = cache_dir().join("exports");
    fs::create_dir_all(&base).map_err(|e| format!("创建导出目录失败: {}", e))?;

    if item.page_type == "folder" {
        let name = sanitize_name(&item.title, &item.id);
        let dir = base.join(&name);
        if dir.exists() {
            fs::remove_dir_all(&dir)
                .map_err(|e| format!("清理旧导出目录 {} 失败: {}", dir.display(), e))?;
        }
        fs::create_dir_all(&dir)
            .map_err(|e| format!("创建导出目录 {} 失败: {}", dir.display(), e))?;
        let mut files = 0usize;
        let mut missing = 0usize;
        write_children(
            cache,
            &item.id,
            &dir,
            &mut HashSet::new(),
            &mut files,
            &mut missing,
        )?;
        Ok(ExportResult {
            root_path: dir,
            files,
            missing,
        })
    } else {
        let doc = cache
            .markdown
            .get(&item.id)
            .ok_or_else(|| "该页面正文尚未缓存，请先按 S 同步".to_string())?;
        let name = unique_name(&mut HashSet::new(), &sanitize_name(&item.title, &item.id), ".md");
        let path = base.join(name);
        fs::write(&path, &doc.markdown)
            .map_err(|e| format!("写入 {} 失败: {}", path.display(), e))?;
        Ok(ExportResult {
            root_path: path,
            files: 1,
            missing: 0,
        })
    }
}

fn percent_encode_path(p: &Path) -> String {
    let s = p.to_string_lossy();
    let mut out = String::new();
    for &b in s.as_bytes() {
        let c = b as char;
        if c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.' | '~') {
            out.push(c);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

pub fn file_uri(p: &Path) -> String {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(p))
            .unwrap_or_else(|_| p.to_path_buf())
    };
    format!("file://{}", percent_encode_path(&abs))
}

pub fn copy_files_to_clipboard(paths: &[PathBuf]) -> bool {
    if paths.is_empty() {
        return false;
    }
    let mut payload = String::from("copy\n");
    for p in paths {
        payload.push_str(&file_uri(p));
        payload.push('\n');
    }

    for (cmd, args) in [
        (
            "xclip",
            vec![
                "-selection",
                "clipboard",
                "-t",
                "x-special/gnome-copied-files",
            ],
        ),
        (
            "wl-copy",
            vec!["--type", "x-special/gnome-copied-files"],
        ),
    ] {
        if let Ok(mut child) = Command::new(cmd)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(payload.as_bytes());
            }
            if let Ok(status) = child.wait() {
                if status.success() {
                    return true;
                }
            }
        }
    }
    false
}
