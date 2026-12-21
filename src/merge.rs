#[derive(Clone, Debug)]
struct Hunk {
    base_start: usize,
    base_end: usize,
    lines: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Remote,
    Local,
}

struct TaggedHunk {
    side: Side,
    hunk: Hunk,
}

#[derive(Clone, Copy, Debug)]
pub struct ConflictBlock {
    pub start: usize,
    pub mid: usize,
    pub end: usize,
}

#[derive(Clone, Copy, Debug)]
pub enum ConflictChoice {
    Remote,
    Local,
    Both,
}

pub fn split_lines(s: &str) -> Vec<String> {
    if s.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<String> = s.split('\n').map(|l| l.to_string()).collect();
    if s.ends_with('\n') {
        lines.pop();
    }
    lines
}

pub fn join_lines(lines: &[String], trailing_newline: bool) -> String {
    let mut out = lines.join("\n");
    if trailing_newline && !out.is_empty() {
        out.push('\n');
    }
    out
}

fn diff_hunks(base: &[String], new: &[String]) -> Vec<Hunk> {
    let n = base.len();
    let m = new.len();
    if base == new {
        return Vec::new();
    }
    if n.saturating_mul(m) > 16_000_000 {
        return vec![Hunk {
            base_start: 0,
            base_end: n,
            lines: new.to_vec(),
        }];
    }
    let w = m + 1;
    let mut lcs = vec![0u16; (n + 1) * (m + 1)];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i * w + j] = if base[i] == new[j] {
                lcs[(i + 1) * w + j + 1].saturating_add(1)
            } else {
                lcs[(i + 1) * w + j].max(lcs[i * w + j + 1])
            };
        }
    }
    let mut hunks: Vec<Hunk> = Vec::new();
    let mut i = 0usize;
    let mut j = 0usize;
    let mut hunk_start: Option<usize> = None;
    let mut hunk_end = 0usize;
    let mut hunk_lines: Vec<String> = Vec::new();
    while i < n || j < m {
        if i < n && j < m && base[i] == new[j] {
            if let Some(s) = hunk_start.take() {
                hunks.push(Hunk {
                    base_start: s,
                    base_end: hunk_end,
                    lines: std::mem::take(&mut hunk_lines),
                });
            }
            i += 1;
            j += 1;
        } else if j >= m || (i < n && lcs[(i + 1) * w + j] >= lcs[i * w + j + 1]) {
            if hunk_start.is_none() {
                hunk_start = Some(i);
            }
            hunk_end = i + 1;
            i += 1;
        } else {
            if hunk_start.is_none() {
                hunk_start = Some(i);
                hunk_end = i;
            }
            hunk_lines.push(new[j].clone());
            j += 1;
        }
    }
    if let Some(s) = hunk_start.take() {
        hunks.push(Hunk {
            base_start: s,
            base_end: hunk_end,
            lines: hunk_lines,
        });
    }
    hunks
}

fn apply_region(base: &[String], gs: usize, ge: usize, hunks: &[&Hunk]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut ordered: Vec<&Hunk> = hunks.to_vec();
    ordered.sort_by_key(|h| (h.base_start, h.base_end));
    let mut cur = gs;
    for h in ordered {
        let start = h.base_start.max(gs).min(ge);
        let end = h.base_end.max(gs).min(ge);
        if start > cur {
            for k in cur..start {
                out.push(base[k].clone());
            }
        }
        out.extend(h.lines.iter().cloned());
        if end > cur {
            cur = end;
        }
    }
    if cur < ge {
        for k in cur..ge {
            out.push(base[k].clone());
        }
    }
    out
}

