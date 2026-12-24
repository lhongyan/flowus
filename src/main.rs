mod api;
mod app;
mod cache;
mod config;
mod create;
mod edit;
mod export;
mod markdown;
mod merge;
mod model;
mod sync;
mod tui;
mod ui;

use api::FlowUsApi;
use config::{load_config, prompt_token, resolve_base_url, resolve_token, save_config};
use std::sync::Arc;

fn print_help() {
    println!(
        "flowus — FlowUs 只读终端浏览器（yazi 风格）

用法:
  flowus [--token TOKEN] [--base-url URL]       启动 TUI
  flowus [--page ID/URL] [--result-file PATH] [--pick-on-enter] [--esc-exits]
                                                   启动 TUI、定位页面、退出写入选中页面 JSON；Enter 打开文件即退出；Esc 空闲时退出
  flowus auth                                   交互式保存 API Token
  flowus whoami                                 验证 Token 并显示身份/权限
  flowus status [--json] [--offline]            显示配置、缓存、备份、编辑器和远端连通性诊断
  flowus search <关键词> [--json]               命令行搜索并输出结果
  flowus cat <page_id>                          输出页面 Markdown
  flowus writeback <page_id> --base-file BASE --file NEW [--json]
                                                  非交互回传 Markdown（用于编辑器集成）
  flowus edit <page_id> [--yes]                 用编辑器（配置 editor / $EDITOR / 默认 vim）编辑并回传
  flowus check [--page-id ID/URL]... [--content] [--json]
                                                   检查远程与本地缓存差异，列出新增/修改/删除页面
  flowus sync [--page-id ID/URL]... [--full] [--workers N] [--delay-ms N]
                                                   增量同步缓存（仅下载新增/变更页面，--full 全量）
  flowus reload-cache [...]                     sync 的别名

同步限流:
  自动识别空间套餐: 免费档默认 2 并发 / 350ms 间隔（180 次/60s）
  付费档默认 4 并发 / 110ms 间隔（600 次/60s，留有余量）
  可用 --workers 1-8、--delay-ms N 手动覆盖
  遇到 429/503 会按 Retry-After 自动退避重试
  flowus --help / --version

鉴权:
  Token 读取顺序: --token > 环境变量 FLOWUS_TOKEN > 配置文件
  配置文件: ~/.config/flowus/config.json (权限 600)
  页面级 Token 可在配置文件中添加 root_pages: [页面ID或URL, ...] 作为缓存同步入口
  可通过配置文件 editor 字段指定 Markdown 编辑器（默认 vim，可带参数，如 \"nvim -u NONE\"）
  可通过配置文件 layout_ratio 字段设置三栏宽度比例（默认 \"1:4:3\"）
  可通过 guide_style（box/ascii/double/rounded/heavy/compact）与 guide_color（颜色名或 #RRGGBB）设置层级参考线
  环境变量 FLOWUS_BASE_URL / --base-url 可覆盖 API 地址，默认 https://api.flowus.cn
"
    );
}

fn format_unix_utc(ts: u64) -> String {
    let days = (ts / 86400) as i64;
    let secs = ts % 86400;
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if mo <= 2 { 1 } else { 0 };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
        year, mo, d, h, m, s
    )
}

fn dir_stats(path: &std::path::Path) -> (usize, u64) {
    let mut count = 0usize;
    let mut bytes = 0u64;
    if let Ok(rd) = std::fs::read_dir(path) {
        for ent in rd.flatten() {
            if let Ok(md) = ent.metadata() {
                if md.is_file() {
                    count += 1;
                    bytes += md.len();
                }
            }
        }
    }
    (count, bytes)
}

