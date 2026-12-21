use crate::model::{sort_pages, PageItem};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedDoc {
    pub markdown: String,
    pub last_edited_time: String,
    pub fetched_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentEntry {
    pub id: String,
    pub title: String,
    pub path: String,
    pub visited_at: u64,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Cache {
    #[serde(default)]
    pub pages: HashMap<String, PageItem>,
    #[serde(default)]
    pub markdown: HashMap<String, CachedDoc>,
    #[serde(default)]
    pub last_sync: Option<u64>,
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn cache_dir() -> PathBuf {
    for key in ["FLOWUS_CACHE_DIR", "FLOWUS_TUI_CACHE_DIR"] {
        if let Ok(dir) = env::var(key) {
            if !dir.is_empty() {
                return PathBuf::from(dir);
            }
        }
    }
    if let Ok(dir) = env::var("XDG_CACHE_HOME") {
        if !dir.is_empty() {
            return PathBuf::from(dir).join("flowus");
        }
    }
    let home = env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".cache").join("flowus")
}

pub fn cache_file() -> PathBuf {
    cache_dir().join("cache.json")
}
pub fn recent_file() -> PathBuf {
    cache_dir().join("recent.json")
}

pub fn load_recent() -> Vec<RecentEntry> {
    match fs::read_to_string(recent_file()) {
        Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
        Err(_) => Vec::new(),
    }
}

pub fn save_recent(entries: &[RecentEntry]) {
    let dir = cache_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let Ok(data) = serde_json::to_vec_pretty(entries) else {
        return;
    };
    let tmp = dir.join("recent.json.tmp");
    if fs::write(&tmp, data).is_ok() {
        let _ = fs::rename(&tmp, recent_file());
    }
}


impl Cache {
    pub fn load() -> Self {
        let path = cache_file();
        match fs::read_to_string(&path) {
            Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
            Err(_) => Cache::default(),
        }
    }

    pub fn save(&self) {
        let dir = cache_dir();
        if fs::create_dir_all(&dir).is_err() {
            return;
        }
        let path = cache_file();
        let tmp = dir.join("cache.json.tmp");
        let Ok(data) = serde_json::to_vec(self) else {
            return;
        };
        if fs::write(&tmp, data).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }

    pub fn upsert_pages(&mut self, pages: &[PageItem]) {
        for p in pages {
            match self.pages.get_mut(&p.id) {
                Some(existing) => {
                    let keep_section = existing.section.clone();
                    let new_section = p.section.clone().or(keep_section);
                    *existing = p.clone();
                    existing.section = new_section;
                }
                None => {
                    self.pages.insert(p.id.clone(), p.clone());
                }
            }
        }
    }

    pub fn put_markdown(&mut self, page_id: &str, markdown: String, last_edited_time: String) {
        self.markdown.insert(
            page_id.to_string(),
            CachedDoc {
                markdown,
                last_edited_time,
                fetched_at: now_secs(),
            },
        );
        // Make sure a page entry exists even if fetched directly by id
        if !self.pages.contains_key(page_id) {
            self.pages.insert(
                page_id.to_string(),
                PageItem {
                    id: page_id.to_string(),
                    title: page_id.to_string(),
                    object: "page".to_string(),
                    page_type: "page".to_string(),
                    icon: String::new(),
                    url: format!("https://flowus.cn/{}", page_id),
                    parent_id: String::new(),
                    has_children: false,
                    last_edited_time: String::new(),
                    section: None,
                },
            );
        }
    }

    pub fn count(&self) -> usize {
        self.pages.len()
    }

    pub fn all_pages_sorted(&self) -> Vec<PageItem> {
        let mut all: Vec<PageItem> = self.pages.values().cloned().collect();
        all.sort_by(|a, b| {
            b.last_edited_time
                .cmp(&a.last_edited_time)
                .then_with(|| a.title.cmp(&b.title))
        });
        all
    }

    pub fn root_pages(&self) -> Vec<PageItem> {
        let mut roots: Vec<PageItem> = self
            .pages
            .values()
            .filter(|p| p.parent_id.is_empty() || !self.pages.contains_key(&p.parent_id))
            .cloned()
            .collect();
        sort_pages(&mut roots);
        roots
    }

    pub fn children_of(&self, parent_id: &str) -> Vec<PageItem> {
        let mut kids: Vec<PageItem> = self
            .pages
            .values()
            .filter(|p| p.parent_id == parent_id)
            .cloned()
            .collect();
        sort_pages(&mut kids);
        kids
    }

    pub fn local_search(&self, query: &str) -> Vec<PageItem> {
        self.local_search_scoped(query, true)
    }

    pub fn local_search_scoped(&self, query: &str, include_content: bool) -> Vec<PageItem> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return self.all_pages_sorted().into_iter().take(200).collect();
        }
        let mut scored: Vec<(i32, &PageItem)> = Vec::new();
        for (id, p) in &self.pages {
            let title = p.title.to_lowercase();
            let mut score = 0i32;
            if title == q {
                score = 2000;
            } else if title.starts_with(&q) {
                score = 1600 - (title.chars().count() as i32 - q.chars().count() as i32).max(0);
            } else if let Some(pos) = title.find(&q) {
                score = 1200 - pos as i32 * 4;
            } else if let Some(f) = fuzzy_score(&title, &q) {
                score = f;
            }
            if include_content {
                if let Some(doc) = self.markdown.get(id) {
                    let body = doc.markdown.to_lowercase();
                    let hits = if q.is_empty() { 0 } else { body.matches(&q).count() };
                    if hits > 0 {
                        // full-text matches rank below title matches, more hits score higher
                        score = score.max(600 + (hits.min(20) as i32) * 10);
                    }
                }
            }
            if score > 0 {
                scored.push((score, p));
            }
        }
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.last_edited_time.cmp(&a.1.last_edited_time))
                .then_with(|| a.1.title.cmp(&b.1.title))
        });
        scored.into_iter().map(|(_, p)| p.clone()).take(300).collect()
    }
}

fn fuzzy_score(haystack: &str, needle: &str) -> Option<i32> {
    let mut hchars = haystack.char_indices();
    let mut last_idx: Option<usize> = None;
    let mut gaps = 0usize;
    for nc in needle.chars() {
        loop {
            let (idx, hc) = hchars.next()?;
            if hc == nc {
                if let Some(prev) = last_idx {
                    let gap = haystack[prev..idx].chars().count().saturating_sub(1);
                    gaps += gap;
                }
                last_idx = Some(idx);
                break;
            }
        }
    }
    Some(400 - gaps as i32 * 3)
}
