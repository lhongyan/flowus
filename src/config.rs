use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    /// 页面级凭据无法列出空间目录时，用于同步缓存的根页面 ID 或链接
    #[serde(default)]
    pub root_pages: Vec<String>,
    /// 编辑 Markdown 使用的编辑器命令（默认 vim，可带参数，如 "nvim -u NONE"）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor: Option<String>,
    /// 三栏宽度比例，格式 "a:b:c"（默认 "1:4:3"）
    #[serde(
        default,
        alias = "ratio",
        alias = "window_ratio",
        alias = "column_ratio",
        skip_serializing_if = "Option::is_none"
    )]
    pub layout_ratio: Option<String>,
    /// 预览区文件夹树的层级参考线样式：box（默认）/ ascii / double / rounded / heavy / compact
    #[serde(
        default,
        alias = "tree_style",
        alias = "guide_line_style",
        skip_serializing_if = "Option::is_none"
    )]
    pub guide_style: Option<String>,
    /// 预览区文件夹树的层级参考线颜色：命名颜色或 #RRGGBB / #RGB（默认 gray）
    #[serde(
        default,
        alias = "tree_color",
        alias = "guide_line_color",
        skip_serializing_if = "Option::is_none"
    )]
    pub guide_color: Option<String>,
    /// 预览区普通模式复制格式：rendered（默认，渲染后的纯文本）/ markdown（原始 Markdown）
    #[serde(
        default,
        alias = "copy_mode",
        alias = "preview_copy",
        skip_serializing_if = "Option::is_none"
    )]
    pub preview_copy_mode: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuideStyle {
    Box,
    Ascii,
    Double,
    Rounded,
    Heavy,
    Compact,
}

impl GuideStyle {
    pub fn branch(self) -> &'static str {
        match self {
            GuideStyle::Box => "├─ ",
            GuideStyle::Ascii => "|- ",
            GuideStyle::Double => "╠═ ",
            GuideStyle::Rounded => "├─ ",
            GuideStyle::Heavy => "┣━ ",
            GuideStyle::Compact => "├ ",
        }
    }

    pub fn last(self) -> &'static str {
        match self {
            GuideStyle::Box => "└─ ",
            GuideStyle::Ascii => "`- ",
            GuideStyle::Double => "╚═ ",
            GuideStyle::Rounded => "╰─ ",
            GuideStyle::Heavy => "┗━ ",
            GuideStyle::Compact => "└ ",
        }
    }

    pub fn vertical(self) -> &'static str {
        match self {
            GuideStyle::Box => "│  ",
            GuideStyle::Ascii => "|  ",
            GuideStyle::Double => "║  ",
            GuideStyle::Rounded => "│  ",
            GuideStyle::Heavy => "┃  ",
            GuideStyle::Compact => "│ ",
        }
    }

    pub fn blank(self) -> &'static str {
        match self {
            GuideStyle::Compact => "  ",
            _ => "   ",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct GuideConfig {
    pub style: GuideStyle,
    pub color: (u8, u8, u8),
}

pub fn resolve_preview_copy_raw(cfg: &Config) -> bool {
    matches!(
        cfg.preview_copy_mode
            .as_deref()
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref(),
        Some("markdown") | Some("raw") | Some("source") | Some("md")
    )
}

pub fn resolve_guide(cfg: &Config) -> GuideConfig {
    let style = match cfg
        .guide_style
        .as_deref()
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("ascii") => GuideStyle::Ascii,
        Some("double") => GuideStyle::Double,
        Some("rounded") => GuideStyle::Rounded,
        Some("heavy") | Some("thick") | Some("bold") => GuideStyle::Heavy,
        Some("compact") | Some("short") | Some("minimal") => GuideStyle::Compact,
        _ => GuideStyle::Box,
    };
    let color = cfg
        .guide_color
        .as_deref()
        .and_then(parse_color)
        .unwrap_or((146, 131, 116));
    GuideConfig { style, color }
}

