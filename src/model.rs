use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PageItem {
    pub id: String,
    pub title: String,
    pub object: String,
    pub page_type: String,
    pub icon: String,
    pub url: String,
    pub parent_id: String,
    pub has_children: bool,
    pub last_edited_time: String,
    #[serde(default)]
    pub section: Option<String>,
}

pub fn rich_text_plain(items: &[Value]) -> String {
    let mut out = String::new();
    for item in items {
        if let Some(s) = item.get("plain_text").and_then(|v| v.as_str()) {
            out.push_str(s);
        } else if let Some(s) = item
            .get("text")
            .and_then(|v| v.get("content"))
            .and_then(|v| v.as_str())
        {
            out.push_str(s);
        } else if let Some(s) = item.get("content").and_then(|v| v.as_str()) {
            out.push_str(s);
        } else if let Some(s) = item.get("title").and_then(|v| v.as_str()) {
            out.push_str(s);
        }
    }
    out
}

fn extract_title(v: &Value) -> String {
    if let Some(s) = v.get("title").and_then(|t| t.as_str()) {
        return s.to_string();
    }
    if let Some(arr) = v.get("title").and_then(|t| t.as_array()) {
        let s = rich_text_plain(arr);
        if !s.is_empty() {
            return s;
        }
    }
    if let Some(props) = v.get("properties").and_then(|p| p.as_object()) {
        if let Some(title_prop) = props.get("title") {
            if let Some(arr) = title_prop.get("title").and_then(|t| t.as_array()) {
                let s = rich_text_plain(arr);
                if !s.is_empty() {
                    return s;
                }
            }
            if let Some(s) = title_prop.get("plain_text").and_then(|t| t.as_str()) {
                if !s.is_empty() {
                    return s.to_string();
                }
            }
            if let Some(arr) = title_prop.as_array() {
                let s = rich_text_plain(arr);
                if !s.is_empty() {
                    return s;
                }
            }
        }
        // Fall back to the first title/rich_text-like property
        for (_, p) in props {
            if let Some(arr) = p.get("title").and_then(|t| t.as_array()) {
                let s = rich_text_plain(arr);
                if !s.is_empty() {
                    return s;
                }
            }
        }
    }
    "(无标题)".to_string()
}

fn extract_icon(v: &Value) -> String {
    let icon = v.get("icon");
    if let Some(icon) = icon {
        if let Some(emoji) = icon.get("emoji").and_then(|e| e.as_str()) {
            return emoji.to_string();
        }
        if icon.get("type").and_then(|t| t.as_str()) == Some("external") {
            return "🔗".to_string();
        }
        if icon.get("type").and_then(|t| t.as_str()) == Some("file") {
            return "🖼".to_string();
        }
    }
    String::new()
}

fn parent_id_of(v: &Value) -> String {
    let parent = v.get("parent");
    if let Some(p) = parent {
        if let Some(s) = p.get("page_id").and_then(|x| x.as_str()) {
            return s.to_string();
        }
        if let Some(s) = p.get("database_id").and_then(|x| x.as_str()) {
            return s.to_string();
        }
    }
    String::new()
}

pub fn parse_page_item(v: &Value, section: Option<&str>) -> Option<PageItem> {
    let id = v.get("id")?.as_str()?.to_string();
    let object = v
        .get("object")
        .and_then(|x| x.as_str())
        .unwrap_or("page")
        .to_string();
    let page_type = v
        .get("page_type")
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            if object == "database" {
                "database".to_string()
            } else {
                "page".to_string()
            }
        });
    let title = extract_title(v);
    let icon = extract_icon(v);
    let url = v
        .get("url")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let parent_id = parent_id_of(v);
    let has_children = v
        .get("has_children")
        .and_then(|x| x.as_bool())
        .unwrap_or(page_type == "folder" || page_type == "database");
    let last_edited_time = v
        .get("last_edited_time")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    Some(PageItem {
        id,
        title,
        object,
        page_type,
        icon,
        url,
        parent_id,
        has_children,
        last_edited_time,
        section: section.map(|s| s.to_string()),
    })
}

pub fn format_time(iso: &str) -> String {
    if iso.len() >= 16 {
        let date = &iso[..10];
        let hm = &iso[11..16];
        format!("{} {}", date, hm)
    } else {
        iso.to_string()
    }
}

pub fn type_label(item: &PageItem) -> &'static str {
    match item.page_type.as_str() {
        "folder" => "文件夹",
        "database" => "多维表",
        "mind_map" => "思维导图",
        "page" => "页面",
        _ => "页面",
    }
}

pub fn can_enter(item: &PageItem) -> bool {
    is_folder_like(item)
}


/// macOS Big Sur 蓝色文件夹图标的主色（取自
/// ~/图片/icons/macos_big_sur_wpaper_folder_icon_186058.png）
pub const FOLDER_ICON_COLOR: (u8, u8, u8) = (80, 192, 240);

/// Nerd Font FontAwesome 实心文件夹字形
pub const FOLDER_GLYPH: &str = "\u{f07b}";

pub fn is_folder_like(item: &PageItem) -> bool {
    item.page_type == "folder" || item.has_children
}

pub fn display_icon(item: &PageItem) -> String {
    if is_folder_like(item) {
        return FOLDER_GLYPH.to_string();
    }
    if !item.icon.is_empty() {
        return item.icon.clone();
    }
    match item.page_type.as_str() {
        "database" => "▦".to_string(),
        "mind_map" => "≋".to_string(),
        _ => String::new(),
    }
}

pub fn icon_rgb(item: &PageItem) -> (u8, u8, u8) {
    if is_folder_like(item) {
        return FOLDER_ICON_COLOR;
    }
    match item.page_type.as_str() {
        "folder" => FOLDER_ICON_COLOR,
        "database" => (211, 134, 155),
        "mind_map" => (184, 187, 38),
        _ => (235, 219, 178),
    }
}

pub fn icon_prefix(item: &PageItem) -> String {
    let icon = display_icon(item);
    if icon.is_empty() {
        "  ".to_string()
    } else {
        format!("{} ", icon)
    }
}


fn natural_cmp(a: &str, b: &str) -> Ordering {
    let a: Vec<char> = a.to_lowercase().chars().collect();
    let b: Vec<char> = b.to_lowercase().chars().collect();
    let (mut i, mut j) = (0usize, 0usize);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let si = i;
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            let sj = j;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let na: String = a[si..i].iter().collect();
            let nb: String = b[sj..j].iter().collect();
            let ta = na.trim_start_matches('0');
            let tb = nb.trim_start_matches('0');
            let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            let ord = a[i].cmp(&b[j]);
            if ord != Ordering::Equal {
                return ord;
            }
            i += 1;
            j += 1;
        }
    }
    a.len().cmp(&b.len())
}

/// yazi 风格排序：文件夹在前，其余按自然名称升序，名称相同按更新时间倒序
pub fn sort_pages(items: &mut Vec<PageItem>) {
    items.sort_by(|a, b| {
        let fa = if a.page_type == "folder" { 0 } else { 1 };
        let fb = if b.page_type == "folder" { 0 } else { 1 };
        fa.cmp(&fb)
            .then_with(|| natural_cmp(&a.title, &b.title))
            .then_with(|| b.last_edited_time.cmp(&a.last_edited_time))
    });
}