fn find_executable(cmd: &str) -> Option<std::path::PathBuf> {
    if cmd.contains('/') {
        let p = std::path::PathBuf::from(cmd);
        return if p.is_file() { Some(p) } else { None };
    }
    let path = std::env::var("PATH").ok()?;
    for dir in path.split(':') {
        if dir.is_empty() {
            continue;
        }
        let p = std::path::Path::new(dir).join(cmd);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn print_status(
    cfg: &config::Config,
    base_url: &str,
    cli_token: Option<String>,
    json_flag: bool,
    offline: bool,
) {
    let token_in_env = std::env::var("FLOWUS_TOKEN")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .is_some();
    let token_in_cfg = cfg
        .token
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let token_set = cli_token
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
        || token_in_env
        || token_in_cfg;
    let token_source = if cli_token
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
    {
        "命令行 --token"
    } else if token_in_env {
        "环境变量 FLOWUS_TOKEN"
    } else if token_in_cfg {
        "配置文件"
    } else {
        "未设置"
    };

    let cfg_path = config::config_file();
    let config_valid = match std::fs::read_to_string(&cfg_path) {
        Ok(txt) => serde_json::from_str::<config::Config>(&txt)
            .map(|_| None)
            .unwrap_or_else(|e| Some(format!("JSON 解析失败: {}", e))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => Some(format!("读取失败: {}", e)),
    };
    let cache_path = cache::cache_file();
    let cache_size = std::fs::metadata(&cache_path).map(|m| m.len()).unwrap_or(0);
    let cache_parsed = match std::fs::read_to_string(&cache_path) {
        Ok(txt) => match serde_json::from_str::<cache::Cache>(&txt) {
            Ok(c) => (
                c,
                None,
            ),
            Err(e) => (cache::Cache::load(), Some(format!("JSON 解析失败: {}", e))),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (cache::Cache::load(), None),
        Err(e) => (
            cache::Cache::load(),
            Some(format!("读取失败: {}", e)),
        ),
    };
    let (cache, cache_error) = cache_parsed;
    let backups_dir = cache::cache_dir().join("backups");
    let (backup_count, backup_bytes) = dir_stats(&backups_dir);
    let attachments_dir = cache::cache_dir().join("attachments");
    let (attachment_count, attachment_bytes) = dir_stats(&attachments_dir);
    let recent_count = cache::load_recent().len();
    let layout = config::resolve_layout_ratio(cfg);
    let guide = config::resolve_guide(cfg);
    let editor = config::resolve_editor(cfg);
    let editor_base = editor.split_whitespace().next().unwrap_or("vim");
    let editor_path = find_executable(editor_base);
    let last_sync = cache
        .last_sync
        .map(format_unix_utc)
        .unwrap_or_else(|| "从未同步".to_string());
    let guide_hex = format!(
        "#{:02X}{:02X}{:02X}",
        guide.color.0, guide.color.1, guide.color.2
    );
    let guide_style = format!("{:?}", guide.style).to_lowercase();

    let mut remote_checked = false;
    let mut remote_ok = false;
    let mut remote_latency_ms = 0u128;
    let mut remote_bot = String::new();
    let mut remote_workspace = String::new();
    let mut remote_type = String::new();
    let mut remote_capabilities: Vec<String> = Vec::new();
    let mut remote_plan = String::new();
    let mut remote_scope = String::new();
    let mut remote_root_pages = 0u64;
    let mut remote_error = String::new();
    if !offline && token_set {
        if let Some(token) = resolve_token(cli_token, cfg) {
            remote_checked = true;
            let api = FlowUsApi::new(base_url, &token);
            let started = std::time::Instant::now();
            match api.whoami() {
                Ok(v) => {
                    remote_ok = true;
                    remote_latency_ms = started.elapsed().as_millis();
                    remote_bot = v
                        .get("name")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    remote_workspace = v
                        .get("workspace_name")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    remote_type = v
                        .get("type")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .to_string();
                    if let Some(caps) = v.get("capabilities").and_then(|c| c.as_object()) {
                        remote_capabilities = caps
                            .iter()
                            .filter(|(_, val)| val.as_bool().unwrap_or(false))
                            .map(|(k, _)| k.clone())
                            .collect();
                    }
                    if let Ok(ws) = api.workspace_overview() {
                        if let Some(cred) = ws.get("credential") {
                            remote_scope = cred
                                .get("resource_scope")
                                .and_then(|x| x.as_str())
                                .unwrap_or("unknown")
                                .to_string();
                            remote_root_pages = ws
                                .get("root_page_count")
                                .and_then(|x| x.as_u64())
                                .unwrap_or(0);
                        }
                        if let Some(plan) = ws.get("plan_type").and_then(|x| x.as_str()) {
                            remote_plan = plan.to_string();
                        }
                    }
                }
                Err(e) => remote_error = e.to_string(),
            }
        }
    }

    if json_flag {
        let obj = serde_json::json!({
            "config_file": cfg_path.display().to_string(),
            "config_exists": cfg_path.exists(),
            "config_valid": config_error_is_none(&config_valid),
            "config_error": config_valid,
            "base_url": base_url,
            "token_set": token_set,
            "token_source": token_source,
            "editor": editor,
            "editor_path": editor_path.as_ref().map(|p| p.display().to_string()),
            "layout_ratio": format!("{}:{}:{}", layout.0, layout.1, layout.2),
            "guide_style": guide_style,
            "guide_color": guide_hex,
            "root_pages": cfg.root_pages,
            "cache_file": cache_path.display().to_string(),
            "cache_bytes": cache_size,
            "cache_valid": cache_error.is_none(),
            "cache_error": cache_error,
            "cache_pages": cache.pages.len(),
            "cache_markdowns": cache.markdown.len(),
            "last_sync": cache.last_sync.map(format_unix_utc),
            "backups_dir": backups_dir.display().to_string(),
            "backups_count": backup_count,
            "backups_bytes": backup_bytes,
            "attachments_dir": attachments_dir.display().to_string(),
            "attachments_count": attachment_count,
            "attachments_bytes": attachment_bytes,
            "recent_count": recent_count,
            "remote_checked": remote_checked,
            "remote_ok": remote_ok,
            "remote_latency_ms": remote_latency_ms,
            "remote_bot": remote_bot,
            "remote_workspace": remote_workspace,
            "remote_type": remote_type,
            "remote_capabilities": remote_capabilities,
            "remote_plan": remote_plan,
            "remote_scope": remote_scope,
            "remote_root_pages": remote_root_pages,
            "remote_error": remote_error,
        });
        println!("{}", serde_json::to_string_pretty(&obj).unwrap_or_default());
        return;
    }

    println!("FlowUs 配置与诊断");
    println!(
        "配置文件: {} ({})",
        cfg_path.display(),
        if cfg_path.exists() { "存在" } else { "不存在" }
    );
    if let Some(err) = &config_valid {
        println!("配置格式: 异常（{}）", err);
    } else {
        println!("配置格式: 正常");
    }
    println!("API 地址: {}", base_url);
    println!(
        "Token: {}（来源: {}）",
        if token_set { "已设置" } else { "未设置" },
        token_source
    );
    println!(
        "编辑器: {}（{}）",
        editor,
        match &editor_path {
            Some(p) => format!("可执行文件: {}", p.display()),
            None => format!("未在 PATH 中找到 {}", editor_base),
        }
    );
    println!("三栏比例: {}:{}:{}", layout.0, layout.1, layout.2);
    println!("层级参考线: {} {}", guide_style, guide_hex);
    println!(
        "root_pages: {}",
        if cfg.root_pages.is_empty() {
            "（未配置）".to_string()
        } else {
            cfg.root_pages.join(", ")
        }
    );
    println!(
        "缓存文件: {}（{} 字节，{}）",
        cache_path.display(),
        cache_size,
        if cache_error.is_none() { "格式正常" } else { "格式异常" }
    );
    if let Some(err) = &cache_error {
        println!("缓存问题: {}", err);
    }
    println!(
        "缓存页面: {} 篇，正文: {} 篇",
        cache.pages.len(),
        cache.markdown.len()
    );
    println!("最后同步: {}", last_sync);
    println!(
        "备份目录: {}（{} 个文件，{} 字节）",
        backups_dir.display(),
        backup_count,
        backup_bytes
    );
    println!(
        "附件目录: {}（{} 个文件，{} 字节）",
        attachments_dir.display(),
        attachment_count,
        attachment_bytes
    );
    println!("最近访问: {} 条", recent_count);

    if offline {
        println!("远端诊断: 已跳过（--offline）");
    } else if !token_set {
        println!("远端诊断: 已跳过（未设置 Token）");
    } else if remote_ok {
        println!(
            "远端诊断: 连接正常（{} ms）",
            remote_latency_ms
        );
        println!("  Bot: {} / Workspace: {}", remote_bot, remote_workspace);
        println!("  Type: {}", remote_type);
        if !remote_capabilities.is_empty() {
            println!("  Capabilities: {}", remote_capabilities.join(", "));
        }
        if !remote_plan.is_empty() {
            println!("  Plan type: {}", remote_plan);
        }
        if !remote_scope.is_empty() {
            println!(
                "  Credential scope: {} (root_page_count={})",
                remote_scope, remote_root_pages
            );
        }
    } else {
        println!("远端诊断: 失败（{}）", remote_error);
    }
}

fn config_error_is_none(v: &Option<String>) -> bool {
    v.is_none()
}

fn require_token(cli_token: Option<String>, cfg: &config::Config) -> Result<String, String> {
    resolve_token(cli_token, cfg).ok_or_else(|| {
        format!(
            "未找到 FlowUs API Token。\n请设置环境变量 FLOWUS_TOKEN，或运行 `flowus auth`。\n配置文件位置: {}",
            config::config_file().display()
        )
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut cli_token: Option<String> = None;
    let mut cli_base_url: Option<String> = None;
    let mut positionals: Vec<String> = Vec::new();
    let mut json_flag = false;
    let mut offline_flag = false;
    let mut page_id_args: Vec<String> = Vec::new();
    let mut full_sync = false;
    let mut yes_flag = false;
    let mut sync_workers: Option<usize> = None;
    let mut sync_delay_ms: Option<u64> = None;
    let mut start_page: Option<String> = None;
    let mut result_file: Option<String> = None;
    let mut base_file: Option<String> = None;
    let mut new_file: Option<String> = None;
    let mut content_check = false;
    let mut pick_on_enter = false;
    let mut esc_exits = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--token" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--token 需要一个值");
                    std::process::exit(2);
                }
                cli_token = Some(args[i].clone());
            }
            "--base-url" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--base-url 需要一个值");
                    std::process::exit(2);
                }
                cli_base_url = Some(args[i].clone());
            }
            "--json" => json_flag = true,
            "--offline" => offline_flag = true,
            "--content" => content_check = true,
            "--pick-on-enter" => pick_on_enter = true,
            "--esc-exits" => esc_exits = true,
            "--page" | "--open-page" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("{} 需要一个页面 ID 或 URL", args[i - 1]);
                    std::process::exit(2);
                }
                start_page = Some(args[i].clone());
            }
            "--result-file" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--result-file 需要一个路径");
                    std::process::exit(2);
                }
                result_file = Some(args[i].clone());
            }
            "--base-file" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--base-file 需要一个路径");
                    std::process::exit(2);
                }
                base_file = Some(args[i].clone());
            }
            "--file" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--file 需要一个路径");
                    std::process::exit(2);
                }
                new_file = Some(args[i].clone());
            }
            "--full" => full_sync = true,
            "--yes" => yes_flag = true,
            "--page-id" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--page-id 需要一个值");
                    std::process::exit(2);
                }
                page_id_args.push(args[i].clone());
            }
            "--workers" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--workers 需要一个值");
                    std::process::exit(2);
                }
                match args[i].parse::<usize>() {
                    Ok(n) if (1..=8).contains(&n) => sync_workers = Some(n),
                    _ => {
                        eprintln!("--workers 取值 1-8");
                        std::process::exit(2);
                    }
                }
            }
            "--delay-ms" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--delay-ms 需要一个值");
                    std::process::exit(2);
                }
                match args[i].parse::<u64>() {
                    Ok(n) => sync_delay_ms = Some(n),
                    Err(_) => {
                        eprintln!("--delay-ms 需要非负整数");
                        std::process::exit(2);
                    }
                }
            }
            "-h" | "--help" => {
                print_help();
                return;
            }
            "-V" | "--version" => {
                println!("flowus {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            other => {
                if other.starts_with("--") && positionals.is_empty() {
                    eprintln!("未知选项: {}", other);
                    std::process::exit(2);
                }
                positionals.push(other.to_string());
            }
        }
        i += 1;
    }

    let cfg = load_config();
    let base_url = resolve_base_url(cli_base_url, &cfg);

    let cmd = positionals.first().map(|s| s.as_str());
    match cmd {
        Some("auth") => {
            match prompt_token() {
                Ok(Some(token)) => {
                    let new_cfg = config::Config {
                        token: Some(token),
                        base_url: cfg.base_url,
                        root_pages: cfg.root_pages,
                        editor: cfg.editor,
                        layout_ratio: cfg.layout_ratio,
                        guide_style: cfg.guide_style,
                        guide_color: cfg.guide_color,
                        preview_copy_mode: cfg.preview_copy_mode,
                    };
                    match save_config(&new_cfg) {
                        Ok(path) => println!("Token 已保存到 {} (权限 600)", path.display()),
                        Err(e) => {
                            eprintln!("保存失败: {}", e);
                            std::process::exit(1);
                        }
                    }
                }
                Ok(None) => {
                    eprintln!("Token 为空，未保存");
                    std::process::exit(1);
                }
                Err(e) => {
                    eprintln!("读取 Token 失败: {}", e);
                    std::process::exit(1);
                }
            }
        }
        Some("status") | Some("doctor") => {
            print_status(&cfg, &base_url, cli_token, json_flag, offline_flag);
        }
        Some("whoami") => {
            let token = match require_token(cli_token, &cfg) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("{}", e);
                    std::process::exit(2);
                }
            };
            let api = FlowUsApi::new(&base_url, &token);
            match api.whoami() {
                Ok(v) => {
                    let name = v.get("name").and_then(|x| x.as_str()).unwrap_or("");
                    let workspace = v
                        .get("workspace_name")
                        .and_then(|x| x.as_str())
                        .unwrap_or("");
                    let kind = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
                    println!("Bot: {}", name);
                    println!("Workspace: {}", workspace);
                    println!("Type: {}", kind);
                    if let Some(caps) = v.get("capabilities").and_then(|c| c.as_object()) {
                        let enabled: Vec<&str> = caps
                            .iter()
                            .filter(|(_, val)| val.as_bool().unwrap_or(false))
                            .map(|(k, _)| k.as_str())
                            .collect();
                        println!("Capabilities: {}", enabled.join(", "));
                    }
                    if let Ok(ws) = api.workspace_overview() {
                        if let Some(cred) = ws.get("credential") {
                            let scope = cred
                                .get("resource_scope")
                                .and_then(|x| x.as_str())
                                .unwrap_or("unknown");
                            let roots = ws
                                .get("root_page_count")
                                .and_then(|x| x.as_u64())
                                .unwrap_or(0);
                            if let Some(plan) = ws.get("plan_type").and_then(|x| x.as_str()) {
                                println!("Plan type: {}", plan);
                            }
                            println!("Credential scope: {} (root_page_count={})", scope, roots);
                            if scope != "workspace" {
                                println!("提示: 当前是页面级凭据，无法列出空间目录，仅能通过搜索访问已授权页面。");
                            }
                        }
                    }
                }
                Err(e) => {
                    eprintln!("验证失败: {}", e);
                    std::process::exit(1);
                }
            }
        }
        Some("search") => {
            let query = positionals
                .iter()
                .skip(1)
                .filter(|s| s.as_str() != "--json")
                .cloned()
                .collect::<Vec<_>>()
                .join(" ");
            if query.trim().is_empty() {
                eprintln!("用法: flowus search <关键词>");
                std::process::exit(2);
            }
            let token = match require_token(cli_token, &cfg) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("{}", e);
                    std::process::exit(2);
                }
            };
            let api = FlowUsApi::new(&base_url, &token);
            match api.search(&query) {
                Ok(items) => {
                    if json_flag {
                        println!(
                            "{}",
                            serde_json::to_string_pretty(&items)
                                .unwrap_or_else(|_| "[]".to_string())
                        );
                    } else {
                        for it in &items {
                            println!(
                                "{}\t{}\t{}\t{}",
                                it.id,
                                it.title,
                                model::type_label(it),
                                it.last_edited_time
                            );
                        }
                        eprintln!("共 {} 条结果", items.len());
                    }
                }
                Err(e) => {
                    eprintln!("搜索失败: {}", e);
                    std::process::exit(1);
                }
            }
        }
        Some("check") | Some("diff") => {
            let token = match require_token(cli_token, &cfg) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("{}", e);
                    std::process::exit(2);
                }
            };
            let api = FlowUsApi::new(&base_url, &token);
            let cache = cache::Cache::load();
            let mut roots = cfg.root_pages.clone();
            roots.extend(page_id_args.clone());
            let mut notify = |msg: String| eprintln!("  {}", msg);
            match sync::check_updates(&api, &cache, &roots, content_check, &mut notify) {
                Ok(report) => {
                    if json_flag {
                        let added: Vec<serde_json::Value> = report.added.iter().map(|e| serde_json::json!({
                            "id": e.id, "title": e.title, "path": e.path, "url": e.url,
                            "parent_id": e.parent_id, "last_edited_time": e.last_edited_time
                        })).collect();
                        let modified: Vec<serde_json::Value> = report.modified.iter().map(|e| serde_json::json!({
                            "id": e.id, "title": e.title, "path": e.path, "url": e.url,
                            "parent_id": e.parent_id, "last_edited_time": e.last_edited_time,
                            "old_last_edited_time": e.old_last_edited_time, "reason": e.reason
                        })).collect();
                        let removed: Vec<serde_json::Value> = report.removed.iter().map(|e| serde_json::json!({
                            "id": e.id, "title": e.title, "path": e.path, "url": e.url,
                            "parent_id": e.parent_id, "old_last_edited_time": e.old_last_edited_time
                        })).collect();
                        let obj = serde_json::json!({
                            "remote_pages": report.remote_pages,
                            "unchanged": report.unchanged,
                            "added": added,
                            "modified": modified,
                            "removed": removed,
                            "notes": report.notes,
                        });
                        println!("{}", serde_json::to_string_pretty(&obj).unwrap_or_default());
                    } else {
                        println!("文档更新检查（远程 {} 篇，未变更 {} 篇）", report.remote_pages, report.unchanged);
                        println!("新增: {} 篇", report.added.len());
                        for e in &report.added {
                            println!("  + {}  [{}]", e.path, e.id);
                        }
                        println!("修改: {} 篇", report.modified.len());
                        for e in &report.modified {
                            println!("  ~ {}  ({})  [{}]", e.path, e.reason, e.id);
                        }
                        println!("删除: {} 篇", report.removed.len());
                        for e in &report.removed {
                            println!("  - {}  [{}]", e.path, e.id);
                        }
                        for note in &report.notes {
                            println!("  提示: {}", note);
                        }
                        if report.added.is_empty()
                            && report.modified.is_empty()
                            && report.removed.is_empty()
                        {
                            println!("本地缓存与远程一致，没有更新。");
                        }
                    }
                }
                Err(e) => {
                    eprintln!("检查更新失败: {}", e);
                    std::process::exit(1);
                }
            }
        }
        Some("sync") | Some("reload-cache") => {
            let token = match require_token(cli_token, &cfg) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("{}", e);
                    std::process::exit(2);
                }
            };
            let mut api = FlowUsApi::new(&base_url, &token);
            let mut plan_type = String::from("unknown");
            if let Ok(ws) = api.workspace_overview() {
                if let Some(p) = ws.get("plan_type").and_then(|x| x.as_str()) {
                    plan_type = p.to_string();
                }
            }
            let is_free = plan_type.eq_ignore_ascii_case("free");
            let (default_workers, default_delay_ms) = if is_free { (2usize, 350u64) } else { (4usize, 110u64) };
            let workers = sync_workers.unwrap_or(default_workers);
            let delay_ms = sync_delay_ms.unwrap_or(default_delay_ms);
            api.set_min_interval_ms(delay_ms);
            let mut cache = cache::Cache::load();
            let mut roots = cfg.root_pages.clone();
            roots.extend(page_id_args.clone());
            println!(
                "空间套餐: {}（{}档限速）",
                plan_type,
                if is_free { "免费" } else { "付费" }
            );
            println!(
                "开始{}同步 FlowUs 缓存（并发 {}，请求间隔 {}ms，429/503 自动退避重试）…",
                if full_sync { "全量" } else { "增量" },
                workers,
                delay_ms
            );
            let mut notify = |msg: String| eprintln!("  {}", msg);
            match sync::run_sync(&api, &mut cache, &roots, workers, full_sync, &mut notify) {
                Ok(report) => {
                    println!(
                        "同步完成: 根节点 {} 个，缓存页面 {} 篇；本次更新 Markdown {} 篇，跳过未变更 {} 篇，失败 {} 篇",
                        report.roots,
                        report.pages,
                        report.markdown_ok,
                        report.markdown_skipped,
                        report.markdown_err
                    );
                    for note in &report.notes {
                        println!("  提示: {}", note);
                    }
                    println!("缓存位置: {}", cache::cache_file().display());
                }
                Err(e) => {
                    eprintln!("同步失败: {}", e);
                    std::process::exit(1);
                }
            }
        }
        Some("edit") => {
            let page_id = match positionals.get(1) {
                Some(p) => p.clone(),
                None => {
                    eprintln!("用法: flowus edit <page_id> [--yes]");
                    std::process::exit(2);
                }
            };
            let token = match require_token(cli_token, &cfg) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("{}", e);
                    std::process::exit(2);
                }
            };
            let api = FlowUsApi::new(&base_url, &token);
            let (base_md, _) = match api.page_markdown(&page_id) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("获取页面失败: {}", e);
                    std::process::exit(1);
                }
            };
            println!("页面已拉取，正在打开编辑器（保存退出后确认回传）…");
            let edited = match edit::run_editor(&page_id, &base_md, false) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("{}", e);
                    std::process::exit(1);
                }
            };
            if edited == base_md {
                println!("未修改内容，未回传");
                return;
            }
            if !yes_flag {
                use std::io::Write;
                eprint!(
                    "检测到修改（{} → {} 字符），确认回传到 FlowUs？[y/N] ",
                    base_md.chars().count(),
                    edited.chars().count()
                );
                let _ = std::io::stderr().flush();
                let mut line = String::new();
                if std::io::stdin().read_line(&mut line).is_err() {
                    std::process::exit(1);
                }
                let answer = line.trim().to_lowercase();
                if answer != "y" && answer != "yes" {
                    println!("已取消回传");
                    return;
                }
            }
            match edit::writeback(&api, &page_id, &base_md, &edited) {
                Ok(res) => {
                    let mut cache = cache::Cache::load();
                    cache.put_markdown(&page_id, res.markdown.clone(), res.last_edited_time.clone());
                    if let Some(page) = cache.pages.get_mut(&page_id) {
                        page.last_edited_time = res.last_edited_time.clone();
                    }
                    cache.save();
                    println!(
                        "回传成功: {} 个旧块 → {} 个新块\n原文备份: {}\n编辑稿: {}",
                        res.old_blocks, res.new_blocks, res.backup_path, res.edited_path
                    );
                }
                Err(e) => {
                    eprintln!("回传失败: {}", e);
                    std::process::exit(1);
                }
            }
        }
        Some("writeback") => {
            let page_id = match positionals.get(1) {
                Some(p) => p.clone(),
                None => {
                    eprintln!("用法: flowus writeback <page_id> --base-file BASE --file NEW [--json]");
                    std::process::exit(2);
                }
            };
            let (Some(base_path), Some(new_path)) = (base_file, new_file) else {
                eprintln!("writeback 需要 --base-file 和 --file");
                std::process::exit(2);
            };
            let base_md = match std::fs::read_to_string(&base_path) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("读取基线文件失败: {}", e);
                    std::process::exit(1);
                }
            };
            let new_md = match std::fs::read_to_string(&new_path) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("读取新内容文件失败: {}", e);
                    std::process::exit(1);
                }
            };
            let token = match require_token(cli_token, &cfg) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("{}", e);
                    std::process::exit(2);
                }
            };
            let api = FlowUsApi::new(&base_url, &token);
            match edit::writeback(&api, &page_id, &base_md, &new_md) {
                Ok(res) => {
                    let mut cache = cache::Cache::load();
                    cache.put_markdown(
                        &page_id,
                        res.markdown.clone(),
                        res.last_edited_time.clone(),
                    );
                    if let Some(page) = cache.pages.get_mut(&page_id) {
                        page.last_edited_time = res.last_edited_time.clone();
                    }
                    cache.save();
                    if json_flag {
                        let obj = serde_json::json!({
                            "ok": true,
                            "page_id": page_id,
                            "markdown": res.markdown,
                            "last_edited_time": res.last_edited_time,
                            "old_blocks": res.old_blocks,
                            "new_blocks": res.new_blocks,
                            "backup_path": res.backup_path,
                            "edited_path": res.edited_path,
                        });
                        println!("{}", serde_json::to_string(&obj).unwrap_or_default());
                    } else {
                        println!(
                            "回传成功: {} 个旧块 → {} 个新块\n原文备份: {}\n编辑稿: {}",
                            res.old_blocks, res.new_blocks, res.backup_path, res.edited_path
                        );
                    }
                }
                Err(e) => {
                    if json_flag {
                        let obj = serde_json::json!({"ok": false, "error": e});
                        println!("{}", serde_json::to_string(&obj).unwrap_or_default());
                    } else {
                        eprintln!("回传失败: {}", e);
                    }
                    std::process::exit(1);
                }
            }
        }
        Some("cat") => {
            let page_id = match positionals.get(1) {
                Some(p) => p.clone(),
                None => {
                    eprintln!("用法: flowus cat <page_id>");
                    std::process::exit(2);
                }
            };
            let token = match require_token(cli_token, &cfg) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("{}", e);
                    std::process::exit(2);
                }
            };
            let api = FlowUsApi::new(&base_url, &token);
            match api.page_markdown(&page_id) {
                Ok((md, _)) => print!("{}", md),
                Err(e) => {
                    eprintln!("获取失败: {}", e);
                    std::process::exit(1);
                }
            }
        }
        None => {
            let token = match require_token(cli_token, &cfg) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!("{}", e);
                    std::process::exit(2);
                }
            };
            let api = Arc::new(FlowUsApi::new(&base_url, &token));
            let start = start_page.or_else(|| {
                std::env::var("FLOWUS_OPEN_PAGE")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            });
            let result = result_file.or_else(|| {
                std::env::var("FLOWUS_RESULT_FILE")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
            });
            if let Err(e) = tui::run(api, start, result, pick_on_enter, esc_exits) {
                eprintln!("{}", e);
                std::process::exit(1);
            }
        }
        Some(other) => {
            eprintln!("未知命令: {}\n运行 flowus --help 查看用法", other);
            std::process::exit(2);
        }
    }
}