fn parse_color(s: &str) -> Option<(u8, u8, u8)> {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix('#') {
        if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            return Some((r, g, b));
        }
        if hex.len() == 3 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            return Some((r, g, b));
        }
        return None;
    }
    match t.to_ascii_lowercase().as_str() {
        "gray" | "grey" => Some((146, 131, 116)),
        "fg" | "white" => Some((235, 219, 178)),
        "yellow" => Some((250, 189, 47)),
        "orange" => Some((254, 128, 25)),
        "blue" => Some((131, 165, 152)),
        "green" => Some((184, 187, 38)),
        "aqua" | "cyan" => Some((142, 192, 124)),
        "red" => Some((251, 73, 52)),
        "purple" | "magenta" => Some((211, 134, 155)),
        _ => None,
    }
}

pub fn config_dir() -> PathBuf {
    if let Ok(dir) = env::var("XDG_CONFIG_HOME") {
        if !dir.is_empty() {
            return PathBuf::from(dir).join("flowus");
        }
    }
    let home = env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".config").join("flowus")
}

pub fn config_file() -> PathBuf {
    config_dir().join("config.json")
}

pub fn load_config() -> Config {
    match fs::read_to_string(config_file()) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
        Err(_) => Config::default(),
    }
}

pub fn save_config(cfg: &Config) -> io::Result<PathBuf> {
    let dir = config_dir();
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    let path = config_file();
    let data = serde_json::to_vec_pretty(cfg).map_err(io::Error::other)?;
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true).mode(0o600);
    let mut f = opts.open(&path)?;
    f.write_all(&data)?;
    Ok(path)
}

pub fn resolve_token(cli_token: Option<String>, cfg: &Config) -> Option<String> {
    cli_token
        .filter(|s| !s.trim().is_empty())
        .or_else(|| env::var("FLOWUS_TOKEN").ok().filter(|s| !s.trim().is_empty()))
        .or_else(|| cfg.token.clone().filter(|s| !s.trim().is_empty()))
}

pub fn resolve_layout_ratio(cfg: &Config) -> (u16, u16, u16) {
    cfg.layout_ratio
        .as_deref()
        .and_then(parse_layout_ratio)
        .unwrap_or((1, 4, 3))
}

fn parse_layout_ratio(s: &str) -> Option<(u16, u16, u16)> {
    let parts: Vec<u16> = s
        .split(':')
        .map(|p| p.trim().parse::<u16>().ok())
        .collect::<Option<Vec<_>>>()?;
    if parts.len() == 3 && parts.iter().all(|&v| v > 0) {
        Some((parts[0], parts[1], parts[2]))
    } else {
        None
    }
}

pub fn resolve_editor(cfg: &Config) -> String {
    cfg.editor
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| env::var("FLOWUS_EDITOR").ok().filter(|s| !s.trim().is_empty()))
        .or_else(|| env::var("EDITOR").ok().filter(|s| !s.trim().is_empty()))
        .unwrap_or_else(|| "vim".to_string())
}

pub fn resolve_base_url(cli_url: Option<String>, cfg: &Config) -> String {
    cli_url
        .filter(|s| !s.trim().is_empty())
        .or_else(|| env::var("FLOWUS_BASE_URL").ok().filter(|s| !s.trim().is_empty()))
        .or_else(|| cfg.base_url.clone().filter(|s| !s.trim().is_empty()))
        .unwrap_or_else(|| "https://api.flowus.cn".to_string())
}

pub fn prompt_token() -> io::Result<Option<String>> {
    let stdin = io::stdin();
    let tty = stdin.is_terminal();
    if tty {
        let _ = std::process::Command::new("stty")
            .arg("-echo")
            .status();
    }
    eprint!("FlowUs API Token: ");
    let _ = io::stderr().flush();
    let mut line = String::new();
    let res = stdin.read_line(&mut line);
    if tty {
        let _ = std::process::Command::new("stty").arg("echo").status();
        eprintln!();
    }
    res?;
    let token = line.trim().to_string();
    if token.is_empty() {
        Ok(None)
    } else {
        Ok(Some(token))
    }
}
