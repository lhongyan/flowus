use crate::model::{parse_page_item, PageItem};
use serde_json::{json, Value};
use std::fmt;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct ApiError(pub String);

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for ApiError {}

pub struct FlowUsApi {
    base_url: String,
    token: String,
    agent: ureq::Agent,
    min_interval: Duration,
    last_request: Mutex<Option<Instant>>,
    quiet: bool,
}

impl FlowUsApi {
    pub fn new(base_url: &str, token: &str) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(30))
            .build();
        FlowUsApi {
            base_url: base_url.trim_end_matches('/').to_string(),
            token: token.to_string(),
            agent,
            min_interval: Duration::ZERO,
            last_request: Mutex::new(None),
            quiet: false,
        }
    }

    pub fn set_min_interval_ms(&mut self, ms: u64) {
        self.min_interval = Duration::from_millis(ms);
    }

    pub fn set_quiet(&mut self, quiet: bool) {
        self.quiet = quiet;
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    fn pace(&self) {
        if self.min_interval.is_zero() {
            return;
        }
        let mut guard = match self.last_request.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(last) = *guard {
            let elapsed = last.elapsed();
            if elapsed < self.min_interval {
                std::thread::sleep(self.min_interval - elapsed);
            }
        }
        *guard = Some(Instant::now());
    }

    fn request(
        &self,
        method: &str,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Value, ApiError> {
        let mut url = format!("{}{}", self.base_url, path);
        if !query.is_empty() {
            let qs: Vec<String> = query
                .iter()
                .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
                .collect();
            url.push('?');
            url.push_str(&qs.join("&"));
        }
        let auth = format!("Bearer {}", self.token);
        let payload = if let Some(b) = body {
            Some(
                serde_json::to_string(b)
                    .map_err(|e| ApiError(format!("序列化请求失败: {}", e)))?,
            )
        } else {
            None
        };

        const MAX_RETRIES: usize = 6;
        let mut attempt = 0usize;
        loop {
            self.pace();
            let req = match method {
                "GET" | "POST" | "PATCH" | "DELETE" => self.agent.request(method, &url),
                _ => return Err(ApiError(format!("unsupported method {}", method))),
            }
            .set("Authorization", &auth)
            .set("Accept", "application/json")
            .set("User-Agent", "flowus/0.1");

            let result = if let Some(pl) = &payload {
                req.set("Content-Type", "application/json")
                    .send_string(pl)
            } else {
                req.call()
            };

            match result {
                Ok(resp) => {
                    let text = resp
                        .into_string()
                        .map_err(|e| ApiError(format!("读取响应失败: {}", e)))?;
                    if text.trim().is_empty() {
                        return Ok(json!({}));
                    } else {
                        return serde_json::from_str(&text)
                            .map_err(|e| ApiError(format!("解析响应 JSON 失败: {}", e)));
                    }
                }
                Err(ureq::Error::Status(code, resp)) => {
                    if (code == 429 || code == 503) && attempt < MAX_RETRIES {
                        let retry_after = resp
                            .header("Retry-After")
                            .and_then(parse_retry_after);
                        let remaining = resp
                            .header("X-RateLimit-Remaining")
                            .map(|s| s.to_string());
                        let text = resp.into_string().unwrap_or_default();
                        let msg = extract_error_message(&text);
                        let base = retry_after.unwrap_or_else(|| backoff_delay(attempt));
                        let wait = base + jitter_delay();
                        let label = if code == 429 {
                            "限流"
                        } else if msg.contains("休眠") || msg.contains("唤醒") {
                            "文件唤醒"
                        } else {
                            "服务暂不可用"
                        };
                        if !self.quiet {
                            eprintln!(
                                "  [{}] HTTP {}: {}；等待 {:.1}s 后重试 ({}/{}){}",
                            label,
                            code,
                            msg,
                            wait.as_secs_f64(),
                            attempt + 1,
                            MAX_RETRIES,
                                remaining
                                    .map(|r| format!("，X-RateLimit-Remaining={}", r))
                                    .unwrap_or_default()
                            );
                        }
                        std::thread::sleep(wait);
                        attempt += 1;
                        continue;
                    }
                    let text = resp.into_string().unwrap_or_default();
                    let msg = extract_error_message(&text);
                    return Err(ApiError(format!("HTTP {}: {}", code, msg)));
                }
                Err(ureq::Error::Transport(e)) => {
                    return Err(ApiError(format!("网络请求失败: {}", e)));
                }
            }
        }
    }

    pub fn whoami(&self) -> Result<Value, ApiError> {
        self.request("GET", "/v2/users/me", &[], None)
    }

    pub fn workspace_overview(&self) -> Result<Value, ApiError> {
        self.request("GET", "/v2/workspace", &[], None)
    }

    pub fn get_page(&self, page_id: &str) -> Result<PageItem, ApiError> {
        let path = format!("/v2/pages/{}", percent_encode(page_id));
        let v = self.request("GET", &path, &[], None)?;
        parse_page_item(&v, None)
            .ok_or_else(|| ApiError(format!("页面 {} 响应缺少 id", page_id)))
    }

    pub fn search(&self, query: &str) -> Result<Vec<PageItem>, ApiError> {
        let body = json!({
            "query": query,
            "page_size": 100,
            "sort": { "timestamp": "last_edited_time", "direction": "descending" }
        });
        let v = self.request("POST", "/v2/search", &[], Some(&body))?;
        let arr = v
            .get("results")
            .and_then(|r| r.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(arr
            .iter()
            .filter_map(|item| parse_page_item(item, None))
            .collect())
    }

    pub fn workspace_pages(&self) -> Result<Vec<PageItem>, ApiError> {
        let v = self.request(
            "GET",
            "/v2/workspace/pages",
            &[("page_size", "100")],
            None,
        )?;
        let sections = [
            ("favorites", "收藏"),
            ("team", "团队"),
            ("shared", "共享"),
            ("private", "私有"),
        ];
        let mut pages = Vec::new();
        for (key, label) in sections {
            let sec = v.get(key);
            let arr = sec
                .and_then(|s| s.get("results"))
                .and_then(|r| r.as_array())
                .cloned()
                .unwrap_or_default();
            pages.extend(
                arr.iter()
                    .filter_map(|item| parse_page_item(item, Some(label))),
            );
            let mut has_more = sec
                .and_then(|s| s.get("has_more"))
                .and_then(|x| x.as_bool())
                .unwrap_or(false);
            let mut cursor = sec
                .and_then(|s| s.get("next_cursor"))
                .and_then(|x| x.as_str())
                .map(|s| s.to_string());
            let mut guard = 0;
            while has_more && cursor.is_some() && guard < 20 {
                guard += 1;
                let cur = cursor.clone().unwrap_or_default();
                let path = format!("/v2/workspace/pages/{}", key);
                let page = self.request(
                    "GET",
                    &path,
                    &[("page_size", "100"), ("start_cursor", &cur)],
                    None,
                )?;
                let arr = page
                    .get("results")
                    .and_then(|r| r.as_array())
                    .cloned()
                    .unwrap_or_default();
                pages.extend(
                    arr.iter()
                        .filter_map(|item| parse_page_item(item, Some(label))),
                );
                has_more = page
                    .get("has_more")
                    .and_then(|x| x.as_bool())
                    .unwrap_or(false);
                cursor = page
                    .get("next_cursor")
                    .and_then(|x| x.as_str())
                    .map(|s| s.to_string());
            }
        }
        Ok(pages)
    }

    pub fn list_pages(&self, parent_id: Option<&str>) -> Result<Vec<PageItem>, ApiError> {
        let mut result = Vec::new();
        let mut cursor: Option<String> = None;
        let mut guard = 0;
        loop {
            guard += 1;
            if guard > 20 {
                break;
            }
            let mut query: Vec<(&str, &str)> = vec![("page_size", "100")];
            if let Some(pid) = parent_id {
                query.push(("parent_id", pid));
            }
            let cur_owned;
            if let Some(c) = &cursor {
                cur_owned = c.clone();
                query.push(("start_cursor", &cur_owned));
            }
            let v = self.request("GET", "/v2/pages", &query, None)?;
            let arr = v
                .get("results")
                .and_then(|r| r.as_array())
                .cloned()
                .unwrap_or_default();
            result.extend(arr.iter().filter_map(|item| parse_page_item(item, None)));
            let has_more = v
                .get("has_more")
                .and_then(|x| x.as_bool())
                .unwrap_or(false);
            if !has_more {
                break;
            }
            cursor = v
                .get("next_cursor")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string());
            if cursor.is_none() {
                break;
            }
        }
        Ok(result)
    }

    pub fn create_page(
        &self,
        parent_page_id: Option<&str>,
        title: &str,
    ) -> Result<PageItem, ApiError> {
        let title_arr = json!([
            {
                "type": "text",
                "text": { "content": title }
            }
        ]);
        let mut body = json!({
            "properties": {
                "title": {
                    "type": "title",
                    "title": title_arr
                }
            }
        });
        if let Some(pid) = parent_page_id {
            body["parent"] = json!({ "page_id": pid });
        }
        let v = self.request("POST", "/v2/pages", &[], Some(&body))?;
        parse_page_item(&v, None)
            .ok_or_else(|| ApiError("创建页面响应缺少 id".to_string()))
    }

    pub fn update_page_title(
        &self,
        page_id: &str,
        title: &str,
    ) -> Result<PageItem, ApiError> {
        let body = json!({
            "properties": {
                "title": {
                    "type": "title",
                    "title": [{ "type": "text", "text": { "content": title } }]
                }
            }
        });
        let path = format!("/v2/pages/{}", percent_encode(page_id));
        let v = self.request("PATCH", &path, &[], Some(&body))?;
        parse_page_item(&v, None)
            .ok_or_else(|| ApiError("更新页面响应缺少 id".to_string()))
    }

    pub fn move_page(&self, page_id: &str, new_parent_id: Option<&str>) -> Result<Value, ApiError> {
        let path = format!("/v2/pages/{}/move", percent_encode(page_id));
        let parent = match new_parent_id {
            Some(pid) => json!({ "page_id": pid }),
            None => json!({ "workspace": true }),
        };
        let body = json!({ "parent": parent });
        self.request("PATCH", &path, &[], Some(&body))
    }

    pub fn page_markdown(&self, page_id: &str) -> Result<(String, String), ApiError> {
        let path = format!("/v2/pages/{}/content/markdown", percent_encode(page_id));
        let v = self.request("GET", &path, &[], None)?;
        let markdown = v
            .get("markdown")
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string();
        let last_edited = v
            .get("last_edited_time")
            .and_then(|m| m.as_str())
            .unwrap_or("")
            .to_string();
        Ok((markdown, last_edited))
    }

    pub fn block_children(&self, block_id: &str) -> Result<Vec<Value>, ApiError> {
        let mut results = Vec::new();
        let mut cursor: Option<String> = None;
        let mut guard = 0;
        loop {
            guard += 1;
            if guard > 50 {
                break;
            }
            let path = format!("/v2/blocks/{}/children", percent_encode(block_id));
            let mut query: Vec<(&str, &str)> = vec![("page_size", "100")];
            let cur_owned;
            if let Some(c) = &cursor {
                cur_owned = c.clone();
                query.push(("start_cursor", &cur_owned));
            }
            let v = self.request("GET", &path, &query, None)?;
            if let Some(arr) = v.get("results").and_then(|r| r.as_array()) {
                results.extend(arr.iter().cloned());
            }
            let has_more = v
                .get("has_more")
                .and_then(|x| x.as_bool())
                .unwrap_or(false);
            if !has_more {
                break;
            }
            cursor = v
                .get("next_cursor")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string());
            if cursor.is_none() {
                break;
            }
        }
        Ok(results)
    }

    pub fn append_block_children(
        &self,
        block_id: &str,
        children: &[Value],
    ) -> Result<Value, ApiError> {
        let path = format!("/v2/blocks/{}/children", percent_encode(block_id));
        let body = json!({ "children": children });
        self.request("PATCH", &path, &[], Some(&body))
    }

    pub fn delete_block(&self, block_id: &str) -> Result<Value, ApiError> {
        let path = format!("/v2/blocks/{}", percent_encode(block_id));
        self.request("DELETE", &path, &[], None)
    }
}

