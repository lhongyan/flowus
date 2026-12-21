use crate::api::FlowUsApi;
use crate::cache::{now_secs, Cache};
use crate::model::PageItem;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;

pub struct SyncReport {
    pub roots: usize,
    pub pages: usize,
    pub markdown_ok: usize,
    pub markdown_skipped: usize,
    pub markdown_err: usize,
    pub notes: Vec<String>,
}

pub fn parse_page_id(raw: &str) -> String {
    let s = raw.trim();
    let s = s.split(['?', '#']).next().unwrap_or(s);
    let trimmed = s.trim_end_matches('/');
    if trimmed.contains('/') {
        trimmed.rsplit('/').next().unwrap_or(trimmed).to_string()
    } else {
        trimmed.to_string()
    }
}

pub fn run_sync(
    api: &FlowUsApi,
    cache: &mut Cache,
    extra_roots: &[String],
    workers: usize,
    force_full: bool,
    notify: &mut dyn FnMut(String),
) -> Result<SyncReport, String> {
    let mut notes: Vec<String> = Vec::new();
    let mut roots: Vec<PageItem> = Vec::new();

    match api.workspace_pages() {
        Ok(mut pages) => roots.append(&mut pages),
        Err(e) => {
            if e.0.contains("workspace-scoped") || e.0.contains("page-scoped") {
                notes.push("当前 Token 为页面级凭据，无法列出空间目录，改用子页面遍历/已有缓存".into());
            } else {
                notes.push(format!("列出空间目录失败: {}", e));
            }
        }
    }

    for raw in extra_roots {
        let pid = parse_page_id(raw);
        if pid.is_empty() {
            continue;
        }
        match api.get_page(&pid) {
            Ok(mut item) => {
                if item.page_type != "database" && item.page_type != "mind_map" {
                    item.has_children = true;
                }
                roots.push(item);
            }
            Err(e) => notes.push(format!("无法读取根页面 {}: {}", raw, e)),
        }
    }

    // Dedupe roots
    let mut seen_roots = HashSet::new();
    roots.retain(|r| seen_roots.insert(r.id.clone()));

    if roots.is_empty() {
        match api.list_pages(None) {
            Ok(mut pages) => roots.append(&mut pages),
            Err(e) => {
                if !e.0.contains("workspace-scoped") {
                    notes.push(format!("列出根页面失败: {}", e));
                }
            }
        }
    }

    if roots.is_empty() {
        let cached_roots: Vec<PageItem> = cache
            .pages
            .values()
            .filter(|p| p.parent_id.is_empty())
            .cloned()
            .collect();
        if !cached_roots.is_empty() {
            notes.push("没有可用的目录入口，使用已有缓存中无父级的页面作为刷新起点".into());
            roots = cached_roots;
        } else if !cache.pages.is_empty() {
            notes.push("没有可用的目录入口，使用全部已有缓存页面作为刷新起点".into());
            roots = cache.pages.values().cloned().collect();
        }
    }

    if roots.is_empty() {
        return Err(format!(
            "没有可访问的页面。若使用页面级 Token，请在 config.json 的 root_pages 填入授权页面 ID/链接，或运行 `flowus sync --page-id <页面ID>`。{}",
            if notes.is_empty() {
                String::new()
            } else {
                format!("（{}）", notes.join("；"))
            }
        ));
    }

    // Crawl page tree
    let mut all: HashMap<String, PageItem> = HashMap::new();
    let mut queue: VecDeque<PageItem> = roots.iter().cloned().collect();
    let mut visited: HashSet<String> = HashSet::new();
    let mut child_errors = 0usize;

    while let Some(item) = queue.pop_front() {
        if !visited.insert(item.id.clone()) {
            continue;
        }
        if all.len() >= 5000 {
            notes.push("页面数达到 5000 上限，停止继续遍历".into());
            break;
        }
        all.insert(item.id.clone(), item.clone());
        let should_list = item.has_children || item.page_type == "folder";
        if should_list {
            match api.list_pages(Some(&item.id)) {
                Ok(children) => {
                    for child in children {
                        if !visited.contains(&child.id) {
                            queue.push_back(child);
                        }
                    }
                }
                Err(e) => {
                    child_errors += 1;
                    if child_errors <= 5 {
                        notes.push(format!("列出子页面失败 {}: {}", item.title, e));
                    }
                }
            }
        }
    }

    let pages_vec: Vec<PageItem> = all.values().cloned().collect();
    cache.upsert_pages(&pages_vec);

    let all_targets: Vec<PageItem> = pages_vec
        .into_iter()
        .filter(|p| p.page_type != "folder")
        .collect();
    let mut skipped = 0usize;
    let targets: Vec<PageItem> = if force_full {
        all_targets
    } else {
        let mut fetch_list = Vec::new();
        for p in all_targets {
            let unchanged = cache
                .markdown
                .get(&p.id)
                .map(|doc| {
                    !p.last_edited_time.is_empty()
                        && doc.last_edited_time == p.last_edited_time
                })
                .unwrap_or(false);
            if unchanged {
                skipped += 1;
            } else {
                fetch_list.push(p);
            }
        }
        fetch_list
    };
    let total = targets.len();
    let mut ok_count = 0usize;
    let mut err_count = 0usize;
    let mut err_samples: Vec<String> = Vec::new();
    if skipped > 0 {
        notify(format!("跳过未变更页面 {} 篇（增量同步）", skipped));
    }

    if total > 0 {
        let (tx, rx) = mpsc::channel();
        let next_idx = AtomicUsize::new(0);
        let workers = workers.clamp(1, 8).min(total);
        thread::scope(|scope| {
            for _ in 0..workers {
                let tx = tx.clone();
                let next_idx = &next_idx;
                let targets_ref = &targets;
                scope.spawn(move || loop {
                    let i = next_idx.fetch_add(1, Ordering::SeqCst);
                    if i >= targets_ref.len() {
                        break;
                    }
                    let item = &targets_ref[i];
                    let res = api.page_markdown(&item.id);
                    if tx.send((i, res)).is_err() {
                        break;
                    }
                });
            }
            drop(tx);
            let mut done = 0usize;
            while done < total {
                let Ok((i, res)) = rx.recv() else {
                    break;
                };
                done += 1;
                let item = &targets[i];
                match res {
                    Ok((md, edited)) => {
                        cache.put_markdown(&item.id, md, edited);
                        ok_count += 1;
                    }
                    Err(e) => {
                        err_count += 1;
                        if err_samples.len() < 8 {
                            err_samples.push(format!("{}: {}", item.title, e));
                        }
                    }
                }
                if done == 1 || done % 10 == 0 || done == total {
                    notify(format!("同步中 {}/{}: {}", done, total, item.title));
                }
            }
        });
    }

    cache.last_sync = Some(now_secs());
    cache.save();

    for s in err_samples {
        notes.push(format!("Markdown 获取失败: {}", s));
    }

    Ok(SyncReport {
        roots: roots.len(),
        pages: cache.count(),
        markdown_ok: ok_count,
        markdown_skipped: skipped,
        markdown_err: err_count,
        notes,
    })
}

