use crate::api::FlowUsApi;
use crate::cache::Cache;
use crate::model::{is_folder_like, PageItem};

pub struct CreateResult {
    pub created: Vec<PageItem>,
    pub reused: usize,
    pub target: PageItem,
    pub first_created_id: Option<String>,
}

fn find_existing(
    api: &FlowUsApi,
    cache: &mut Cache,
    parent_id: Option<&str>,
    title: &str,
) -> Option<PageItem> {
    let mut candidates: Vec<PageItem> = Vec::new();
    // 先取远端最新子页面/根页面，失败则退回缓存
    let remote = if let Some(pid) = parent_id {
        api.list_pages(Some(pid)).ok()
    } else {
        api.list_pages(None).ok().filter(|v| !v.is_empty())
    };
    if let Some(pages) = remote {
        cache.upsert_pages(&pages);
        candidates.extend(pages);
    }
    if let Some(pid) = parent_id {
        candidates.extend(cache.children_of(pid));
    } else {
        candidates.extend(cache.root_pages());
    }
    candidates.into_iter().find(|p| p.title == title)
}

fn mark_has_children(cache: &mut Cache, page_id: &str) {
    if let Some(p) = cache.pages.get_mut(page_id) {
        p.has_children = true;
    }
}

#[allow(dead_code)]
pub fn create_path(
    api: &FlowUsApi,
    cache: &mut Cache,
    base_parent: Option<&str>,
    raw: &str,
) -> Result<CreateResult, String> {
    create_path_with_progress(api, cache, base_parent, raw, |_, _| {})
}

pub fn create_path_with_progress<F: FnMut(usize, usize)>(
    api: &FlowUsApi,
    cache: &mut Cache,
    base_parent: Option<&str>,
    raw: &str,
    mut progress: F,
) -> Result<CreateResult, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("路径不能为空".to_string());
    }
    let is_dir = trimmed.ends_with('/');
    let mut segments: Vec<String> = trimmed
        .split('/')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect();
    if segments.is_empty() {
        return Err("路径不能为空".to_string());
    }
    for seg in &segments {
        if seg == "." || seg == ".." {
            return Err("路径片段不能是 . 或 ..".to_string());
        }
    }
    // 文件可省略 .md 后缀
    if !is_dir {
        if let Some(last) = segments.last_mut() {
            if last.to_lowercase().ends_with(".md") && last.len() > 3 {
                last.truncate(last.len() - 3);
            }
        }
    }

    let total_steps = segments.len();
    progress(0, total_steps);
    let mut parent_id: Option<String> = base_parent.map(|s| s.to_string());
    let mut created: Vec<PageItem> = Vec::new();
    let mut reused = 0usize;
    let mut target: Option<PageItem> = None;
    let mut first_created_id: Option<String> = None;

    for (idx, seg) in segments.iter().enumerate() {
        let is_last = idx + 1 == segments.len();
        let seg_is_dir = !is_last || is_dir;

        let existing = find_existing(api, cache, parent_id.as_deref(), seg);
        let mut item = if let Some(existing) = existing {
            if is_last {
                return Err(format!("目标已存在: {}", raw));
            }
            reused += 1;
            existing
        } else {
            let mut new_item = api
                .create_page(parent_id.as_deref(), seg)
                .map_err(|e| format!("创建 `{}` 失败: {}", seg, e))?;
            if seg_is_dir {
                new_item.has_children = true;
            }
            if let Some(pid) = &parent_id {
                if let Some(parent) = cache.pages.get(pid).cloned() {
                    if !is_folder_like(&parent) {
                        mark_has_children(cache, pid);
                    } else {
                        mark_has_children(cache, pid);
                    }
                } else {
                    mark_has_children(cache, pid);
                }
            }
            cache.upsert_pages(std::slice::from_ref(&new_item));
            if first_created_id.is_none() {
                first_created_id = Some(new_item.id.clone());
            }
            created.push(new_item.clone());
            new_item
        };

        if seg_is_dir {
            item.has_children = true;
            cache.upsert_pages(std::slice::from_ref(&item));
        }
        if is_last {
            target = Some(item.clone());
        } else {
            parent_id = Some(item.id.clone());
        }
        progress(idx + 1, total_steps);
    }

    cache.save();
    let target = target.ok_or_else(|| "路径解析失败".to_string())?;
    Ok(CreateResult {
        created,
        reused,
        target,
        first_created_id,
    })
}