fn extract_error_message(text: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        if let Some(msg) = v.get("message").and_then(|m| m.as_str()) {
            return msg.to_string();
        }
        if let Some(code) = v.get("code").and_then(|c| c.as_str()) {
            let msg = match v.get("error") {
                Some(e) => e
                    .get("message")
                    .and_then(|m| m.as_str())
                    .or_else(|| e.as_str())
                    .unwrap_or(""),
                None => "",
            };
            return format!("{} {}", code, msg).trim().to_string();
        }
        if let Some(err_obj) = v.get("error") {
            if let Some(msg) = err_obj.get("message").and_then(|m| m.as_str()) {
                return msg.to_string();
            }
            if let Some(msg) = err_obj.as_str() {
                return msg.to_string();
            }
        }
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        "请求失败".to_string()
    } else {
        trimmed.chars().take(300).collect()
    }
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        let c = *b as char;
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~') {
            out.push(c);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}


fn parse_retry_after(s: &str) -> Option<Duration> {
    let t = s.trim();
    if let Ok(secs) = t.parse::<f64>() {
        if secs.is_finite() && secs >= 0.0 {
            return Some(Duration::from_secs_f64(secs.min(120.0)));
        }
    }
    None
}

fn backoff_delay(attempt: usize) -> Duration {
    let secs = 1u64 << attempt.min(5);
    Duration::from_secs(secs.min(30))
}

fn jitter_delay() -> Duration {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    Duration::from_millis((nanos % 500) as u64)
}
