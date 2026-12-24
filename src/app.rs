use crate::api::FlowUsApi;
use crate::cache::Cache;
use crate::markdown::{
    display_width, line_plain_text, markdown_to_plain, render_markdown_doc,
    rendered_line_content, strip_render_prefix, BlockKind, LineMeta, C_BLUE, C_FG, C_GRAY,
    C_RED, C_YELLOW,
};
use crate::model::{can_enter, format_time, icon_prefix, icon_rgb, is_folder_like, sort_pages, PageItem};
use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ViewKind {
    Workspace,
    Children,
    Search,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Focus {
    List,
    Preview,
    FullPreview,
}

#[derive(Clone)]
pub struct Level {
    pub kind: ViewKind,
    pub title: String,
    pub parent_id: Option<String>,
    pub items: Vec<PageItem>,
    pub selected: usize,
    pub scroll: usize,
    pub query: Option<String>,
    pub loading: bool,
    pub local_only: bool,
    pub filter_query: Option<String>,
    pub base_items: Option<Vec<PageItem>>,
    pub search_content: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InputPurpose {
    Search,
    Create,
    Find,
    Filter,
    Rename,
    PreviewSearch,
}

pub struct InputState {
    pub text: String,
    pub cursor: usize,
    pub purpose: InputPurpose,
    pub search_content: bool,
    pub find_reverse: bool,
    backup_stack: Vec<Level>,
}

impl InputState {
    fn new(text: String, backup_stack: Vec<Level>, purpose: InputPurpose) -> Self {
        let cursor = text.chars().count();
        InputState {
            text,
            cursor,
            purpose,
            search_content: true,
            find_reverse: false,
            backup_stack,
        }
    }

    fn char_count(&self) -> usize {
        self.text.chars().count()
    }

    fn byte_at(&self, char_idx: usize) -> usize {
        self.text
            .char_indices()
            .nth(char_idx)
            .map(|(i, _)| i)
            .unwrap_or(self.text.len())
    }

    fn chars(&self) -> Vec<char> {
        self.text.chars().collect()
    }

    fn insert_char(&mut self, c: char) {
        let b = self.byte_at(self.cursor);
        self.text.insert(b, c);
        self.cursor += 1;
    }

    fn insert_str(&mut self, s: &str) {
        let b = self.byte_at(self.cursor);
        self.text.insert_str(b, s);
        self.cursor += s.chars().count();
    }

    fn backspace(&mut self) {
        if self.cursor > 0 {
            let a = self.byte_at(self.cursor - 1);
            let b = self.byte_at(self.cursor);
            self.text.replace_range(a..b, "");
            self.cursor -= 1;
        }
    }

    fn delete_at(&mut self) {
        let len = self.char_count();
        if self.cursor < len {
            let a = self.byte_at(self.cursor);
            let b = self.byte_at(self.cursor + 1);
            self.text.replace_range(a..b, "");
        }
    }

    fn delete_to_end(&mut self) {
        let b = self.byte_at(self.cursor);
        self.text.truncate(b);
    }

    fn delete_to_start(&mut self) {
        let b = self.byte_at(self.cursor);
        self.text.replace_range(0..b, "");
        self.cursor = 0;
    }

    fn delete_word_before(&mut self) {
        let chars = self.chars();
        let start = prev_word_start(&chars, self.cursor);
        let a = self.byte_at(start);
        let b = self.byte_at(self.cursor);
        if b > a {
            self.text.replace_range(a..b, "");
            self.cursor = start;
        }
    }

}

fn is_word_char(c: char) -> bool {
    !c.is_whitespace()
}



fn prev_word_start(chars: &[char], cursor: usize) -> usize {
    let mut i = cursor.min(chars.len());
    if i == 0 {
        return 0;
    }
    i -= 1;
    while i > 0 && !is_word_char(chars[i]) {
        i -= 1;
    }
    while i > 0 && is_word_char(chars[i - 1]) {
        i -= 1;
    }
    i
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisualMode {
    Line,
    Char,
}

#[derive(Debug, Clone, Copy)]
pub struct VisualState {
    pub anchor: usize,
    pub cursor: usize,
    pub mode: VisualMode,
    pub anchor_col: usize,
    pub cursor_col: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct VisualSelectState {
    pub anchor: usize,
    pub select: bool,
}

struct EditorContext {
    page_id: String,
    base: String,
    opened: String,
}

#[derive(Clone)]
pub struct PendingEdit {
    pub page_id: String,
    pub base: String,
    pub edited: String,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YankStage {
    Operator,
    TextInner,
    TextAround,
    G,
}

#[derive(Clone, Copy, Debug)]
pub struct YankPending {
    pub stage: YankStage,
    pub op_count: usize,
    pub num: usize,
    pub has_num: bool,
}

impl YankPending {
    pub fn total_count(&self) -> usize {
        let motion = if self.has_num { self.num } else { 1 };
        self.op_count.saturating_mul(motion).max(1)
    }
}

#[derive(Clone)]
pub struct PreviewState {
    pub item: Option<PageItem>,
    pub markdown: String,
    pub last_edited_time: String,
    pub scroll: usize,
    pub loading: bool,
    pub from_cache: bool,
    pub meta_only: bool,
    pub error: Option<String>,
    pub dirty: bool,
    pub rendered: Vec<Line<'static>>,
    pub rendered_width: usize,
    pub view_height: usize,
    pub max_scroll: usize,
    pub visual: Option<VisualState>,
    pub search_query: String,
    pub search_matches: Vec<usize>,
    pub search_index: usize,
    pub headings: Vec<usize>,
    pub cursor: usize,
    pub cursor_col: usize,
    pub meta: Vec<LineMeta>,
    pub logical_plain: Vec<String>,
    pub content_start: usize,
    pub pending_yank: Option<YankPending>,
    pub pending_g: bool,
    pub count_prefix: Option<usize>,
    pub rendered_item_id: Option<String>,
}

impl Default for PreviewState {
    fn default() -> Self {
        PreviewState {
            item: None,
            markdown: String::new(),
            last_edited_time: String::new(),
            scroll: 0,
            loading: false,
            from_cache: false,
            meta_only: false,
            error: None,
            dirty: true,
            rendered: Vec::new(),
            rendered_width: 0,
            view_height: 10,
            max_scroll: 0,
            visual: None,
            search_query: String::new(),
            search_matches: Vec::new(),
            search_index: 0,
            headings: Vec::new(),
            cursor: 0,
            cursor_col: 0,
            meta: Vec::new(),
            logical_plain: Vec::new(),
            content_start: 0,
            pending_yank: None,
            pending_g: false,
            count_prefix: None,
            rendered_item_id: None,
        }
    }
}

#[derive(Debug)]
enum ListCmd {
    Workspace { gen: u64 },
    Children { gen: u64, parent_id: String },
    Search { gen: u64, query: String },
}

#[derive(Debug)]
enum ListMsg {
    Workspace {
        gen: u64,
        res: Result<Vec<PageItem>, String>,
    },
    Children {
        gen: u64,
        parent_id: String,
        res: Result<Vec<PageItem>, String>,
    },
    Search {
        gen: u64,
        query: String,
        res: Result<Vec<PageItem>, String>,
    },
}

#[derive(Debug)]
enum PreviewCmd {
    Load { gen: u64, page_id: String },
}

#[derive(Debug)]
enum PreviewMsg {
    Loaded {
        gen: u64,
        page_id: String,
        res: Result<(String, String), String>,
    },
}

enum SyncMsg {
    Progress(String),
    Done {
        res: Result<crate::sync::SyncReport, String>,
        cache: Cache,
    },
}

#[derive(Clone)]
pub struct WriteTaskState {
    pub label: String,
    pub current: usize,
    pub total: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MergeKind {
    Edit,
    Compare,
}

#[derive(Clone)]
pub struct MergeState {
    pub kind: MergeKind,
    pub page_id: String,
    pub title: String,
    pub base: String,
    pub remote: String,
    pub local: String,
    pub result: String,
    pub remote_time: String,
    pub pane: usize,
    pub scrolls: [usize; 3],
    pub view_height: usize,
    pub current_conflict: usize,
}

#[derive(Clone)]
pub struct TabState {
    pub stack: Vec<Level>,
    pub focus: Focus,
    pub full_from: Focus,
    pub preview: PreviewState,
    pub selected_ids: HashSet<String>,
    pub last_find: Option<String>,
}

impl TabState {
    pub fn label(&self) -> String {
        match self.stack.last() {
            Some(level) => match level.kind {
                ViewKind::Search => format!(
                    "搜索: {}",
                    level.query.as_deref().unwrap_or("").trim()
                ),
                _ => level.title.clone(),
            },
            None => "标签页".to_string(),
        }
    }
}

#[derive(Clone)]
pub enum UndoAction {
    Rename {
        page_id: String,
        old_title: String,
    },
    Move {
        old_parents: Vec<(String, String)>,
    },
}

#[derive(Clone)]
pub struct BackupEntry {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub size: u64,
}

#[derive(Clone)]
pub struct BackupModal {
    pub page_id: String,
    pub title: String,
    pub entries: Vec<BackupEntry>,
    pub selected: usize,
}

#[derive(Clone)]
pub struct RecentModal {
    pub selected: usize,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LinkKind {
    Page,
    Image,
    Attachment,
    External,
}

#[derive(Clone)]
pub struct LinkEntry {
    pub label: String,
    pub url: String,
    pub kind: LinkKind,
}

#[derive(Clone)]
pub struct LinkModal {
    pub links: Vec<LinkEntry>,
    pub selected: usize,
}

#[derive(Clone)]
pub struct OutlineEntry {
    pub line: usize,
    pub title: String,
}

#[derive(Clone)]
pub struct OutlineModal {
    pub entries: Vec<OutlineEntry>,
    pub selected: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CommandAction {
    Create,
    Rename,
    Move,
    Export,
    CopyUrl,
    CopyMarkdown,
    CopyPlain,
    CopyTitle,
    SearchName,
    SearchContent,
    Find,
    Filter,
    PreviewSearch,
    NewTab,
    CloseTab,
    NextTab,
    PrevTab,
    Sync,
    Logs,
    Recent,
    Outline,
    Links,
    Compare,
    Undo,
    Backups,
    Refresh,
    FullPreview,
    Help,
    PreviewFocus,
}

#[derive(Clone, Copy)]
pub struct CommandEntry {
    pub action: CommandAction,
    pub label: &'static str,
    pub keywords: &'static str,
    pub key: &'static str,
}

#[derive(Clone)]
pub struct CommandPalette {
    pub query: String,
    pub selected: usize,
    pub filtered: Vec<CommandEntry>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LogLevel {
    Info,
    Success,
    Warn,
    Error,
}

#[derive(Clone)]
pub struct LogEntry {
    pub at_secs: u64,
    pub level: LogLevel,
    pub message: String,
    key: Option<&'static str>,
}

#[derive(Clone)]
pub struct LogModal {
    pub scroll: usize,
    pub follow: bool,
    pub view_height: usize,
}
#[derive(Clone, Copy, Default)]
pub struct ListMouseArea {
    pub inner: Rect,
    pub scroll: usize,
}

#[derive(Clone, Default)]
pub struct MouseAreas {
    pub parent: Option<ListMouseArea>,
    pub current: Option<ListMouseArea>,
    pub preview: Option<Rect>,
    pub tabbar: Option<Rect>,
    pub tab_rects: Vec<Rect>,
    pub preview_links: Vec<(Rect, LinkEntry)>,
}

impl MergeState {
    pub fn pane_text(&self, pane: usize) -> &str {
        match pane {
            0 => &self.remote,
            1 => &self.result,
            _ => &self.local,
        }
    }

    pub fn pane_line_count(&self, pane: usize) -> usize {
        crate::merge::split_lines(self.pane_text(pane)).len().max(1)
    }
}

enum WriteMsg {
    Progress {
        label: String,
        current: usize,
        total: usize,
    },
    Done(WriteOutcome),
}

enum WriteOutcome {
    Created {
        res: Result<crate::create::CreateResult, String>,
        cache: Cache,
    },
    Renamed {
        page_id: String,
        old_title: String,
        res: Result<PageItem, String>,
    },
    Moved {
        dest_title: String,
        moved: usize,
        skipped: usize,
        errors: Vec<String>,
        moved_ids: Vec<String>,
        old_parents: Vec<(String, String)>,
        cache: Cache,
    },
    Edited {
        page_id: String,
        res: Result<crate::edit::EditResult, String>,
    },
    EditConflict {
        page_id: String,
        base: String,
        local: String,
        remote: String,
    },
    MergeFetched {
        page_id: String,
        title: String,
        kind: MergeKind,
        base: String,
        local: String,
        res: Result<(String, String), String>,
    },
    UndoRenameDone {
        page_id: String,
        title: String,
        res: Result<PageItem, String>,
    },
    UndoMoveDone {
        moved: usize,
        errors: Vec<String>,
        cache: Cache,
    },
    AttachmentDownloaded {
        label: String,
        url: String,
        res: Result<String, String>,
    },
}

pub struct App {
    pub stack: Vec<Level>,
    pub focus: Focus,
    pub full_from: Focus,
    pub input: Option<InputState>,
    pub preview: PreviewState,
    pub status: String,
    pub status_is_error: bool,
    pub show_help: bool,
    pub pending_prefix: Option<char>,
    pub selected_ids: HashSet<String>,
    pub cut_ids: HashSet<String>,
    pub layout_ratio: (u16, u16, u16),
    pub guide: crate::config::GuideConfig,
    pub preview_copy_raw: bool,
    pub show_spot: bool,
    pub list_view_height: usize,
    pub spinner_frame: usize,
    pub should_quit: bool,

    api: Arc<FlowUsApi>,
    cache: Cache,
    cache_dirty: bool,
    last_save: Instant,
    start: Instant,
    list_gen: u64,
    preview_gen: u64,
    list_tx: Sender<ListCmd>,
    list_rx: Receiver<ListMsg>,
    preview_tx: Sender<PreviewCmd>,
    preview_rx: Receiver<PreviewMsg>,
    search_due: Option<Instant>,
    last_remote_query: Option<String>,
    editor_request: Option<(String, String)>,
    editor_context: Option<EditorContext>,
    pub pending_edit: Option<PendingEdit>,
    sync_running: bool,
    pub visual_select: Option<VisualSelectState>,
    rename_original: Option<String>,
    last_find: Option<String>,
    sync_tx: Sender<SyncMsg>,
    sync_rx: Receiver<SyncMsg>,
    pub write_task: Option<WriteTaskState>,
    write_tx: Sender<WriteMsg>,
    write_rx: Receiver<WriteMsg>,
    pub merge: Option<MergeState>,
    pub backup_modal: Option<BackupModal>,
    pub logs: Vec<LogEntry>,
    pub log_modal: Option<LogModal>,
    pub tabs: Vec<TabState>,
    pub active_tab: usize,
    pub pick_on_enter: bool,
    pub esc_exits: bool,
    pub picked: bool,
    pub mouse: MouseAreas,
    last_click: Option<(u16, u16, Instant)>,
    pub recent: Vec<crate::cache::RecentEntry>,
    pub recent_modal: Option<RecentModal>,
    pub link_modal: Option<LinkModal>,
    pub outline_modal: Option<OutlineModal>,
    pub command_palette: Option<CommandPalette>,
    recent_dirty: bool,
    last_recent_save: Instant,
    undo_stack: Vec<UndoAction>,
}

fn push_preview_meta(
    out: &mut Vec<Line<'static>>,
    label: &str,
    value: &str,
    value_style: Style,
    width: usize,
) {
    const LABEL_W: usize = 10;
    let label_style = Style::default().fg(C_GRAY);
    let label_w = display_width(label);
    let padded = format!("{}{}", label, " ".repeat(LABEL_W.saturating_sub(label_w)));
    let max_val = width.saturating_sub(LABEL_W).max(4);
    if width <= LABEL_W + 4 {
        let clipped = crate::markdown::truncate_to_width(
            value,
            width.saturating_sub(label_w + 2).max(2),
        );
        out.push(Line::from(vec![
            Span::styled(format!("{}: ", label), label_style),
            Span::styled(clipped, value_style),
        ]));
        return;
    }
    let chars: Vec<char> = value.chars().collect();
    if chars.is_empty() {
        out.push(Line::from(vec![
            Span::styled(padded, label_style),
            Span::styled("-".to_string(), value_style),
        ]));
        return;
    }
    let mut start = 0usize;
    let mut first = true;
    while start < chars.len() {
        let mut w = 0usize;
        let mut end = start;
        while end < chars.len() {
            let cw = unicode_width::UnicodeWidthChar::width(chars[end]).unwrap_or(0);
            if w + cw > max_val && end > start {
                break;
            }
            w += cw;
            end += 1;
        }
        let seg: String = chars[start..end].iter().collect();
        let mut spans = Vec::new();
        if first {
            spans.push(Span::styled(padded.clone(), label_style));
            first = false;
        } else {
            spans.push(Span::raw(" ".repeat(LABEL_W)));
        }
        spans.push(Span::styled(seg, value_style));
        out.push(Line::from(spans));
        start = end;
    }
}

fn pad_meta_other(lines_len: usize, meta: &mut Vec<LineMeta>) {
    while meta.len() < lines_len {
        meta.push(LineMeta::other());
    }
}

fn append_plain_lines(
    new_lines: Vec<Line<'static>>,
    lines: &mut Vec<Line<'static>>,
    meta: &mut Vec<LineMeta>,
    logical_plain: &mut Vec<String>,
    kind: BlockKind,
) {
    for line in new_lines {
        let plain = strip_render_prefix(&line_plain_text(&line));
        let id = logical_plain.len();
        logical_plain.push(plain);
        lines.push(line);
        meta.push(LineMeta {
            source_line: None,
            logical_line: Some(id),
            kind,
        });
    }
}

fn word_range_in_line(content: &str, col: usize, around: bool) -> Option<(usize, usize)> {
    let chars: Vec<char> = content.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let col = col.min(chars.len() - 1);
    let class = |c: char| -> u8 {
        if c.is_whitespace() {
            0
        } else if c.is_alphanumeric() || c == '_' || !c.is_ascii() {
            1
        } else {
            2
        }
    };
    let cls = class(chars[col]);
    let mut start = col;
    while start > 0 && class(chars[start - 1]) == cls {
        start -= 1;
    }
    let mut end = col;
    while end + 1 < chars.len() && class(chars[end + 1]) == cls {
        end += 1;
    }
    if around {
        let mut e = end;
        while e + 1 < chars.len() && chars[e + 1].is_whitespace() {
            e += 1;
        }
        if e > end {
            end = e;
        } else {
            let mut s = start;
            while s > 0 && chars[s - 1].is_whitespace() {
                s -= 1;
            }
            start = s;
        }
    }
    Some((start, end))
}

fn source_line_indent(line: &str) -> usize {
    let mut n = 0usize;
    for c in line.chars() {
        match c {
            ' ' => n += 1,
            '\t' => n += 4,
            _ => break,
        }
    }
    n
}

fn source_list_marker_indent(line: &str) -> Option<usize> {
    let indent = source_line_indent(line);
    let t = line.trim_start();
    if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") {
        return Some(indent);
    }
    let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && t[digits..].starts_with(". ") {
        return Some(indent);
    }
    None
}

fn source_heading_level(line: &str) -> Option<usize> {
    let t = line.trim_start();
    let hashes = t.chars().take_while(|c| *c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = &t[hashes..];
    if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
        Some(hashes)
    } else {
        None
    }
}

fn source_paragraph_range(
    lines: &[&str],
    cur: usize,
    include_blank: bool,
) -> Option<(usize, usize)> {
    let n = lines.len();
    if n == 0 {
        return None;
    }
    let cur = cur.min(n - 1);
    let blank = |i: usize| lines[i].trim().is_empty();
    let mut seed = cur;
    if blank(seed) {
        if let Some(j) = (seed + 1..n).find(|&j| !blank(j)) {
            seed = j;
        } else if let Some(j) = (0..seed).rev().find(|&j| !blank(j)) {
            seed = j;
        } else {
            return Some((cur, cur));
        }
    }
    let mut lo = seed;
    while lo > 0 && !blank(lo - 1) {
        lo -= 1;
    }
    let mut hi = seed;
    while hi + 1 < n && !blank(hi + 1) {
        hi += 1;
    }
    if include_blank && hi + 1 < n && blank(hi + 1) {
        hi += 1;
    }
    Some((lo, hi))
}

fn source_code_block_range(lines: &[&str], cur: usize) -> Option<(usize, usize)> {
    let mut in_code = false;
    let mut start = 0usize;
    for (i, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with("```") {
            if !in_code {
                in_code = true;
                start = i;
            } else {
                if cur >= start && cur <= i {
                    return Some((start, i));
                }
                in_code = false;
            }
        }
    }
    None
}

fn source_heading_section_range(
    lines: &[&str],
    cur: usize,
    include_heading: bool,
) -> Option<(usize, usize)> {
    let n = lines.len();
    if n == 0 {
        return None;
    }
    let cur = cur.min(n - 1);
    let mut head: Option<(usize, usize)> = None;
    for i in 0..=cur {
        if let Some(level) = source_heading_level(lines[i]) {
            head = Some((i, level));
        }
    }
    let (heading_idx, level) = head?;
    let mut end = n - 1;
    for j in heading_idx + 1..n {
        if let Some(l) = source_heading_level(lines[j]) {
            if l <= level {
                end = j - 1;
                break;
            }
        }
    }
    let start = if include_heading {
        heading_idx
    } else {
        heading_idx + 1
    };
    if start > end {
        return None;
    }
    Some((start, end))
}

fn source_list_item_range(lines: &[&str], cur: usize, around: bool) -> Option<(usize, usize)> {
    let n = lines.len();
    if n == 0 || cur >= n {
        return None;
    }
    let (item_start, item_indent) = if let Some(ind) = source_list_marker_indent(lines[cur]) {
        (cur, ind)
    } else {
        let cur_indent = source_line_indent(lines[cur]);
        if cur_indent == 0 {
            return None;
        }
        let mut found = None;
        for i in (0..cur).rev() {
            if lines[i].trim().is_empty() {
                break;
            }
            if let Some(ind) = source_list_marker_indent(lines[i]) {
                if ind < cur_indent {
                    found = Some((i, ind));
                    break;
                }
            }
        }
        found?
    };
    let mut end = item_start;
    for j in item_start + 1..n {
        let l = lines[j];
        if l.trim().is_empty() {
            break;
        }
        if let Some(ind) = source_list_marker_indent(l) {
            if ind <= item_indent {
                break;
            }
            end = j;
            continue;
        }
        if source_line_indent(l) <= item_indent {
            break;
        }
        end = j;
    }
    if around {
        Some((item_start, end))
    } else {
        let mut inner_end = item_start;
        for j in item_start + 1..=end {
            if let Some(ind) = source_list_marker_indent(lines[j]) {
                if ind > item_indent {
                    break;
                }
            }
            inner_end = j;
        }
        Some((item_start, inner_end))
    }
}

impl App {
    pub fn new(api: Arc<FlowUsApi>) -> Self {
        let cache = Cache::load();
        let cached_recent = cache.local_search("");

        let (list_tx, list_cmd_rx) = mpsc::channel::<ListCmd>();
        let (list_evt_tx, list_rx) = mpsc::channel::<ListMsg>();
        let api_list = Arc::clone(&api);
        thread::spawn(move || {
            while let Ok(cmd) = list_cmd_rx.recv() {
                let msg = match cmd {
                    ListCmd::Workspace { gen } => ListMsg::Workspace {
                        gen,
                        res: api_list.workspace_pages().map_err(|e| e.to_string()),
                    },
                    ListCmd::Children { gen, parent_id } => ListMsg::Children {
                        gen,
                        parent_id: parent_id.clone(),
                        res: api_list
                            .list_pages(Some(&parent_id))
                            .map_err(|e| e.to_string()),
                    },
                    ListCmd::Search { gen, query } => ListMsg::Search {
                        gen,
                        query: query.clone(),
                        res: api_list.search(&query).map_err(|e| e.to_string()),
                    },
                };
                if list_evt_tx.send(msg).is_err() {
                    break;
                }
            }
        });

        let (preview_tx, preview_cmd_rx) = mpsc::channel::<PreviewCmd>();
        let (preview_evt_tx, preview_rx) = mpsc::channel::<PreviewMsg>();
        let api_preview = Arc::clone(&api);
        thread::spawn(move || {
            while let Ok(cmd) = preview_cmd_rx.recv() {
                let PreviewCmd::Load { gen, page_id } = cmd;
                let res = api_preview
                    .page_markdown(&page_id)
                    .map_err(|e| e.to_string());
                if preview_evt_tx
                    .send(PreviewMsg::Loaded {
                        gen,
                        page_id,
                        res,
                    })
                    .is_err()
                {
                    break;
                }
            }
        });

        let (sync_tx, sync_rx) = mpsc::channel::<SyncMsg>();
        let (write_tx, write_rx) = mpsc::channel::<WriteMsg>();
        let cache_count = cache.count();
        let has_cache = cache_count > 0;
        let initial_items = if has_cache {
            cache.root_pages()
        } else {
            cached_recent
        };
        let initial = Level {
            kind: ViewKind::Workspace,
            title: if has_cache {
                "顶层页面".to_string()
            } else {
                "空间目录".to_string()
            },
            parent_id: None,
            items: initial_items,
            selected: 0,
            scroll: 0,
            query: None,
            loading: !has_cache,
            local_only: true,
            filter_query: None,
            base_items: None,
            search_content: true,
        };
        let initial_status = if has_cache {
            format!("已加载缓存 {} 篇 · s 搜索名称 · S 搜索内容 · w 同步缓存", cache_count)
        } else {
            "加载空间目录…".to_string()
        };

        let mut app = App {
            stack: vec![initial],
            focus: Focus::List,
            full_from: Focus::List,
            input: None,
            preview: PreviewState::default(),
            status: initial_status,
            status_is_error: false,
            show_help: false,
            pending_prefix: None,
            selected_ids: HashSet::new(),
            cut_ids: HashSet::new(),
            layout_ratio: crate::config::resolve_layout_ratio(&crate::config::load_config()),
            guide: crate::config::resolve_guide(&crate::config::load_config()),
            preview_copy_raw: crate::config::resolve_preview_copy_raw(&crate::config::load_config()),
            show_spot: false,
            list_view_height: 20,
            spinner_frame: 0,
            should_quit: false,
            api,
            cache,
            cache_dirty: false,
            last_save: Instant::now(),
            start: Instant::now(),
            list_gen: 1,
            preview_gen: 0,
            list_tx,
            list_rx,
            preview_tx,
            preview_rx,
            search_due: None,
            last_remote_query: None,
            editor_request: None,
            editor_context: None,
            pending_edit: None,
            sync_running: false,
            visual_select: None,
            rename_original: None,
            last_find: None,
            sync_tx,
            sync_rx,
            write_task: None,
            write_tx,
            write_rx,
            merge: None,
            backup_modal: None,
            logs: Vec::new(),
            log_modal: None,
            tabs: Vec::new(),
            active_tab: 0,
            pick_on_enter: false,
            esc_exits: false,
            picked: false,
            mouse: MouseAreas::default(),
            last_click: None,
            recent: crate::cache::load_recent(),
            recent_modal: None,
            link_modal: None,
            outline_modal: None,
            command_palette: None,
            recent_dirty: false,
            last_recent_save: Instant::now(),
            undo_stack: Vec::new(),
        };
        if !has_cache {
            let _ = app.list_tx.send(ListCmd::Workspace { gen: 1 });
        }
        let cache_total = app.cache.count();
        let md_total = app.cache.markdown.len();
        app.push_log(
            LogLevel::Info,
            format!("启动 FlowUs TUI，已加载缓存 {} 篇（正文 {} 篇）", cache_total, md_total),
        );
        app.on_selection_changed(true);
        let snap = app.snapshot_current();
        app.tabs.push(snap);
        app
    }

    pub fn cache(&self) -> &Cache {
        &self.cache
    }

    pub fn current_level(&self) -> Option<&Level> {
        self.stack.last()
    }

    pub fn current_item(&self) -> Option<&PageItem> {
        let level = self.stack.last()?;
        level.items.get(level.selected)
    }

    pub fn current_title(&self) -> String {
        match self.stack.last() {
            Some(level) => match level.kind {
                ViewKind::Search => format!(
                    "搜索: {}",
                    level.query.as_deref().unwrap_or("").trim()
                ),
                _ => level.title.clone(),
            },
            None => "FlowUs".to_string(),
        }
    }

    pub fn is_loading(&self) -> bool {
        self.sync_running
            || self.write_task.is_some()
            || self.stack.last().map(|l| l.loading).unwrap_or(false)
            || self.preview.loading
    }

    fn write_busy_error(&mut self) -> bool {
        if let Some(task) = &self.write_task {
            let label = task.label.clone();
            self.set_error(format!("已有写操作进行中: {}（请等待右下角进度条完成）", label));
            true
        } else {
            false
        }
    }

    pub fn spinner_char(&self) -> &'static str {
        const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        FRAMES[self.spinner_frame % FRAMES.len()]
    }

    fn set_status(&mut self, msg: impl Into<String>) {
        self.status = msg.into();
        self.status_is_error = false;
    }

    fn set_error(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        self.push_log(LogLevel::Error, msg.clone());
        self.status = msg;
        self.status_is_error = true;
    }

    fn push_log(&mut self, level: LogLevel, msg: impl Into<String>) {
        self.push_log_keyed(None, level, msg);
    }

    fn push_log_keyed(
        &mut self,
        key: Option<&'static str>,
        level: LogLevel,
        msg: impl Into<String>,
    ) {
        let at_secs = self.start.elapsed().as_secs();
        let message = msg.into();
        if let Some(k) = key {
            if let Some(last) = self.logs.last_mut() {
                if last.key == Some(k) {
                    last.at_secs = at_secs;
                    last.level = level;
                    last.message = message;
                    return;
                }
            }
        }
        if self.logs.len() >= 1000 {
            self.logs.remove(0);
        }
        self.logs.push(LogEntry {
            at_secs,
            level,
            message,
            key,
        });
    }

    fn update_log(&mut self, key: &'static str, level: LogLevel, msg: impl Into<String>) {
        self.push_log_keyed(Some(key), level, msg);
    }

    fn open_log_modal(&mut self) {
        self.log_modal = Some(LogModal {
            scroll: 0,
            follow: true,
            view_height: 10,
        });
        self.set_status("异步日志: j/k 滚动 · PgUp/PgDn 翻页 · G 最新 · c 清空 · L/Esc 关闭");
    }

    fn scroll_log_by(&mut self, delta: i32) {
        let total = self.logs.len();
        if let Some(m) = &mut self.log_modal {
            let max = total.saturating_sub(m.view_height.max(1)) as i32;
            let cur = if m.follow {
                max
            } else {
                (m.scroll as i32).min(max)
            };
            let next = (cur + delta).clamp(0, max.max(0)) as usize;
            m.scroll = next;
            m.follow = next as i32 >= max;
        }
    }

    fn handle_log_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let page = self
            .log_modal
            .as_ref()
            .map(|m| m.view_height.max(1) as i32)
            .unwrap_or(10);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('L') => {
                self.log_modal = None;
                self.set_status("关闭异步日志");
            }
            KeyCode::Char('c') if ctrl => {
                self.log_modal = None;
                self.set_status("关闭异步日志");
            }
            KeyCode::Char('c') => {
                self.logs.clear();
                if let Some(m) = &mut self.log_modal {
                    m.scroll = 0;
                    m.follow = true;
                }
                self.set_status("已清空异步日志");
            }
            KeyCode::Char('j') | KeyCode::Down => self.scroll_log_by(1),
            KeyCode::Char('k') | KeyCode::Up => self.scroll_log_by(-1),
            KeyCode::Char('d') if ctrl => self.scroll_log_by((page / 2).max(1)),
            KeyCode::Char('u') if ctrl => self.scroll_log_by(-((page / 2).max(1))),
            KeyCode::Char('f') if ctrl => self.scroll_log_by(page),
            KeyCode::Char('b') if ctrl => self.scroll_log_by(-page),
            KeyCode::Char(' ') | KeyCode::PageDown => self.scroll_log_by(page),
            KeyCode::Char('b') | KeyCode::PageUp => self.scroll_log_by(-page),
            KeyCode::Char('g') | KeyCode::Home => {
                if let Some(m) = &mut self.log_modal {
                    m.scroll = 0;
                    m.follow = false;
                }
            }
            KeyCode::Char('G') | KeyCode::End => {
                if let Some(m) = &mut self.log_modal {
                    m.follow = true;
                }
            }
            _ => {}
        }
    }

    fn on_selection_changed(&mut self, allow_fetch: bool) {
        let item = self.current_item().cloned();
        if let Some(it) = &item {
            self.record_recent(it);
        }
        let Some(item) = item else {
            self.preview_gen += 1;
            self.preview = PreviewState::default();
            return;
        };
        let same = self
            .preview
            .item
            .as_ref()
            .map(|p| p.id == item.id && p.title == item.title && p.last_edited_time == item.last_edited_time)
            .unwrap_or(false);
        if same && self.preview.error.is_none() {
            return;
        }

        self.preview_gen += 1;
        let gen = self.preview_gen;
        let mut p = PreviewState {
            item: Some(item.clone()),
            dirty: true,
            ..Default::default()
        };

        if item.page_type == "folder" {
            p.meta_only = true;
            self.preview = p;
            return;
        }

        let cached = self.cache.markdown.get(&item.id).cloned();
        if let Some(doc) = cached {
            p.markdown = doc.markdown.clone();
            p.last_edited_time = doc.last_edited_time.clone();
            p.from_cache = true;
            self.preview = p;

            let cache_fresh = !item.last_edited_time.is_empty()
                && doc.last_edited_time == item.last_edited_time;
            if allow_fetch && !cache_fresh {
                self.preview.loading = true;
                self.preview.dirty = true;
                let _ = self.preview_tx.send(PreviewCmd::Load {
                    gen,
                    page_id: item.id.clone(),
                });
            }
        } else {
            self.preview = p;
            if allow_fetch {
                self.preview.loading = true;
                self.preview.dirty = true;
                let _ = self.preview_tx.send(PreviewCmd::Load {
                    gen,
                    page_id: item.id.clone(),
                });
            }
        }
    }

    fn force_refresh_preview(&mut self) {
        let Some(item) = self.current_item().cloned() else {
            return;
        };
        if item.page_type == "folder" {
            self.set_status("文件夹没有 Markdown 预览，按 Enter 进入目录");
            return;
        }
        self.preview_gen += 1;
        let gen = self.preview_gen;
        let mut p = PreviewState {
            item: Some(item.clone()),
            dirty: true,
            ..Default::default()
        };
        if let Some(doc) = self.cache.markdown.get(&item.id).cloned() {
            p.markdown = doc.markdown;
            p.last_edited_time = doc.last_edited_time;
            p.from_cache = true;
        }
        p.loading = true;
        self.preview = p;
        let _ = self.preview_tx.send(PreviewCmd::Load {
            gen,
            page_id: item.id,
        });
        self.set_status(format!("刷新预览: {}", item.title));
    }

    fn refresh_list(&mut self) {
        let Some(level) = self.stack.last().cloned() else {
            return;
        };
        match level.kind {
            ViewKind::Workspace => {
                self.list_gen += 1;
                let gen = self.list_gen;
                if let Some(l) = self.stack.last_mut() {
                    l.loading = true;
                }
                let _ = self.list_tx.send(ListCmd::Workspace { gen });
                self.set_status("刷新空间目录…");
            }
            ViewKind::Children => {
                if let Some(parent) = level.parent_id.clone() {
                    self.list_gen += 1;
                    let gen = self.list_gen;
                    if let Some(l) = self.stack.last_mut() {
                        l.loading = true;
                    }
                    let _ = self.list_tx.send(ListCmd::Children { gen, parent_id: parent });
                    self.set_status("刷新子目录…");
                }
            }
            ViewKind::Search => {
                self.trigger_remote_search(true);
            }
        }
    }

    fn move_selection(&mut self, delta: i32) {
        let changed = {
            let Some(level) = self.stack.last_mut() else {
                return;
            };
            if level.items.is_empty() {
                false
            } else {
                let len = level.items.len() as i32;
                let cur = level.selected as i32;
                let next = (cur + delta).clamp(0, len - 1);
                if next != cur {
                    level.selected = next as usize;
                    true
                } else {
                    false
                }
            }
        };
        if changed {
            self.on_selection_changed(true);
        }
    }

    fn select_index(&mut self, idx: usize) {
        let changed = {
            let Some(level) = self.stack.last_mut() else {
                return;
            };
            if level.items.is_empty() {
                false
            } else {
                let next = idx.min(level.items.len() - 1);
                let changed = next != level.selected;
                level.selected = next;
                changed
            }
        };
        if changed {
            self.on_selection_changed(true);
        }
    }

    fn enter_folder(&mut self, parent: PageItem) {
        self.list_gen += 1;
        let gen = self.list_gen;
        let cached_children = self.cache.children_of(&parent.id);
        let has_cached = !cached_children.is_empty();
        self.stack.push(Level {
            kind: ViewKind::Children,
            title: parent.title.clone(),
            parent_id: Some(parent.id.clone()),
            items: cached_children,
            selected: 0,
            scroll: 0,
            query: None,
            loading: !has_cached,
            local_only: has_cached,
            filter_query: None,
            base_items: None,
            search_content: true,
        });
        let _ = self.list_tx.send(ListCmd::Children {
            gen,
            parent_id: parent.id.clone(),
        });
        let c = self
            .stack
            .last()
            .map(|l| l.items.len())
            .unwrap_or(0);
        if has_cached {
            self.set_status(format!("进入目录: {}（缓存 {} 项，后台刷新中）", parent.title, c));
        } else {
            self.set_status(format!("进入目录: {}", parent.title));
        }
        self.on_selection_changed(true);
    }

    fn go_back_level(&mut self) {
        if self.stack.len() > 1 {
            self.stack.pop();
            self.list_gen += 1;
            self.search_due = None;
            self.last_remote_query = None;
            self.focus = Focus::List;
            self.set_status("返回上一级");
            self.on_selection_changed(true);
        }
    }

    fn begin_search(&mut self, content: bool) {
        if self.input.is_some() {
            return;
        }
        let prefill = self
            .current_level()
            .filter(|l| l.kind == ViewKind::Search)
            .and_then(|l| l.query.clone())
            .unwrap_or_default();
        let mut st = InputState::new(prefill, self.stack.clone(), InputPurpose::Search);
        st.search_content = content;
        self.input = Some(st);
        self.focus = Focus::List;
        self.set_status(if content {
            "搜索内容（标题 + 已缓存 Markdown 全文）· Enter 定位 · Ctrl+o 在线搜索"
        } else {
            "搜索名称（页面标题）· Enter 定位 · Ctrl+o 在线搜索"
        });
        self.refresh_input_filter();
    }

    fn begin_find(&mut self, reverse: bool) {
        if self.input.is_some() {
            return;
        }
        let mut st = InputState::new(String::new(), self.stack.clone(), InputPurpose::Find);
        st.find_reverse = reverse;
        st.search_content = false;
        self.input = Some(st);
        self.focus = Focus::List;
        self.set_status(if reverse {
            "向下查找（当前目录及子目录，输入即时定位）· Enter 确认 · Esc 取消"
        } else {
            "查找（当前目录及子目录，输入即时定位）· Enter 确认 · Esc 取消"
        });
    }

    fn begin_filter(&mut self) {
        if self.input.is_some() {
            return;
        }
        self.input = Some(InputState::new(String::new(), self.stack.clone(), InputPurpose::Filter));
        self.focus = Focus::List;
        self.set_status("过滤当前列表 · 输入关键词 · Esc 取消");
    }

    fn begin_preview_search(&mut self) {
        if self.input.is_some() {
            return;
        }
        if self.preview.item.is_none() {
            self.set_error("当前没有可搜索的预览内容");
            return;
        }
        self.preview.search_query.clear();
        self.preview.search_matches.clear();
        self.preview.search_index = 0;
        self.input = Some(InputState::new(
            String::new(),
            self.stack.clone(),
            InputPurpose::PreviewSearch,
        ));
        self.set_status("页内搜索：输入关键词 · Enter 确认 · Esc 取消");
    }

    fn refresh_preview_indexes(&mut self) {
        let q = self.preview.search_query.trim().to_lowercase();
        let mut headings = Vec::new();
        let mut matches = Vec::new();
        for (idx, line) in self.preview.rendered.iter().enumerate() {
            let plain = line_plain_text(line);
            if plain.starts_with("▌ ") {
                headings.push(idx);
            }
            if !q.is_empty() && plain.to_lowercase().contains(&q) {
                matches.push(idx);
            }
        }
        self.preview.headings = headings;
        self.preview.search_matches = matches;
        if self.preview.search_matches.is_empty() {
            self.preview.search_index = 0;
        } else if self.preview.search_index >= self.preview.search_matches.len() {
            self.preview.search_index = 0;
        }
    }

    fn scroll_preview_to_line(&mut self, line: usize) {
        let height = self.preview.view_height.max(1);
        let target = line.saturating_sub(height / 3);
        self.preview.scroll = target.min(self.preview.max_scroll.max(target));
        if !self.preview.rendered.is_empty() {
            let start = self.preview.content_start.min(self.preview.rendered.len() - 1);
            self.preview.cursor = line
                .min(self.preview.rendered.len() - 1)
                .max(start);
        }
    }

    fn apply_preview_search_live(&mut self) {
        let Some(text) = self.input.as_ref().map(|i| i.text.clone()) else {
            return;
        };
        let q = text.trim().to_string();
        self.preview.search_query = q.clone();
        self.refresh_preview_indexes();
        let n = self.preview.search_matches.len();
        if q.is_empty() {
            self.preview.search_index = 0;
            self.set_status("页内搜索：输入关键词");
        } else if n == 0 {
            self.set_error(format!("页内无匹配: {}", q));
        } else {
            self.preview.search_index = 0;
            let line = self.preview.search_matches[0];
            self.scroll_preview_to_line(line);
            self.set_status(format!(
                "页内匹配 {} 行（第 1/{} 行）· n/N 跳转",
                n, n
            ));
        }
    }

    fn preview_next_match(&mut self, reverse: bool) {
        if self.preview.search_query.trim().is_empty() {
            self.set_status("没有页内搜索（按 / 在预览区搜索）");
            return;
        }
        if self.preview.search_matches.is_empty() {
            self.set_error(format!(
                "页内无匹配: {}",
                self.preview.search_query.trim()
            ));
            return;
        }
        let n = self.preview.search_matches.len();
        let cur = self.preview.search_index.min(n - 1);
        let next = if reverse {
            (cur + n - 1) % n
        } else {
            (cur + 1) % n
        };
        self.preview.search_index = next;
        let line = self.preview.search_matches[next];
        self.scroll_preview_to_line(line);
        self.set_status(format!("页内匹配 {}/{} 行 · n/N 跳转", next + 1, n));
    }

    fn jump_preview_heading(&mut self, forward: bool) {
        if self.preview.headings.is_empty() {
            self.set_status("当前预览没有标题");
            return;
        }
        let cur = self.preview.scroll;
        let target = if forward {
            self.preview
                .headings
                .iter()
                .copied()
                .find(|&line| line > cur)
        } else {
            self.preview
                .headings
                .iter()
                .rev()
                .copied()
                .find(|&line| line < cur)
        };
        match target {
            Some(line) => {
                self.preview.scroll = line;
                let plain = self
                    .preview
                    .rendered
                    .get(line)
                    .map(line_plain_text)
                    .unwrap_or_default();
                let title = plain.trim_start_matches("▌ ").trim().to_string();
                let short: String = title.chars().take(40).collect();
                self.set_status(if forward {
                    format!("下一个标题: {}", short)
                } else {
                    format!("上一个标题: {}", short)
                });
            }
            None => {
                if forward {
                    self.set_error("已是最后一个标题");
                } else {
                    self.set_error("已是第一个标题");
                }
            }
        }
    }

    fn begin_rename(&mut self) {
        if self.input.is_some() {
            return;
        }
        if self.write_busy_error() {
            return;
        }
        if self.sync_running {
            self.set_error("正在同步缓存，请等待同步完成后再重命名");
            return;
        }
        let Some(item) = self.current_item().cloned() else {
            self.set_error("没有选中的条目");
            return;
        };
        self.rename_original = Some(item.title.clone());
        let mut st = InputState::new(item.title.clone(), self.stack.clone(), InputPurpose::Rename);
        st.cursor = st.text.chars().count();
        self.input = Some(st);
        self.focus = Focus::List;
        self.set_status("重命名：修改标题后 Enter 确认 · Esc 取消");
    }

    fn on_input_text_changed(&mut self) {
        let purpose = self.input.as_ref().map(|i| i.purpose);
        match purpose {
            Some(InputPurpose::Search) => self.refresh_input_filter(),
            Some(InputPurpose::Find) => self.apply_find_live(),
            Some(InputPurpose::Filter) => self.apply_filter_live(),
            Some(InputPurpose::PreviewSearch) => self.apply_preview_search_live(),
            _ => {}
        }
    }

    fn apply_find_live(&mut self) {
        let Some((text, backup, reverse)) = self
            .input
            .as_ref()
            .map(|i| (i.text.clone(), i.backup_stack.clone(), i.find_reverse))
        else {
            return;
        };
        let q = text.trim().to_lowercase();
        let mut new_stack = backup.clone();
        if q.is_empty() {
            self.stack = new_stack;
            self.set_status("查找：输入关键词");
            self.preview.dirty = true;
            self.on_selection_changed(true);
            return;
        }
        let scope_parent: Option<String> = match new_stack.last() {
            Some(level) => match level.kind {
                ViewKind::Children => level.parent_id.clone(),
                ViewKind::Workspace => None,
                ViewKind::Search => None,
            },
            None => None,
        };
        let mut matches: Vec<PageItem> = self
            .cache
            .local_search_scoped(&text, false)
            .into_iter()
            .filter(|p| match &scope_parent {
                Some(scope) => self.page_in_subtree(&p.id, scope),
                None => true,
            })
            .collect();
        if matches.is_empty() {
            self.stack = new_stack;
            self.set_error(format!("无匹配: {}", text));
            self.preview.dirty = true;
            self.on_selection_changed(false);
            return;
        }
        if reverse {
            matches.reverse();
        }
        let count = matches.len();
        new_stack.push(Level {
            kind: ViewKind::Search,
            title: "查找".to_string(),
            parent_id: None,
            items: matches,
            selected: 0,
            scroll: 0,
            query: Some(text.clone()),
            loading: false,
            local_only: true,
            filter_query: None,
            base_items: None,
            search_content: false,
        });
        self.stack = new_stack;
        self.list_gen += 1;
        self.last_remote_query = None;
        self.search_due = None;
        self.set_status(format!("查找匹配 {} 条（当前目录及子目录）", count));
        self.preview.dirty = true;
        self.on_selection_changed(false);
    }

    fn page_in_subtree(&self, page_id: &str, root_id: &str) -> bool {
        let mut cur = Some(page_id.to_string());
        let mut seen: HashSet<String> = HashSet::new();
        while let Some(id) = cur {
            if id == root_id {
                return true;
            }
            if !seen.insert(id.clone()) {
                break;
            }
            cur = self
                .cache
                .pages
                .get(&id)
                .map(|p| p.parent_id.clone())
                .filter(|pid| !pid.is_empty());
        }
        false
    }

    fn apply_filter_live(&mut self) {
        let Some((text, backup)) = self
            .input
            .as_ref()
            .map(|i| (i.text.clone(), i.backup_stack.clone()))
        else {
            return;
        };
        let q = text.trim().to_lowercase();
        let mut new_stack = backup;
        if let Some(level) = new_stack.last_mut() {
            if q.is_empty() {
                level.filter_query = None;
                level.base_items = None;
            } else {
                let base = level
                    .base_items
                    .clone()
                    .unwrap_or_else(|| level.items.clone());
                let filtered: Vec<PageItem> = base
                    .iter()
                    .filter(|p| p.title.to_lowercase().contains(&q))
                    .cloned()
                    .collect();
                level.items = filtered;
                level.selected = 0;
                level.scroll = 0;
                level.filter_query = Some(text.clone());
                level.base_items = Some(base);
            }
        }
        let shown = new_stack.last().map(|l| l.items.len()).unwrap_or(0);
        self.stack = new_stack;
        self.set_status(format!("过滤 “{}” · {} 项", text.trim(), shown));
        self.preview.dirty = true;
        self.on_selection_changed(false);
    }

    fn clear_current_filter(&mut self) -> bool {
        let restored = if let Some(level) = self.stack.last_mut() {
            if let Some(base) = level.base_items.take() {
                level.items = base;
                level.filter_query = None;
                level.selected = 0;
                level.scroll = 0;
                true
            } else {
                false
            }
        } else {
            false
        };
        if restored {
            self.set_status("已清除过滤");
            self.preview.dirty = true;
            self.on_selection_changed(true);
        }
        restored
    }

    fn begin_create(&mut self) {
        if self.input.is_some() {
            return;
        }
        if self.write_busy_error() {
            return;
        }
        if self.sync_running {
            self.set_error("正在同步缓存，请等待同步完成后再创建");
            return;
        }
        self.input = Some(InputState::new(
            String::new(),
            self.stack.clone(),
            InputPurpose::Create,
        ));
        self.focus = Focus::List;
        self.set_status("新建：输入路径（多级用 /，末尾 / 建目录）· Enter 创建 · Esc 取消");
    }

    fn refresh_input_filter(&mut self) {
        let Some((text, backup)) = self
            .input
            .as_ref()
            .map(|i| (i.text.clone(), i.backup_stack.clone()))
        else {
            return;
        };
        let has_cache = self.cache.count() > 0;
        let non_empty = !text.trim().is_empty();

        // 空查询不展开全部文档：保持当前视图，输入关键词后才显示搜索结果
        if !non_empty {
            self.stack = backup;
            self.list_gen += 1;
            self.last_remote_query = None;
            self.search_due = None;
            if has_cache {
                self.set_status(format!(
                    "缓存 {} 篇 · 输入关键词本地搜索 · Enter 在线",
                    self.cache.count()
                ));
            } else {
                self.set_status("输入关键词搜索（当前无本地缓存）");
            }
            self.preview.dirty = true;
            self.on_selection_changed(true);
            return;
        }

        let include_content = self
            .input
            .as_ref()
            .map(|i| i.search_content)
            .unwrap_or(true);
        let local = self.cache.local_search_scoped(&text, include_content);
        let local_len = local.len();
        let auto_online = !has_cache;
        let mut new_stack = backup;
        if let Some(last) = new_stack.last_mut() {
            if last.kind == ViewKind::Search {
                last.query = Some(text.clone());
                last.items = local;
                last.selected = 0;
                last.scroll = 0;
                last.loading = auto_online;
                last.local_only = true;
                last.search_content = include_content;
            } else {
                new_stack.push(Level {
                    kind: ViewKind::Search,
                    title: "搜索".to_string(),
                    parent_id: None,
                    items: local,
                    selected: 0,
                    scroll: 0,
                    query: Some(text.clone()),
                    loading: auto_online,
                    local_only: true,
                    filter_query: None,
                    base_items: None,
                    search_content: include_content,
                });
            }
        }
        self.stack = new_stack;
        self.list_gen += 1;
        self.last_remote_query = None;
        self.search_due = if auto_online {
            Some(Instant::now() + Duration::from_millis(400))
        } else {
            None
        };
        if has_cache {
            self.set_status(format!("本地缓存匹配 {} 条 · Enter 在线搜索", local_len));
        } else {
            self.set_status(format!("本地匹配 {} 条 · 正在请求在线搜索…", local_len));
        }
        self.preview.dirty = true;
        self.on_selection_changed(false);
    }

    fn cancel_input(&mut self) {
        let Some(input) = self.input.take() else {
            return;
        };
        let status_msg = match input.purpose {
            InputPurpose::Search => "已取消搜索",
            InputPurpose::Create => "已取消创建",
            InputPurpose::Find => "已取消查找",
            InputPurpose::Filter => "已取消过滤",
            InputPurpose::Rename => "已取消重命名",
            InputPurpose::PreviewSearch => "已取消页内搜索",
        };
        self.stack = input.backup_stack;
        self.list_gen += 1;
        self.search_due = None;
        self.last_remote_query = None;
        if input.purpose == InputPurpose::Rename {
            self.rename_original = None;
        }
        if input.purpose == InputPurpose::PreviewSearch {
            self.preview.search_query.clear();
            self.preview.search_matches.clear();
            self.preview.search_index = 0;
        }
        self.set_status(status_msg);
        self.preview.dirty = true;
        self.on_selection_changed(true);
    }

    fn start_rename_async(&mut self, new_title: String) {
        if self.write_busy_error() {
            return;
        }
        if self.sync_running {
            self.set_error("正在同步缓存，请等待同步完成后再重命名");
            return;
        }
        let Some(item) = self.current_item().cloned() else {
            self.set_error("没有选中的条目");
            return;
        };
        let page_id = item.id.clone();
        let old_title = item.title.clone();
        let label = format!("重命名 {}", item.title);
        self.write_task = Some(WriteTaskState {
            label: label.clone(),
            current: 0,
            total: 0,
        });
        self.set_status(format!("正在重命名: {} → {} …", item.title, new_title));
        let api = Arc::clone(&self.api);
        let tx = self.write_tx.clone();
        thread::spawn(move || {
            let _ = tx.send(WriteMsg::Progress {
                label: label.clone(),
                current: 0,
                total: 1,
            });
            let res = api
                .update_page_title(&page_id, &new_title)
                .map_err(|e| e.to_string());
            let _ = tx.send(WriteMsg::Done(WriteOutcome::Renamed {
                page_id,
                old_title,
                res,
            }));
        });
    }

    fn apply_title_update(&mut self, page_id: &str, mut updated: PageItem) {
        if let Some(old) = self.cache.pages.get(page_id).cloned() {
            if updated.last_edited_time.is_empty() {
                updated.last_edited_time = old.last_edited_time;
            }
            if old.has_children {
                updated.has_children = true;
            }
            if updated.section.is_none() {
                updated.section = old.section;
            }
        }
        self.cache.upsert_pages(std::slice::from_ref(&updated));
        for level in &mut self.stack {
            for it in &mut level.items {
                if it.id == page_id {
                    it.title = updated.title.clone();
                }
            }
            if let Some(base) = level.base_items.as_mut() {
                for it in base {
                    if it.id == page_id {
                        it.title = updated.title.clone();
                    }
                }
            }
        }
        if let Some(pe) = self.pending_edit.as_mut() {
            if pe.page_id == page_id {
                // keep pending edit context
            }
        }
        if self
            .preview
            .item
            .as_ref()
            .map(|i| i.id == page_id)
            .unwrap_or(false)
        {
            if let Some(pi) = self.preview.item.as_mut() {
                pi.title = updated.title.clone();
            }
            self.preview.dirty = true;
        }
        self.cache.save();
        self.cache_dirty = false;
    }

    fn handle_rename_done(&mut self, page_id: &str, old_title: String, res: Result<PageItem, String>) {
        match res {
            Ok(updated) => {
                let new_title = updated.title.clone();
                if old_title != new_title {
                    self.undo_stack.push(UndoAction::Rename {
                        page_id: page_id.to_string(),
                        old_title,
                    });
                }
                self.apply_title_update(page_id, updated);
                let msg = format!("已重命名: {}", new_title);
                self.set_status(msg.clone());
                self.push_log(LogLevel::Success, msg);
            }
            Err(e) => self.set_error(format!("重命名失败: {}", e)),
        }
    }

    fn undo_last_write(&mut self) {
        if self.write_busy_error() {
            return;
        }
        if self.sync_running {
            self.set_error("正在同步缓存，请等待同步完成后再撤销");
            return;
        }
        let Some(action) = self.undo_stack.pop() else {
            self.set_status("没有可撤销的写操作（支持撤销移动与重命名）");
            return;
        };
        match action {
            UndoAction::Rename { page_id, old_title } => {
                let label = format!("撤销重命名 {}", old_title);
                self.write_task = Some(WriteTaskState {
                    label,
                    current: 0,
                    total: 0,
                });
                self.set_status(format!("正在撤销重命名: {} …", old_title));
                let api = Arc::clone(&self.api);
                let tx = self.write_tx.clone();
                thread::spawn(move || {
                    let res = api
                        .update_page_title(&page_id, &old_title)
                        .map_err(|e| e.to_string());
                    let _ = tx.send(WriteMsg::Done(WriteOutcome::UndoRenameDone {
                        page_id,
                        title: old_title,
                        res,
                    }));
                });
            }
            UndoAction::Move { old_parents } => {
                let count = old_parents.len();
                let label = format!("撤销移动 {} 项", count);
                self.write_task = Some(WriteTaskState {
                    label: label.clone(),
                    current: 0,
                    total: 0,
                });
                self.set_status(format!("正在撤销移动 {} 项 …", count));
                let api = Arc::clone(&self.api);
                let mut cache = self.cache.clone();
                let tx = self.write_tx.clone();
                thread::spawn(move || {
                    let total = old_parents.len();
                    let mut moved = 0usize;
                    let mut errors: Vec<String> = Vec::new();
                    let _ = tx.send(WriteMsg::Progress {
                        label: label.clone(),
                        current: 0,
                        total,
                    });
                    for (idx, (id, old_parent)) in old_parents.iter().enumerate() {
                        let dest = if old_parent.is_empty() {
                            None
                        } else {
                            Some(old_parent.as_str())
                        };
                        match api.move_page(id, dest) {
                            Ok(_) => {
                                if let Some(page) = cache.pages.get_mut(id) {
                                    page.parent_id = old_parent.clone();
                                }
                                moved += 1;
                            }
                            Err(e) => errors.push(format!("{}: {}", id, e)),
                        }
                        let _ = tx.send(WriteMsg::Progress {
                            label: label.clone(),
                            current: idx + 1,
                            total,
                        });
                    }
                    let _ = tx.send(WriteMsg::Done(WriteOutcome::UndoMoveDone {
                        moved,
                        errors,
                        cache,
                    }));
                });
            }
        }
    }

    fn handle_undo_rename_done(
        &mut self,
        page_id: &str,
        title: String,
        res: Result<PageItem, String>,
    ) {
        match res {
            Ok(updated) => {
                self.apply_title_update(page_id, updated);
                let msg = format!("已撤销重命名: {}", title);
                self.set_status(msg.clone());
                self.push_log(LogLevel::Success, msg);
            }
            Err(e) => self.set_error(format!("撤销重命名失败: {}", e)),
        }
    }

    fn handle_undo_move_done(&mut self, moved: usize, errors: Vec<String>, cache: Cache) {
        self.cache = cache;
        if moved > 0 {
            self.rebuild_levels_from_cache();
            self.cache_dirty = true;
            self.cache.save();
            self.preview.dirty = true;
            self.on_selection_changed(true);
        }
        let mut msg = format!("已撤销移动: 恢复 {} 项", moved);
        if !errors.is_empty() {
            msg.push_str(&format!(
                "，失败 {} 项: {}",
                errors.len(),
                errors.join("; ")
            ));
            self.set_error(msg);
        } else {
            self.set_status(msg.clone());
            self.push_log(LogLevel::Success, msg);
        }
    }

    fn item_full_path(&self, item: &PageItem) -> String {
        let mut chain: Vec<String> = Vec::new();
        let mut visited: HashSet<String> = HashSet::new();
        let mut cur = Some(item.clone());
        while let Some(node) = cur {
            if !visited.insert(node.id.clone()) {
                break;
            }
            chain.push(node.title.clone());
            cur = if node.parent_id.is_empty() {
                None
            } else {
                self.cache.pages.get(&node.parent_id).cloned()
            };
        }
        chain.reverse();
        chain.join(" / ")
    }

    fn record_recent(&mut self, item: &PageItem) {
        if item.page_type == "folder" {
            return;
        }
        if self
            .recent
            .first()
            .map(|r| r.id == item.id)
            .unwrap_or(false)
        {
            return;
        }
        let entry = crate::cache::RecentEntry {
            id: item.id.clone(),
            title: item.title.clone(),
            path: self.item_full_path(item),
            visited_at: crate::cache::now_secs(),
        };
        self.recent.retain(|r| r.id != item.id);
        self.recent.insert(0, entry);
        self.recent.truncate(60);
        self.recent_dirty = true;
    }

    fn find_page_by_url(&self, url: &str) -> Option<String> {
        if url.starts_with('#') {
            return None;
        }
        for id in self.cache.pages.keys() {
            if !id.is_empty() && url.contains(id.as_str()) {
                return Some(id.clone());
            }
        }
        None
    }

    pub fn classify_link(&self, url: &str, is_image: bool) -> LinkKind {
        if self.find_page_by_url(url).is_some() {
            return LinkKind::Page;
        }
        let clean = url.split('?').next().unwrap_or(url).split('#').next().unwrap_or(url);
        let lower = clean.to_lowercase();
        let img_exts = [".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".svg", ".ico"];
        let att_exts = [
            ".pdf", ".zip", ".rar", ".7z", ".tar", ".gz", ".tgz", ".doc", ".docx", ".xls",
            ".xlsx", ".ppt", ".pptx", ".txt", ".md", ".csv", ".json", ".xml", ".mp3", ".mp4",
            ".mov", ".avi", ".wav",
        ];
        if is_image || img_exts.iter().any(|e| lower.ends_with(e)) {
            return LinkKind::Image;
        }
        if att_exts.iter().any(|e| lower.ends_with(e)) {
            return LinkKind::Attachment;
        }
        LinkKind::External
    }

    fn extract_preview_links(&self) -> Vec<LinkEntry> {
        let md = self.preview.markdown.clone();
        let mut out: Vec<LinkEntry> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for line in md.lines() {
            let chars: Vec<char> = line.chars().collect();
            let mut i = 0usize;
            while i < chars.len() {
                let is_image = chars[i] == '!' && i + 1 < chars.len() && chars[i + 1] == '[';
                let label_start = if is_image {
                    i + 2
                } else if chars[i] == '[' {
                    i + 1
                } else {
                    i += 1;
                    continue;
                };
                if let Some(close_rel) = (label_start..chars.len()).find(|&k| chars[k] == ']') {
                    if close_rel + 1 < chars.len() && chars[close_rel + 1] == '(' {
                        if let Some(paren_rel) = (close_rel + 2..chars.len()).find(|&k| chars[k] == ')') {
                            let label: String = chars[label_start..close_rel].iter().collect();
                            let url: String = chars[close_rel + 2..paren_rel].iter().collect();
                            let url = url.trim().to_string();
                            if !url.is_empty() && !url.starts_with('#') && seen.insert(url.clone()) {
                                let kind = self.classify_link(&url, is_image);
                                let label = if label.trim().is_empty() {
                                    url.clone()
                                } else {
                                    label.trim().to_string()
                                };
                                out.push(LinkEntry { label, url, kind });
                            }
                            i = paren_rel + 1;
                            continue;
                        }
                    }
                }
                i += 1;
            }
            let mut search = 0usize;
            while let Some(rel) = line[search..].find("http") {
                let start = search + rel;
                let rest = &line[start..];
                if rest.starts_with("http://") || rest.starts_with("https://") {
                    let end_rel = rest
                        .char_indices()
                        .find(|(_, ch)| {
                            ch.is_whitespace()
                                || matches!(ch, ')' | ']' | '>' | '"' | '\'' | '，' | '。')
                        })
                        .map(|(idx, _)| idx)
                        .unwrap_or(rest.len());
                    let url = rest[..end_rel]
                        .trim_end_matches(|c: char| matches!(c, '.' | ',' | ';'))
                        .to_string();
                    if !url.is_empty() && seen.insert(url.clone()) {
                        let kind = self.classify_link(&url, false);
                        out.push(LinkEntry {
                            label: url.clone(),
                            url,
                            kind,
                        });
                    }
                    search = start + end_rel.max(1);
                } else {
                    search = start + 4;
                }
                if search >= line.len() {
                    break;
                }
            }
        }
        out
    }

    fn open_links_modal(&mut self) {
        if self.preview.markdown.trim().is_empty() {
            self.set_status("当前预览没有可解析的链接");
            return;
        }
        let links = self.extract_preview_links();
        if links.is_empty() {
            self.set_status("当前预览没有链接或附件");
            return;
        }
        self.link_modal = Some(LinkModal { links, selected: 0 });
        self.set_status("链接: j/k 选择 · Enter 打开/下载 · c 复制地址 · Esc 关闭");
    }

    fn handle_link_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.link_modal = None;
                self.set_status("关闭链接列表");
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if let Some(m) = &mut self.link_modal {
                    if m.selected + 1 < m.links.len() {
                        m.selected += 1;
                    }
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if let Some(m) = &mut self.link_modal {
                    m.selected = m.selected.saturating_sub(1);
                }
            }
            KeyCode::Char('g') | KeyCode::Home => {
                if let Some(m) = &mut self.link_modal {
                    m.selected = 0;
                }
            }
            KeyCode::Char('G') | KeyCode::End => {
                if let Some(m) = &mut self.link_modal {
                    m.selected = m.links.len().saturating_sub(1);
                }
            }
            KeyCode::Char('c') => {
                let url = self
                    .link_modal
                    .as_ref()
                    .and_then(|m| m.links.get(m.selected))
                    .map(|l| l.url.clone())
                    .unwrap_or_default();
                if !url.is_empty() && copy_to_clipboard(&url) {
                    self.set_status(format!("已复制链接地址: {}", url));
                } else {
                    self.set_error("复制失败");
                }
            }
            KeyCode::Enter => self.activate_selected_link(),
            _ => {}
        }
    }

    pub fn activate_link(&mut self, link: LinkEntry) {
        self.link_modal = None;
        match link.kind {
            LinkKind::Page => {
                if let Some(id) = self.find_page_by_url(&link.url) {
                    self.reveal_in_parent(&id);
                    self.set_status(format!("已打开链接页面: {}", link.label));
                } else {
                    self.set_error(format!("链接页面不在缓存中: {}", link.url));
                }
            }
            LinkKind::Image | LinkKind::Attachment => {
                self.start_attachment_download(link);
            }
            LinkKind::External => {
                self.open_with_system(&link.url);
            }
        }
    }

    fn activate_selected_link(&mut self) {
        let Some(m) = self.link_modal.clone() else {
            return;
        };
        let Some(link) = m.links.get(m.selected).cloned() else {
            return;
        };
        self.activate_link(link);
    }

    fn command_entries() -> Vec<CommandEntry> {
        vec![
            CommandEntry { action: CommandAction::Create, label: "新建页面/目录", keywords: "create new file folder path a", key: "a" },
            CommandEntry { action: CommandAction::Rename, label: "重命名", keywords: "rename title r", key: "r" },
            CommandEntry { action: CommandAction::Move, label: "移动剪切的条目到当前目录", keywords: "move paste cut p", key: "p" },
            CommandEntry { action: CommandAction::Export, label: "导出并复制选中/当前条目", keywords: "export yank clipboard y", key: "y" },
            CommandEntry { action: CommandAction::CopyUrl, label: "复制地址", keywords: "copy url link cc", key: "cc" },
            CommandEntry { action: CommandAction::CopyMarkdown, label: "复制 Markdown", keywords: "copy markdown cm", key: "cm" },
            CommandEntry { action: CommandAction::CopyPlain, label: "复制纯文本", keywords: "copy plain text cp", key: "cp" },
            CommandEntry { action: CommandAction::CopyTitle, label: "复制标题", keywords: "copy title cf", key: "cf" },
            CommandEntry { action: CommandAction::SearchName, label: "搜索名称（全局）", keywords: "search name title s", key: "s" },
            CommandEntry { action: CommandAction::SearchContent, label: "搜索内容（标题+正文）", keywords: "search content full text S", key: "S" },
            CommandEntry { action: CommandAction::Find, label: "查找当前目录及子目录", keywords: "find /", key: "/" },
            CommandEntry { action: CommandAction::Filter, label: "过滤当前列表", keywords: "filter f", key: "f" },
            CommandEntry { action: CommandAction::PreviewSearch, label: "预览页内搜索", keywords: "preview search page /", key: "/ (预览)" },
            CommandEntry { action: CommandAction::NewTab, label: "新建标签页（当前目录）", keywords: "new tab tt", key: "tt" },
            CommandEntry { action: CommandAction::CloseTab, label: "关闭当前标签页", keywords: "close tab tc", key: "tc" },
            CommandEntry { action: CommandAction::NextTab, label: "下一个标签页", keywords: "next tab ]", key: "]" },
            CommandEntry { action: CommandAction::PrevTab, label: "上一个标签页", keywords: "prev tab [", key: "[" },
            CommandEntry { action: CommandAction::Sync, label: "同步缓存（后台增量）", keywords: "sync reload cache w", key: "w" },
            CommandEntry { action: CommandAction::Logs, label: "查看异步日志", keywords: "log logs L", key: "L" },
            CommandEntry { action: CommandAction::Recent, label: "最近访问", keywords: "recent history H", key: "H" },
            CommandEntry { action: CommandAction::Outline, label: "标题大纲", keywords: "outline toc heading T", key: "T" },
            CommandEntry { action: CommandAction::Links, label: "链接与附件", keywords: "links attachments preview o", key: "o" },
            CommandEntry { action: CommandAction::Compare, label: "远程/本地比对与三方合并", keywords: "compare diff merge C", key: "C" },
            CommandEntry { action: CommandAction::Undo, label: "撤销上次移动/重命名", keywords: "undo revert U", key: "U" },
            CommandEntry { action: CommandAction::Backups, label: "备份恢复", keywords: "backup restore B", key: "B" },
            CommandEntry { action: CommandAction::Refresh, label: "刷新预览与列表", keywords: "refresh reload R", key: "R" },
            CommandEntry { action: CommandAction::FullPreview, label: "切换全屏预览", keywords: "full screen preview F", key: "F" },
            CommandEntry { action: CommandAction::PreviewFocus, label: "聚焦预览窗格", keywords: "focus preview Ctrl+p", key: "Ctrl+p" },
            CommandEntry { action: CommandAction::Help, label: "帮助", keywords: "help ?", key: "~" },
        ]
    }

    fn filter_command_palette(query: &str, entries: &[CommandEntry]) -> Vec<CommandEntry> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return entries.to_vec();
        }
        let tokens: Vec<&str> = q.split_whitespace().collect();
        entries
            .iter()
            .copied()
            .filter(|e| {
                let hay = format!(
                    "{} {} {}",
                    e.label.to_lowercase(),
                    e.keywords.to_lowercase(),
                    e.key.to_lowercase()
                );
                tokens.iter().all(|t| hay.contains(t))
            })
            .collect()
    }

    fn open_command_palette(&mut self) {
        let entries = Self::command_entries();
        let filtered = Self::filter_command_palette("", &entries);
        self.command_palette = Some(CommandPalette {
            query: String::new(),
            selected: 0,
            filtered,
        });
        self.set_status("命令面板: 输入过滤 · ↑/↓ 选择 · Enter 执行 · Esc 关闭");
    }

    fn refresh_command_palette(&mut self) {
        let Some(p) = &mut self.command_palette else {
            return;
        };
        let entries = Self::command_entries();
        p.filtered = Self::filter_command_palette(&p.query, &entries);
        p.selected = 0;
    }

    fn handle_command_palette_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc => {
                self.command_palette = None;
                self.set_status("关闭命令面板");
            }
            KeyCode::Char('c') if ctrl => {
                self.command_palette = None;
                self.set_status("关闭命令面板");
            }
            KeyCode::Enter => self.execute_selected_command(),
            KeyCode::Up => {
                if let Some(p) = &mut self.command_palette {
                    p.selected = p.selected.saturating_sub(1);
                }
            }
            KeyCode::Down => {
                if let Some(p) = &mut self.command_palette {
                    if p.selected + 1 < p.filtered.len() {
                        p.selected += 1;
                    }
                }
            }
            KeyCode::Char('j') if ctrl => {
                if let Some(p) = &mut self.command_palette {
                    if p.selected + 1 < p.filtered.len() {
                        p.selected += 1;
                    }
                }
            }
            KeyCode::Char('k') if ctrl => {
                if let Some(p) = &mut self.command_palette {
                    p.selected = p.selected.saturating_sub(1);
                }
            }
            KeyCode::Backspace => {
                if let Some(p) = &mut self.command_palette {
                    p.query.pop();
                }
                self.refresh_command_palette();
            }
            KeyCode::Char('u') if ctrl => {
                if let Some(p) = &mut self.command_palette {
                    p.query.clear();
                }
                self.refresh_command_palette();
            }
            KeyCode::Char(c) if !ctrl && !alt => {
                if let Some(p) = &mut self.command_palette {
                    p.query.push(c);
                }
                self.refresh_command_palette();
            }
            _ => {}
        }
    }

    fn execute_selected_command(&mut self) {
        let Some(p) = self.command_palette.take() else {
            return;
        };
        let Some(entry) = p.filtered.get(p.selected).copied() else {
            self.set_status("没有匹配的命令");
            return;
        };
        match entry.action {
            CommandAction::Create => self.begin_create(),
            CommandAction::Rename => self.begin_rename(),
            CommandAction::Move => self.paste_move_here(),
            CommandAction::Export => self.yank_files_to_clipboard(),
            CommandAction::CopyUrl => self.copy_url(),
            CommandAction::CopyMarkdown => self.copy_page_markdown(),
            CommandAction::CopyPlain => self.copy_page_plain(),
            CommandAction::CopyTitle => self.copy_current_title(false),
            CommandAction::SearchName => self.begin_search(false),
            CommandAction::SearchContent => self.begin_search(true),
            CommandAction::Find => self.begin_find(false),
            CommandAction::Filter => self.begin_filter(),
            CommandAction::PreviewSearch => self.begin_preview_search(),
            CommandAction::NewTab => self.new_tab(),
            CommandAction::CloseTab => self.close_current_tab(),
            CommandAction::NextTab => self.switch_tab_relative(1),
            CommandAction::PrevTab => self.switch_tab_relative(-1),
            CommandAction::Sync => self.start_sync(),
            CommandAction::Logs => self.open_log_modal(),
            CommandAction::Recent => self.open_recent_modal(),
            CommandAction::Outline => self.open_outline_modal(),
            CommandAction::Links => self.open_links_modal(),
            CommandAction::Compare => self.start_compare_merge(),
            CommandAction::Undo => self.undo_last_write(),
            CommandAction::Backups => self.open_backup_modal(),
            CommandAction::Refresh => {
                self.force_refresh_preview();
                self.refresh_list();
            }
            CommandAction::FullPreview => self.enter_full_preview(),
            CommandAction::Help => self.show_help = true,
            CommandAction::PreviewFocus => {
                if self.preview.item.is_some() {
                    self.focus = Focus::Preview;
                    self.preview.dirty = true;
                    self.focus_preview_cursor_from_view();
                    self.update_preview_cursor_status();
                } else {
                    self.set_status("当前没有可预览内容");
                }
            }
        }
    }

    fn open_outline_modal(&mut self) {
        if self.preview.item.is_none() {
            self.set_status("当前没有预览内容");
            return;
        }
        if self.preview.rendered.is_empty() || self.preview.dirty {
            let width = self.preview.rendered_width.max(40);
            self.ensure_preview_rendered(width);
        }
        let mut entries: Vec<OutlineEntry> = Vec::new();
        for line_idx in self.preview.headings.clone() {
            if let Some(line) = self.preview.rendered.get(line_idx) {
                let plain = line_plain_text(line);
                let title = plain.trim_start_matches("▌ ").trim().to_string();
                if !title.is_empty() {
                    entries.push(OutlineEntry {
                        line: line_idx,
                        title,
                    });
                }
            }
        }
        if entries.is_empty() {
            self.set_status("当前预览没有 Markdown 标题");
            return;
        }
        self.outline_modal = Some(OutlineModal {
            entries,
            selected: 0,
        });
        self.set_status("标题大纲: j/k 选择 · Enter 跳转 · Esc 关闭");
    }

    fn handle_outline_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('T') => {
                self.outline_modal = None;
                self.set_status("关闭标题大纲");
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if let Some(m) = &mut self.outline_modal {
                    if m.selected + 1 < m.entries.len() {
                        m.selected += 1;
                    }
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if let Some(m) = &mut self.outline_modal {
                    m.selected = m.selected.saturating_sub(1);
                }
            }
            KeyCode::Char('g') | KeyCode::Home => {
                if let Some(m) = &mut self.outline_modal {
                    m.selected = 0;
                }
            }
            KeyCode::Char('G') | KeyCode::End => {
                if let Some(m) = &mut self.outline_modal {
                    m.selected = m.entries.len().saturating_sub(1);
                }
            }
            KeyCode::Enter => self.activate_selected_outline(),
            _ => {}
        }
    }

    fn activate_selected_outline(&mut self) {
        let Some(m) = self.outline_modal.clone() else {
            return;
        };
        let Some(entry) = m.entries.get(m.selected).cloned() else {
            return;
        };
        self.outline_modal = None;
        self.preview.scroll = entry.line.saturating_sub(1);
        if !self.preview.rendered.is_empty() {
            let start = self.preview.content_start.min(self.preview.rendered.len() - 1);
            self.preview.cursor = entry
                .line
                .saturating_sub(1)
                .min(self.preview.rendered.len() - 1)
                .max(start);
        }
        if self.focus != Focus::FullPreview {
            self.focus = Focus::Preview;
        }
        self.preview.dirty = true;
        self.set_status(format!("跳转标题: {}", entry.title));
    }

    fn open_with_system(&mut self, target: &str) {
        match Command::new("xdg-open")
            .arg(target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(_) => {
                let msg = format!("已用系统默认程序打开: {}", target);
                self.set_status(msg.clone());
                self.push_log(LogLevel::Info, msg);
            }
            Err(e) => self.set_error(format!("打开失败（需要 xdg-open）: {}", e)),
        }
    }

    fn start_attachment_download(&mut self, link: LinkEntry) {
        if self.write_busy_error() {
            return;
        }
        if self.sync_running {
            self.set_error("正在同步缓存，请稍等再下载附件");
            return;
        }
        let kind_name = if link.kind == LinkKind::Image {
            "下载图片"
        } else {
            "下载附件"
        };
        let label = format!("{} {}", kind_name, link.label);
        self.write_task = Some(WriteTaskState {
            label: label.clone(),
            current: 0,
            total: 0,
        });
        self.set_status(format!("正在{}: {} …", kind_name, link.label));
        let tx = self.write_tx.clone();
        thread::spawn(move || {
            let _ = tx.send(WriteMsg::Progress {
                label: label.clone(),
                current: 0,
                total: 0,
            });
            let res = download_attachment_to_cache(&link.url);
            let _ = tx.send(WriteMsg::Done(WriteOutcome::AttachmentDownloaded {
                label: link.label,
                url: link.url,
                res,
            }));
        });
    }

    fn handle_attachment_done(
        &mut self,
        label: String,
        url: String,
        res: Result<String, String>,
    ) {
        match res {
            Ok(path) => {
                let msg = format!("已下载 {}: {}", label, path);
                self.set_status(msg.clone());
                self.push_log(LogLevel::Success, msg);
                self.open_with_system(&path);
            }
            Err(e) => {
                self.set_error(format!("下载 {} 失败: {}", label, e));
                let _ = url;
            }
        }
    }

    fn open_recent_modal(&mut self) {
        if self.recent.is_empty() {
            self.set_status("暂无最近访问记录");
            return;
        }
        self.recent_modal = Some(RecentModal { selected: 0 });
        self.set_status("最近访问: j/k 选择 · Enter 定位 · c 清空 · Esc 关闭");
    }

    fn handle_recent_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('H') => {
                self.recent_modal = None;
                self.set_status("关闭最近访问");
            }
            KeyCode::Char('c') if ctrl => {
                self.recent_modal = None;
                self.set_status("关闭最近访问");
            }
            KeyCode::Char('c') => {
                self.recent.clear();
                self.recent_dirty = true;
                self.recent_modal = None;
                self.set_status("已清空最近访问");
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if let Some(m) = &mut self.recent_modal {
                    if m.selected + 1 < self.recent.len() {
                        m.selected += 1;
                    }
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if let Some(m) = &mut self.recent_modal {
                    m.selected = m.selected.saturating_sub(1);
                }
            }
            KeyCode::Char('g') | KeyCode::Home => {
                if let Some(m) = &mut self.recent_modal {
                    m.selected = 0;
                }
            }
            KeyCode::Char('G') | KeyCode::End => {
                if let Some(m) = &mut self.recent_modal {
                    m.selected = self.recent.len().saturating_sub(1);
                }
            }
            KeyCode::Enter => self.open_selected_recent(),
            _ => {}
        }
    }

    fn open_selected_recent(&mut self) {
        let Some(m) = self.recent_modal.clone() else {
            return;
        };
        let Some(entry) = self.recent.get(m.selected).cloned() else {
            return;
        };
        self.recent_modal = None;
        if self.cache.pages.contains_key(&entry.id) {
            self.reveal_in_parent(&entry.id);
            self.set_status(format!("最近访问: {}", entry.title));
        } else {
            self.set_error(format!("最近访问页面不在当前缓存中: {}", entry.title));
        }
    }

    fn open_backup_modal(&mut self) {
        if self.write_busy_error() {
            return;
        }
        let item = self
            .current_item()
            .cloned()
            .or_else(|| self.preview.item.clone());
        let Some(item) = item else {
            self.set_error("没有选中的条目");
            return;
        };
        if is_folder_like(&item) {
            self.set_error("文件夹没有编辑备份");
            return;
        }
        let dir = crate::cache::cache_dir().join("backups");
        let prefix = format!("{}-", item.id);
        let mut entries: Vec<BackupEntry> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for ent in rd.flatten() {
                let name = ent.file_name().to_string_lossy().to_string();
                if !name.starts_with(&prefix) {
                    continue;
                }
                let path = ent.path();
                if !path.is_file() {
                    continue;
                }
                let kind = if name.ends_with("-original.md") {
                    "原文备份"
                } else if name.ends_with("-edited.md") {
                    "编辑稿"
                } else {
                    continue;
                };
                let size = ent.metadata().map(|m| m.len()).unwrap_or(0);
                entries.push(BackupEntry {
                    name,
                    path: path.display().to_string(),
                    kind: kind.to_string(),
                    size,
                });
            }
        }
        entries.sort_by(|a, b| b.name.cmp(&a.name));
        if entries.is_empty() {
            self.set_error(format!("当前页面没有备份: {}", item.title));
            return;
        }
        self.backup_modal = Some(BackupModal {
            page_id: item.id,
            title: item.title,
            entries,
            selected: 0,
        });
        self.set_status("备份列表: j/k 选择 · Enter 载入为待回传编辑 · Esc 关闭");
    }

    fn handle_backup_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.backup_modal = None;
                self.set_status("关闭备份列表");
            }
            KeyCode::Char('c') if ctrl => {
                self.backup_modal = None;
                self.set_status("关闭备份列表");
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if let Some(m) = &mut self.backup_modal {
                    if m.selected + 1 < m.entries.len() {
                        m.selected += 1;
                    }
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if let Some(m) = &mut self.backup_modal {
                    m.selected = m.selected.saturating_sub(1);
                }
            }
            KeyCode::Char('g') | KeyCode::Home => {
                if let Some(m) = &mut self.backup_modal {
                    m.selected = 0;
                }
            }
            KeyCode::Char('G') | KeyCode::End => {
                if let Some(m) = &mut self.backup_modal {
                    m.selected = m.entries.len().saturating_sub(1);
                }
            }
            KeyCode::Enter => self.restore_selected_backup(),
            _ => {}
        }
    }

    fn restore_selected_backup(&mut self) {
        let Some(m) = self.backup_modal.clone() else {
            return;
        };
        let Some(entry) = m.entries.get(m.selected).cloned() else {
            return;
        };
        match std::fs::read_to_string(&entry.path) {
            Ok(content) => {
                let base = self
                    .cache
                    .markdown
                    .get(&m.page_id)
                    .map(|d| d.markdown.clone())
                    .or_else(|| {
                        self.preview
                            .item
                            .as_ref()
                            .filter(|i| i.id == m.page_id)
                            .map(|_| self.preview.markdown.clone())
                    })
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| content.clone());
                self.pending_edit = Some(PendingEdit {
                    page_id: m.page_id.clone(),
                    base,
                    edited: content,
                    error: None,
                });
                self.backup_modal = None;
                self.set_status(format!(
                    "已从备份载入: {}（{}）· y 回传 · m 三方合并 · n 放弃",
                    entry.name, entry.kind
                ));
            }
            Err(e) => {
                self.backup_modal = None;
                self.set_error(format!("读取备份失败: {}", e));
            }
        }
    }

    fn start_create_async(&mut self, text: String, parent_id: Option<String>) {
        if self.write_busy_error() {
            return;
        }
        if self.sync_running {
            self.set_error("正在同步缓存，请等待同步完成后再创建");
            return;
        }
        let label = format!("创建 {}", text);
        self.write_task = Some(WriteTaskState {
            label: label.clone(),
            current: 0,
            total: 0,
        });
        self.set_status(format!("正在创建: {} …", text));
        let api = Arc::clone(&self.api);
        let mut cache = self.cache.clone();
        let tx = self.write_tx.clone();
        thread::spawn(move || {
            let label_progress = label.clone();
            let tx_progress = tx.clone();
            let res = crate::create::create_path_with_progress(
                &api,
                &mut cache,
                parent_id.as_deref(),
                &text,
                |cur, total| {
                    let _ = tx_progress.send(WriteMsg::Progress {
                        label: label_progress.clone(),
                        current: cur,
                        total,
                    });
                },
            );
            let _ = tx.send(WriteMsg::Done(WriteOutcome::Created { res, cache }));
        });
    }

    fn handle_create_done(
        &mut self,
        res: Result<crate::create::CreateResult, String>,
        cache: Cache,
    ) {
        self.cache = cache;
        self.cache_dirty = true;
        match res {
            Ok(res) => {
                self.after_create_result(res);
                let msg = self.status.clone();
                self.push_log(LogLevel::Success, msg);
            }
            Err(e) => {
                self.set_error(format!("创建失败: {}", e));
                self.after_cache_reload();
            }
        }
    }

    fn current_create_parent_id(&self) -> Option<String> {
        for level in self.stack.iter().rev() {
            match level.kind {
                ViewKind::Children => return level.parent_id.clone(),
                ViewKind::Workspace => return None,
                ViewKind::Search => continue,
            }
        }
        None
    }

    fn after_create_result(&mut self, res: crate::create::CreateResult) {
        self.after_cache_reload();
        if let Some(id) = &res.first_created_id {
            if let Some(level) = self.stack.last_mut() {
                if let Some(pos) = level.items.iter().position(|i| i.id == *id) {
                    level.selected = pos;
                    level.scroll = level.scroll.min(pos);
                }
            }
        }
        self.preview_gen += 1;
        self.preview = PreviewState::default();
        self.on_selection_changed(true);
        let mut msg = format!("已创建 {} 项", res.created.len());
        if res.reused > 0 {
            msg.push_str(&format!("（复用已有 {} 级）", res.reused));
        }
        msg.push_str(&format!(": {}", res.target.title));
        self.set_status(msg);
    }

    fn commit_input(&mut self) {
        let Some(input) = self.input.take() else {
            return;
        };
        let text = input.text.trim().to_string();
        self.search_due = None;
        match input.purpose {
            InputPurpose::PreviewSearch => {
                if text.is_empty() {
                    self.preview.search_query.clear();
                    self.preview.search_matches.clear();
                    self.preview.search_index = 0;
                    self.set_status("已取消页内搜索");
                } else {
                    self.preview.search_query = text.clone();
                    self.refresh_preview_indexes();
                    let n = self.preview.search_matches.len();
                    if n == 0 {
                        self.set_error(format!("页内无匹配: {}", text));
                    } else {
                        self.preview.search_index = 0;
                        let line = self.preview.search_matches[0];
                        self.scroll_preview_to_line(line);
                        self.set_status(format!(
                            "页内搜索 “{}”: 第 1/{} 行 · n/N 跳转 · Esc 清除",
                            text, n
                        ));
                    }
                }
                return;
            }
            InputPurpose::Find => {
                if text.is_empty() {
                    self.stack = input.backup_stack;
                    self.list_gen += 1;
                    self.last_remote_query = None;
                    self.set_status("已取消查找");
                    self.preview.dirty = true;
                    self.on_selection_changed(true);
                    return;
                }
                self.last_find = Some(text.clone());
                let selected_item = self
                    .current_level()
                    .filter(|l| l.kind == ViewKind::Search)
                    .and_then(|l| l.items.get(l.selected).cloned());
                if let Some(item) = selected_item {
                    self.focus = Focus::List;
                    self.reveal_in_parent(&item.id);
                    self.set_status(format!("查找定位: {}", item.title));
                    return;
                }
                self.set_error(format!("无匹配: {}", text));
                self.preview.dirty = true;
                self.on_selection_changed(true);
                return;
            }
            InputPurpose::Filter => {
                if text.is_empty() {
                    self.stack = input.backup_stack;
                    self.set_status("已取消过滤");
                } else {
                    self.set_status(format!("已过滤 “{}”，Esc 清除过滤", text));
                }
                self.preview.dirty = true;
                self.on_selection_changed(true);
                return;
            }
            InputPurpose::Rename => {
                self.stack = input.backup_stack;
                self.list_gen += 1;
                self.last_remote_query = None;
                self.focus = Focus::List;
                let original = self.rename_original.take();
                if text.is_empty() || Some(text.as_str()) == original.as_deref() {
                    self.set_status("未修改名称");
                    self.on_selection_changed(true);
                    return;
                }
                self.start_rename_async(text.clone());
                return;
            }
            InputPurpose::Create => {
                self.stack = input.backup_stack;
                self.list_gen += 1;
                self.last_remote_query = None;
                self.focus = Focus::List;
                if text.is_empty() {
                    self.set_status("已取消创建");
                    self.on_selection_changed(true);
                    return;
                }
                let parent_id = self.current_create_parent_id();
                self.start_create_async(text.clone(), parent_id);
                return;
            }
            InputPurpose::Search => {
                if text.is_empty() {
                    self.stack = input.backup_stack;
                    self.list_gen += 1;
                    self.last_remote_query = None;
                    self.set_status("已取消搜索");
                    self.on_selection_changed(true);
                    return;
                }
                self.focus = Focus::List;
                let selected_item = self
                    .current_level()
                    .filter(|l| l.kind == ViewKind::Search)
                    .and_then(|l| l.items.get(l.selected).cloned());
                if let Some(item) = selected_item {
                    self.reveal_in_parent(&item.id);
                    self.set_status(format!("搜索定位: {}", item.title));
                    return;
                }
                self.set_error(format!("无匹配: {}", text));
                return;
            }
        }
    }

    fn trigger_remote_search(&mut self, force: bool) {
        let query = if let Some(input) = &self.input {
            input.text.trim().to_string()
        } else {
            self.current_level()
                .and_then(|l| l.query.clone())
                .map(|q| q.trim().to_string())
                .unwrap_or_default()
        };
        if query.is_empty() {
            return;
        }
        if !force {
            let already_requested = self
                .current_level()
                .map(|l| {
                    l.kind == ViewKind::Search
                        && (l.loading || !l.local_only)
                        && self.last_remote_query.as_deref() == Some(query.as_str())
                })
                .unwrap_or(false);
            if already_requested {
                return;
            }
        }
        self.list_gen += 1;
        let gen = self.list_gen;
        if let Some(level) = self.stack.last_mut() {
            if level.kind == ViewKind::Search {
                level.loading = true;
            }
        }
        self.last_remote_query = Some(query.clone());
        self.search_due = None;
        let _ = self.list_tx.send(ListCmd::Search {
            gen,
            query: query.clone(),
        });
        self.set_status(format!("在线搜索 “{}” …", query));
    }

    fn enter_full_preview(&mut self) {
        match self.focus {
            Focus::FullPreview => {
                self.focus = self.full_from;
                self.preview.dirty = true;
            }
            other => {
                self.full_from = other;
                self.focus = Focus::FullPreview;
                self.preview.dirty = true;
                if other == Focus::Preview {
                    self.ensure_preview_cursor_ready();
                } else {
                    self.focus_preview_cursor_from_view();
                }
            }
        }
    }

    fn scroll_preview(&mut self, delta: i64) {
        let max = self.preview.max_scroll as i64;
        let cur = self.preview.scroll as i64;
        let next = (cur + delta).clamp(0, max.max(0)) as usize;
        self.preview.scroll = next;
    }

    fn current_markdown(&self) -> Option<String> {
        let item = self.current_item()?;
        if item.page_type == "folder" {
            return None;
        }
        if self
            .preview
            .item
            .as_ref()
            .map(|p| p.id == item.id)
            .unwrap_or(false)
            && !self.preview.markdown.is_empty()
        {
            return Some(self.preview.markdown.clone());
        }
        self.cache.markdown.get(&item.id).map(|d| d.markdown.clone())
    }

    fn selected_or_current_items(&self) -> Vec<PageItem> {
        let mut items: Vec<PageItem> = Vec::new();
        if !self.selected_ids.is_empty() {
            if let Some(level) = self.current_level() {
                for it in &level.items {
                    if self.selected_ids.contains(&it.id)
                        && !items.iter().any(|x| x.id == it.id)
                    {
                        items.push(it.clone());
                    }
                }
            }
            for (id, p) in &self.cache.pages {
                if self.selected_ids.contains(id) && !items.iter().any(|x| &x.id == id) {
                    items.push(p.clone());
                }
            }
        } else if let Some(it) = self.current_item() {
            items.push(it.clone());
        } else if let Some(it) = self.preview.item.clone() {
            items.push(it);
        }
        items
    }

    fn copy_url(&mut self) {
        let items = self.selected_or_current_items();
        let urls: Vec<String> = items
            .iter()
            .map(|i| i.url.trim().to_string())
            .filter(|u| !u.is_empty())
            .collect();
        if urls.is_empty() {
            self.set_error("当前条目没有可复制的地址");
            return;
        }
        let text = urls.join("\n");
        if copy_to_clipboard(&text) {
            if urls.len() == 1 {
                self.set_status(format!("已复制地址: {}", urls[0]));
            } else {
                self.set_status(format!("已复制 {} 个地址", urls.len()));
            }
        } else {
            self.set_error("复制失败：未找到 xclip / wl-copy");
        }
    }

    fn markdown_for_copy(&self, item: &PageItem) -> Option<String> {
        if item.page_type == "folder" {
            return None;
        }
        self.cache
            .markdown
            .get(&item.id)
            .map(|d| d.markdown.clone())
            .or_else(|| {
                if self
                    .preview
                    .item
                    .as_ref()
                    .map(|p| p.id == item.id && !self.preview.markdown.is_empty())
                    .unwrap_or(false)
                {
                    Some(self.preview.markdown.clone())
                } else {
                    None
                }
            })
    }

    fn copy_page_markdown(&mut self) {
        let items = self.selected_or_current_items();
        let mut parts: Vec<String> = Vec::new();
        for item in &items {
            if let Some(md) = self.markdown_for_copy(item) {
                if !md.is_empty() {
                    parts.push(md);
                }
            }
        }
        if parts.is_empty() {
            if items.iter().any(|i| i.page_type == "folder") {
                self.set_error("文件夹没有可复制的笔记内容");
            } else {
                self.set_error("当前笔记内容尚未加载，按 r 重试");
            }
            return;
        }
        let joined = parts.join("\n\n---\n\n");
        if copy_to_clipboard(&joined) {
            if parts.len() == 1 {
                self.set_status(format!(
                    "已复制笔记 Markdown（{} 字符）",
                    joined.chars().count()
                ));
            } else {
                self.set_status(format!("已复制 {} 篇 Markdown", parts.len()));
            }
        } else {
            self.set_error("复制失败：未找到 xclip / wl-copy");
        }
    }

    fn copy_page_plain(&mut self) {
        let items = self.selected_or_current_items();
        let mut parts: Vec<String> = Vec::new();
        for item in &items {
            if let Some(md) = self.markdown_for_copy(item) {
                if !md.is_empty() {
                    let plain = markdown_to_plain(&md);
                    if !plain.is_empty() {
                        parts.push(plain);
                    }
                }
            }
        }
        if parts.is_empty() {
            self.set_error("当前笔记内容尚未加载，按 r 重试");
            return;
        }
        let joined = parts.join("\n\n");
        if copy_to_clipboard(&joined) {
            if parts.len() == 1 {
                self.set_status(format!(
                    "已复制纯文本（{} 字符）",
                    joined.chars().count()
                ));
            } else {
                self.set_status(format!("已复制 {} 篇纯文本", parts.len()));
            }
        } else {
            self.set_error("复制失败：未找到 xclip / wl-copy");
        }
    }

    fn request_editor(&mut self) {
        if self.sync_running {
            self.set_error("正在同步缓存，请等待同步完成后再编辑");
            return;
        }
        let Some(item) = self.current_item().cloned() else {
            self.set_error("没有选中的笔记");
            return;
        };
        if item.page_type == "folder" {
            self.set_error("文件夹没有可打开的内容");
            return;
        }
        match self.current_markdown() {
            Some(md) if !md.is_empty() => {
                self.editor_context = Some(EditorContext {
                    page_id: item.id.clone(),
                    base: md.clone(),
                    opened: md.clone(),
                });
                self.editor_request = Some((item.id.clone(), md));
                let editor = crate::config::resolve_editor(&crate::config::load_config());
                self.set_status(format!(
                    "在 {} 中编辑: {}（保存退出后确认回传）",
                    editor, item.title
                ));
            }
            _ => self.set_error("当前笔记内容尚未加载，按 r 重试"),
        }
    }

    fn start_sync(&mut self) {
        if self.write_busy_error() {
            return;
        }
        if self.sync_running {
            self.set_status("同步进行中…");
            return;
        }
        self.sync_running = true;
        self.set_status("开始同步缓存（增量）…");
        self.push_log(LogLevel::Info, "开始后台同步缓存（增量）…");
        let cache_snapshot = self.cache.clone();
        let api_base = self.api.base_url().to_string();
        let api_token = self.api.token().to_string();
        let root_pages = crate::config::load_config().root_pages;
        let tx = self.sync_tx.clone();
        std::thread::spawn(move || {
            let mut api = FlowUsApi::new(&api_base, &api_token);
            api.set_quiet(true);
            let mut plan = String::from("unknown");
            if let Ok(ws) = api.workspace_overview() {
                if let Some(p) = ws.get("plan_type").and_then(|x| x.as_str()) {
                    plan = p.to_string();
                }
            }
            let is_free = plan.eq_ignore_ascii_case("free");
            let (workers, delay_ms) = if is_free { (2usize, 350u64) } else { (4usize, 110u64) };
            api.set_min_interval_ms(delay_ms);
            let mut cache = cache_snapshot;
            let mut notify = |msg: String| {
                let _ = tx.send(SyncMsg::Progress(msg));
            };
            let res = crate::sync::run_sync(
                &api,
                &mut cache,
                &root_pages,
                workers,
                false,
                &mut notify,
            );
            let _ = tx.send(SyncMsg::Done { res, cache });
        });
    }

    fn after_cache_reload(&mut self) {
        let cur_id = self.current_item().map(|i| i.id.clone());
        let Some((kind, parent_id, query)) = self
            .stack
            .last()
            .map(|l| (l.kind, l.parent_id.clone(), l.query.clone()))
        else {
            return;
        };
        let new_items = match kind {
            ViewKind::Workspace => self.cache.root_pages(),
            ViewKind::Children => parent_id
                .as_deref()
                .map(|pid| self.cache.children_of(pid))
                .unwrap_or_default(),
            ViewKind::Search => query
                .as_deref()
                .map(|q| self.cache.local_search(q))
                .unwrap_or_default(),
        };
        if let Some(level) = self.stack.last_mut() {
            let was_first = level.selected == 0;
            level.items = new_items;
            if was_first {
                level.selected = 0;
                level.scroll = 0;
            } else if let Some(id) = cur_id {
                if let Some(pos) = level.items.iter().position(|i| i.id == id) {
                    level.selected = pos;
                } else {
                    level.selected = level.selected.min(level.items.len().saturating_sub(1));
                }
                level.scroll = level.scroll.min(level.selected);
            } else {
                level.selected = level.selected.min(level.items.len().saturating_sub(1));
                level.scroll = level.scroll.min(level.selected);
            }
        }
        if let Some(item) = self.current_item().cloned() {
            if let Some(doc) = self.cache.markdown.get(&item.id).cloned() {
                let same = self
                    .preview
                    .item
                    .as_ref()
                    .map(|p| p.id == item.id)
                    .unwrap_or(false);
                if same {
                    self.preview.markdown = doc.markdown;
                    self.preview.last_edited_time = doc.last_edited_time;
                    self.preview.from_cache = true;
                    self.preview.loading = false;
                    self.preview.error = None;
                    self.preview.visual = None;
                    self.preview.dirty = true;
                }
            }
        }
    }

    pub fn take_editor_request(&mut self) -> Option<(String, String)> {
        self.editor_request.take()
    }

    pub fn finish_editor(&mut self, edited: String) {
        let Some(ctx) = self.editor_context.take() else {
            return;
        };
        if edited == ctx.opened {
            self.set_status("未修改内容");
            return;
        }
        self.pending_edit = Some(PendingEdit {
            page_id: ctx.page_id,
            base: ctx.base,
            edited,
            error: None,
        });
        self.set_status("检测到修改：按 y 确认回传 FlowUs · n 放弃 · e 继续编辑");
    }

    pub fn fail_editor(&mut self, err: String) {
        self.editor_context = None;
        self.set_error(format!("启动编辑器失败: {}", err));
    }

    fn reedit_pending(&mut self) {
        let Some(p) = self.pending_edit.clone() else {
            return;
        };
        self.editor_context = Some(EditorContext {
            page_id: p.page_id.clone(),
            base: p.base.clone(),
            opened: p.edited.clone(),
        });
        self.editor_request = Some((p.page_id.clone(), p.edited.clone()));
        let editor = crate::config::resolve_editor(&crate::config::load_config());
        self.set_status(format!("继续在 {} 中编辑…", editor));
    }

    fn confirm_upload(&mut self) {
        let Some(p) = self.pending_edit.clone() else {
            return;
        };
        if self.write_busy_error() {
            return;
        }
        if self.sync_running {
            self.set_error("正在同步缓存，请等待同步完成后再回传");
            return;
        }
        self.start_writeback_async(p.page_id, p.base, p.edited);
    }

    fn start_writeback_async(&mut self, page_id: String, base: String, local: String) {
        if self.write_busy_error() {
            return;
        }
        if self.sync_running {
            self.set_error("正在同步缓存，请等待同步完成后再回传");
            return;
        }
        let title = self
            .preview
            .item
            .as_ref()
            .filter(|i| i.id == page_id)
            .map(|i| i.title.clone())
            .or_else(|| self.cache.pages.get(&page_id).map(|p| p.title.clone()))
            .unwrap_or_else(|| page_id.clone());
        let label = format!("回传 {}", title);
        self.write_task = Some(WriteTaskState {
            label: label.clone(),
            current: 0,
            total: 0,
        });
        self.set_status(format!("正在回传 FlowUs: {} …", page_id));
        let api = Arc::clone(&self.api);
        let tx = self.write_tx.clone();
        thread::spawn(move || {
            let _ = tx.send(WriteMsg::Progress {
                label: label.clone(),
                current: 0,
                total: 0,
            });
            match api.page_markdown(&page_id) {
                Err(e) => {
                    let _ = tx.send(WriteMsg::Done(WriteOutcome::Edited {
                        page_id,
                        res: Err(format!("回写前获取远端内容失败: {}", e)),
                    }));
                }
                Ok((remote, _)) => {
                    if remote != base {
                        let _ = tx.send(WriteMsg::Done(WriteOutcome::EditConflict {
                            page_id,
                            base,
                            local,
                            remote,
                        }));
                    } else {
                        let res = crate::edit::writeback_with_remote(
                            &api, &page_id, &base, &local, &remote,
                        );
                        let _ = tx.send(WriteMsg::Done(WriteOutcome::Edited {
                            page_id,
                            res,
                        }));
                    }
                }
            }
        });
    }

    fn open_merge_conflict(
        &mut self,
        page_id: String,
        base: String,
        local: String,
        remote: String,
    ) {
        let title = self
            .preview
            .item
            .as_ref()
            .filter(|i| i.id == page_id)
            .map(|i| i.title.clone())
            .or_else(|| self.cache.pages.get(&page_id).map(|p| p.title.clone()))
            .unwrap_or_else(|| page_id.clone());
        let result = crate::merge::merge3(&base, &remote, &local);
        let conflicts = crate::merge::conflict_count(&result);
        self.pending_edit = Some(PendingEdit {
            page_id: page_id.clone(),
            base: base.clone(),
            edited: local.clone(),
            error: None,
        });
        self.merge = Some(MergeState {
            kind: MergeKind::Edit,
            page_id,
            title,
            base,
            remote,
            local,
            result,
            remote_time: String::new(),
            pane: 1,
            scrolls: [0, 0, 0],
            view_height: 10,
            current_conflict: usize::MAX,
        });
        let msg = format!(
            "检测到远端变化：三方合并 {} 处冲突 · Tab 切窗格 · [ ] 跳冲突 · r 远程 / l 本地 / B 两者 · y 回传 · Esc 返回",
            conflicts
        );
        self.set_status(msg.clone());
        self.push_log(LogLevel::Warn, msg);
    }

    fn start_merge_fetch(
        &mut self,
        kind: MergeKind,
        page_id: String,
        title: String,
        base: String,
        local: String,
    ) {
        if self.write_busy_error() {
            return;
        }
        let label = format!("获取远程内容 {}", title);
        self.write_task = Some(WriteTaskState {
            label: label.clone(),
            current: 0,
            total: 0,
        });
        self.set_status(format!("正在获取远程内容: {} …", title));
        self.push_log(LogLevel::Info, format!("获取远程内容: {}", title));
        let api = Arc::clone(&self.api);
        let tx = self.write_tx.clone();
        thread::spawn(move || {
            let res = api.page_markdown(&page_id).map_err(|e| e.to_string());
            let _ = tx.send(WriteMsg::Done(WriteOutcome::MergeFetched {
                page_id,
                title,
                kind,
                base,
                local,
                res,
            }));
        });
    }

    fn start_merge_from_pending(&mut self) {
        let Some(p) = self.pending_edit.clone() else {
            self.set_status("没有待合并的本地编辑");
            return;
        };
        let title = self
            .preview
            .item
            .as_ref()
            .filter(|i| i.id == p.page_id)
            .map(|i| i.title.clone())
            .or_else(|| self.cache.pages.get(&p.page_id).map(|p| p.title.clone()))
            .unwrap_or_else(|| p.page_id.clone());
        self.start_merge_fetch(
            MergeKind::Edit,
            p.page_id,
            title,
            p.base,
            p.edited,
        );
    }

    fn start_compare_merge(&mut self) {
        if self.write_busy_error() {
            return;
        }
        let Some(item) = self.current_item().cloned() else {
            self.set_error("没有选中的条目");
            return;
        };
        if is_folder_like(&item) {
            self.set_error("文件夹不支持文本比对");
            return;
        }
        let Some(doc) = self.cache.markdown.get(&item.id).cloned() else {
            self.set_error("当前页面没有本地缓存内容，请先同步缓存或打开预览");
            return;
        };
        self.start_merge_fetch(
            MergeKind::Compare,
            item.id.clone(),
            item.title.clone(),
            doc.markdown.clone(),
            doc.markdown,
        );
    }

    fn open_merge_from_fetch(
        &mut self,
        page_id: String,
        title: String,
        kind: MergeKind,
        base: String,
        local: String,
        res: Result<(String, String), String>,
    ) {
        match res {
            Ok((remote, remote_time)) => {
                let result = crate::merge::merge3(&base, &remote, &local);
                let conflicts = crate::merge::conflict_count(&result);
                self.merge = Some(MergeState {
                    kind,
                    page_id,
                    title: title.clone(),
                    base,
                    remote,
                    local,
                    result,
                    remote_time,
                    pane: 1,
                    scrolls: [0, 0, 0],
                    view_height: 10,
                    current_conflict: usize::MAX,
                });
                let msg = match kind {
                    MergeKind::Edit => format!(
                        "三方合并完成（{} 处冲突）· Tab 切窗格 · [ ] 跳冲突 · r 远程 / l 本地 / B 两者 · y 回传 · Esc 返回",
                        conflicts
                    ),
                    MergeKind::Compare => {
                        "远程/本地比对 · 左侧远程 / 中间结果 / 右侧本地 · y 应用结果到本地缓存 · Esc 返回".to_string()
                    }
                };
                self.set_status(msg.clone());
                self.push_log(LogLevel::Info, msg);
            }
            Err(e) => {
                self.set_error(format!("获取远程内容失败: {}", e));
            }
        }
    }

    fn close_merge(&mut self) {
        self.merge = None;
        if self.pending_edit.is_some() {
            self.set_status("返回待回传编辑：y 回传 · m 三方合并 · e 继续编辑 · n 放弃");
        } else {
            self.set_status("退出合并视图");
        }
    }

    fn merge_scroll_by(&mut self, delta: i32) {
        if let Some(m) = &mut self.merge {
            let pane = m.pane.min(2);
            let count = m.pane_line_count(pane);
            let max = count.saturating_sub(m.view_height.max(1)) as i32;
            let cur = m.scrolls[pane] as i32;
            m.scrolls[pane] = (cur + delta).clamp(0, max.max(0)) as usize;
        }
    }

    fn merge_set_pane(&mut self, pane: usize) {
        let Some(m) = &mut self.merge else {
            return;
        };
        m.pane = pane.min(2);
        let name = match m.pane {
            0 => "远程",
            1 => "结果",
            _ => "本地",
        };
        self.set_status(format!("当前窗格: {} · j/k 滚动 · Tab 切换", name));
    }

    fn merge_cycle_pane(&mut self, delta: i32) {
        let Some(m) = &self.merge else {
            return;
        };
        let next = ((m.pane as i32 + delta).rem_euclid(3)) as usize;
        self.merge_set_pane(next);
    }

    fn merge_jump_conflict(&mut self, forward: bool) {
        let Some(m) = &self.merge else {
            return;
        };
        let blocks = crate::merge::conflict_blocks(&m.result);
        if blocks.is_empty() {
            self.set_status("当前结果没有冲突");
            return;
        }
        let cur = m.current_conflict;
        let next = if cur >= blocks.len() {
            if forward { 0 } else { blocks.len() - 1 }
        } else if forward {
            (cur + 1) % blocks.len()
        } else {
            (cur + blocks.len() - 1) % blocks.len()
        };
        let start = blocks[next].start;
        if let Some(m) = &mut self.merge {
            m.current_conflict = next;
            m.pane = 1;
            let target = start.saturating_sub(2);
            m.scrolls[1] = target;
        }
        self.set_status(format!(
            "冲突 {}/{}（第 {} 行）· r 采用远程 · l 采用本地 · B 两者",
            next + 1,
            blocks.len(),
            start + 1
        ));
    }

    fn merge_resolve(&mut self, choice: crate::merge::ConflictChoice) {
        let Some(m) = self.merge.clone() else {
            return;
        };
        let blocks = crate::merge::conflict_blocks(&m.result);
        if blocks.is_empty() {
            self.set_status("当前没有未解决的冲突");
            return;
        }
        let idx = if m.current_conflict < blocks.len() {
            m.current_conflict
        } else {
            0
        };
        let Some(new_result) = crate::merge::resolve_conflict(&m.result, idx, choice) else {
            return;
        };
        let row = blocks[idx].start;
        let remaining = crate::merge::conflict_count(&new_result);
        if let Some(mut mut_state) = self.merge.take() {
            mut_state.result = new_result;
            mut_state.pane = 1;
            mut_state.scrolls[1] = row.saturating_sub(2);
            if remaining == 0 {
                mut_state.current_conflict = usize::MAX;
            } else {
                mut_state.current_conflict = idx.min(remaining - 1);
            }
            self.merge = Some(mut_state);
        }
        let choice_name = match choice {
            crate::merge::ConflictChoice::Remote => "远程",
            crate::merge::ConflictChoice::Local => "本地",
            crate::merge::ConflictChoice::Both => "远程+本地",
        };
        if remaining == 0 {
            self.set_status(format!(
                "已采用{} · 冲突已全部解决，按 y 应用",
                choice_name
            ));
        } else {
            self.set_status(format!(
                "已采用{} · 剩余 {} 处冲突 · [ ] 跳转",
                choice_name, remaining
            ));
        }
    }

    fn confirm_merge(&mut self) {
        let Some(m) = self.merge.clone() else {
            return;
        };
        let conflicts = crate::merge::conflict_count(&m.result);
        if conflicts > 0 {
            self.set_error(format!(
                "仍有 {} 处冲突未解决：] / [ 跳转，r 取远程，l 取本地，B 取两者",
                conflicts
            ));
            return;
        }
        match m.kind {
            MergeKind::Compare => {
                self.cache.put_markdown(
                    &m.page_id,
                    m.result.clone(),
                    m.remote_time.clone(),
                );
                if let Some(page) = self.cache.pages.get_mut(&m.page_id) {
                    if !m.remote_time.is_empty() {
                        page.last_edited_time = m.remote_time.clone();
                    }
                }
                for level in &mut self.stack {
                    for item in &mut level.items {
                        if item.id == m.page_id && !m.remote_time.is_empty() {
                            item.last_edited_time = m.remote_time.clone();
                        }
                    }
                }
                let same_preview = self
                    .preview
                    .item
                    .as_ref()
                    .map(|i| i.id == m.page_id)
                    .unwrap_or(false);
                if same_preview {
                    if let Some(item) = self.preview.item.as_mut() {
                        if !m.remote_time.is_empty() {
                            item.last_edited_time = m.remote_time.clone();
                        }
                    }
                    self.preview.markdown = m.result.clone();
                    self.preview.last_edited_time = m.remote_time.clone();
                    self.preview.from_cache = true;
                    self.preview.loading = false;
                    self.preview.error = None;
                    self.preview.visual = None;
                    self.preview.dirty = true;
                }
                self.cache.save();
                self.cache_dirty = false;
                self.merge = None;
                self.set_status("已应用合并结果到本地缓存（未上传 FlowUs）");
            }
            MergeKind::Edit => {
                let page_id = m.page_id.clone();
                let base = m.remote.clone();
                let local = m.result.clone();
                self.pending_edit = Some(PendingEdit {
                    page_id: page_id.clone(),
                    base: base.clone(),
                    edited: local.clone(),
                    error: None,
                });
                self.merge = None;
                self.start_writeback_async(page_id, base, local);
            }
        }
    }

    fn handle_merge_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let page = self.merge.as_ref().map(|m| m.view_height.max(1) as i32).unwrap_or(1);
        let half = (page / 2).max(1);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => self.close_merge(),
            KeyCode::Char('c') if ctrl => self.close_merge(),
            KeyCode::Tab => self.merge_cycle_pane(1),
            KeyCode::BackTab => self.merge_cycle_pane(-1),
            KeyCode::Char('1') => self.merge_set_pane(0),
            KeyCode::Char('2') => self.merge_set_pane(1),
            KeyCode::Char('3') => self.merge_set_pane(2),
            KeyCode::Char('j') | KeyCode::Down => self.merge_scroll_by(1),
            KeyCode::Char('k') | KeyCode::Up => self.merge_scroll_by(-1),
            KeyCode::Char('J') => self.merge_scroll_by(5),
            KeyCode::Char('K') => self.merge_scroll_by(-5),
            KeyCode::Char('d') if ctrl => self.merge_scroll_by(half),
            KeyCode::Char('u') if ctrl => self.merge_scroll_by(-half),
            KeyCode::Char('f') if ctrl => self.merge_scroll_by(page),
            KeyCode::Char('b') if ctrl => self.merge_scroll_by(-page),
            KeyCode::Char(' ') => self.merge_scroll_by(page),
            KeyCode::Char('b') => self.merge_scroll_by(-page),
            KeyCode::PageDown => self.merge_scroll_by(page),
            KeyCode::PageUp => self.merge_scroll_by(-page),
            KeyCode::Char('g') | KeyCode::Home => {
                if let Some(m) = &mut self.merge {
                    let p = m.pane.min(2);
                    m.scrolls[p] = 0;
                }
            }
            KeyCode::Char('G') | KeyCode::End => {
                if let Some(m) = &mut self.merge {
                    let p = m.pane.min(2);
                    let count = m.pane_line_count(p);
                    m.scrolls[p] = count.saturating_sub(m.view_height.max(1));
                }
            }
            KeyCode::Char('[') => self.merge_jump_conflict(false),
            KeyCode::Char(']') => self.merge_jump_conflict(true),
            KeyCode::Char('r') => self.merge_resolve(crate::merge::ConflictChoice::Remote),
            KeyCode::Char('l') => self.merge_resolve(crate::merge::ConflictChoice::Local),
            KeyCode::Char('B') => self.merge_resolve(crate::merge::ConflictChoice::Both),
            KeyCode::Char('y') => self.confirm_merge(),
            _ => {}
        }
    }

    fn handle_edit_done(
        &mut self,
        page_id: &str,
        res: Result<crate::edit::EditResult, String>,
    ) {
        match res {
            Ok(res) => {
                self.cache.put_markdown(
                    page_id,
                    res.markdown.clone(),
                    res.last_edited_time.clone(),
                );
                if let Some(page) = self.cache.pages.get_mut(page_id) {
                    page.last_edited_time = res.last_edited_time.clone();
                }
                for level in &mut self.stack {
                    for item in &mut level.items {
                        if item.id == page_id {
                            item.last_edited_time = res.last_edited_time.clone();
                        }
                    }
                }
                let same_preview = self
                    .preview
                    .item
                    .as_ref()
                    .map(|i| i.id == page_id)
                    .unwrap_or(false);
                if same_preview {
                    if let Some(item) = self.preview.item.as_mut() {
                        item.last_edited_time = res.last_edited_time.clone();
                    }
                    self.preview.markdown = res.markdown.clone();
                    self.preview.last_edited_time = res.last_edited_time.clone();
                    self.preview.from_cache = false;
                    self.preview.loading = false;
                    self.preview.error = None;
                    self.preview.visual = None;
                    self.preview.dirty = true;
                }
                self.cache.save();
                self.cache_dirty = false;
                self.pending_edit = None;
                let msg = format!(
                    "已回传 FlowUs（{} 旧块 → {} 新块）· 原文备份: {}",
                    res.old_blocks, res.new_blocks, res.backup_path
                );
                self.set_status(msg.clone());
                self.push_log(LogLevel::Success, msg);
            }
            Err(e) => {
                if let Some(pe) = self.pending_edit.as_mut() {
                    if pe.page_id == page_id {
                        pe.error = Some(e.clone());
                    }
                }
                self.set_error(format!(
                    "回传失败: {}（y 重试 · n 放弃 · e 继续编辑）",
                    e
                ));
            }
        }
    }

    fn preview_content_bounds(&self) -> (usize, usize) {
        let len = self.preview.rendered.len();
        if len == 0 {
            return (0, 0);
        }
        let start = self.preview.content_start.min(len - 1);
        (start, len - 1)
    }

    fn preview_cursor(&self) -> usize {
        let len = self.preview.rendered.len();
        if len == 0 {
            return 0;
        }
        let (start, end) = self.preview_content_bounds();
        self.preview.cursor.clamp(start, end)
    }

    fn preview_line_content(&self, idx: usize) -> String {
        let len = self.preview.rendered.len();
        if len == 0 || idx >= len {
            return String::new();
        }
        let kind = self
            .preview
            .meta
            .get(idx)
            .map(|m| m.kind)
            .unwrap_or(BlockKind::Other);
        rendered_line_content(&self.preview.rendered[idx], kind)
    }

    fn preview_line_char_len(&self, idx: usize) -> usize {
        self.preview_line_content(idx).chars().count()
    }

    fn clamp_preview_cursor_col(&mut self) {
        let idx = self.preview_cursor();
        let max = self.preview_line_char_len(idx);
        if self.preview.cursor_col > max {
            self.preview.cursor_col = max;
        }
    }

    fn move_preview_col(&mut self, delta: i64) {
        if self.preview.rendered.is_empty() {
            return;
        }
        let idx = self.preview_cursor();
        let max = self.preview_line_char_len(idx);
        let cur = self.preview.cursor_col.min(max) as i64;
        self.preview.cursor_col = (cur + delta).clamp(0, max as i64) as usize;
        self.update_preview_cursor_status();
    }

    fn set_preview_col(&mut self, col: usize) {
        if self.preview.rendered.is_empty() {
            return;
        }
        let idx = self.preview_cursor();
        let max = self.preview_line_char_len(idx);
        self.preview.cursor_col = col.min(max);
    }

    fn set_preview_col_first_non_space(&mut self) {
        if self.preview.rendered.is_empty() {
            return;
        }
        let idx = self.preview_cursor();
        let content = self.preview_line_content(idx);
        let col = content.chars().position(|c| !c.is_whitespace()).unwrap_or(0);
        self.preview.cursor_col = col;
    }

    fn set_preview_col_end(&mut self) {
        if self.preview.rendered.is_empty() {
            return;
        }
        let idx = self.preview_cursor();
        let max = self.preview_line_char_len(idx);
        self.preview.cursor_col = max.saturating_sub(1);
    }

    fn ensure_preview_cursor_visible(&mut self) {
        let len = self.preview.rendered.len();
        if len == 0 {
            self.preview.cursor = 0;
            return;
        }
        let (start, end) = self.preview_content_bounds();
        let c = self.preview.cursor.clamp(start, end);
        self.preview.cursor = c;
        let height = self.preview.view_height.max(1);
        if c < self.preview.scroll {
            self.preview.scroll = c;
        } else if c >= self.preview.scroll + height {
            self.preview.scroll = c + 1 - height;
        }
        let max_scroll = len.saturating_sub(height);
        if self.preview.scroll > max_scroll {
            self.preview.scroll = max_scroll;
        }
    }

    fn ensure_preview_cursor_ready(&mut self) {
        let len = self.preview.rendered.len();
        if len == 0 {
            self.preview.cursor = 0;
            self.preview.cursor_col = 0;
            return;
        }
        let (start, end) = self.preview_content_bounds();
        if self.preview.cursor < start || self.preview.cursor > end {
            self.preview.cursor = self.preview.scroll.clamp(start, end);
            self.preview.cursor_col = 0;
        }
        self.ensure_preview_cursor_visible();
        self.clamp_preview_cursor_col();
    }

    fn focus_preview_cursor_from_view(&mut self) {
        let len = self.preview.rendered.len();
        if len == 0 {
            self.preview.cursor = 0;
            self.preview.cursor_col = 0;
            return;
        }
        let (start, end) = self.preview_content_bounds();
        let height = self.preview.view_height.max(1);
        let scroll = self.preview.scroll;
        if self.preview.cursor < start
            || self.preview.cursor > end
            || self.preview.cursor < scroll
            || self.preview.cursor >= scroll + height
        {
            self.preview.cursor = scroll.clamp(start, end);
            self.preview.cursor_col = 0;
        }
        self.ensure_preview_cursor_ready();
    }

    fn set_preview_cursor(&mut self, idx: usize) {
        let len = self.preview.rendered.len();
        if len == 0 {
            self.preview.cursor = 0;
            return;
        }
        let (start, end) = self.preview_content_bounds();
        self.preview.cursor = idx.clamp(start, end);
        self.ensure_preview_cursor_visible();
        self.clamp_preview_cursor_col();
    }

    fn move_preview_cursor(&mut self, delta: i64) {
        let len = self.preview.rendered.len();
        if len == 0 {
            return;
        }
        let (start, end) = self.preview_content_bounds();
        let cur = self.preview_cursor() as i64;
        let next = (cur + delta).clamp(start as i64, end as i64) as usize;
        self.preview.cursor = next;
        self.ensure_preview_cursor_visible();
        self.clamp_preview_cursor_col();
        self.update_preview_cursor_status();
    }

    fn update_preview_cursor_status(&mut self) {
        if self.preview.rendered.is_empty() {
            return;
        }
        let (start, end) = self.preview_content_bounds();
        let c = self.preview_cursor();
        self.set_status(format!(
            "行 {}/{} · y 复制 · v/V 可视选择 · gg/G 首尾",
            c - start + 1,
            end - start + 1
        ));
    }

    fn preview_rendered_blank(&self, idx: usize) -> bool {
        self.preview
            .rendered
            .get(idx)
            .map(|l| line_plain_text(l).trim().is_empty())
            .unwrap_or(true)
    }

    fn rendered_paragraph_range(&self, include_blank: bool) -> (usize, usize) {
        let len = self.preview.rendered.len();
        if len == 0 {
            return (0, 0);
        }
        let (start, end) = self.preview_content_bounds();
        let cur = self.preview_cursor();
        let mut seed = cur;
        if self.preview_rendered_blank(seed) {
            if let Some(j) = (seed + 1..=end).find(|&j| !self.preview_rendered_blank(j)) {
                seed = j;
            } else if let Some(j) = (start..seed).rev().find(|&j| !self.preview_rendered_blank(j)) {
                seed = j;
            } else {
                return (cur, cur);
            }
        }
        let mut lo = seed;
        while lo > start && !self.preview_rendered_blank(lo - 1) {
            lo -= 1;
        }
        let mut hi = seed;
        while hi < end && !self.preview_rendered_blank(hi + 1) {
            hi += 1;
        }
        if include_blank && hi < end && self.preview_rendered_blank(hi + 1) {
            hi += 1;
        }
        (lo, hi)
    }

    fn next_paragraph_boundary(&self, from: usize, forward: bool) -> usize {
        let len = self.preview.rendered.len();
        if len == 0 {
            return 0;
        }
        let (start, end) = self.preview_content_bounds();
        if forward {
            let mut i = from;
            while i < end {
                i += 1;
                if self.preview_rendered_blank(i) {
                    return i;
                }
            }
            end
        } else {
            let mut i = from;
            while i > start {
                i -= 1;
                if self.preview_rendered_blank(i) {
                    return i;
                }
            }
            start
        }
    }

    fn rendered_range_for_sources(&self, slo: usize, shi: usize) -> Option<(usize, usize)> {
        if self.preview.rendered.is_empty() {
            return None;
        }
        let (start, end) = self.preview_content_bounds();
        let mut first: Option<usize> = None;
        let mut last: Option<usize> = None;
        for i in start..=end {
            if let Some(src) = self.preview.meta.get(i).and_then(|m| m.source_line) {
                if src >= slo && src <= shi {
                    if first.is_none() {
                        first = Some(i);
                    }
                    last = Some(i);
                }
            }
        }
        first.zip(last)
    }

    fn finish_preview_copy(&mut self, text: &str, line_count: usize) {
        if text.is_empty() {
            self.set_status("复制内容为空");
            return;
        }
        if copy_to_clipboard(text) {
            let chars = text.chars().count();
            self.preview.pending_yank = None;
            self.set_status(format!("已复制 {} 行（{} 字符）", line_count, chars));
        } else {
            self.set_error("复制失败：未找到 xclip / wl-copy");
        }
    }

    fn copy_raw_source_range(&mut self, slo: usize, shi: usize) {
        let source: Vec<&str> = self.preview.markdown.lines().collect();
        if source.is_empty() {
            self.set_error("当前没有可复制内容");
            return;
        }
        let lo = slo.min(source.len() - 1);
        let hi = shi.min(source.len() - 1).max(lo);
        let text = source[lo..=hi].join("\n");
        let lines = hi - lo + 1;
        self.finish_preview_copy(&text, lines);
    }

    fn copy_rendered_range(&mut self, lo: usize, hi: usize) {
        let len = self.preview.rendered.len();
        if len == 0 {
            self.set_error("当前没有可复制内容");
            return;
        }
        let (start, end) = self.preview_content_bounds();
        let lo = lo.max(start).min(end);
        let hi = hi.max(lo).min(end);
        if self.preview_copy_raw {
            let mut src_range: Option<(usize, usize)> = None;
            for i in lo..=hi {
                if let Some(src) = self.preview.meta.get(i).and_then(|m| m.source_line) {
                    src_range = Some(match src_range {
                        None => (src, src),
                        Some((a, b)) => (a.min(src), b.max(src)),
                    });
                }
            }
            if let Some((slo, shi)) = src_range {
                self.copy_raw_source_range(slo, shi);
                return;
            }
        }
        let mut out: Vec<String> = Vec::new();
        let mut last_logical: Option<usize> = None;
        for i in lo..=hi {
            if let Some(m) = self.preview.meta.get(i) {
                if let Some(id) = m.logical_line {
                    if last_logical != Some(id) {
                        out.push(
                            self.preview
                                .logical_plain
                                .get(id)
                                .cloned()
                                .unwrap_or_default(),
                        );
                        last_logical = Some(id);
                    }
                } else if m.kind == BlockKind::Other && m.source_line.is_none() {
                    let plain = strip_render_prefix(&line_plain_text(&self.preview.rendered[i]));
                    out.push(plain);
                    last_logical = None;
                }
            }
        }
        let text = out.join("\n");
        let lines = out.len();
        self.finish_preview_copy(&text, lines);
    }

    fn copy_source_range(&mut self, slo: usize, shi: usize) {
        if self.preview_copy_raw {
            self.copy_raw_source_range(slo, shi);
        } else if let Some((lo, hi)) = self.rendered_range_for_sources(slo, shi) {
            self.copy_rendered_range(lo, hi);
        } else if self.preview.markdown.is_empty() {
            let (lo, hi) = self.rendered_paragraph_range(false);
            self.copy_rendered_range(lo, hi);
        } else {
            self.set_error("所选内容在预览中不可见");
        }
    }

    fn preview_cursor_source_line(&self) -> Option<usize> {
        let len = self.preview.meta.len();
        if len == 0 {
            return None;
        }
        let cur = self.preview_cursor().min(len - 1);
        if let Some(src) = self.preview.meta[cur].source_line {
            return Some(src);
        }
        for i in (0..cur).rev() {
            if let Some(src) = self.preview.meta[i].source_line {
                return Some(src);
            }
        }
        for i in (cur + 1)..len {
            if let Some(src) = self.preview.meta[i].source_line {
                return Some(src);
            }
        }
        None
    }

    fn apply_yank_text_object(&mut self, ch: char, around: bool) {
        let cur_src = self.preview_cursor_source_line();
        match ch {
            'p' => {
                let range = {
                    let lines: Vec<&str> = self.preview.markdown.lines().collect();
                    if lines.is_empty() {
                        None
                    } else {
                        cur_src.and_then(|c| source_paragraph_range(&lines, c, around))
                    }
                };
                if let Some((lo, hi)) = range {
                    self.copy_source_range(lo, hi);
                } else {
                    let (lo, hi) = self.rendered_paragraph_range(around);
                    self.copy_rendered_range(lo, hi);
                }
            }
            'c' => {
                let lines: Vec<&str> = self.preview.markdown.lines().collect();
                let range = cur_src.and_then(|c| source_code_block_range(&lines, c));
                let Some((fs, fe)) = range else {
                    self.set_error("当前行不在代码块中");
                    return;
                };
                if around {
                    self.copy_source_range(fs, fe);
                } else if fe > fs + 1 {
                    self.copy_source_range(fs + 1, fe - 1);
                } else {
                    self.set_error("代码块为空");
                }
            }
            's' => {
                let lines: Vec<&str> = self.preview.markdown.lines().collect();
                let range = cur_src.and_then(|c| source_heading_section_range(&lines, c, around));
                let Some((lo, hi)) = range else {
                    self.set_error("当前行不在标题小节中");
                    return;
                };
                self.copy_source_range(lo, hi);
            }
            'l' => {
                let lines: Vec<&str> = self.preview.markdown.lines().collect();
                let range = cur_src.and_then(|c| source_list_item_range(&lines, c, around));
                let Some((lo, hi)) = range else {
                    self.set_error("当前行不在列表项中");
                    return;
                };
                self.copy_source_range(lo, hi);
            }
            'w' => {
                let idx = self.preview_cursor();
                let content = self.preview_line_content(idx);
                let char_len = content.chars().count();
                if char_len == 0 {
                    self.set_status("复制内容为空");
                    return;
                }
                let col = self.preview.cursor_col.min(char_len - 1);
                let Some((start, end)) = word_range_in_line(&content, col, around) else {
                    self.set_status("复制内容为空");
                    return;
                };
                let chars: Vec<char> = content.chars().collect();
                let text: String = chars[start..=end].iter().collect();
                self.finish_preview_copy(&text, 1);
            }
            _ => self.set_error("未知文本对象（p 段落 / c 代码块 / s 小节 / l 列表项 / w 单词）"),
        }
    }

    fn start_yank_operator(&mut self, count: Option<usize>) {
        if self.preview.rendered.is_empty() {
            self.set_error("当前没有可复制的预览内容");
            return;
        }
        let count = count.unwrap_or(1);
        self.preview.pending_g = false;
        self.preview.pending_yank = Some(YankPending {
            stage: YankStage::Operator,
            op_count: count.max(1),
            num: 0,
            has_num: false,
        });
        self.set_status("y: 等待动作（yy 当前行 · yip 段落 · yic 代码块 · yj/yk 多行 · yG 到末尾）");
    }

    fn handle_pending_yank_key(&mut self, key: KeyEvent) {
        let Some(mut pending) = self.preview.pending_yank else {
            return;
        };
        if key.code == KeyCode::Esc {
            self.preview.pending_yank = None;
            self.set_status("已取消 y 操作");
            return;
        }
        match pending.stage {
            YankStage::Operator => {
                if let KeyCode::Char(c) = key.code {
                    if c.is_ascii_digit() && (c != '0' || pending.has_num) {
                        let d = c.to_digit(10).unwrap_or(0) as usize;
                        pending.num = if pending.has_num {
                            pending.num.saturating_mul(10).saturating_add(d)
                        } else {
                            d
                        }
                        .min(9999);
                        pending.has_num = true;
                        self.preview.pending_yank = Some(pending);
                        self.set_status(format!("y: 计数 {}", pending.num));
                        return;
                    }
                }
                match key.code {
                    KeyCode::Char('y') => {
                        let n = pending.total_count();
                        let cur = self.preview_cursor();
                        let (_, end) = self.preview_content_bounds();
                        let hi = cur.saturating_add(n.saturating_sub(1)).min(end);
                        self.preview.pending_yank = None;
                        self.copy_rendered_range(cur, hi);
                    }
                    KeyCode::Char('j') | KeyCode::Down => {
                        let n = pending.total_count();
                        let cur = self.preview_cursor();
                        let (_, end) = self.preview_content_bounds();
                        let hi = cur.saturating_add(n).min(end);
                        self.preview.pending_yank = None;
                        self.copy_rendered_range(cur, hi);
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        let n = pending.total_count();
                        let cur = self.preview_cursor();
                        let (start, _) = self.preview_content_bounds();
                        let lo = cur.saturating_sub(n).max(start);
                        self.preview.pending_yank = None;
                        self.copy_rendered_range(lo, cur);
                    }
                    KeyCode::Char('G') => {
                        let cur = self.preview_cursor();
                        let (start, end) = self.preview_content_bounds();
                        let target = if pending.has_num {
                            let line_no = pending
                                .op_count
                                .saturating_mul(pending.num)
                                .max(1);
                            start.saturating_add(line_no.saturating_sub(1)).min(end)
                        } else {
                            end
                        };
                        self.preview.pending_yank = None;
                        if target >= cur {
                            self.copy_rendered_range(cur, target);
                        } else {
                            self.copy_rendered_range(target, cur);
                        }
                    }
                    KeyCode::Char('g') => {
                        pending.stage = YankStage::G;
                        self.preview.pending_yank = Some(pending);
                        self.set_status("y g: 再按 g 复制到文首");
                    }
                    KeyCode::Char('}') => {
                        let n = pending.total_count();
                        let cur = self.preview_cursor();
                        let mut target = cur;
                        for _ in 0..n {
                            target = self.next_paragraph_boundary(target, true);
                        }
                        self.preview.pending_yank = None;
                        self.copy_rendered_range(cur, target.max(cur));
                    }
                    KeyCode::Char('{') => {
                        let n = pending.total_count();
                        let cur = self.preview_cursor();
                        let mut target = cur;
                        for _ in 0..n {
                            target = self.next_paragraph_boundary(target, false);
                        }
                        self.preview.pending_yank = None;
                        self.copy_rendered_range(target.min(cur), cur);
                    }
                    KeyCode::Char('i') => {
                        pending.stage = YankStage::TextInner;
                        self.preview.pending_yank = Some(pending);
                        self.set_status(
                            "y i: 文本对象（p 段落 · c 代码块 · s 小节 · l 列表项 · w 单词）",
                        );
                    }
                    KeyCode::Char('a') => {
                        pending.stage = YankStage::TextAround;
                        self.preview.pending_yank = Some(pending);
                        self.set_status(
                            "y a: 文本对象（p 段落 · c 代码块 · s 小节 · l 列表项 · w 单词）",
                        );
                    }
                    _ => {
                        self.preview.pending_yank = None;
                        self.set_status(
                            "未知 y 动作（yy/yj/yk/yG/ygg/yip/yap/yic/yac/yis/yas/yil/yal）",
                        );
                    }
                }
            }
            YankStage::TextInner | YankStage::TextAround => {
                let around = pending.stage == YankStage::TextAround;
                match key.code {
                    KeyCode::Char(c @ ('p' | 'c' | 's' | 'l' | 'w')) => {
                        self.preview.pending_yank = None;
                        self.apply_yank_text_object(c, around);
                    }
                    _ => {
                        self.preview.pending_yank = None;
                        self.set_status("未知文本对象（p/c/s/l/w）");
                    }
                }
            }
            YankStage::G => match key.code {
                KeyCode::Char('g') => {
                    let cur = self.preview_cursor();
                    let (start, _) = self.preview_content_bounds();
                    self.preview.pending_yank = None;
                    self.copy_rendered_range(start, cur);
                }
                _ => {
                    self.preview.pending_yank = None;
                    self.set_status("y g: 仅支持 ygg");
                }
            },
        }
    }

    fn start_visual(&mut self) {
        self.start_visual_mode(VisualMode::Line);
    }

    fn start_visual_mode(&mut self, mode: VisualMode) {
        if self.preview.rendered.is_empty() {
            self.set_error("当前没有可选择的预览内容");
            return;
        }
        let anchor = self.preview_cursor();
        let max_col = self.preview_line_char_len(anchor);
        let col = self.preview.cursor_col.min(max_col);
        self.preview.pending_yank = None;
        self.preview.pending_g = false;
        self.preview.count_prefix = None;
        self.preview.visual = Some(VisualState {
            anchor,
            cursor: anchor,
            mode,
            anchor_col: if mode == VisualMode::Char { col } else { 0 },
            cursor_col: if mode == VisualMode::Char { col } else { 0 },
        });
        self.update_visual_status();
        self.ensure_visual_visible();
    }

    fn update_visual_status(&mut self) {
        let base = self.preview.content_start;
        if let Some(v) = &self.preview.visual {
            let lo_abs = v.anchor.min(v.cursor);
            let hi_abs = v.anchor.max(v.cursor);
            let lo = lo_abs.saturating_sub(base) + 1;
            let hi = hi_abs.saturating_sub(base) + 1;
            let mode = if v.mode == VisualMode::Char {
                "字符可视选择"
            } else {
                "可视选择"
            };
            self.set_status(format!(
                "{}: 第 {}-{} 行（{} 行）· j/k 调整 · y 复制 · Esc 取消",
                mode,
                lo,
                hi,
                hi_abs - lo_abs + 1
            ));
        }
    }

    fn cancel_visual(&mut self) {
        if self.preview.visual.take().is_some() {
            self.set_status("已退出可视选择");
        }
    }

    fn move_visual_cursor(&mut self, delta: i64) {
        let (start, end) = self.preview_content_bounds();
        let mut new_line = start;
        let mut mode = VisualMode::Line;
        if let Some(v) = &mut self.preview.visual {
            let next = (v.cursor as i64 + delta).clamp(start as i64, end as i64) as usize;
            v.cursor = next;
            mode = v.mode;
            new_line = next;
        }
        if mode == VisualMode::Char {
            let max = self.preview_line_char_len(new_line);
            if let Some(v) = &mut self.preview.visual {
                v.cursor_col = v.cursor_col.min(max);
            }
        }
        self.update_visual_status();
        self.ensure_visual_visible();
    }

    fn set_visual_cursor(&mut self, idx: usize) {
        let (start, end) = self.preview_content_bounds();
        let mut mode = VisualMode::Line;
        let mut new_line = start;
        if let Some(v) = &mut self.preview.visual {
            v.cursor = idx.clamp(start, end);
            mode = v.mode;
            new_line = v.cursor;
        }
        if mode == VisualMode::Char {
            let max = self.preview_line_char_len(new_line);
            if let Some(v) = &mut self.preview.visual {
                v.cursor_col = v.cursor_col.min(max);
            }
        }
        self.update_visual_status();
        self.ensure_visual_visible();
    }

    fn move_visual_col(&mut self, delta: i64) {
        let Some(v) = self.preview.visual else {
            return;
        };
        if v.mode != VisualMode::Char {
            return;
        }
        let len = self.preview.rendered.len();
        if len == 0 {
            return;
        }
        let line_idx = v.cursor.min(len - 1);
        let max_col = self.preview_line_char_len(line_idx);
        if let Some(v) = &mut self.preview.visual {
            let cur = v.cursor_col.min(max_col) as i64;
            v.cursor_col = (cur + delta).clamp(0, max_col as i64) as usize;
        }
        self.update_visual_status();
    }

    fn set_visual_col(&mut self, col: usize) {
        let Some(v) = self.preview.visual else {
            return;
        };
        if v.mode != VisualMode::Char {
            return;
        }
        let len = self.preview.rendered.len();
        if len == 0 {
            return;
        }
        let line_idx = v.cursor.min(len - 1);
        let max_col = self.preview_line_char_len(line_idx);
        if let Some(v) = &mut self.preview.visual {
            v.cursor_col = col.min(max_col);
        }
        self.update_visual_status();
    }

    fn ensure_visual_visible(&mut self) {
        let height = self.preview.view_height.max(1);
        let len = self.preview.rendered.len();
        if let Some(v) = &self.preview.visual {
            let c = v.cursor;
            if c < self.preview.scroll {
                self.preview.scroll = c;
            } else if c >= self.preview.scroll + height {
                self.preview.scroll = c + 1 - height;
            }
            let max_scroll = len.saturating_sub(height);
            if self.preview.scroll > max_scroll {
                self.preview.scroll = max_scroll;
            }
        }
    }

    fn copy_visual_selection(&mut self) {
        let Some(v) = self.preview.visual.take() else {
            return;
        };
        let len = self.preview.rendered.len();
        if len == 0 {
            return;
        }
        if v.mode == VisualMode::Char {
            if self.preview_copy_raw {
                let lo = v.anchor.min(v.cursor).min(len - 1);
                let hi = v.anchor.max(v.cursor).min(len - 1);
                self.copy_rendered_range(lo, hi);
                return;
            }
            let (sl, sc, el, ec) = if v.anchor < v.cursor
                || (v.anchor == v.cursor && v.anchor_col <= v.cursor_col)
            {
                (v.anchor, v.anchor_col, v.cursor, v.cursor_col)
            } else {
                (v.cursor, v.cursor_col, v.anchor, v.anchor_col)
            };
            let sl = sl.min(len - 1);
            let el = el.min(len - 1);
            let mut out: Vec<String> = Vec::new();
            for idx in sl..=el {
                let content = self.preview_line_content(idx);
                let chars: Vec<char> = content.chars().collect();
                let start_col = if idx == sl { sc.min(chars.len()) } else { 0 };
                let end_col = if idx == el {
                    ec.saturating_add(1).min(chars.len())
                } else {
                    chars.len()
                };
                if start_col <= end_col {
                    out.push(chars[start_col..end_col].iter().collect());
                } else {
                    out.push(String::new());
                }
            }
            let lines = out.len();
            let text = out.join("\n");
            self.finish_preview_copy(&text, lines);
            return;
        }
        let lo = v.anchor.min(v.cursor).min(len - 1);
        let hi = v.anchor.max(v.cursor).min(len - 1);
        self.copy_rendered_range(lo, hi);
    }

    pub fn ensure_list_visible(&mut self, height: usize) {
        let height = height.max(1);
        if let Some(level) = self.stack.last_mut() {
            if level.items.is_empty() {
                level.scroll = 0;
                return;
            }
            if level.selected < level.scroll {
                level.scroll = level.selected;
            }
            if level.selected >= level.scroll + height {
                level.scroll = level.selected + 1 - height;
            }
            let max_scroll = level.items.len().saturating_sub(1);
            if level.scroll > max_scroll {
                level.scroll = max_scroll;
            }
        }
    }

    fn collect_folder_tree(
        &self,
        parent_id: &str,
        width: usize,
        ancestor_last: &mut Vec<bool>,
        visited: &mut HashSet<String>,
        out: &mut Vec<Line<'static>>,
    ) {
        let children = self.cache.children_of(parent_id);
        let total = children.len();
        for (idx, child) in children.iter().enumerate() {
            if !visited.insert(child.id.clone()) {
                continue;
            }
            let is_last = idx + 1 == total;
            let style = self.guide.style;
            let mut guide = String::new();
            for &last in ancestor_last.iter() {
                guide.push_str(if last { style.blank() } else { style.vertical() });
            }
            guide.push_str(if is_last { style.last() } else { style.branch() });
            let icon_text = icon_prefix(child);
            let (r, g, b) = icon_rgb(child);
            let fixed = display_width(&guide) + display_width(&icon_text);
            let title_max = width.saturating_sub(fixed).max(4);
            let title_text = crate::markdown::truncate_to_width(&child.title, title_max);
            let title_style = if is_folder_like(child) {
                Style::default().fg(C_FG).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(C_FG)
            };
            let (gr, gg, gb) = self.guide.color;
            out.push(Line::from(vec![
                Span::styled(
                    guide,
                    Style::default().fg(ratatui::style::Color::Rgb(gr, gg, gb)),
                ),
                Span::styled(icon_text, Style::default().fg(ratatui::style::Color::Rgb(r, g, b))),
                Span::styled(title_text, title_style),
            ]));
            if is_folder_like(child) {
                ancestor_last.push(is_last);
                self.collect_folder_tree(&child.id, width, ancestor_last, visited, out);
                ancestor_last.pop();
            }
        }
    }

    pub fn ensure_preview_rendered(&mut self, width: usize) {
        let width = width.max(12);
        if !self.preview.dirty && self.preview.rendered_width == width {
            return;
        }
        let item_id = self.preview.item.as_ref().map(|i| i.id.clone());
        let same_item = self.preview.rendered_item_id == item_id;
        let old_src = if same_item && !self.preview.meta.is_empty() {
            let ci = self.preview.cursor.min(self.preview.meta.len() - 1);
            self.preview.meta.get(ci).and_then(|m| m.source_line)
        } else {
            None
        };
        let (lines, meta, logical_plain, content_start) = self.build_preview_lines(width);
        self.preview.rendered = lines;
        self.preview.meta = meta;
        self.preview.logical_plain = logical_plain;
        self.preview.content_start = content_start;
        self.preview.rendered_item_id = item_id;
        self.preview.rendered_width = width;
        self.preview.dirty = false;
        let len = self.preview.rendered.len();
        if len == 0 {
            self.preview.cursor = 0;
        } else {
            let start = content_start.min(len - 1);
            let desired = if let Some(src) = old_src {
                self.preview
                    .meta
                    .iter()
                    .enumerate()
                    .find(|(i, m)| *i >= start && m.source_line == Some(src))
                    .map(|(i, _)| i)
                    .unwrap_or(start)
            } else {
                start
            };
            self.preview.cursor = desired.clamp(start, len - 1);
        }
        if !same_item {
            self.preview.visual = None;
            self.preview.pending_yank = None;
            self.preview.pending_g = false;
            self.preview.count_prefix = None;
        }
        self.refresh_preview_indexes();
    }

    pub fn clamp_preview(&mut self, view_height: usize) -> usize {
        let height = view_height.max(1);
        self.preview.view_height = height;
        let max_scroll = self
            .preview
            .rendered
            .len()
            .saturating_sub(height);
        self.preview.max_scroll = max_scroll;
        if self.preview.scroll > max_scroll {
            self.preview.scroll = max_scroll;
        }
        self.preview.scroll
    }

    fn build_preview_lines(
        &self,
        width: usize,
    ) -> (Vec<Line<'static>>, Vec<LineMeta>, Vec<String>, usize) {
        let mut lines: Vec<Line<'static>> = Vec::new();
        let mut meta: Vec<LineMeta> = Vec::new();
        let mut logical_plain: Vec<String> = Vec::new();
        let p = &self.preview;
        if let Some(item) = &p.item {
            let is_top_level = item.parent_id.is_empty()
                || !self.cache.pages.contains_key(&item.parent_id);
            push_preview_meta(
                &mut lines,
                "文件名",
                &item.title,
                Style::default().fg(C_FG).add_modifier(Modifier::BOLD),
                width,
            );
            pad_meta_other(lines.len(), &mut meta);
            if !is_top_level {
                let parent_title = self
                    .cache
                    .pages
                    .get(&item.parent_id)
                    .map(|parent| parent.title.clone())
                    .unwrap_or_else(|| "顶层页面".to_string());
                let mut chain: Vec<String> = Vec::new();
                let mut visited: HashSet<String> = HashSet::new();
                let mut cur = Some(item.clone());
                while let Some(node) = cur {
                    if !visited.insert(node.id.clone()) {
                        break;
                    }
                    chain.push(node.title.clone());
                    cur = if node.parent_id.is_empty() {
                        None
                    } else {
                        self.cache.pages.get(&node.parent_id).cloned()
                    };
                }
                chain.reverse();
                let full_path = chain.join(" / ");
                push_preview_meta(
                    &mut lines,
                    "所属目录",
                    &parent_title,
                    Style::default().fg(C_BLUE).add_modifier(Modifier::BOLD),
                    width,
                );
                pad_meta_other(lines.len(), &mut meta);
                push_preview_meta(
                    &mut lines,
                    "全路径",
                    &full_path,
                    Style::default().fg(C_FG),
                    width,
                );
                pad_meta_other(lines.len(), &mut meta);
            }
            if !item.last_edited_time.is_empty() {
                push_preview_meta(
                    &mut lines,
                    "更新时间",
                    &format_time(&item.last_edited_time),
                    Style::default().fg(C_FG),
                    width,
                );
                pad_meta_other(lines.len(), &mut meta);
            }
            if !item.url.is_empty() {
                push_preview_meta(
                    &mut lines,
                    "地址",
                    &item.url,
                    Style::default().fg(C_BLUE),
                    width,
                );
                pad_meta_other(lines.len(), &mut meta);
            }
            lines.push(Line::from(Span::styled(
                "─".repeat(width),
                Style::default().fg(C_GRAY),
            )));
            meta.push(LineMeta::other());
        }
        let content_start = lines.len();

        if p.meta_only {
            if let Some(item) = &p.item {
                let mut visited: HashSet<String> = HashSet::new();
                visited.insert(item.id.clone());
                let mut tree_lines: Vec<Line<'static>> = Vec::new();
                let mut ancestor_last: Vec<bool> = Vec::new();
                self.collect_folder_tree(
                    &item.id,
                    width,
                    &mut ancestor_last,
                    &mut visited,
                    &mut tree_lines,
                );
                if tree_lines.is_empty() {
                    tree_lines.push(Line::from(Span::styled(
                        "（文件夹为空）",
                        Style::default().fg(C_GRAY),
                    )));
                }
                append_plain_lines(
                    tree_lines,
                    &mut lines,
                    &mut meta,
                    &mut logical_plain,
                    BlockKind::Other,
                );
            }
            lines.push(Line::default());
            let id = logical_plain.len();
            logical_plain.push(String::new());
            meta.push(LineMeta {
                source_line: None,
                logical_line: Some(id),
                kind: BlockKind::Blank,
            });
            return (lines, meta, logical_plain, content_start);
        }

        if let Some(err) = &p.error {
            append_plain_lines(
                vec![Line::from(Span::styled(
                    format!("预览失败: {}", err),
                    Style::default().fg(C_RED),
                ))],
                &mut lines,
                &mut meta,
                &mut logical_plain,
                BlockKind::Other,
            );
        }

        if p.loading && p.markdown.is_empty() {
            append_plain_lines(
                vec![Line::from(Span::styled(
                    format!("{} 加载中…", self.spinner_char()),
                    Style::default().fg(C_YELLOW),
                ))],
                &mut lines,
                &mut meta,
                &mut logical_plain,
                BlockKind::Other,
            );
            return (lines, meta, logical_plain, content_start);
        }

        if p.markdown.is_empty() && p.error.is_none() && !p.loading {
            let hint = if self.input.is_some() {
                "输入搜索中… 按 Enter 触发在线搜索后预览"
            } else {
                "暂无可预览内容（按 r 重新加载）"
            };
            append_plain_lines(
                vec![Line::from(Span::styled(
                    hint.to_string(),
                    Style::default().fg(C_GRAY),
                ))],
                &mut lines,
                &mut meta,
                &mut logical_plain,
                BlockKind::Other,
            );
            return (lines, meta, logical_plain, content_start);
        }

        if !p.markdown.is_empty() {
            let doc = render_markdown_doc(&p.markdown, width);
            let base = logical_plain.len();
            for mut m in doc.meta {
                if let Some(id) = m.logical_line {
                    m.logical_line = Some(base + id);
                }
                meta.push(m);
            }
            logical_plain.extend(doc.logical_plain);
            lines.extend(doc.lines);
        }
        pad_meta_other(lines.len(), &mut meta);
        (lines, meta, logical_plain, content_start)
    }

    fn clear_selection(&mut self) {
        if !self.selected_ids.is_empty() {
            let n = self.selected_ids.len();
            self.selected_ids.clear();
            self.set_status(format!("已清除选择（{} 项）", n));
        }
    }

    fn escape_action(&mut self) {
        if self.preview.visual.is_some() {
            self.cancel_visual();
            return;
        }
        if self.visual_select.is_some() {
            self.visual_select = None;
            self.set_status("退出可视选择模式");
            return;
        }
        if !self.selected_ids.is_empty() {
            self.clear_selection();
            return;
        }
        if self.clear_current_filter() {
            return;
        }
        if self
            .current_level()
            .map(|l| l.kind == ViewKind::Search)
            .unwrap_or(false)
        {
            self.go_back_level();
            self.set_status("已取消搜索");
            return;
        }
        if self.focus == Focus::FullPreview {
            self.focus = self.full_from;
            self.preview.dirty = true;
            return;
        }
        if self.focus == Focus::Preview {
            self.focus = Focus::List;
            self.preview.dirty = true;
            return;
        }
        if self.esc_exits {
            self.should_quit = true;
            self.set_status("退出 FlowUs");
        }
    }

    fn go_home(&mut self) {
        if self.stack.len() > 1 {
            self.stack.truncate(1);
            self.list_gen += 1;
            self.search_due = None;
            self.last_remote_query = None;
            self.focus = Focus::List;
            self.set_status("返回顶层");
            self.on_selection_changed(true);
        } else {
            self.select_index(0);
            self.set_status("已在顶层");
        }
    }

    fn toggle_selection_current(&mut self) {
        let Some(item) = self.current_item().cloned() else {
            return;
        };
        if !self.selected_ids.remove(&item.id) {
            self.selected_ids.insert(item.id.clone());
        }
        let n = self.selected_ids.len();
        self.set_status(format!("已选择 {} 项", n));
        self.move_selection(1);
    }

    fn select_all_current(&mut self, invert: bool) {
        let ids: Vec<String> = self
            .current_level()
            .map(|l| l.items.iter().map(|i| i.id.clone()).collect())
            .unwrap_or_default();
        if invert {
            for id in ids {
                if !self.selected_ids.remove(&id) {
                    self.selected_ids.insert(id);
                }
            }
        } else {
            for id in ids {
                self.selected_ids.insert(id);
            }
        }
        let n = self.selected_ids.len();
        self.set_status(format!("已选择 {} 项", n));
    }

    fn start_visual_select(&mut self, select: bool) {
        let idx = self.current_level().map(|l| l.selected).unwrap_or(0);
        self.visual_select = Some(VisualSelectState {
            anchor: idx,
            select,
        });
        self.apply_visual_selection_range();
        self.set_status(format!(
            "可视选择模式（{}）· j/k 移动 · Esc 退出",
            if select { "选择" } else { "取消选择" }
        ));
    }

    fn apply_visual_selection_range(&mut self) {
        let Some(v) = self.visual_select else {
            return;
        };
        let Some(level) = self.current_level() else {
            return;
        };
        if level.items.is_empty() {
            return;
        }
        let idx = level.selected.min(level.items.len() - 1);
        let lo = v.anchor.min(idx);
        let hi = v.anchor.max(idx).min(level.items.len() - 1);
        let ids: Vec<String> = level.items[lo..=hi].iter().map(|i| i.id.clone()).collect();
        if v.select {
            for id in ids {
                self.selected_ids.insert(id);
            }
        } else {
            for id in ids {
                self.selected_ids.remove(&id);
            }
        }
        let n = self.selected_ids.len();
        self.set_status(format!("可视选择模式 · 已选择 {} 项", n));
    }

    fn yank_files_to_clipboard(&mut self) {
        let mut items: Vec<PageItem> = Vec::new();
        if self.selected_ids.is_empty() {
            if let Some(it) = self.current_item() {
                items.push(it.clone());
            }
        } else {
            if let Some(level) = self.current_level() {
                for it in &level.items {
                    if self.selected_ids.contains(&it.id) && !items.iter().any(|x| x.id == it.id) {
                        items.push(it.clone());
                    }
                }
            }
            for (id, p) in &self.cache.pages {
                if self.selected_ids.contains(id) && !items.iter().any(|x| &x.id == id) {
                    items.push(p.clone());
                }
            }
        }
        if items.is_empty() {
            self.set_error("没有可复制的条目");
            return;
        }
        let mut paths = Vec::new();
        let mut missing = 0usize;
        let mut total_files = 0usize;
        let mut errors = Vec::new();
        for it in &items {
            match crate::export::export_item(&self.cache, it) {
                Ok(res) => {
                    missing += res.missing;
                    total_files += res.files;
                    paths.push(res.root_path);
                }
                Err(e) => errors.push(e),
            }
        }
        if paths.is_empty() {
            self.set_error(format!("导出失败: {}", errors.join("; ")));
            return;
        }
        if crate::export::copy_files_to_clipboard(&paths) {
            let mut msg = format!(
                "已复制 {} 项到系统剪贴板（{} 个文件）",
                paths.len(),
                total_files
            );
            if missing > 0 {
                msg.push_str(&format!("（跳过 {} 个未缓存页面）", missing));
            }
            self.set_status(msg);
        } else {
            self.set_error("文件已导出，但写入系统剪贴板失败（未找到 xclip / wl-copy）");
        }
    }

    fn unyank(&mut self) {
        let selected = self.selected_ids.len();
        let cut = self.cut_ids.len();
        if selected == 0 && cut == 0 {
            self.set_status("没有选中的条目");
            return;
        }
        self.selected_ids.clear();
        self.cut_ids.clear();
        if cut > 0 && selected > 0 {
            self.set_status(format!("已取消选择 {} 项、剪切 {} 项", selected, cut));
        } else if cut > 0 {
            self.set_status(format!("已取消剪切 {} 项", cut));
        } else {
            self.set_status(format!("已取消选择 {} 项", selected));
        }
    }

    fn cut_selection_or_current(&mut self) {
        let mut ids: Vec<String> = Vec::new();
        if !self.selected_ids.is_empty() {
            if let Some(level) = self.current_level() {
                for item in &level.items {
                    if self.selected_ids.contains(&item.id) {
                        ids.push(item.id.clone());
                    }
                }
            }
            for id in &self.selected_ids {
                if !ids.contains(id) {
                    ids.push(id.clone());
                }
            }
        } else if let Some(item) = self.current_item() {
            ids.push(item.id.clone());
        }
        if ids.is_empty() {
            self.set_error("没有可剪切的条目");
            return;
        }
        let n = ids.len();
        self.cut_ids = ids.into_iter().collect();
        self.selected_ids.clear();
        self.visual_select = None;
        self.set_status(format!("已剪切 {} 项 · 进入目标目录后按 p 移动", n));
    }

    fn paste_move_here(&mut self) {
        if self.cut_ids.is_empty() {
            self.set_status("没有剪切的条目（先按 x 剪切，再进入目标目录按 p）");
            return;
        }
        if self.write_busy_error() {
            return;
        }
        if self.sync_running {
            self.set_error("正在同步缓存，请等待同步完成后再移动");
            return;
        }
        let (dest, dest_title): (Option<String>, String) = match self.current_level() {
            Some(level) => match level.kind {
                ViewKind::Workspace => (None, "顶层页面".to_string()),
                ViewKind::Children => (level.parent_id.clone(), level.title.clone()),
                ViewKind::Search => {
                    self.set_error("当前是搜索视图，请进入目标目录后再按 p 移动");
                    return;
                }
            },
            None => return,
        };
        let mut ids: Vec<String> = self.cut_ids.iter().cloned().collect();
        ids.sort();
        let count = ids.len();
        let label = format!("移动 {} 项", count);
        self.write_task = Some(WriteTaskState {
            label: label.clone(),
            current: 0,
            total: 0,
        });
        self.set_status(format!(
            "正在移动 {} 项到 {} …",
            count, dest_title
        ));
        let api = Arc::clone(&self.api);
        let mut cache = self.cache.clone();
        let tx = self.write_tx.clone();
        thread::spawn(move || {
            let total = ids.len();
            let mut moved = 0usize;
            let mut skipped = 0usize;
            let mut errors: Vec<String> = Vec::new();
            let mut moved_ids: Vec<String> = Vec::new();
            let mut old_parents: Vec<(String, String)> = Vec::new();
            let _ = tx.send(WriteMsg::Progress {
                label: label.clone(),
                current: 0,
                total,
            });
            for (idx, id) in ids.iter().enumerate() {
                if let Some(item) = cache.pages.get(id).cloned() {
                    let dest_str = dest.clone().unwrap_or_default();
                    if item.parent_id == dest_str
                        && (dest.is_some() || item.parent_id.is_empty())
                    {
                        skipped += 1;
                        moved_ids.push(id.clone());
                    } else {
                        let mut blocked = false;
                        if let Some(pid) = &dest {
                            let mut cur = Some(pid.clone());
                            let mut guard = 0usize;
                            let mut is_self_or_child = *pid == item.id;
                            while !is_self_or_child && guard < 100 {
                                guard += 1;
                                let next = cur
                                    .as_deref()
                                    .and_then(|p| cache.pages.get(p))
                                    .map(|p| p.parent_id.clone())
                                    .unwrap_or_default();
                                if next.is_empty() {
                                    break;
                                }
                                if next == item.id {
                                    is_self_or_child = true;
                                    break;
                                }
                                cur = Some(next);
                            }
                            if is_self_or_child {
                                errors.push(format!(
                                    "{}: 不能移动到自身或子孙目录",
                                    item.title
                                ));
                                blocked = true;
                            }
                        }
                        if !blocked {
                            match api.move_page(id, dest.as_deref()) {
                                Ok(_) => {
                                    if let Some(page) = cache.pages.get_mut(id) {
                                        let old_parent = page.parent_id.clone();
                                        page.parent_id = dest_str;
                                        old_parents.push((id.clone(), old_parent));
                                    }
                                    moved += 1;
                                    moved_ids.push(id.clone());
                                }
                                Err(e) => errors.push(format!("{}: {}", item.title, e)),
                            }
                        }
                    }
                } else {
                    errors.push(format!("{} 不在缓存中", id));
                }
                let _ = tx.send(WriteMsg::Progress {
                    label: label.clone(),
                    current: idx + 1,
                    total,
                });
            }
            if moved > 0 {
                if let Some(pid) = &dest {
                    if let Some(parent) = cache.pages.get_mut(pid) {
                        parent.has_children = true;
                    }
                }
            }
            let _ = tx.send(WriteMsg::Done(WriteOutcome::Moved {
                dest_title,
                moved,
                skipped,
                errors,
                moved_ids,
                old_parents,
                cache,
            }));
        });
    }

    fn handle_move_done(
        &mut self,
        dest_title: String,
        moved: usize,
        skipped: usize,
        errors: Vec<String>,
        moved_ids: Vec<String>,
        old_parents: Vec<(String, String)>,
        cache: Cache,
    ) {
        self.cache = cache;
        for id in &moved_ids {
            self.cut_ids.remove(id);
        }
        if !old_parents.is_empty() {
            self.undo_stack.push(UndoAction::Move { old_parents });
        }
        if moved > 0 {
            self.rebuild_levels_from_cache();
            self.cache_dirty = true;
            self.cache.save();
            self.preview.dirty = true;
            self.on_selection_changed(true);
        }
        let mut msg = format!("已移动 {} 项到 {}", moved, dest_title);
        if skipped > 0 {
            msg.push_str(&format!("，跳过已在当前目录 {} 项", skipped));
        }
        if !errors.is_empty() {
            msg.push_str(&format!(
                "，失败 {} 项: {}",
                errors.len(),
                errors.join("; ")
            ));
            self.set_error(msg);
        } else {
            self.set_status(msg.clone());
            self.push_log(LogLevel::Success, msg);
        }
    }

    fn rebuild_levels_from_cache(&mut self) {
        for level in &mut self.stack {
            let prev_id = level.items.get(level.selected).map(|i| i.id.clone());
            let base: Option<Vec<PageItem>> = match level.kind {
                ViewKind::Workspace => Some(self.cache.root_pages()),
                ViewKind::Children => level
                    .parent_id
                    .as_deref()
                    .map(|pid| self.cache.children_of(pid)),
                ViewKind::Search => None,
            };
            let Some(base) = base else { continue };
            let mut items = base.clone();
            if let Some(q) = &level.filter_query {
                let ql = q.trim().to_lowercase();
                items.retain(|p| p.title.to_lowercase().contains(&ql));
                level.base_items = Some(base);
            } else {
                level.base_items = None;
            }
            level.items = items;
            if let Some(id) = prev_id {
                if let Some(pos) = level.items.iter().position(|i| i.id == id) {
                    level.selected = pos;
                } else {
                    level.selected = level.selected.min(level.items.len().saturating_sub(1));
                }
            } else {
                level.selected = level.selected.min(level.items.len().saturating_sub(1));
            }
            level.scroll = level.scroll.min(level.selected);
        }
    }

    fn repeat_find(&mut self, reverse: bool) {
        let Some(q) = self.last_find.clone() else {
            self.set_status("没有上次查找，按 / 开始查找");
            return;
        };
        let ql = q.to_lowercase();
        let mut found = false;
        if let Some(level) = self.stack.last_mut() {
            let n = level.items.len();
            if n > 0 {
                let cur = level.selected.min(n - 1);
                for step in 1..=n {
                    let cand = if reverse {
                        (cur + n - (step % n)) % n
                    } else {
                        (cur + step) % n
                    };
                    if level.items[cand].title.to_lowercase().contains(&ql) {
                        level.selected = cand;
                        found = true;
                        break;
                    }
                }
            }
        }
        if found {
            self.set_status(format!("查找: {}", q));
            self.preview.dirty = true;
            self.on_selection_changed(true);
        } else {
            self.set_error(format!("无匹配: {}", q));
        }
    }

    fn copy_current_title(&mut self, strip_ext: bool) {
        let items = self.selected_or_current_items();
        if items.is_empty() {
            self.set_error("没有选中的条目");
            return;
        }
        let titles: Vec<String> = items
            .iter()
            .map(|item| {
                let mut title = item.title.clone();
                if strip_ext {
                    if let Some(stem) = title.strip_suffix(".md") {
                        title = stem.to_string();
                    }
                }
                title
            })
            .collect();
        let text = titles.join("\n");
        if copy_to_clipboard(&text) {
            if titles.len() == 1 {
                self.set_status(format!("已复制标题: {}", titles[0]));
            } else {
                self.set_status(format!("已复制 {} 个标题", titles.len()));
            }
        } else {
            self.set_error("复制失败：未找到 xclip / wl-copy");
        }
    }

    fn sort_current_natural(&mut self, reverse: bool) {
        if let Some(level) = self.stack.last_mut() {
            let mut items = match level.base_items.take() {
                Some(base) => base,
                None => std::mem::take(&mut level.items),
            };
            crate::model::sort_pages(&mut items);
            if reverse {
                items.reverse();
            }
            level.items = items;
            level.selected = 0;
            level.scroll = 0;
        }
        self.set_status(format!(
            "按自然名称{}排序",
            if reverse { "倒序" } else { "正序" }
        ));
        self.preview.dirty = true;
        self.on_selection_changed(true);
    }

    fn sort_current_time(&mut self, desc: bool) {
        if let Some(level) = self.stack.last_mut() {
            let mut items = match level.base_items.take() {
                Some(base) => base,
                None => std::mem::take(&mut level.items),
            };
            items.sort_by(|a, b| {
                if desc {
                    b.last_edited_time.cmp(&a.last_edited_time)
                } else {
                    a.last_edited_time.cmp(&b.last_edited_time)
                }
            });
            level.items = items;
            level.selected = 0;
            level.scroll = 0;
        }
        self.set_status(format!(
            "按更新时间{}排序",
            if desc { "倒序" } else { "正序" }
        ));
        self.preview.dirty = true;
        self.on_selection_changed(true);
    }

    fn open_or_enter_current(&mut self) {
        let in_search = self
            .current_level()
            .map(|l| l.kind == ViewKind::Search)
            .unwrap_or(false);
        if let Some(item) = self.current_item().cloned() {
            if in_search {
                self.reveal_in_parent(&item.id);
            } else if can_enter(&item) {
                self.enter_folder(item);
            } else if self.pick_on_enter {
                self.picked = true;
                self.should_quit = true;
                self.set_status(format!("已选择页面: {}，返回编辑器…", item.title));
            } else {
                // 文件不可继续向下进入：Enter/l/→ 落到第三窗格预览
                self.focus = Focus::Preview;
                self.preview.dirty = true;
                self.ensure_preview_cursor_ready();
                self.focus_preview_cursor_from_view();
                if !self.preview.rendered.is_empty() {
                    self.update_preview_cursor_status();
                } else {
                    self.set_status("预览加载中… Esc/Ctrl+p 返回列表");
                }
            }
        }
    }

    pub fn set_pick_on_enter(&mut self, enabled: bool) {
        self.pick_on_enter = enabled;
    }

    pub fn set_esc_exits(&mut self, enabled: bool) {
        self.esc_exits = enabled;
    }

    pub fn open_initial_page(&mut self, target: &str) {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            return;
        }
        let mut id: Option<String> = None;
        if self.cache.pages.contains_key(trimmed) {
            id = Some(trimmed.to_string());
        } else if let Some(found) = self
            .cache
            .pages
            .keys()
            .find(|k| !k.is_empty() && trimmed.contains(k.as_str()))
            .cloned()
        {
            id = Some(found);
        }
        if id.is_none() {
            let seg = trimmed
                .split('?')
                .next()
                .unwrap_or(trimmed)
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or(trimmed)
                .to_string();
            if self.cache.pages.contains_key(&seg) {
                id = Some(seg);
            } else if seg.len() == 36
                && seg.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
            {
                id = Some(seg);
            }
        }
        let Some(id) = id else {
            self.set_error(format!("无法解析页面 ID/URL: {}", target));
            return;
        };
        if !self.cache.pages.contains_key(&id) {
            match self.api.get_page(&id) {
                Ok(page) => {
                    self.cache.upsert_pages(std::slice::from_ref(&page));
                    self.cache_dirty = true;
                }
                Err(e) => {
                    self.set_error(format!("定位页面失败: {}", e));
                    return;
                }
            }
        }
        let title = self
            .cache
            .pages
            .get(&id)
            .map(|p| p.title.clone())
            .unwrap_or_else(|| id.clone());
        self.reveal_in_parent(&id);
        self.set_status(format!("已定位页面: {}", title));
    }

    pub fn write_selection_result(&self, path: &str) {
        let item = self
            .current_item()
            .cloned()
            .or_else(|| self.preview.item.clone());
        let value = if let Some(item) = item {
            let full_path = self.item_full_path(&item);
            serde_json::json!({
                "id": item.id,
                "title": item.title,
                "url": item.url,
                "path": full_path,
                "parent_id": item.parent_id,
                "page_type": item.page_type,
                "action": if self.picked { "open" } else { "close" },
            })
        } else {
            serde_json::Value::Null
        };
        if let Some(parent) = std::path::Path::new(path).parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let _ = std::fs::write(
            path,
            serde_json::to_vec_pretty(&value).unwrap_or_default(),
        );
    }

    fn reveal_in_parent(&mut self, page_id: &str) {
        let Some(item) = self.cache.pages.get(page_id).cloned() else {
            self.set_error("缓存中找不到该条目");
            return;
        };
        let mut chain_ids: Vec<String> = Vec::new();
        let mut visited: HashSet<String> = HashSet::new();
        visited.insert(item.id.clone());
        let mut cur_parent = item.parent_id.clone();
        while !cur_parent.is_empty()
            && self.cache.pages.contains_key(&cur_parent)
            && visited.insert(cur_parent.clone())
        {
            chain_ids.push(cur_parent.clone());
            cur_parent = self
                .cache
                .pages
                .get(&cur_parent)
                .map(|p| p.parent_id.clone())
                .unwrap_or_default();
        }
        chain_ids.reverse();

        let root_items = self.cache.root_pages();
        let root_selected = if let Some(first) = chain_ids.first() {
            root_items
                .iter()
                .position(|p| &p.id == first)
                .unwrap_or(0)
        } else {
            root_items
                .iter()
                .position(|p| p.id == item.id)
                .unwrap_or(0)
        };
        let mut levels: Vec<Level> = vec![Level {
            kind: ViewKind::Workspace,
            title: "顶层页面".to_string(),
            parent_id: None,
            items: root_items,
            selected: root_selected,
            scroll: 0,
            query: None,
            loading: false,
            local_only: true,
            filter_query: None,
            base_items: None,
            search_content: true,
        }];
        for (idx, pid) in chain_ids.iter().enumerate() {
            let items = self.cache.children_of(pid);
            let next_id = if idx + 1 < chain_ids.len() {
                chain_ids[idx + 1].as_str()
            } else {
                item.id.as_str()
            };
            let selected = items.iter().position(|p| p.id == next_id).unwrap_or(0);
            let title = self
                .cache
                .pages
                .get(pid)
                .map(|p| p.title.clone())
                .unwrap_or_else(|| "目录".to_string());
            levels.push(Level {
                kind: ViewKind::Children,
                title,
                parent_id: Some(pid.clone()),
                items,
                selected,
                scroll: 0,
                query: None,
                loading: false,
                local_only: true,
                filter_query: None,
                base_items: None,
                search_content: true,
            });
        }
        let parent_name = if chain_ids.is_empty() {
            "顶层页面".to_string()
        } else {
            self.cache
                .pages
                .get(chain_ids.last().unwrap())
                .map(|p| p.title.clone())
                .unwrap_or_else(|| "顶层页面".to_string())
        };
        self.stack = levels;
        self.list_gen += 1;
        self.search_due = None;
        self.last_remote_query = None;
        self.focus = Focus::List;
        self.set_status(format!("已定位到父目录: {}", parent_name));
        self.preview.dirty = true;
        self.on_selection_changed(true);
    }

    fn snapshot_current(&self) -> TabState {
        TabState {
            stack: self.stack.clone(),
            focus: self.focus,
            full_from: self.full_from,
            preview: self.preview.clone(),
            selected_ids: self.selected_ids.clone(),
            last_find: self.last_find.clone(),
        }
    }

    fn save_active_tab(&mut self) {
        let snap = self.snapshot_current();
        if self.active_tab < self.tabs.len() {
            self.tabs[self.active_tab] = snap;
        } else {
            self.tabs.push(snap);
            self.active_tab = self.tabs.len() - 1;
        }
    }

    fn apply_tab_state(&mut self, mut tab: TabState) {
        for level in &mut tab.stack {
            level.loading = false;
        }
        tab.preview.loading = false;
        self.stack = tab.stack;
        self.focus = tab.focus;
        self.full_from = tab.full_from;
        self.preview = tab.preview;
        self.selected_ids = tab.selected_ids;
        self.last_find = tab.last_find;
        self.visual_select = None;
        self.pending_prefix = None;
        self.list_gen += 1;
        self.preview_gen += 1;
        self.search_due = None;
        self.last_remote_query = None;
        self.preview.dirty = true;
        self.on_selection_changed(true);
    }

    fn new_tab(&mut self) {
        self.save_active_tab();
        let mut new_state = self.snapshot_current();
        let last_idx = new_state.stack.len().saturating_sub(1);
        for (idx, level) in new_state.stack.iter_mut().enumerate() {
            if let Some(base) = level.base_items.take() {
                level.items = base;
            }
            level.filter_query = None;
            if idx == last_idx {
                level.selected = 0;
                level.scroll = 0;
            }
        }
        new_state.focus = Focus::List;
        new_state.full_from = Focus::List;
        new_state.preview = PreviewState::default();
        new_state.selected_ids.clear();
        new_state.last_find = self.last_find.clone();
        let idx = self.tabs.len();
        self.tabs.push(new_state.clone());
        self.active_tab = idx;
        self.apply_tab_state(new_state);
        self.set_status(format!(
            "新建标签页 {}/{}（当前目录）",
            idx + 1,
            self.tabs.len()
        ));
    }

    fn switch_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            self.set_status(format!("标签页 {} 不存在", index + 1));
            return;
        }
        if index == self.active_tab {
            self.set_status(format!("当前已是标签页 {}", index + 1));
            return;
        }
        self.save_active_tab();
        let tab = self.tabs[index].clone();
        self.active_tab = index;
        self.apply_tab_state(tab);
        self.set_status(format!(
            "标签页 {}/{}: {}",
            index + 1,
            self.tabs.len(),
            self.current_title()
        ));
    }

    fn switch_tab_relative(&mut self, delta: i32) {
        if self.tabs.len() <= 1 {
            self.set_status("只有一个标签页（按 tt 新建）");
            return;
        }
        let len = self.tabs.len() as i32;
        let next = ((self.active_tab as i32 + delta).rem_euclid(len)) as usize;
        self.switch_tab(next);
    }

    fn swap_current_tab(&mut self, delta: i32) {
        let len = self.tabs.len();
        if len <= 1 {
            self.set_status("只有一个标签页（按 tt 新建）");
            return;
        }
        let cur = self.active_tab.min(len - 1);
        let target = ((cur as i32 + delta).rem_euclid(len as i32)) as usize;
        if target == cur {
            return;
        }
        self.save_active_tab();
        self.tabs.swap(cur, target);
        self.active_tab = target;
        self.set_status(format!("标签页互换位置: {} ↔ {}", cur + 1, target + 1));
    }

    fn close_current_tab(&mut self) {
        if self.tabs.len() <= 1 {
            self.should_quit = true;
            self.set_status("关闭最后一个标签页，退出 FlowUs");
            return;
        }
        let cur = self.active_tab.min(self.tabs.len() - 1);
        self.tabs.remove(cur);
        let next = cur.min(self.tabs.len() - 1);
        let tab = self.tabs[next].clone();
        self.active_tab = next;
        self.apply_tab_state(tab);
        self.set_status(format!(
            "关闭标签页，当前 {}/{}: {}",
            next + 1,
            self.tabs.len(),
            self.current_title()
        ));
    }

    fn handle_prefix_key(&mut self, key: KeyEvent) {
        let Some(prefix) = self.pending_prefix.take() else {
            return;
        };
        if matches!(key.code, KeyCode::Esc) {
            self.set_status("");
            return;
        }
        match (prefix, key.code) {
            ('g', KeyCode::Char('h')) => self.go_home(),
            ('c', KeyCode::Char('c')) | ('c', KeyCode::Char('C')) => self.copy_url(),
            ('c', KeyCode::Char('m')) => self.copy_page_markdown(),
            ('c', KeyCode::Char('p')) => self.copy_page_plain(),
            ('c', KeyCode::Char('f')) => self.copy_current_title(false),
            ('c', KeyCode::Char('n')) => self.copy_current_title(true),
            ('t', KeyCode::Char('t')) => self.new_tab(),
            ('t', KeyCode::Char('c')) => self.close_current_tab(),
            (',', KeyCode::Char('n')) => self.sort_current_natural(false),
            (',', KeyCode::Char('N')) => self.sort_current_natural(true),
            (',', KeyCode::Char('m')) => self.sort_current_time(false),
            (',', KeyCode::Char('M')) => self.sort_current_time(true),
            ('g', _) => self.set_status("未知 g 前缀按键（gh 顶层）"),
            ('c', _) => {
                self.set_status("未知 c 前缀按键（cc 链接 / cm Markdown / cp 纯文本）")
            }
            (',', _) => self.set_status("未知 , 前缀按键（,n ,N ,m ,M 排序）"),
            ('t', _) => self.set_status("未知 t 前缀按键（tt 新建标签页 / tc 关闭当前标签页）"),
            _ => {}
        }
    }

    fn modal_scroll_selection(&mut self, delta: i32) {
        if let Some(m) = &mut self.recent_modal {
            let len = self.recent.len();
            if len > 0 {
                let cur = m.selected.min(len - 1) as i32;
                m.selected = (cur + delta).clamp(0, len as i32 - 1) as usize;
            }
            return;
        }
        if let Some(m) = &mut self.backup_modal {
            let len = m.entries.len();
            if len > 0 {
                let cur = m.selected.min(len - 1) as i32;
                m.selected = (cur + delta).clamp(0, len as i32 - 1) as usize;
            }
            return;
        }
        if let Some(m) = &mut self.link_modal {
            let len = m.links.len();
            if len > 0 {
                let cur = m.selected.min(len - 1) as i32;
                m.selected = (cur + delta).clamp(0, len as i32 - 1) as usize;
            }
            return;
        }
        if let Some(m) = &mut self.outline_modal {
            let len = m.entries.len();
            if len > 0 {
                let cur = m.selected.min(len - 1) as i32;
                m.selected = (cur + delta).clamp(0, len as i32 - 1) as usize;
            }
        }
    }

    fn point_in_rect(col: u16, row: u16, rect: Rect) -> bool {
        col >= rect.x
            && col < rect.x.saturating_add(rect.width)
            && row >= rect.y
            && row < rect.y.saturating_add(rect.height)
    }

    fn handle_mouse_click(&mut self, col: u16, row: u16) {
        for (idx, rect) in self.mouse.tab_rects.clone().iter().enumerate() {
            if Self::point_in_rect(col, row, *rect) {
                self.switch_tab(idx);
                return;
            }
        }
        if let Some(area) = self.mouse.current {
            if Self::point_in_rect(col, row, area.inner) {
                let rel = (row - area.inner.y) as usize;
                let idx = area.scroll + rel;
                let len = self
                    .current_level()
                    .map(|l| l.items.len())
                    .unwrap_or(0);
                if idx < len {
                    let now = Instant::now();
                    let is_double = matches!(
                        self.last_click,
                        Some((c, r, t))
                            if c == col && r == row && now.duration_since(t) <= Duration::from_millis(450)
                    );
                    self.last_click = Some((col, row, now));
                    self.focus = Focus::List;
                    self.select_index(idx);
                    if is_double {
                        self.open_or_enter_current();
                    }
                }
                return;
            }
        }
        for (rect, link) in self.mouse.preview_links.clone() {
            if Self::point_in_rect(col, row, rect) {
                self.activate_link(link);
                return;
            }
        }
        if let Some(rect) = self.mouse.preview {
            if Self::point_in_rect(col, row, rect) {
                if self.focus != Focus::FullPreview {
                    self.focus = Focus::Preview;
                    self.preview.dirty = true;
                    self.focus_preview_cursor_from_view();
                    let rel = (row.saturating_sub(rect.y)) as usize;
                    let target = self.preview.scroll.saturating_add(rel);
                    self.set_preview_cursor(target);
                    self.update_preview_cursor_status();
                }
                return;
            }
        }
        if let Some(area) = self.mouse.parent {
            if Self::point_in_rect(col, row, area.inner) && self.stack.len() >= 2 {
                let parent_idx = self.stack.len() - 2;
                let rel = (row - area.inner.y) as usize;
                let idx = area.scroll + rel;
                let len = self
                    .stack
                    .get(parent_idx)
                    .map(|l| l.items.len())
                    .unwrap_or(0);
                if idx < len {
                    self.stack.truncate(parent_idx + 1);
                    if let Some(level) = self.stack.last_mut() {
                        level.selected = idx;
                        level.scroll = level.scroll.min(idx);
                    }
                    self.list_gen += 1;
                    self.search_due = None;
                    self.last_remote_query = None;
                    self.focus = Focus::List;
                    self.set_status("返回上一级");
                    self.preview.dirty = true;
                    self.on_selection_changed(true);
                }
            }
        }
    }

    fn handle_mouse_scroll(&mut self, col: u16, row: u16, down: bool) {
        if let Some(rect) = self.mouse.preview {
            if Self::point_in_rect(col, row, rect) {
                self.scroll_preview(if down { 3 } else { -3 });
                return;
            }
        }
        if let Some(area) = self.mouse.current {
            if Self::point_in_rect(col, row, area.inner) {
                self.focus = Focus::List;
                self.move_selection(if down { 3 } else { -3 });
            }
        }
    }

    pub fn handle_mouse(&mut self, mouse: MouseEvent) {
        if self.merge.is_some() {
            match mouse.kind {
                MouseEventKind::ScrollDown => self.merge_scroll_by(3),
                MouseEventKind::ScrollUp => self.merge_scroll_by(-3),
                _ => {}
            }
            return;
        }
        if self.log_modal.is_some() {
            match mouse.kind {
                MouseEventKind::ScrollDown => self.scroll_log_by(3),
                MouseEventKind::ScrollUp => self.scroll_log_by(-3),
                _ => {}
            }
            return;
        }
        if self.recent_modal.is_some()
            || self.backup_modal.is_some()
            || self.link_modal.is_some()
            || self.outline_modal.is_some()
        {
            match mouse.kind {
                MouseEventKind::ScrollDown => self.modal_scroll_selection(1),
                MouseEventKind::ScrollUp => self.modal_scroll_selection(-1),
                _ => {}
            }
            return;
        }
        if self.input.is_some()
            || self.show_help
            || self.show_spot
            || self.pending_edit.is_some()
            || self.pending_prefix.is_some()
            || self.preview.pending_yank.is_some()
            || self.preview.pending_g
        {
            return;
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.handle_mouse_click(mouse.column, mouse.row);
            }
            MouseEventKind::ScrollDown => {
                self.handle_mouse_scroll(mouse.column, mouse.row, true);
            }
            MouseEventKind::ScrollUp => {
                self.handle_mouse_scroll(mouse.column, mouse.row, false);
            }
            _ => {}
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let mods = key.modifiers;
        let ctrl = mods.contains(KeyModifiers::CONTROL);
        let alt = mods.contains(KeyModifiers::ALT);

        if self.merge.is_some() {
            self.handle_merge_key(key);
            return;
        }
        if self.backup_modal.is_some() {
            self.handle_backup_key(key);
            return;
        }
        if self.recent_modal.is_some() {
            self.handle_recent_key(key);
            return;
        }
        if self.link_modal.is_some() {
            self.handle_link_key(key);
            return;
        }
        if self.outline_modal.is_some() {
            self.handle_outline_key(key);
            return;
        }
        if self.command_palette.is_some() {
            self.handle_command_palette_key(key);
            return;
        }
        if self.log_modal.is_some() {
            self.handle_log_key(key);
            return;
        }

        if ctrl && matches!(key.code, KeyCode::Char('c')) {
            if self.pending_prefix.is_some() {
                self.pending_prefix = None;
            } else if self.show_spot {
                self.show_spot = false;
            } else if self.pending_edit.is_some() {
                if self.write_task.is_some() {
                    self.set_status("正在回传 FlowUs，请等待右下角进度条完成…");
                    return;
                }
                self.pending_edit = None;
                self.set_status("已放弃回传，远端未修改");
            } else if self.input.is_some() {
                self.cancel_input();
            } else if self.visual_select.is_some() {
                self.visual_select = None;
                self.set_status("退出可视选择模式");
            } else if self.preview.pending_yank.is_some()
                || self.preview.pending_g
                || self.preview.count_prefix.is_some()
            {
                self.preview.pending_yank = None;
                self.preview.pending_g = false;
                self.preview.count_prefix = None;
                self.set_status("已取消");
            } else {
                self.should_quit = true;
            }
            return;
        }

        if self.show_help {
            self.show_help = false;
            return;
        }

        if self.show_spot {
            if matches!(
                key.code,
                KeyCode::Tab | KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('~')
            ) {
                self.show_spot = false;
            }
            return;
        }

        if self.pending_edit.is_some() {
            if self.write_task.is_some() {
                self.set_status("正在回传 FlowUs，请等待右下角进度条完成…");
                return;
            }
            match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') => self.confirm_upload(),
                KeyCode::Char('m') | KeyCode::Char('M') => self.start_merge_from_pending(),
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                    self.pending_edit = None;
                    self.set_status("已放弃回传，远端未修改");
                }
                KeyCode::Char('e') => self.reedit_pending(),
                KeyCode::Char('q') => self.should_quit = true,
                KeyCode::Char('~') => self.show_help = true,
                _ => {}
            }
            return;
        }

        if self.input.is_some() {
            self.handle_input_key(key);
            return;
        }

        if self.pending_prefix.is_some() {
            self.handle_prefix_key(key);
            return;
        }

        // yazi 风格前缀键（g / c / ,）在列表上下文触发 which-key
        if self.focus == Focus::List && !ctrl && !alt {
            if let KeyCode::Char(c @ ('g' | 'c' | ',' | 't')) = key.code {
                self.pending_prefix = Some(c);
                return;
            }
        }

        if ctrl && matches!(key.code, KeyCode::Char('l')) {
            return;
        }

        match self.focus {
            Focus::List => self.handle_list_key(key),
            Focus::Preview | Focus::FullPreview => self.handle_preview_key(key),
        }
    }

    fn handle_input_key(&mut self, key: KeyEvent) {
        self.handle_input_insert_key(key);
    }

    fn handle_input_insert_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let page = self.list_view_height.max(1) as i32;
        let mut changed = false;
        let mut nav = false;
        match key.code {
            KeyCode::Esc => {
                self.cancel_input();
                return;
            }
            KeyCode::Char('o') if ctrl => {
                let purpose = self.input.as_ref().map(|i| i.purpose);
                match purpose {
                    Some(InputPurpose::Search) => {
                        let q = self
                            .input
                            .as_ref()
                            .map(|i| i.text.trim().to_string())
                            .unwrap_or_default();
                        if q.is_empty() {
                            self.set_status("先输入关键词，再按 Ctrl+o 触发在线搜索");
                        } else {
                            self.trigger_remote_search(true);
                        }
                    }
                    Some(InputPurpose::Find) => {
                        self.set_status("查找仅使用本地缓存；在线搜索请使用 s/S 后按 Ctrl+o");
                    }
                    _ => {}
                }
                return;
            }
            KeyCode::Enter => {
                self.commit_input();
                return;
            }
            KeyCode::Tab => {
                let purpose = self.input.as_ref().map(|i| i.purpose);
                let in_search_results = self
                    .current_level()
                    .map(|l| l.kind == ViewKind::Search)
                    .unwrap_or(false);
                if matches!(purpose, Some(InputPurpose::Search) | Some(InputPurpose::Find))
                    && in_search_results
                {
                    self.input = None;
                    self.focus = Focus::Preview;
                    self.preview.dirty = true;
                    self.focus_preview_cursor_from_view();
                    self.set_status("预览搜索结果 · Esc/Ctrl+p 返回列表");
                    return;
                }
                self.commit_input();
                if self.preview.item.is_some() {
                    self.focus = Focus::Preview;
                    self.preview.dirty = true;
                    self.focus_preview_cursor_from_view();
                }
                return;
            }
            KeyCode::Down => {
                self.move_selection(1);
                self.preview.dirty = true;
                nav = true;
            }
            KeyCode::Up => {
                self.move_selection(-1);
                self.preview.dirty = true;
                nav = true;
            }
            KeyCode::PageDown => {
                self.move_selection(page);
                self.preview.dirty = true;
                nav = true;
            }
            KeyCode::PageUp => {
                self.move_selection(-page);
                self.preview.dirty = true;
                nav = true;
            }
            KeyCode::Char('n') if ctrl => {
                self.move_selection(1);
                self.preview.dirty = true;
                nav = true;
            }
            KeyCode::Char('p') if ctrl => {
                self.move_selection(-1);
                self.preview.dirty = true;
                nav = true;
            }
            _ => {}
        }
        if nav {
            return;
        }
        if let Some(input) = &mut self.input {
            match key.code {
                KeyCode::Left => {
                    input.cursor = input.cursor.saturating_sub(1);
                }
                KeyCode::Right => {
                    input.cursor = (input.cursor + 1).min(input.char_count());
                }
                KeyCode::Home => input.cursor = 0,
                KeyCode::End => input.cursor = input.char_count(),
                KeyCode::Backspace => {
                    let before = input.text.clone();
                    input.backspace();
                    changed = input.text != before;
                }
                KeyCode::Delete => {
                    let before = input.text.clone();
                    input.delete_at();
                    changed = input.text != before;
                }
                KeyCode::Char('u') if ctrl => {
                    let before = input.text.clone();
                    input.delete_to_start();
                    changed = input.text != before;
                }
                KeyCode::Char('k') if ctrl => {
                    let before = input.text.clone();
                    input.delete_to_end();
                    changed = input.text != before;
                }
                KeyCode::Char('w') if ctrl => {
                    let before = input.text.clone();
                    input.delete_word_before();
                    changed = input.text != before;
                }
                KeyCode::Char('a') if ctrl => input.cursor = 0,
                KeyCode::Char('e') if ctrl => input.cursor = input.char_count(),
                KeyCode::Char(c) if !ctrl && !alt => {
                    input.insert_char(c);
                    changed = true;
                }
                _ => {}
            }
        }
        if changed {
            self.on_input_text_changed();
        }
    }

    fn handle_list_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if self.visual_select.is_some() {
            match key.code {
                KeyCode::Esc | KeyCode::Char('v') | KeyCode::Char('V') => {
                    self.visual_select = None;
                    self.set_status("退出可视选择模式");
                }
                KeyCode::Char('y') => {
                    self.visual_select = None;
                    self.yank_files_to_clipboard();
                }
                KeyCode::Char('x') => {
                    self.cut_selection_or_current();
                }
                KeyCode::Char('Y') | KeyCode::Char('X') => {
                    self.visual_select = None;
                    self.unyank();
                }
                KeyCode::Char('j') | KeyCode::Down => {
                    self.move_selection(1);
                    self.apply_visual_selection_range();
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    self.move_selection(-1);
                    self.apply_visual_selection_range();
                }
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Char('Q') => self.should_quit = true,
            KeyCode::Char('~') | KeyCode::F(1) => self.show_help = true,
            KeyCode::Esc => self.escape_action(),
            KeyCode::Char('k') if ctrl => self.open_command_palette(),
            KeyCode::Char('j') | KeyCode::Down => self.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_selection(-1),
            KeyCode::Char(c) if ('1'..='9').contains(&c) => {
                let idx = (c as u8).saturating_sub(b'1') as usize;
                self.switch_tab(idx);
            }
            KeyCode::Char('[') => self.switch_tab_relative(-1),
            KeyCode::Char(']') => self.switch_tab_relative(1),
            KeyCode::Char('{') => self.swap_current_tab(-1),
            KeyCode::Char('}') => self.swap_current_tab(1),
            KeyCode::Char('f') if ctrl => {
                let page = self.preview.view_height.max(1) as i64;
                self.scroll_preview(page);
                self.set_status("预览向下翻一页");
            }
            KeyCode::Char('b') if ctrl => {
                let page = self.preview.view_height.max(1) as i64;
                self.scroll_preview(-page);
                self.set_status("预览向上翻一页");
            }
            KeyCode::Char(' ') => self.toggle_selection_current(),
            KeyCode::Char('a') if ctrl => self.select_all_current(false),
            KeyCode::Char('r') if ctrl => self.select_all_current(true),
            KeyCode::Char('s') if ctrl => {
                if self
                    .current_level()
                    .map(|l| l.kind == ViewKind::Search)
                    .unwrap_or(false)
                {
                    self.go_back_level();
                    self.set_status("已取消搜索");
                } else {
                    self.set_status("没有正在进行的搜索");
                }
            }
            KeyCode::Char('o') if ctrl => {
                if self
                    .current_level()
                    .map(|l| l.kind == ViewKind::Search)
                    .unwrap_or(false)
                {
                    self.trigger_remote_search(true);
                } else {
                    self.set_status("当前不在搜索结果视图");
                }
            }
            KeyCode::Char('p') if ctrl => {
                if self.preview.item.is_some() {
                    self.focus = Focus::Preview;
                    self.preview.dirty = true;
                    self.focus_preview_cursor_from_view();
                    self.update_preview_cursor_status();
                } else {
                    self.set_status("当前没有可预览内容");
                }
            }
            KeyCode::Char('v') if ctrl => {
                if self.preview.item.is_some() {
                    self.focus = Focus::Preview;
                    self.preview.dirty = true;
                    self.focus_preview_cursor_from_view();
                    self.start_visual();
                }
            }
            KeyCode::Char('v') => self.start_visual_select(true),
            KeyCode::Char('V') => self.start_visual_select(false),
            KeyCode::Char('J') => self.scroll_preview(5),
            KeyCode::Char('K') => self.scroll_preview(-5),
            KeyCode::Tab => self.show_spot = !self.show_spot,
            KeyCode::Enter | KeyCode::Char('o') => self.open_or_enter_current(),
            KeyCode::Char('l') | KeyCode::Right => self.open_or_enter_current(),
            KeyCode::Char('h') | KeyCode::Left => self.go_back_level(),
            KeyCode::Char('a') => self.begin_create(),
            KeyCode::Char('r') => self.begin_rename(),
            KeyCode::Char('R') => {
                self.force_refresh_preview();
                self.refresh_list();
            }
            KeyCode::Char('F') => self.enter_full_preview(),
            KeyCode::Char('e') => self.request_editor(),
            KeyCode::Char('y') => self.yank_files_to_clipboard(),
            KeyCode::Char('x') => self.cut_selection_or_current(),
            KeyCode::Char('p') | KeyCode::Char('P') if !ctrl => self.paste_move_here(),
            KeyCode::Char('Y') | KeyCode::Char('X') => self.unyank(),
            KeyCode::Char('s') => self.begin_search(false),
            KeyCode::Char('S') => self.begin_search(true),
            KeyCode::Char('f') => self.begin_filter(),
            KeyCode::Char('/') => self.begin_find(false),
            KeyCode::Char('?') => self.begin_find(true),
            KeyCode::Char('n') => self.repeat_find(false),
            KeyCode::Char('N') => self.repeat_find(true),
            KeyCode::Char('w') => self.start_sync(),
            KeyCode::Char('C') => self.start_compare_merge(),
            KeyCode::Char('U') => self.undo_last_write(),
            KeyCode::Char('B') => self.open_backup_modal(),
            KeyCode::Char('L') => self.open_log_modal(),
            KeyCode::Char('H') => self.open_recent_modal(),
            KeyCode::Char('T') => self.open_outline_modal(),
            _ => {}
        }
    }

    fn handle_preview_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let page = self.preview.view_height.max(1) as i64;
        let half = (page / 2).max(1);
        if self.preview.visual.is_some() {
            match key.code {
                KeyCode::Esc | KeyCode::Char('V') | KeyCode::Char('v') => {
                    self.cancel_visual();
                }
                KeyCode::Char('j') | KeyCode::Down => self.move_visual_cursor(1),
                KeyCode::Char('k') | KeyCode::Up => self.move_visual_cursor(-1),
                KeyCode::Char('h') | KeyCode::Left => self.move_visual_col(-1),
                KeyCode::Char('l') | KeyCode::Right => self.move_visual_col(1),
                KeyCode::Char('d') if ctrl => self.move_visual_cursor(half),
                KeyCode::Char('u') if ctrl => self.move_visual_cursor(-half),
                KeyCode::PageDown => self.move_visual_cursor(page),
                KeyCode::PageUp => self.move_visual_cursor(-page),
                KeyCode::Char('0') => self.set_visual_col(0),
                KeyCode::Char('$') => self.set_visual_col(usize::MAX),
                KeyCode::Char('g') => {
                    let start = self.preview_content_bounds().0;
                    self.set_visual_cursor(start);
                }
                KeyCode::Char('G') => {
                    let end = self.preview_content_bounds().1;
                    self.set_visual_cursor(end);
                }
                KeyCode::Char('}') => {
                    let cur = self.preview.visual.map(|v| v.cursor).unwrap_or(0);
                    let target = self.next_paragraph_boundary(cur, true);
                    self.set_visual_cursor(target);
                }
                KeyCode::Char('{') => {
                    let cur = self.preview.visual.map(|v| v.cursor).unwrap_or(0);
                    let target = self.next_paragraph_boundary(cur, false);
                    self.set_visual_cursor(target);
                }
                KeyCode::Char('y') | KeyCode::Enter => self.copy_visual_selection(),
                KeyCode::Char('c') => self.copy_visual_selection(),
                KeyCode::Char('q') => self.should_quit = true,
                KeyCode::Char('~') | KeyCode::F(1) => self.show_help = true,
                _ => {}
            }
            return;
        }

        if self.preview.pending_yank.is_some() {
            self.handle_pending_yank_key(key);
            return;
        }

        if self.preview.pending_g {
            self.preview.pending_g = false;
            match key.code {
                KeyCode::Char('g') => {
                    let start = self.preview_content_bounds().0;
                    self.set_preview_cursor(start);
                    self.update_preview_cursor_status();
                }
                KeyCode::Char('y') => {
                    self.copy_page_markdown();
                }
                KeyCode::Esc => {
                    self.set_status("已取消 g 前缀");
                }
                _ => {
                    self.set_status("未知 g 前缀（gg 到开头 · gy 复制整页 Markdown）");
                }
            }
            return;
        }

        if let KeyCode::Char(c) = key.code {
            if !ctrl && !alt && c.is_ascii_digit() {
                if c != '0' || self.preview.count_prefix.is_some() {
                    let d = c.to_digit(10).unwrap_or(0) as usize;
                    let next = self
                        .preview
                        .count_prefix
                        .unwrap_or(0)
                        .saturating_mul(10)
                        .saturating_add(d)
                        .min(9999);
                    self.preview.count_prefix = Some(next);
                    self.set_status(format!("计数: {}", next));
                    return;
                }
            }
        }
        let count = self.preview.count_prefix.take();

        match key.code {
            KeyCode::Char('q') | KeyCode::Char('Q') => self.should_quit = true,
            KeyCode::Char('~') | KeyCode::F(1) => self.show_help = true,
            KeyCode::Esc => {
                self.set_status("");
                if !self.preview.search_query.is_empty() {
                    self.preview.search_query.clear();
                    self.preview.search_matches.clear();
                    self.preview.search_index = 0;
                    self.set_status("已清除页内搜索");
                    return;
                }
                if self.focus == Focus::FullPreview {
                    self.focus = self.full_from;
                } else {
                    self.focus = Focus::List;
                }
                self.preview.dirty = true;
            }
            KeyCode::Char('h') | KeyCode::Left => {
                self.move_preview_col(-1);
            }
            KeyCode::Char('l') | KeyCode::Right => {
                self.move_preview_col(1);
            }
            KeyCode::Char('0') => {
                self.set_preview_col(0);
                self.update_preview_cursor_status();
            }
            KeyCode::Char('^') => {
                self.set_preview_col_first_non_space();
                self.update_preview_cursor_status();
            }
            KeyCode::Char('$') => {
                self.set_preview_col_end();
                self.update_preview_cursor_status();
            }
            KeyCode::Char('p') if ctrl => {
                if self.focus == Focus::FullPreview {
                    self.focus = self.full_from;
                } else {
                    self.focus = Focus::List;
                }
                self.preview.dirty = true;
                self.set_status("返回列表");
            }
            KeyCode::Char('F') => self.enter_full_preview(),
            KeyCode::Char('k') if ctrl => self.open_command_palette(),
            KeyCode::Char('j') | KeyCode::Down => {
                let n = count.unwrap_or(1) as i64;
                self.move_preview_cursor(n);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                let n = count.unwrap_or(1) as i64;
                self.move_preview_cursor(-n);
            }
            KeyCode::Char('J') => self.move_preview_cursor(5),
            KeyCode::Char('K') => self.move_preview_cursor(-5),
            KeyCode::Char('d') if ctrl => self.move_preview_cursor(half),
            KeyCode::Char('u') if ctrl => self.move_preview_cursor(-half),
            KeyCode::Char('f') if ctrl => self.move_preview_cursor(page),
            KeyCode::Char('b') if ctrl => self.move_preview_cursor(-page),
            KeyCode::Char(' ') => self.move_preview_cursor(page),
            KeyCode::Char('b') => self.move_preview_cursor(-page),
            KeyCode::PageDown => self.move_preview_cursor(page),
            KeyCode::PageUp => self.move_preview_cursor(-page),
            KeyCode::Char('g') => {
                self.preview.pending_g = true;
                self.set_status("g: gg 到开头 · gy 复制整页 Markdown");
            }
            KeyCode::Char('G') => {
                let (start, end) = self.preview_content_bounds();
                let target = if let Some(n) = count {
                    start.saturating_add(n.saturating_sub(1)).min(end)
                } else {
                    end
                };
                self.set_preview_cursor(target);
                self.update_preview_cursor_status();
            }
            KeyCode::Char('/') | KeyCode::Char('?') => self.begin_preview_search(),
            KeyCode::Char('n') => self.preview_next_match(false),
            KeyCode::Char('N') => self.preview_next_match(true),
            KeyCode::Char(']') => self.jump_preview_heading(true),
            KeyCode::Char('[') => self.jump_preview_heading(false),
            KeyCode::Enter | KeyCode::Char('o') => self.open_links_modal(),
            KeyCode::Char('v') if ctrl => self.start_visual(),
            KeyCode::Char('V') => self.start_visual_mode(VisualMode::Line),
            KeyCode::Char('v') => self.start_visual_mode(VisualMode::Char),
            KeyCode::Char('y') => self.start_yank_operator(count),
            KeyCode::Tab => self.show_spot = !self.show_spot,
            KeyCode::Char('c') => self.copy_page_plain(),
            KeyCode::Char('Y') => self.copy_url(),
            KeyCode::Char('e') => self.request_editor(),
            KeyCode::Char('C') => self.start_compare_merge(),
            KeyCode::Char('U') => self.undo_last_write(),
            KeyCode::Char('B') => self.open_backup_modal(),
            KeyCode::Char('L') => self.open_log_modal(),
            KeyCode::Char('H') => self.open_recent_modal(),
            KeyCode::Char('T') => self.open_outline_modal(),
            _ => {}
        }
    }

    pub fn handle_paste(&mut self, text: &str) {
        if let Some(input) = &mut self.input {
            let cleaned: String = text.chars().filter(|c| !c.is_control()).collect();
            input.insert_str(&cleaned);
        }
        if self.input.is_some() {
            self.on_input_text_changed();
        }
    }

    pub fn tick(&mut self) {
        loop {
            match self.list_rx.try_recv() {
                Ok(msg) => self.handle_list_msg(msg),
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }
        loop {
            match self.preview_rx.try_recv() {
                Ok(msg) => self.handle_preview_msg(msg),
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }
        loop {
            match self.sync_rx.try_recv() {
                Ok(SyncMsg::Progress(msg)) => {
                    self.set_status(format!("同步: {}", msg));
                    self.update_log("sync", LogLevel::Info, format!("同步: {}", msg));
                }
                Ok(SyncMsg::Done { res, cache }) => {
                    self.sync_running = false;
                    self.cache = cache;
                    match res {
                        Ok(report) => {
                            self.after_cache_reload();
                            let mut msg = format!(
                                "同步完成: 更新 {} 篇，跳过 {} 篇，失败 {}",
                                report.markdown_ok, report.markdown_skipped, report.markdown_err
                            );
                            if !report.notes.is_empty() {
                                msg.push_str(&format!("（提示 {} 条）", report.notes.len()));
                            }
                            if report.markdown_err > 0 {
                                self.set_error(msg);
                            } else {
                                self.set_status(msg.clone());
                                self.push_log(LogLevel::Success, msg);
                            }
                        }
                        Err(e) => self.set_error(format!("同步失败: {}", e)),
                    }
                }
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }

        loop {
            match self.write_rx.try_recv() {
                Ok(WriteMsg::Progress {
                    label,
                    current,
                    total,
                }) => {
                    let log_msg = if total > 0 {
                        format!("{} ({}/{})", label, current, total)
                    } else {
                        label.clone()
                    };
                    if let Some(task) = &mut self.write_task {
                        task.label = label;
                        task.current = current;
                        task.total = total;
                    }
                    self.update_log("write-progress", LogLevel::Info, log_msg);
                }
                Ok(WriteMsg::Done(outcome)) => {
                    self.write_task = None;
                    self.handle_write_done(outcome);
                }
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }

        if let Some(due) = self.search_due {
            if Instant::now() >= due {
                self.search_due = None;
                if self.input.is_some() {
                    self.trigger_remote_search(false);
                }
            }
        }

        self.spinner_frame = (self.start.elapsed().as_millis() / 100) as usize;

        if self.cache_dirty
            && self.write_task.is_none()
            && self.last_save.elapsed() >= Duration::from_secs(1)
        {
            self.cache.save();
            self.cache_dirty = false;
            self.last_save = Instant::now();
        }
        if self.recent_dirty && self.last_recent_save.elapsed() >= Duration::from_secs(1) {
            crate::cache::save_recent(&self.recent);
            self.recent_dirty = false;
            self.last_recent_save = Instant::now();
        }
    }

    fn handle_write_done(&mut self, outcome: WriteOutcome) {
        match outcome {
            WriteOutcome::Created { res, cache } => self.handle_create_done(res, cache),
            WriteOutcome::Renamed {
                page_id,
                old_title,
                res,
            } => self.handle_rename_done(&page_id, old_title, res),
            WriteOutcome::Moved {
                dest_title,
                moved,
                skipped,
                errors,
                moved_ids,
                old_parents,
                cache,
            } => self.handle_move_done(
                dest_title,
                moved,
                skipped,
                errors,
                moved_ids,
                old_parents,
                cache,
            ),
            WriteOutcome::Edited { page_id, res } => {
                self.handle_edit_done(&page_id, res)
            }
            WriteOutcome::EditConflict {
                page_id,
                base,
                local,
                remote,
            } => self.open_merge_conflict(page_id, base, local, remote),
            WriteOutcome::MergeFetched {
                page_id,
                title,
                kind,
                base,
                local,
                res,
            } => self.open_merge_from_fetch(page_id, title, kind, base, local, res),
            WriteOutcome::UndoRenameDone {
                page_id,
                title,
                res,
            } => self.handle_undo_rename_done(&page_id, title, res),
            WriteOutcome::UndoMoveDone {
                moved,
                errors,
                cache,
            } => self.handle_undo_move_done(moved, errors, cache),
            WriteOutcome::AttachmentDownloaded { label, url, res } => {
                self.handle_attachment_done(label, url, res)
            }
        }
    }

    fn handle_list_msg(&mut self, msg: ListMsg) {
        match msg {
            ListMsg::Workspace { gen, res } => match res {
                Ok(pages) => {
                    self.cache.upsert_pages(&pages);
                    self.cache_dirty = true;
                    if gen == self.list_gen {
                        let mut applied = false;
                        if let Some(level) = self.stack.last_mut() {
                            if level.kind == ViewKind::Workspace {
                                let mut pages = pages;
                                sort_pages(&mut pages);
                                let was_first = level.selected == 0;
                                let prev_id = level.items.get(level.selected).map(|i| i.id.clone());
                                level.items = pages;
                                if was_first {
                                    level.selected = 0;
                                    level.scroll = 0;
                                } else if let Some(pid) = prev_id {
                                    if let Some(pos) = level.items.iter().position(|i| i.id == pid) {
                                        level.selected = pos;
                                    } else {
                                        level.selected =
                                            level.selected.min(level.items.len().saturating_sub(1));
                                    }
                                } else {
                                    level.selected =
                                        level.selected.min(level.items.len().saturating_sub(1));
                                }
                                level.loading = false;
                                level.local_only = false;
                                let shown = level.items.len();
                                self.set_status(format!("空间目录 · {} 项", shown));
                                applied = true;
                            }
                        }
                        if applied {
                            self.on_selection_changed(true);
                        }
                    }
                }
                Err(e) => {
                    if gen == self.list_gen {
                        if let Some(level) = self.stack.last_mut() {
                            if level.kind == ViewKind::Workspace {
                                level.loading = false;
                            }
                        }
                        let page_scoped = e.contains("workspace-scoped")
                            || e.contains("page-scoped credentials");
                        if page_scoped {
                            self.set_error(
                                "当前 Token 为页面级授权，无法列出空间目录；请按 / 搜索，或先运行 flowus sync --page-id <页面ID> 建立缓存",
                            );
                        } else {
                            self.set_error(format!("加载空间目录失败: {}", e));
                        }
                    }
                }
            },
            ListMsg::Children {
                gen,
                parent_id,
                res,
            } => match res {
                Ok(pages) => {
                    self.cache.upsert_pages(&pages);
                    self.cache_dirty = true;
                    if gen == self.list_gen {
                        let mut applied = false;
                        if let Some(level) = self.stack.last_mut() {
                            if level.kind == ViewKind::Children
                                && level.parent_id.as_deref() == Some(parent_id.as_str())
                            {
                                let mut pages = pages;
                                sort_pages(&mut pages);
                                let was_first = level.selected == 0;
                                let prev_id = level.items.get(level.selected).map(|i| i.id.clone());
                                level.items = pages;
                                if was_first {
                                    level.selected = 0;
                                    level.scroll = 0;
                                } else if let Some(pid) = prev_id {
                                    if let Some(pos) =
                                        level.items.iter().position(|i| i.id == pid)
                                    {
                                        level.selected = pos;
                                    } else {
                                        level.selected = 0;
                                        level.scroll = 0;
                                    }
                                } else {
                                    level.selected = 0;
                                    level.scroll = 0;
                                }
                                level.loading = false;
                                level.local_only = false;
                                let shown = level.items.len();
                                self.set_status(format!("子目录 · {} 项", shown));
                                applied = true;
                            }
                        }
                        if applied {
                            self.on_selection_changed(true);
                        }
                    }
                }
                Err(e) => {
                    if gen == self.list_gen {
                        let had_items = if let Some(level) = self.stack.last_mut() {
                            if level.kind == ViewKind::Children {
                                level.loading = false;
                                !level.items.is_empty()
                            } else {
                                false
                            }
                        } else {
                            false
                        };
                        if had_items {
                            self.set_error(format!("刷新子页面失败，继续显示缓存: {}", e));
                        } else {
                            self.set_error(format!("加载子页面失败: {}", e));
                        }
                    }
                }
            },
            ListMsg::Search { gen, query, res } => match res {
                Ok(pages) => {
                    let remote_len = pages.len();
                    self.cache.upsert_pages(&pages);
                    self.cache_dirty = true;
                    if gen == self.list_gen {
                        let mut applied = false;
                        let mut toast = String::new();
                        if let Some(level) = self.stack.last_mut() {
                            if level.kind == ViewKind::Search
                                && level.query.as_deref() == Some(query.as_str())
                            {
                                let remote_ids: HashSet<String> =
                                    pages.iter().map(|p| p.id.clone()).collect();
                                let include_content = level.search_content;
                                let local_extra: Vec<PageItem> = self
                                    .cache
                                    .local_search_scoped(&query, include_content)
                                    .into_iter()
                                    .filter(|p| !remote_ids.contains(&p.id))
                                    .collect();
                                let extra_len = local_extra.len();
                                let mut merged = pages;
                                merged.extend(local_extra);
                                let len = merged.len();
                                level.items = merged;
                                level.selected =
                                    level.selected.min(len.saturating_sub(1));
                                level.loading = false;
                                level.local_only = false;
                                let msg = if len == 0 {
                                    format!("在线搜索 “{}” · 0 条（页面级 Token 请确认已在 FlowUs 授权页面）", query)
                                } else if extra_len > 0 {
                                    format!(
                                        "在线搜索 “{}” · {} 条（在线 {} + 本地缓存 {}）",
                                        query, len, remote_len, extra_len
                                    )
                                } else {
                                    format!("在线搜索 “{}” · {} 条", query, len)
                                };
                                toast = msg;
                                applied = true;
                            }
                        }
                        if applied {
                            self.set_status(toast.clone());
                            self.push_log(LogLevel::Info, toast);
                        }
                        if applied {
                            if self.input.is_some() {
                                self.preview.dirty = true;
                                self.on_selection_changed(false);
                            } else {
                                self.on_selection_changed(true);
                            }
                        }
                    }
                }
                Err(e) => {
                    if gen == self.list_gen {
                        if let Some(level) = self.stack.last_mut() {
                            if level.kind == ViewKind::Search
                                && level.query.as_deref() == Some(query.as_str())
                            {
                                level.loading = false;
                            }
                        }
                        self.set_error(format!("搜索失败: {}（保留本地缓存结果）", e));
                    }
                }
            },
        }
    }

    fn handle_preview_msg(&mut self, msg: PreviewMsg) {
        let PreviewMsg::Loaded {
            gen,
            page_id,
            res,
        } = msg;
        match res {
            Ok((markdown, last_edited)) => {
                self.cache
                    .put_markdown(&page_id, markdown.clone(), last_edited.clone());
                self.cache_dirty = true;
                if gen == self.preview_gen
                    && self
                        .preview
                        .item
                        .as_ref()
                        .map(|i| i.id == page_id)
                        .unwrap_or(false)
                {
                    self.preview.markdown = markdown;
                    self.preview.last_edited_time = last_edited;
                    self.preview.loading = false;
                    self.preview.from_cache = false;
                    self.preview.error = None;
                    self.preview.visual = None;
                    self.preview.dirty = true;
                }
            }
            Err(e) => {
                if gen == self.preview_gen
                    && self
                        .preview
                        .item
                        .as_ref()
                        .map(|i| i.id == page_id)
                        .unwrap_or(false)
                {
                    self.preview.loading = false;
                    if self.preview.markdown.is_empty() {
                        self.preview.error = Some(e.clone());
                        self.push_log(LogLevel::Error, format!("预览失败 {}: {}", page_id, e));
                    } else {
                        self.set_error(format!("刷新预览失败: {}", e));
                    }
                    self.preview.dirty = true;
                }
            }
        }
    }

    pub fn save_cache(&mut self) {
        if self.cache_dirty {
            self.cache.save();
            self.cache_dirty = false;
        }
        if self.recent_dirty {
            crate::cache::save_recent(&self.recent);
            self.recent_dirty = false;
        }
    }
}

fn download_attachment_to_cache(url: &str) -> Result<String, String> {
    let resp = ureq::get(url)
        .timeout(Duration::from_secs(60))
        .call()
        .map_err(|e| format!("HTTP 请求失败: {}", e))?;
    let mut bytes: Vec<u8> = Vec::new();
    resp.into_reader()
        .read_to_end(&mut bytes)
        .map_err(|e| format!("读取内容失败: {}", e))?;
    let raw_name = url
        .split('?')
        .next()
        .unwrap_or(url)
        .split('#')
        .next()
        .unwrap_or(url)
        .rsplit('/')
        .next()
        .unwrap_or("attachment");
    let safe_name: String = raw_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let name = if safe_name.is_empty() || safe_name == "." || safe_name == ".." {
        "attachment".to_string()
    } else {
        safe_name
    };
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut hasher);
    let hash = hasher.finish();
    let dir = crate::cache::cache_dir().join("attachments");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建附件目录失败: {}", e))?;
    let path = dir.join(format!("{:08x}-{}", hash as u32, name));
    std::fs::write(&path, &bytes).map_err(|e| format!("写入附件失败: {}", e))?;
    Ok(path.display().to_string())
}

fn copy_to_clipboard(text: &str) -> bool {
    for (cmd, args) in [
        ("xclip", vec!["-selection", "clipboard"]),
        ("wl-copy", vec![]),
    ] {
        if let Ok(mut child) = Command::new(cmd)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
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