pub fn merge3(base: &str, remote: &str, local: &str) -> String {
    let base_lines = split_lines(base);
    let remote_lines = split_lines(remote);
    let local_lines = split_lines(local);
    let trailing = base.ends_with('\n') || remote.ends_with('\n') || local.ends_with('\n');

    let mut all: Vec<TaggedHunk> = Vec::new();
    for h in diff_hunks(&base_lines, &remote_lines) {
        all.push(TaggedHunk {
            side: Side::Remote,
            hunk: h,
        });
    }
    for h in diff_hunks(&base_lines, &local_lines) {
        all.push(TaggedHunk {
            side: Side::Local,
            hunk: h,
        });
    }
    all.sort_by_key(|t| (t.hunk.base_start, t.hunk.base_end));

    let mut out: Vec<String> = Vec::new();
    let mut pos = 0usize;
    let mut idx = 0usize;
    while idx < all.len() {
        let gs = all[idx].hunk.base_start;
        let mut ge = all[idx].hunk.base_end;
        let mut group_is_point = all[idx].hunk.base_start == all[idx].hunk.base_end;
        let point = gs;
        let mut end_idx = idx + 1;
        while end_idx < all.len() {
            let h = &all[end_idx].hunk;
            let overlaps = if group_is_point {
                if h.base_start == h.base_end {
                    h.base_start == point
                } else {
                    h.base_start <= point && point < h.base_end
                }
            } else if h.base_start == h.base_end {
                gs <= h.base_start && h.base_start < ge
            } else {
                h.base_start < ge && h.base_end > gs
            };
            if !overlaps {
                break;
            }
            if h.base_start != h.base_end {
                group_is_point = false;
            }
            ge = ge.max(h.base_end);
            end_idx += 1;
        }
        if gs > pos {
            out.extend(base_lines[pos..gs].iter().cloned());
        }
        let group = &all[idx..end_idx];
        let local_hunks: Vec<&Hunk> = group
            .iter()
            .filter(|t| t.side == Side::Local)
            .map(|t| &t.hunk)
            .collect();
        let remote_hunks: Vec<&Hunk> = group
            .iter()
            .filter(|t| t.side == Side::Remote)
            .map(|t| &t.hunk)
            .collect();
        let base_slice = &base_lines[gs..ge];
        let local_text = apply_region(&base_lines, gs, ge, &local_hunks);
        let remote_text = apply_region(&base_lines, gs, ge, &remote_hunks);
        if local_hunks.is_empty() {
            out.extend(remote_text);
        } else if remote_hunks.is_empty() {
            out.extend(local_text);
        } else if local_text == remote_text {
            out.extend(local_text);
        } else if local_text == base_slice {
            out.extend(remote_text);
        } else if remote_text == base_slice {
            out.extend(local_text);
        } else {
            out.push("<<<<<<< 远程".to_string());
            out.extend(remote_text);
            out.push("=======".to_string());
            out.extend(local_text);
            out.push(">>>>>>> 本地".to_string());
        }
        pos = ge;
        idx = end_idx;
    }
    if pos < base_lines.len() {
        out.extend(base_lines[pos..].iter().cloned());
    }
    join_lines(&out, trailing)
}

pub fn conflict_blocks(result: &str) -> Vec<ConflictBlock> {
    let lines = split_lines(result);
    let mut blocks = Vec::new();
    let mut i = 0usize;
    while i < lines.len() {
        if lines[i].starts_with("<<<<<<<") {
            if let Some(mid_rel) = lines[i + 1..].iter().position(|l| l == "=======") {
                let mid = i + 1 + mid_rel;
                if let Some(end_rel) = lines[mid + 1..].iter().position(|l| l.starts_with(">>>>>>>")) {
                    let end = mid + 1 + end_rel;
                    blocks.push(ConflictBlock {
                        start: i,
                        mid,
                        end,
                    });
                    i = end + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    blocks
}

pub fn conflict_count(result: &str) -> usize {
    conflict_blocks(result).len()
}

pub fn resolve_conflict(
    result: &str,
    idx: usize,
    choice: ConflictChoice,
) -> Option<String> {
    let lines = split_lines(result);
    let blocks = conflict_blocks(result);
    let block = blocks.get(idx)?;
    let trailing = result.ends_with('\n');
    let remote_part = &lines[block.start + 1..block.mid];
    let local_part = &lines[block.mid + 1..block.end];
    let mut replacement: Vec<String> = Vec::new();
    match choice {
        ConflictChoice::Remote => replacement.extend(remote_part.iter().cloned()),
        ConflictChoice::Local => replacement.extend(local_part.iter().cloned()),
        ConflictChoice::Both => {
            replacement.extend(remote_part.iter().cloned());
            replacement.extend(local_part.iter().cloned());
        }
    }
    let mut new_lines: Vec<String> = Vec::new();
    new_lines.extend(lines[..block.start].iter().cloned());
    new_lines.extend(replacement);
    new_lines.extend(lines[block.end + 1..].iter().cloned());
    Some(join_lines(&new_lines, trailing))
}

pub fn changed_line_flags(base: &str, new: &str) -> Vec<bool> {
    let base_lines = split_lines(base);
    let new_lines = split_lines(new);
    let hunks = diff_hunks(&base_lines, &new_lines);
    let mut flags = vec![false; new_lines.len()];
    let mut base_pos = 0usize;
    let mut new_pos = 0usize;
    for h in hunks {
        new_pos += h.base_start.saturating_sub(base_pos);
        for k in 0..h.lines.len() {
            if new_pos + k < flags.len() {
                flags[new_pos + k] = true;
            }
        }
        new_pos += h.lines.len();
        base_pos = h.base_end;
    }
    flags
}