#[derive(Debug, Clone)]
pub struct DiffEntry {
    pub id: String,
    pub title: String,
    pub path: String,
    pub url: String,
    pub parent_id: String,
    pub last_edited_time: String,
    pub old_last_edited_time: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct DiffReport {
    pub remote_pages: usize,
    pub added: Vec<DiffEntry>,
    pub modified: Vec<DiffEntry>,
    pub removed: Vec<DiffEntry>,
    pub unchanged: usize,
    pub notes: Vec<String>,
}

fn full_path(pages: &HashMap<String, PageItem>, item: &PageItem) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut cur = Some(item.clone());
    let mut seen: HashSet<String> = HashSet::new();
    while let Some(node) = cur {
        if !seen.insert(node.id.clone()) {
            break;
        }
        parts.push(node.title.clone());
        cur = if node.parent_id.is_empty() {
            None
        } else {
            pages.get(&node.parent_id).cloned()
        };
    }
    parts.reverse();
    parts.join(" / ")
}

pub fn check_updates(
    api: &FlowUsApi,
    cache: &Cache,
    extra_roots: &[String],
    check_content: bool,
    notify: &mut dyn FnMut(String),
) -> Result<DiffReport, String> {
    let mut notes: Vec<String> = Vec::new();
    let mut roots: Vec<PageItem> = Vec::new();
    match api.workspace_pages() {
        Ok(mut pages) => roots.append(&mut pages),
        Err(e) => {
            if e.0.contains("workspace-scoped") || e.0.contains("page-scoped") {
                notes.push("当前 Token 为页面级凭据，无法列出空间目录，改用子页面遍历/已有缓存".into());
            } else {
                notes.push(format!("列出空间目录失败: {}", e));
            }
        }
    }
    for raw in extra_roots {
        let pid = parse_page_id(raw);
        if pid.is_empty() {
            continue;
        }
        match api.get_page(&pid) {
            Ok(mut item) => {
                if item.page_type != "database" && item.page_type != "mind_map" {
                    item.has_children = true;
                }
                roots.push(item);
            }
            Err(e) => notes.push(format!("无法读取根页面 {}: {}", raw, e)),
        }
    }
    let mut seen_roots = HashSet::new();
    roots.retain(|r| seen_roots.insert(r.id.clone()));
    if roots.is_empty() {
        match api.list_pages(None) {
            Ok(mut pages) => roots.append(&mut pages),
            Err(e) => {
                if !e.0.contains("workspace-scoped") {
                    notes.push(format!("列出根页面失败: {}", e));
                }
            }
        }
    }
    if roots.is_empty() {
        let cached_roots: Vec<PageItem> = cache
            .pages
            .values()
            .filter(|p| p.parent_id.is_empty())
            .cloned()
            .collect();
        if !cached_roots.is_empty() {
            notes.push("没有可用的目录入口，使用已有缓存中无父级的页面作为检查起点".into());
            roots = cached_roots;
        } else if !cache.pages.is_empty() {
            notes.push("没有可用的目录入口，使用全部已有缓存页面作为检查起点".into());
            roots = cache.pages.values().cloned().collect();
        }
    }
    if roots.is_empty() {
        return Err(format!(
            "没有可访问的页面。若使用页面级 Token，请在 config.json 的 root_pages 填入授权页面 ID/链接，或运行 `flowus check --page-id <页面ID>`。{}",
            if notes.is_empty() {
                String::new()
            } else {
                format!("（{}）", notes.join("；"))
            }
        ));
    }
    let root_ids: HashSet<String> = roots.iter().map(|r| r.id.clone()).collect();
    let mut all: HashMap<String, PageItem> = HashMap::new();
    let mut queue: VecDeque<PageItem> = roots.iter().cloned().collect();
    let mut visited: HashSet<String> = HashSet::new();
    let mut child_errors = 0usize;
    while let Some(item) = queue.pop_front() {
        if !visited.insert(item.id.clone()) {
            continue;
        }
        if all.len() >= 5000 {
            notes.push("页面数达到 5000 上限，停止继续遍历".into());
            break;
        }
        all.insert(item.id.clone(), item.clone());
        let should_list = item.has_children || item.page_type == "folder";
        if should_list {
            match api.list_pages(Some(&item.id)) {
                Ok(children) => {
                    for child in children {
                        if !visited.contains(&child.id) {
                            queue.push_back(child);
                        }
                    }
                }
                Err(e) => {
                    child_errors += 1;
                    if child_errors <= 5 {
                        notes.push(format!("列出子页面失败 {}: {}", item.title, e));
                    }
                }
            }
        }
    }

    let mut report = DiffReport {
        remote_pages: all.len(),
        notes,
        ..Default::default()
    };
    let mut remote_list: Vec<&PageItem> = all.values().collect();
    remote_list.sort_by(|a, b| full_path(&all, a).cmp(&full_path(&all, b)));
    let mut checked_content = 0usize;
    for p in remote_list {
        let path = full_path(&all, p);
        match cache.pages.get(&p.id) {
            None => report.added.push(DiffEntry {
                id: p.id.clone(),
                title: p.title.clone(),
                path,
                url: p.url.clone(),
                parent_id: p.parent_id.clone(),
                last_edited_time: p.last_edited_time.clone(),
                old_last_edited_time: String::new(),
                reason: "新增".to_string(),
            }),
            Some(old) => {
                let mut reasons: Vec<String> = Vec::new();
                if old.title != p.title {
                    reasons.push("标题变化".to_string());
                }
                if old.last_edited_time != p.last_edited_time {
                    reasons.push("更新时间变化".to_string());
                }
                if reasons.is_empty() && check_content && p.page_type != "folder" {
                    if let Some(doc) = cache.markdown.get(&p.id) {
                        checked_content += 1;
                        if checked_content % 20 == 0 {
                            notify(format!("对比内容 {}/{}: {}", checked_content, all.len(), p.title));
                        }
                        match api.page_markdown(&p.id) {
                            Ok((md, _)) => {
                                if md != doc.markdown {
                                    reasons.push("内容变化".to_string());
                                }
                            }
                            Err(e) => {
                                if report.notes.len() < 20 {
                                    report
                                        .notes
                                        .push(format!("对比内容失败 {}: {}", p.title, e));
                                }
                            }
                        }
                    }
                }
                if reasons.is_empty() {
                    report.unchanged += 1;
                } else {
                    report.modified.push(DiffEntry {
                        id: p.id.clone(),
                        title: p.title.clone(),
                        path,
                        url: p.url.clone(),
                        parent_id: p.parent_id.clone(),
                        last_edited_time: p.last_edited_time.clone(),
                        old_last_edited_time: old.last_edited_time.clone(),
                        reason: reasons.join("、"),
                    });
                }
            }
        }
    }
    let in_scope = |p: &PageItem| -> bool {
        if root_ids.contains(&p.id) {
            return true;
        }
        let mut cur = Some(p.id.clone());
        let mut seen: HashSet<String> = HashSet::new();
        while let Some(id) = cur {
            if !seen.insert(id.clone()) {
                break;
            }
            let Some(node) = cache.pages.get(&id) else {
                return true;
            };
            if root_ids.contains(&id) {
                return true;
            }
            if node.parent_id.is_empty() {
                return true;
            }
            if !cache.pages.contains_key(&node.parent_id) {
                return true;
            }
            cur = Some(node.parent_id.clone());
        }
        false
    };
    for old in cache.pages.values() {
        if !all.contains_key(&old.id) && in_scope(old) {
            report.removed.push(DiffEntry {
                id: old.id.clone(),
                title: old.title.clone(),
                path: full_path(&cache.pages, old),
                url: old.url.clone(),
                parent_id: old.parent_id.clone(),
                last_edited_time: String::new(),
                old_last_edited_time: old.last_edited_time.clone(),
                reason: "删除".to_string(),
            });
        }
    }
    report.added.sort_by(|a, b| a.path.cmp(&b.path));
    report.modified.sort_by(|a, b| a.path.cmp(&b.path));
    report.removed.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(report)
}
