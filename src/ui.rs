use crate::app::{App, Focus, InputPurpose, LinkKind, LogLevel, ViewKind, VisualMode, YankStage};
use crate::model::{format_time, icon_prefix, icon_rgb};
use crate::markdown::{
    display_width, line_plain_text, rendered_line_content, rendered_line_prefix, truncate_to_width,
    BlockKind, C_BG, C_BLUE, C_FG, C_GRAY, C_GREEN, C_ORANGE, C_PURPLE, C_RED, C_SELECT_BG,
    C_YELLOW,
};
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;
use unicode_width::UnicodeWidthChar;

const C_HEADER_BG: Color = Color::Rgb(60, 56, 54);

fn icon_color(item: &crate::model::PageItem) -> Color {
    let (r, g, b) = icon_rgb(item);
    Color::Rgb(r, g, b)
}

fn draw_outer_frame(frame: &mut Frame, area: Rect) -> Rect {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::default().fg(C_GRAY))
        .style(Style::default().bg(C_BG));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    inner
}

fn draw_column_separator(frame: &mut Frame, col: Rect, frame_area: Rect) {
    if col.width == 0 || col.height == 0 {
        return;
    }
    let style = Style::default().fg(C_GRAY).bg(C_BG);
    let lines: Vec<Line<'static>> = (0..col.height)
        .map(|_| Line::from(Span::styled("│", style)))
        .collect();
    frame.render_widget(Paragraph::new(lines), col);
    if frame_area.height >= 2 {
        let x = col.x;
        let top_y = frame_area.y;
        let bottom_y = frame_area.y + frame_area.height - 1;
        let buf = frame.buffer_mut();
        buf.set_string(x, top_y, "┬", style);
        buf.set_string(x, bottom_y, "┴", style);
    }
}


pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    frame.render_widget(
        Block::default().style(Style::default().bg(C_BG).fg(C_FG)),
        area,
    );
    app.mouse = crate::app::MouseAreas::default();
    if app.merge.is_some() {
        draw_merge_view(frame, app, area);
        return;
    }

    let show_tabbar = app.tabs.len() > 1;
    let (top_area, tab_area, main_area, status_area) = if show_tabbar {
        let parts = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Min(0),
                Constraint::Length(1),
            ])
            .split(area);
        (parts[0], Some(parts[1]), parts[2], parts[3])
    } else {
        let parts = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Min(0),
                Constraint::Length(1),
            ])
            .split(area);
        (parts[0], None, parts[1], parts[2])
    };

    draw_topbar(frame, app, top_area);
    if let Some(tab_bar) = tab_area {
        draw_tabbar(frame, app, tab_bar);
    }
    let pane_search = !app.show_help
        && app
            .input
            .as_ref()
            .map(|i| {
                matches!(
                    i.purpose,
                    InputPurpose::Search
                        | InputPurpose::Find
                        | InputPurpose::Filter
                        | InputPurpose::PreviewSearch
                )
            })
            .unwrap_or(false);
    let mut input_rect: Option<Rect> = None;
    let in_unified = app.focus != Focus::FullPreview && main_area.width >= 64;
    if !in_unified {
        if pane_search {
            let (bar, content) = split_search_bar(main_area);
            input_rect = Some(bar);
            draw_preview(frame, app, content, true);
        } else {
            draw_preview(frame, app, main_area, true);
        }
    } else {
        let inner = draw_outer_frame(frame, main_area);
        if inner.height > 0 && inner.width > 0 {
            let yazi_columns = main_area.width >= 96;
            if yazi_columns {
                let (r0, r1, r2) = app.layout_ratio;
                let total = (r0 as u32 + r1 as u32 + r2 as u32).max(1);
                let available = inner.width.saturating_sub(2);
                let _ = r2;
                let mut parent_w = ((available as u32 * r0 as u32) / total).max(10) as u16;
                let mut current_w = ((available as u32 * r1 as u32) / total).max(14) as u16;
                let preview_min = 20u16;
                while parent_w + current_w + preview_min > available {
                    if current_w > 14 && current_w >= parent_w {
                        current_w -= 1;
                    } else if parent_w > 10 {
                        parent_w -= 1;
                    } else {
                        break;
                    }
                }
                if pane_search {
                    let left_w = (parent_w + current_w).min(available.saturating_sub(16));
                    let cols = Layout::default()
                        .direction(Direction::Horizontal)
                        .constraints([
                            Constraint::Length(left_w),
                            Constraint::Length(1),
                            Constraint::Min(0),
                        ])
                        .split(inner);
                    draw_column_separator(frame, cols[1], main_area);
                    let (bar, list_area) = split_search_bar(cols[0]);
                    input_rect = Some(bar);
                    draw_list(frame, app, list_area);
                    draw_preview(frame, app, cols[2], false);
                } else {
                    let cols = Layout::default()
                        .direction(Direction::Horizontal)
                        .constraints([
                            Constraint::Length(parent_w),
                            Constraint::Length(1),
                            Constraint::Length(current_w),
                            Constraint::Length(1),
                            Constraint::Min(0),
                        ])
                        .split(inner);
                    draw_column_separator(frame, cols[1], main_area);
                    draw_column_separator(frame, cols[3], main_area);
                    if app.stack.len() >= 2 {
                        draw_parent(frame, app, cols[0]);
                        draw_list(frame, app, cols[2]);
                    } else {
                        draw_list(frame, app, cols[0]);
                        draw_root_subpane(frame, app, cols[2]);
                    }
                    draw_preview(frame, app, cols[4], false);
                }
            } else {
                let (r0, r1, r2) = app.layout_ratio;
                let left_ratio = (r0 as u32 + r1 as u32).max(1);
                let total = (left_ratio + r2 as u32).max(1);
                let available = inner.width.saturating_sub(1);
                let list_width = ((available as u32 * left_ratio) / total) as u16;
                let list_width = list_width
                    .clamp(24, 60)
                    .min(available.saturating_sub(24));
                let cols = Layout::default()
                    .direction(Direction::Horizontal)
                    .constraints([
                        Constraint::Length(list_width),
                        Constraint::Length(1),
                        Constraint::Min(0),
                    ])
                    .split(inner);
                draw_column_separator(frame, cols[1], main_area);
                if pane_search {
                    let left_area = cols[0];
                    let (bar, list_area) = split_search_bar(left_area);
                    input_rect = Some(bar);
                    draw_list(frame, app, list_area);
                } else {
                    draw_list(frame, app, cols[0]);
                }
                draw_preview(frame, app, cols[2], false);
            }
        }
    }

    draw_status(frame, app, status_area);

    if app.show_help {
        draw_help(frame, area);
    }
    if (app.pending_prefix.is_some()
        || app.preview.pending_yank.is_some()
        || app.preview.pending_g)
        && !app.show_help
    {
        draw_which_key(frame, app, area);
    }
    if app.pending_edit.is_some() && !app.show_help {
        draw_edit_confirm_popup(frame, app, area);
    }
    if let Some(rect) = input_rect {
        if !app.show_help {
            draw_input_box(frame, app, rect);
        }
    } else if app.input.is_some() && !app.show_help {
        draw_input_popup(frame, app, area);
    }
    if app.show_spot && !app.show_help {
        draw_spot_popup(frame, app, area);
    }
    if app.backup_modal.is_some() && !app.show_help {
        draw_backup_popup(frame, app, area);
    }
    if app.recent_modal.is_some() && !app.show_help {
        draw_recent_popup(frame, app, area);
    }
    if app.link_modal.is_some() && !app.show_help {
        draw_link_popup(frame, app, area);
    }
    if app.outline_modal.is_some() && !app.show_help {
        draw_outline_popup(frame, app, area);
    }
    if app.log_modal.is_some() && !app.show_help {
        draw_log_popup(frame, app, area);
    }
    if app.command_palette.is_some() && !app.show_help {
        draw_command_palette(frame, app, area);
    }
    if app.write_task.is_some() && !app.show_help {
        draw_write_progress(frame, app, main_area);
    }
}

fn format_size(n: u64) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    } else if n >= 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{} B", n)
    }
}

fn draw_backup_popup(frame: &mut Frame, app: &App, area: Rect) {
    let Some(m) = &app.backup_modal else {
        return;
    };
    let popup_w = area.width.saturating_sub(8).clamp(50, 88).min(area.width);
    let visible = m.entries.len().clamp(1, 14) as u16;
    let popup_h = (visible + 4)
        .min(area.height.saturating_sub(2))
        .max(5)
        .min(area.height);
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let ideal_y = area.y + area.height / 3;
    let max_y = area.y + area.height.saturating_sub(popup_h + 1);
    let y = ideal_y.min(max_y);
    let popup = Rect {
        x,
        y,
        width: popup_w,
        height: popup_h,
    };
    frame.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::default().fg(C_YELLOW))
        .title(Span::styled(
            format!(" 备份恢复 · {} ", m.title),
            Style::default()
                .fg(C_ORANGE)
                .add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(C_BG).fg(C_FG));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let max_rows = inner.height.saturating_sub(1).max(1) as usize;
    let start = if m.selected >= max_rows {
        m.selected + 1 - max_rows
    } else {
        0
    };
    let mut lines: Vec<Line<'static>> = Vec::new();
    for idx in start..m.entries.len().min(start + max_rows) {
        let e = &m.entries[idx];
        let selected = idx == m.selected;
        let pointer = if selected { "▌ " } else { "  " };
        let pointer_style = if selected {
            Style::default().fg(C_ORANGE).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_GRAY)
        };
        let text = format!(
            "{}  [{}]  {}",
            e.name,
            e.kind,
            format_size(e.size)
        );
        let text = truncate_to_width(&text, inner.width.saturating_sub(2) as usize);
        let style = if selected {
            Style::default().fg(C_FG).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_GRAY)
        };
        let mut line = Line::from(vec![
            Span::styled(pointer, pointer_style),
            Span::styled(text, style),
        ]);
        if selected {
            line = line.style(Style::default().bg(C_SELECT_BG));
        }
        lines.push(line);
    }
    lines.push(Line::from(Span::styled(
        truncate_to_width(
            " j/k 选择 · Enter 载入为待回传编辑 · Esc 关闭",
            inner.width as usize,
        ),
        Style::default().fg(C_GRAY),
    )));
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_merge_view(frame: &mut Frame, app: &mut App, area: Rect) {
    let Some(mut m) = app.merge.clone() else {
        return;
    };
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .split(area);

    let mode_label = match m.kind {
        crate::app::MergeKind::Edit => "三方合并",
        crate::app::MergeKind::Compare => "远程/本地比对",
    };
    let pane_name = match m.pane {
        0 => "远程",
        1 => "结果",
        _ => "本地",
    };
    let left = format!(" FlowUs {} › {} ", mode_label, m.title);
    let right = format!("[{}] ", pane_name);
    let avail_left = area.width.saturating_sub(display_width(&right) as u16 + 4) as usize;
    let left_trunc = truncate_to_width(&left, avail_left.max(4));
    let left_w = display_width(&left_trunc);
    let gap = (area.width as usize).saturating_sub(left_w + display_width(&right) + 1);
    let top = Line::from(vec![
        Span::styled(
            left_trunc,
            Style::default()
                .fg(C_FG)
                .bg(C_HEADER_BG)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" ".repeat(gap)),
        Span::styled(
            right,
            Style::default()
                .fg(C_YELLOW)
                .bg(C_HEADER_BG)
                .add_modifier(Modifier::BOLD),
        ),
    ]);
    frame.render_widget(
        Paragraph::new(top).style(Style::default().bg(C_HEADER_BG)),
        chunks[0],
    );

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(32),
            Constraint::Percentage(36),
            Constraint::Percentage(32),
        ])
        .split(chunks[1]);

    let conflicts = crate::merge::conflict_blocks(&m.result);
    let remote_flags = crate::merge::changed_line_flags(&m.base, &m.remote);
    let local_flags = crate::merge::changed_line_flags(&m.base, &m.local);
    let mut view_h = 10usize;

    for pane in 0..3usize {
        let active = m.pane == pane;
        let border_style = Style::default().fg(if active { C_YELLOW } else { C_GRAY });
        let title = match pane {
            0 => " 远程 (FlowUs) ".to_string(),
            1 => format!(" 结果 ({} 冲突) ", conflicts.len()),
            _ => match m.kind {
                crate::app::MergeKind::Edit => " 本地 (编辑稿) ".to_string(),
                crate::app::MergeKind::Compare => " 本地 (缓存) ".to_string(),
            },
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(ratatui::widgets::BorderType::Rounded)
            .border_style(border_style)
            .title(Span::styled(
                truncate_to_width(&title, cols[pane].width.saturating_sub(2) as usize),
                Style::default()
                    .fg(if active { C_YELLOW } else { C_FG })
                    .add_modifier(Modifier::BOLD),
            ))
            .style(Style::default().bg(C_BG).fg(C_FG));
        let inner = block.inner(cols[pane]);
        frame.render_widget(block, cols[pane]);
        if inner.height == 0 || inner.width == 0 {
            continue;
        }
        if pane == 0 {
            view_h = inner.height as usize;
        }
        let text = m.pane_text(pane).to_string();
        let all_lines = crate::merge::split_lines(&text);
        let total = all_lines.len().max(1);
        let max_scroll = total.saturating_sub(inner.height as usize);
        let scroll = m.scrolls[pane].min(max_scroll);
        m.scrolls[pane] = scroll;
        let mut out: Vec<Line<'static>> = Vec::new();
        if all_lines.is_empty() {
            out.push(Line::from(Span::styled(
                "（空）",
                Style::default().fg(C_GRAY),
            )));
        } else {
            let content_w = inner.width.saturating_sub(6) as usize;
            let end = (scroll + inner.height as usize).min(all_lines.len());
            for idx in scroll..end {
                let raw = all_lines[idx].replace('\t', "    ");
                let content = truncate_to_width(&raw, content_w);
                let num = format!("{:>4} ", idx + 1);
                let mut style = Style::default().fg(C_FG);
                let mut bg: Option<Color> = None;
                if pane == 0 || pane == 2 {
                    let flags = if pane == 0 { &remote_flags } else { &local_flags };
                    if flags.get(idx).copied().unwrap_or(false) {
                        bg = Some(Color::Rgb(66, 58, 45));
                        style = style.fg(C_YELLOW);
                    }
                } else if let Some((ci, block)) = conflicts
                    .iter()
                    .enumerate()
                    .find(|(_, b)| idx >= b.start && idx <= b.end)
                {
                    let current = m.current_conflict == ci;
                    bg = Some(if current {
                        Color::Rgb(92, 74, 62)
                    } else {
                        Color::Rgb(64, 54, 50)
                    });
                    if idx == block.start || idx == block.end {
                        style = style.fg(C_RED).add_modifier(Modifier::BOLD);
                    } else if idx == block.mid {
                        style = style.fg(C_ORANGE).add_modifier(Modifier::BOLD);
                    } else if idx < block.mid {
                        style = style.fg(C_BLUE);
                    } else {
                        style = style.fg(C_GREEN);
                    }
                }
                let mut line = Line::from(vec![
                    Span::styled(num, Style::default().fg(C_GRAY)),
                    Span::styled(content, style),
                ]);
                if let Some(bg) = bg {
                    line = line.style(Style::default().bg(bg));
                }
                out.push(line);
            }
        }
        frame.render_widget(Paragraph::new(out).style(Style::default().bg(C_BG)), inner);
    }

    m.view_height = view_h.max(1);
    if let Some(state) = app.merge.as_mut() {
        state.scrolls = m.scrolls;
        state.view_height = m.view_height;
    }

    let default_hint = match m.kind {
        crate::app::MergeKind::Edit => {
            "Tab 切窗格 · j/k 滚动 · [ ] 跳冲突 · r 远程 · l 本地 · B 两者 · y 回传 · Esc 返回"
        }
        crate::app::MergeKind::Compare => {
            "Tab 切窗格 · j/k 滚动 · y 应用结果到本地缓存 · Esc 返回"
        }
    };
    let status = if app.status.is_empty() {
        default_hint.to_string()
    } else {
        app.status.clone()
    };
    let style = if app.status_is_error {
        Style::default().fg(C_RED)
    } else {
        Style::default().fg(C_GRAY)
    };
    let line = Line::from(vec![
        Span::styled(" ", style),
        Span::styled(
            truncate_to_width(&status, area.width.saturating_sub(2) as usize),
            style,
        ),
    ]);
    frame.render_widget(Paragraph::new(line), chunks[2]);
}

fn draw_recent_popup(frame: &mut Frame, app: &App, area: Rect) {
    let Some(m) = &app.recent_modal else {
        return;
    };
    let popup_w = area.width.saturating_sub(8).clamp(50, 92).min(area.width);
    let visible = app.recent.len().clamp(1, 14) as u16;
    let popup_h = (visible + 4)
        .min(area.height.saturating_sub(2))
        .max(5)
        .min(area.height);
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let ideal_y = area.y + area.height / 3;
    let max_y = area.y + area.height.saturating_sub(popup_h + 2);
    let y = ideal_y.min(max_y);
    let popup = Rect {
        x,
        y,
        width: popup_w,
        height: popup_h,
    };
    frame.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::default().fg(C_YELLOW))
        .title(Span::styled(
            " 最近访问 ",
            Style::default()
                .fg(C_ORANGE)
                .add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(C_BG).fg(C_FG));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let max_rows = inner.height.saturating_sub(1).max(1) as usize;
    let start = if m.selected >= max_rows {
        m.selected + 1 - max_rows
    } else {
        0
    };
    let mut lines: Vec<Line<'static>> = Vec::new();
    for idx in start..app.recent.len().min(start + max_rows) {
        let entry = &app.recent[idx];
        let selected = idx == m.selected;
        let pointer = if selected { "▌ " } else { "  " };
        let pointer_style = if selected {
            Style::default().fg(C_ORANGE).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_GRAY)
        };
        let title_style = if selected {
            Style::default().fg(C_FG).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_FG)
        };
        let title = truncate_to_width(&entry.title, inner.width.saturating_sub(2) as usize);
        let path_w = (inner.width as usize)
            .saturating_sub(2 + display_width(&title) + 2)
            .max(4);
        let path = truncate_to_width(&entry.path, path_w);
        let mut line = Line::from(vec![
            Span::styled(pointer, pointer_style),
            Span::styled(title, title_style),
            Span::raw("  "),
            Span::styled(path, Style::default().fg(C_GRAY)),
        ]);
        if selected {
            line = line.style(Style::default().bg(C_SELECT_BG));
        }
        lines.push(line);
    }
    lines.push(Line::from(Span::styled(
        truncate_to_width(
            " j/k 选择 · Enter 定位 · c 清空 · H/Esc 关闭",
            inner.width as usize,
        ),
        Style::default().fg(C_GRAY),
    )));
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_link_popup(frame: &mut Frame, app: &App, area: Rect) {
    let Some(m) = &app.link_modal else {
        return;
    };
    let popup_w = area.width.saturating_sub(6).clamp(50, 104).min(area.width);
    let visible = m.links.len().clamp(1, 14) as u16;
    let popup_h = (visible + 4)
        .min(area.height.saturating_sub(2))
        .max(5)
        .min(area.height);
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let ideal_y = area.y + area.height / 3;
    let max_y = area.y + area.height.saturating_sub(popup_h + 2);
    let y = ideal_y.min(max_y);
    let popup = Rect {
        x,
        y,
        width: popup_w,
        height: popup_h,
    };
    frame.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::default().fg(C_YELLOW))
        .title(Span::styled(
            format!(" 链接与附件 ({}) ", m.links.len()),
            Style::default()
                .fg(C_ORANGE)
                .add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(C_BG).fg(C_FG));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let max_rows = inner.height.saturating_sub(1).max(1) as usize;
    let start = if m.selected >= max_rows {
        m.selected + 1 - max_rows
    } else {
        0
    };
    let mut lines: Vec<Line<'static>> = Vec::new();
    for idx in start..m.links.len().min(start + max_rows) {
        let link = &m.links[idx];
        let selected = idx == m.selected;
        let pointer = if selected { "▌ " } else { "  " };
        let pointer_style = if selected {
            Style::default().fg(C_ORANGE).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_GRAY)
        };
        let (tag, tag_color) = match link.kind {
            LinkKind::Page => ("页面", C_BLUE),
            LinkKind::Image => ("图片", C_GREEN),
            LinkKind::Attachment => ("附件", C_YELLOW),
            LinkKind::External => ("链接", C_PURPLE),
        };
        let text = format!("{}  ({})", link.label, link.url);
        let text = truncate_to_width(&text, inner.width.saturating_sub(2) as usize);
        let style = if selected {
            Style::default().fg(C_FG).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_FG)
        };
        let mut line = Line::from(vec![
            Span::styled(pointer, pointer_style),
            Span::styled(format!("[{}] ", tag), Style::default().fg(tag_color).add_modifier(Modifier::BOLD)),
            Span::styled(text, style),
        ]);
        if selected {
            line = line.style(Style::default().bg(C_SELECT_BG));
        }
        lines.push(line);
    }
    lines.push(Line::from(Span::styled(
        truncate_to_width(
            " j/k 选择 · Enter 打开/下载 · c 复制地址 · Esc 关闭",
            inner.width as usize,
        ),
        Style::default().fg(C_GRAY),
    )));
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_outline_popup(frame: &mut Frame, app: &App, area: Rect) {
    let Some(m) = &app.outline_modal else {
        return;
    };
    let popup_w = area.width.saturating_sub(8).clamp(50, 84).min(area.width);
    let visible = m.entries.len().clamp(1, 16) as u16;
    let popup_h = (visible + 4)
        .min(area.height.saturating_sub(2))
        .max(5)
        .min(area.height);
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let ideal_y = area.y + area.height / 3;
    let max_y = area.y + area.height.saturating_sub(popup_h + 2);
    let y = ideal_y.min(max_y);
    let popup = Rect {
        x,
        y,
        width: popup_w,
        height: popup_h,
    };
    frame.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::default().fg(C_YELLOW))
        .title(Span::styled(
            format!(" 标题大纲 ({}) ", m.entries.len()),
            Style::default()
                .fg(C_ORANGE)
                .add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(C_BG).fg(C_FG));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let max_rows = inner.height.saturating_sub(1).max(1) as usize;
    let start = if m.selected >= max_rows {
        m.selected + 1 - max_rows
    } else {
        0
    };
    let mut lines: Vec<Line<'static>> = Vec::new();
    for idx in start..m.entries.len().min(start + max_rows) {
        let entry = &m.entries[idx];
        let selected = idx == m.selected;
        let pointer = if selected { "▌ " } else { "  " };
        let pointer_style = if selected {
            Style::default().fg(C_ORANGE).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_GRAY)
        };
        let title = truncate_to_width(&entry.title, inner.width.saturating_sub(2) as usize);
        let style = if selected {
            Style::default().fg(C_FG).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_FG)
        };
        let mut line = Line::from(vec![
            Span::styled(pointer, pointer_style),
            Span::styled(title, style),
        ]);
        if selected {
            line = line.style(Style::default().bg(C_SELECT_BG));
        }
        lines.push(line);
    }
    lines.push(Line::from(Span::styled(
        truncate_to_width(
            " j/k 选择 · Enter 跳转标题 · Esc 关闭",
            inner.width as usize,
        ),
        Style::default().fg(C_GRAY),
    )));
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_command_palette(frame: &mut Frame, app: &mut App, area: Rect) {
    let Some(p) = app.command_palette.clone() else {
        return;
    };
    let popup_w = area.width.saturating_sub(8).clamp(52, 86).min(area.width);
    let list_rows = p.filtered.len().clamp(1, 12) as u16;
    let popup_h = (list_rows + 5)
        .min(area.height.saturating_sub(2))
        .max(7)
        .min(area.height);
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let ideal_y = area.y + area.height / 3;
    let max_y = area.y + area.height.saturating_sub(popup_h + 2);
    let y = ideal_y.min(max_y);
    let popup = Rect {
        x,
        y,
        width: popup_w,
        height: popup_h,
    };
    frame.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::default().fg(C_YELLOW))
        .title(Span::styled(
            " 命令面板 ",
            Style::default()
                .fg(C_ORANGE)
                .add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(C_BG).fg(C_FG));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .split(inner);
    let prompt = "› ";
    let max_text_w = rows[0].width.saturating_sub(3) as usize;
    let (shown, cursor_w) = input_view(&p.query, p.query.chars().count(), max_text_w);
    let input_line = Line::from(vec![
        Span::styled(
            prompt,
            Style::default().fg(C_GREEN).add_modifier(Modifier::BOLD),
        ),
        Span::styled(shown, Style::default().fg(C_FG)),
    ]);
    frame.render_widget(Paragraph::new(input_line), rows[0]);
    frame.render_widget(
        Paragraph::new(Span::styled(
            "─".repeat(rows[1].width as usize),
            Style::default().fg(C_GRAY),
        )),
        rows[1],
    );
    let list_h = rows[2].height as usize;
    let mut list_lines: Vec<Line<'static>> = Vec::new();
    if p.filtered.is_empty() {
        list_lines.push(Line::from(Span::styled(
            "没有匹配的命令",
            Style::default().fg(C_GRAY),
        )));
    } else if list_h > 0 {
        let start = if p.selected >= list_h {
            p.selected + 1 - list_h
        } else {
            0
        };
        for idx in start..p.filtered.len().min(start + list_h) {
            let entry = &p.filtered[idx];
            let selected = idx == p.selected;
            let pointer = if selected { "▌ " } else { "  " };
            let pointer_style = if selected {
                Style::default().fg(C_ORANGE).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(C_GRAY)
            };
            let key = format!(" {} ", entry.key);
            let key_w = display_width(&key);
            let label_w = (rows[2].width as usize).saturating_sub(2 + key_w + 1);
            let label = truncate_to_width(entry.label, label_w);
            let gap = (rows[2].width as usize)
                .saturating_sub(2 + display_width(&label) + key_w)
                .max(1);
            let label_style = if selected {
                Style::default().fg(C_FG).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(C_FG)
            };
            let mut line = Line::from(vec![
                Span::styled(pointer, pointer_style),
                Span::styled(label, label_style),
                Span::raw(" ".repeat(gap)),
                Span::styled(key, Style::default().fg(C_GRAY)),
            ]);
            if selected {
                line = line.style(Style::default().bg(C_SELECT_BG));
            }
            list_lines.push(line);
        }
    }
    frame.render_widget(Paragraph::new(list_lines), rows[2]);
    frame.render_widget(
        Paragraph::new(Span::styled(
            truncate_to_width(
                " 输入过滤 · ↑/↓ 选择 · Enter 执行 · Esc 关闭",
                rows[3].width as usize,
            ),
            Style::default().fg(C_GRAY),
        )),
        rows[3],
    );
    let cursor_x = (rows[0].x + display_width(prompt) as u16 + cursor_w.min(max_text_w) as u16)
        .min(rows[0].x + rows[0].width.saturating_sub(1));
    frame.set_cursor_position((cursor_x, rows[0].y));
}

fn draw_log_popup(frame: &mut Frame, app: &mut App, area: Rect) {
    let Some(m) = app.log_modal.clone() else {
        return;
    };
    let popup_w = area.width.saturating_sub(4).clamp(50, 120).min(area.width);
    let popup_h = area
        .height
        .saturating_sub(2)
        .clamp(8, 30)
        .min(area.height);
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let y = area.y + (area.height.saturating_sub(popup_h)) / 2;
    let popup = Rect {
        x,
        y,
        width: popup_w,
        height: popup_h,
    };
    frame.render_widget(Clear, popup);
    let title = format!(" 异步日志 ({} 条) ", app.logs.len());
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::default().fg(C_BLUE))
        .title(Span::styled(
            truncate_to_width(&title, popup_w.saturating_sub(4) as usize),
            Style::default()
                .fg(C_ORANGE)
                .add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(C_BG).fg(C_FG));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(0), Constraint::Length(1)])
        .split(inner);
    let content_h = rows[0].height as usize;
    let total = app.logs.len();
    let max_scroll = total.saturating_sub(content_h);
    let scroll = if m.follow {
        max_scroll
    } else {
        m.scroll.min(max_scroll)
    };
    let mut lines: Vec<Line<'static>> = Vec::new();
    if app.logs.is_empty() {
        lines.push(Line::from(Span::styled(
            "暂无日志",
            Style::default().fg(C_GRAY),
        )));
    } else if content_h > 0 {
        let start = scroll.min(total.saturating_sub(1));
        let end = (start + content_h).min(total);
        let content_w = rows[0].width as usize;
        for entry in &app.logs[start..end] {
            let time = format!(
                "{:02}:{:02}",
                entry.at_secs / 60,
                entry.at_secs % 60
            );
            let (tag, tag_color, msg_color) = match entry.level {
                LogLevel::Info => ("信息", C_BLUE, C_FG),
                LogLevel::Success => ("成功", C_GREEN, C_GREEN),
                LogLevel::Warn => ("警告", C_YELLOW, C_YELLOW),
                LogLevel::Error => ("错误", C_RED, C_RED),
            };
            let prefix_len = time.len() + tag.len() * 2 + 4;
            let msg = truncate_to_width(
                &entry.message,
                content_w.saturating_sub(prefix_len).max(4),
            );
            lines.push(Line::from(vec![
                Span::styled(time, Style::default().fg(C_GRAY)),
                Span::raw(" "),
                Span::styled(
                    format!("[{}]", tag),
                    Style::default()
                        .fg(tag_color)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
                Span::styled(msg, Style::default().fg(msg_color)),
            ]));
        }
    }
    frame.render_widget(Paragraph::new(lines), rows[0]);
    let hint = " j/k 滚动 · PgUp/PgDn 翻页 · g/G 首尾 · c 清空 · L/Esc 关闭";
    frame.render_widget(
        Paragraph::new(Span::styled(
            truncate_to_width(hint, rows[1].width as usize),
            Style::default().fg(C_GRAY),
        )),
        rows[1],
    );
    if let Some(state) = app.log_modal.as_mut() {
        state.scroll = scroll;
        state.view_height = content_h;
    }
}

fn draw_write_progress(frame: &mut Frame, app: &App, area: Rect) {
    let Some(task) = &app.write_task else {
        return;
    };
    let box_w = area.width.saturating_sub(2).clamp(24, 48).min(area.width);
    let box_h = 3u16.min(area.height);
    if box_w < 8 || box_h < 3 {
        return;
    }
    let x = area.x + area.width.saturating_sub(box_w + 1);
    let y = area.y + area.height.saturating_sub(box_h);
    let popup = Rect {
        x,
        y,
        width: box_w,
        height: box_h,
    };
    frame.render_widget(Clear, popup);

    let known = task.total > 0 && task.current > 0;
    let title = if known {
        format!(" {} ", task.label)
    } else {
        format!(" {} {} ", app.spinner_char(), task.label)
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::default().fg(C_ORANGE))
        .title(Span::styled(
            truncate_to_width(&title, box_w.saturating_sub(4) as usize),
            Style::default()
                .fg(C_ORANGE)
                .add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(C_BG).fg(C_FG));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let pct = if task.total > 0 {
        (task.current * 100 / task.total).min(100)
    } else {
        0
    };
    let suffix = if task.total > 0 {
        format!(" {:>3}%", pct)
    } else {
        " ...".to_string()
    };
    let suffix_w = display_width(&suffix);
    let bar_w = inner.width.saturating_sub(suffix_w as u16 + 1) as usize;
    let mut spans: Vec<Span<'static>> = Vec::new();
    if task.total > 0 && task.current > 0 {
        let filled = (task.current * bar_w / task.total).min(bar_w);
        if filled > 0 {
            spans.push(Span::styled(
                "━".repeat(filled),
                Style::default().fg(C_ORANGE),
            ));
        }
        if filled < bar_w {
            spans.push(Span::styled(
                "─".repeat(bar_w - filled),
                Style::default().fg(C_GRAY),
            ));
        }
    } else {
        let seg_len = (bar_w / 4).max(3).min(bar_w.max(1));
        let span = bar_w + seg_len;
        let pos = (app.spinner_frame * 2) % span.max(1);
        let mid_start = pos.saturating_sub(seg_len).min(bar_w);
        let mid_end = pos.min(bar_w);
        if mid_start > 0 {
            spans.push(Span::styled(
                "─".repeat(mid_start),
                Style::default().fg(C_GRAY),
            ));
        }
        if mid_end > mid_start {
            spans.push(Span::styled(
                "━".repeat(mid_end - mid_start),
                Style::default().fg(C_ORANGE),
            ));
        }
        if mid_end < bar_w {
            spans.push(Span::styled(
                "─".repeat(bar_w - mid_end),
                Style::default().fg(C_GRAY),
            ));
        }
    }
    spans.push(Span::styled(
        suffix,
        Style::default()
            .fg(C_YELLOW)
            .add_modifier(Modifier::BOLD),
    ));
    frame.render_widget(Paragraph::new(Line::from(spans)), inner);
}


fn draw_topbar(frame: &mut Frame, app: &App, area: Rect) {
    frame.render_widget(
        Block::default().style(Style::default().bg(C_HEADER_BG).fg(C_FG)),
        area,
    );

    let mut crumb_parts: Vec<String> = Vec::new();
    for (i, level) in app.stack.iter().enumerate() {
        if i == app.stack.len() - 1 {
            crumb_parts.push(app.current_title());
        } else {
            crumb_parts.push(level.title.clone());
        }
    }
    let crumb = crumb_parts.join(" › ");

    let (focus_label, focus_color) = match app.focus {
        Focus::List => ("列表", C_ORANGE),
        Focus::Preview => ("预览", C_BLUE),
        Focus::FullPreview => ("全屏预览", C_PURPLE),
    };
    let badge = format!(" {} ", focus_label);
    let spinner = if app.is_loading() {
        format!("{} ", app.spinner_char())
    } else {
        String::new()
    };

    let brand = " FlowUs ";
    let brand_w = display_width(brand);
    let right_w = display_width(&spinner) + 1 + display_width(&badge) + 1;
    let max_crumb = (area.width as usize)
        .saturating_sub(brand_w + 1)
        .saturating_sub(right_w)
        .saturating_sub(1);
    let crumb_text = format!(" {} ", crumb);
    let crumb_trunc = truncate_to_width(&crumb_text, max_crumb.max(1));
    let crumb_w = display_width(&crumb_trunc);

    let mut spans: Vec<Span<'static>> = vec![
        Span::styled(
            brand,
            Style::default()
                .fg(C_BG)
                .bg(C_ORANGE)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("", Style::default().fg(C_ORANGE).bg(C_HEADER_BG)),
        Span::styled(
            crumb_trunc,
            Style::default()
                .fg(C_FG)
                .bg(C_HEADER_BG)
                .add_modifier(Modifier::BOLD),
        ),
    ];
    let gap = (area.width as usize)
        .saturating_sub(brand_w + 1 + crumb_w + right_w);
    spans.push(Span::raw(" ".repeat(gap)));
    if !spinner.is_empty() {
        spans.push(Span::styled(
            spinner,
            Style::default()
                .fg(C_YELLOW)
                .bg(C_HEADER_BG)
                .add_modifier(Modifier::BOLD),
        ));
    }
    spans.push(Span::styled(
        "",
        Style::default().fg(focus_color).bg(C_HEADER_BG),
    ));
    spans.push(Span::styled(
        badge,
        Style::default()
            .fg(C_BG)
            .bg(focus_color)
            .add_modifier(Modifier::BOLD),
    ));
    spans.push(Span::raw(" "));
    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(C_HEADER_BG)),
        area,
    );
}
fn draw_tabbar(frame: &mut Frame, app: &mut App, area: Rect) {
    frame.render_widget(
        Block::default().style(Style::default().bg(C_HEADER_BG)),
        area,
    );
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut tab_rects: Vec<Rect> = Vec::new();
    let mut x = area.x;
    let limit = area.x.saturating_add(area.width);
    for (idx, tab) in app.tabs.iter().enumerate() {
        let label = if idx == app.active_tab {
            app.current_title()
        } else {
            tab.label()
        };
        let text = truncate_to_width(&format!(" {}:{} ", idx + 1, label), 22);
        let w = display_width(&text) as u16;
        if x < limit && w > 0 {
            tab_rects.push(Rect {
                x,
                y: area.y,
                width: w.min(limit.saturating_sub(x)),
                height: 1,
            });
        }
        x = x.saturating_add(w).saturating_add(1);
        let style = if idx == app.active_tab {
            Style::default()
                .fg(C_BG)
                .bg(C_ORANGE)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_GRAY).bg(C_HEADER_BG)
        };
        spans.push(Span::styled(text, style));
        spans.push(Span::styled(" ", Style::default().bg(C_HEADER_BG)));
    }
    app.mouse.tabbar = Some(area);
    app.mouse.tab_rects = tab_rects;
    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(C_HEADER_BG)),
        area,
    );
}

fn split_search_bar(area: Rect) -> (Rect, Rect) {
    let bar_h = 4u16.min(area.height);
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(bar_h), Constraint::Min(0)])
        .split(area);
    (rows[0], rows[1])
}

fn short_time(iso: &str) -> String {
    if iso.len() >= 16 {
        let month_day = &iso[5..10];
        let hm = &iso[11..16];
        format!("{} {}", month_day, hm)
    } else if iso.len() >= 10 {
        iso[..10].to_string()
    } else {
        String::new()
    }
}

fn draw_root_subpane(frame: &mut Frame, app: &App, area: Rect) {
    let Some(item) = app.current_item() else {
        return;
    };
    let inner = area;
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let children = app.cache().children_of(&item.id);
    if children.is_empty() {
        let msg = if item.page_type == "folder" || item.has_children {
            "暂无已缓存子页面\n按 Enter 进入加载 / flowus sync 同步"
        } else {
            "该页面无子页面\n按 Enter 或 Tab 查看预览"
        };
        frame.render_widget(
            Paragraph::new(msg)
                .style(Style::default().fg(C_GRAY))
                .wrap(Wrap { trim: false }),
            inner,
        );
        return;
    }

    let width = inner.width as usize;
    let height = inner.height as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();
    for child in children.iter().take(height) {
        let icon_text = icon_prefix(child);
        let fixed = 2 + display_width(&icon_text);
        let title_max = width.saturating_sub(fixed).max(3);
        let title = truncate_to_width(&child.title, title_max);
        let tw = display_width(&title);
        let gap = width.saturating_sub(2 + display_width(&icon_text) + tw);
        lines.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(icon_text, Style::default().fg(icon_color(child))),
            Span::styled(title, Style::default().fg(C_GRAY)),
            Span::raw(" ".repeat(gap)),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_parent(frame: &mut Frame, app: &mut App, area: Rect) {
    let Some(parent) = app.stack.get(app.stack.len().saturating_sub(2)) else {
        return;
    };
    let mut level = parent.clone();
    let inner = area;
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let height = inner.height as usize;
    if !level.items.is_empty() {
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
    app.mouse.parent = Some(crate::app::ListMouseArea {
        inner,
        scroll: level.scroll,
    });
    if level.items.is_empty() {
        frame.render_widget(
            Paragraph::new("（空）").style(Style::default().fg(C_GRAY)),
            inner,
        );
        return;
    }
    let width = inner.width as usize;
    let total = level.items.len();
    let start = level.scroll.min(total.saturating_sub(1));
    let end = (start + height).min(total);
    let mut lines: Vec<Line<'static>> = Vec::new();
    for idx in start..end {
        let item = &level.items[idx];
        let selected = idx == level.selected;
        let pointer = if selected { "▌ " } else { "  " };
        let ptr_style = if selected {
            Style::default().fg(C_ORANGE).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_GRAY)
        };
        let icon_text = icon_prefix(item);
        let fixed = 2 + display_width(&icon_text);
        let title_max = width.saturating_sub(fixed).max(3);
        let title = truncate_to_width(&item.title, title_max);
        let tw = display_width(&title);
        let gap = width.saturating_sub(2 + display_width(&icon_text) + tw);
        let style = if selected {
            Style::default().fg(C_FG).add_modifier(Modifier::BOLD)
        } else if item.page_type == "folder" {
            Style::default().fg(C_FG).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_GRAY)
        };
        let line = Line::from(vec![
            Span::styled(pointer, ptr_style),
            Span::styled(icon_text, Style::default().fg(icon_color(item))),
            Span::styled(title, style),
            Span::raw(" ".repeat(gap)),
        ]);
        let line = if selected {
            line.style(Style::default().bg(C_SELECT_BG))
        } else {
            line
        };
        lines.push(line);
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

fn highlight_title_spans(text: &str, query: &str, base: Style) -> Vec<Span<'static>> {
    let q: Vec<char> = query.trim().chars().collect();
    if q.is_empty() {
        return vec![Span::styled(text.to_string(), base)];
    }
    let chars: Vec<char> = text.chars().collect();
    let hl = Style::default()
        .fg(C_BG)
        .bg(C_YELLOW)
        .add_modifier(Modifier::BOLD);
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut buf = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        let matched = i + q.len() <= chars.len()
            && (0..q.len()).all(|k| chars[i + k].eq_ignore_ascii_case(&q[k]));
        if matched {
            if !buf.is_empty() {
                spans.push(Span::styled(std::mem::take(&mut buf), base));
            }
            let seg: String = chars[i..i + q.len()].iter().collect();
            spans.push(Span::styled(seg, hl));
            i += q.len();
        } else {
            buf.push(chars[i]);
            i += 1;
        }
    }
    if !buf.is_empty() {
        spans.push(Span::styled(buf, base));
    }
    spans
}

fn draw_list(frame: &mut Frame, app: &mut App, area: Rect) {
    if app.current_level().is_none() {
        return;
    }
    let inner = area;
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let height = inner.height as usize;
    app.ensure_list_visible(height);
    let current_scroll = app.stack.last().map(|l| l.scroll).unwrap_or(0);
    app.mouse.current = Some(crate::app::ListMouseArea {
        inner,
        scroll: current_scroll,
    });

    let level = app.stack.last().unwrap();
    if level.items.is_empty() {
        let msg = if level.loading {
            format!("{} 加载中…", app.spinner_char())
        } else if level.kind == ViewKind::Search {
            "没有匹配结果\n按 / 修改关键词".to_string()
        } else {
            "暂无条目\n按 R 刷新".to_string()
        };
        let p = Paragraph::new(msg)
            .style(Style::default().fg(C_GRAY))
            .wrap(Wrap { trim: false });
        frame.render_widget(p, inner);
        return;
    }

    let width = inner.width as usize;
    let total = level.items.len();
    let show_scrollbar = total > height;
    let content_width = width.saturating_sub(if show_scrollbar { 1 } else { 0 });
    let search_query = if level.kind == ViewKind::Search {
        level.query.clone().unwrap_or_default()
    } else {
        String::new()
    };
    let start = level.scroll.min(total.saturating_sub(1));
    let end = (start + height).min(total);
    let mut lines: Vec<Line<'static>> = Vec::new();

    for idx in start..end {
        let item = &level.items[idx];
        let selected = idx == level.selected;
        let cut = app.cut_ids.contains(&item.id);
        let marked = app.selected_ids.contains(&item.id);
        let mark = if cut {
            "✂ "
        } else if marked {
            "✓ "
        } else {
            "  "
        };
        let mark_style = if cut {
            Style::default().fg(C_ORANGE).add_modifier(Modifier::BOLD)
        } else if marked {
            Style::default().fg(C_GREEN).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_GRAY)
        };
        let pointer = if selected { "▌ " } else { "  " };
        let pointer_style = if selected {
            Style::default().fg(C_ORANGE).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_GRAY)
        };
        let icon_text = icon_prefix(item);
        let icon_style = Style::default()
            .fg(icon_color(item))
            .add_modifier(if selected { Modifier::BOLD } else { Modifier::empty() });

        let mut right_spans: Vec<Span<'static>> = Vec::new();
        if content_width >= 52 {
            if let Some(sec) = &item.section {
                right_spans.push(Span::styled(
                    format!("{} ", sec),
                    Style::default().fg(if selected { C_BLUE } else { C_GRAY }),
                ));
            }
            let rt = short_time(&item.last_edited_time);
            if !rt.is_empty() {
                right_spans.push(Span::styled(
                    rt,
                    Style::default().fg(if selected { C_FG } else { C_GRAY }),
                ));
            }
        }
        let right_w: usize = right_spans
            .iter()
            .map(|sp| display_width(&sp.content))
            .sum();
        let fixed = 4 + display_width(&icon_text) + if right_w > 0 { right_w + 1 } else { 0 };
        let title_max = content_width.saturating_sub(fixed).max(4);
        let title_text = truncate_to_width(&item.title, title_max);
        let title_w = display_width(&title_text);
        let used = 4 + display_width(&icon_text) + title_w;
        let gap = if right_w > 0 {
            content_width.saturating_sub(used + right_w).max(1)
        } else {
            content_width.saturating_sub(used)
        };

        let title_style = if selected {
            Style::default()
                .fg(C_FG)
                .add_modifier(Modifier::BOLD)
        } else if item.page_type == "folder" {
            Style::default().fg(C_FG).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(C_FG)
        };
        let mut spans = vec![
            Span::styled(mark, mark_style),
            Span::styled(pointer, pointer_style),
            Span::styled(icon_text, icon_style),
        ];
        if !search_query.is_empty() {
            spans.extend(highlight_title_spans(&title_text, &search_query, title_style));
        } else {
            spans.push(Span::styled(title_text, title_style));
        }
        spans.push(Span::raw(" ".repeat(gap)));
        spans.extend(right_spans);
        let line = Line::from(spans);
        let line = if selected {
            line.style(Style::default().bg(C_SELECT_BG).fg(C_FG))
        } else {
            line
        };
        lines.push(line);
    }

    frame.render_widget(Paragraph::new(lines), inner);
    if show_scrollbar && height > 0 {
        let max_scroll = total.saturating_sub(height);
        let thumb_h = ((height * height) / total.max(1)).max(1).min(height);
        let thumb_top = if max_scroll > 0 {
            (start * (height - thumb_h)) / max_scroll
        } else {
            0
        };
        let mut sb_lines: Vec<Line<'static>> = Vec::with_capacity(height);
        for row in 0..height {
            if row >= thumb_top && row < thumb_top + thumb_h {
                sb_lines.push(Line::from(Span::styled(
                    "┃",
                    Style::default().fg(C_YELLOW),
                )));
            } else {
                sb_lines.push(Line::from(Span::styled(
                    "│",
                    Style::default().fg(C_GRAY),
                )));
            }
        }
        let sb_area = Rect {
            x: inner.x + inner.width.saturating_sub(1),
            y: inner.y,
            width: 1,
            height: height as u16,
        };
        frame.render_widget(Paragraph::new(sb_lines), sb_area);
    }
}

fn highlight_line_char_range(
    line: &Line<'static>,
    prefix_chars: usize,
    start: usize,
    end_excl: usize,
    bg: Color,
) -> Line<'static> {
    let mut out: Vec<Span<'static>> = Vec::new();
    let mut idx = 0usize;
    for sp in &line.spans {
        let mut seg = String::new();
        let mut seg_selected = false;
        for ch in sp.content.chars() {
            let global = idx;
            idx += 1;
            let selected = global >= prefix_chars + start && global < prefix_chars + end_excl;
            if selected != seg_selected && !seg.is_empty() {
                let st = if seg_selected {
                    sp.style.fg(C_FG).bg(bg)
                } else {
                    sp.style
                };
                out.push(Span::styled(std::mem::take(&mut seg), st));
            }
            seg_selected = selected;
            seg.push(ch);
        }
        if !seg.is_empty() {
            let st = if seg_selected {
                sp.style.fg(C_FG).bg(bg)
            } else {
                sp.style
            };
            out.push(Span::styled(seg, st));
        }
    }
    Line::from(out)
}

fn draw_preview(frame: &mut Frame, app: &mut App, area: Rect, full: bool) {
    let active = app.focus == Focus::Preview || app.focus == Focus::FullPreview;
    let border_style = if active {
        Style::default().fg(C_YELLOW)
    } else {
        Style::default().fg(C_GRAY)
    };

    let raw_inner = if full {
        let block = Block::default()
            .borders(Borders::ALL)
            .border_type(ratatui::widgets::BorderType::Rounded)
            .border_style(border_style)
            .style(Style::default().bg(C_BG));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        inner
    } else {
        area
    };
    let inner = if raw_inner.width > 2 {
        Rect {
            x: raw_inner.x + 1,
            y: raw_inner.y,
            width: raw_inner.width - 2,
            height: raw_inner.height,
        }
    } else {
        raw_inner
    };

    if inner.height == 0 || inner.width == 0 {
        return;
    }
    app.mouse.preview = Some(inner);

    let width = inner.width as usize;
    app.ensure_preview_rendered(width);
    let view_height = inner.height as usize;
    let scroll = app.clamp_preview(view_height);
    let mut lines = app.preview.rendered.clone();
    let search_q = app.preview.search_query.trim().to_lowercase();
    if !search_q.is_empty() {
        let current_match = app
            .preview
            .search_matches
            .get(app.preview.search_index)
            .copied();
        for (idx, line) in lines.iter_mut().enumerate() {
            if line_plain_text(line).to_lowercase().contains(&search_q) {
                let is_current = current_match == Some(idx);
                let bg = if is_current {
                    C_YELLOW
                } else {
                    Color::Rgb(80, 73, 69)
                };
                let spans: Vec<Span<'static>> = line
                    .spans
                    .iter()
                    .map(|sp| {
                        let mut st = sp.style.bg(bg);
                        if is_current {
                            st = st.fg(C_BG);
                        }
                        Span::styled(sp.content.clone(), st)
                    })
                    .collect();
                *line = Line::from(spans);
            }
        }
    }
    // 可视选区优先于搜索高亮显示
    if let Some(v) = app.preview.visual {
        if !lines.is_empty() {
            let last = lines.len() - 1;
            let sel_bg = Color::Rgb(69, 133, 136);
            if v.mode == VisualMode::Line {
                let lo = v.anchor.min(v.cursor).min(last);
                let hi = v.anchor.max(v.cursor).min(last);
                for line in lines.iter_mut().take(hi + 1).skip(lo) {
                    let spans: Vec<Span<'static>> = line
                        .spans
                        .iter()
                        .map(|sp| {
                            let st = sp.style.fg(C_FG).bg(sel_bg);
                            Span::styled(sp.content.clone(), st)
                        })
                        .collect();
                    *line = Line::from(spans).style(Style::default().bg(sel_bg).fg(C_FG));
                }
            } else {
                let (sl, sc, el, ec) = if v.anchor < v.cursor
                    || (v.anchor == v.cursor && v.anchor_col <= v.cursor_col)
                {
                    (v.anchor, v.anchor_col, v.cursor, v.cursor_col)
                } else {
                    (v.cursor, v.cursor_col, v.anchor, v.anchor_col)
                };
                let sl = sl.min(last);
                let el = el.min(last);
                for idx in sl..=el {
                    let kind = app
                        .preview
                        .meta
                        .get(idx)
                        .map(|m| m.kind)
                        .unwrap_or(BlockKind::Other);
                    let (prefix_chars, _) =
                        rendered_line_prefix(&app.preview.rendered[idx], kind);
                    let content_len = rendered_line_content(&app.preview.rendered[idx], kind)
                        .chars()
                        .count();
                    let start = if idx == sl { sc.min(content_len) } else { 0 };
                    let end_excl = if idx == el {
                        ec.saturating_add(1).min(content_len)
                    } else {
                        content_len
                    };
                    if start < end_excl {
                        lines[idx] = highlight_line_char_range(
                            &lines[idx],
                            prefix_chars,
                            start,
                            end_excl,
                            sel_bg,
                        );
                    }
                }
            }
        }
    } else if active && !app.preview.rendered.is_empty() {
        let cursor = app.preview.cursor.min(app.preview.rendered.len() - 1);
        if cursor >= scroll && cursor < scroll + lines.len() {
            let rel = cursor - scroll;
            let cursor_bg = Color::Rgb(56, 52, 48);
            lines[rel] = lines[rel]
                .clone()
                .style(Style::default().bg(cursor_bg));
        }
    }
    let mut link_rects: Vec<(Rect, crate::app::LinkEntry)> = Vec::new();
    let vis_start = scroll;
    let vis_end = (scroll + view_height).min(app.preview.rendered.len());
    for (offset, idx) in (vis_start..vis_end).enumerate() {
        let plain = line_plain_text(&app.preview.rendered[idx]);
        let mut search = 0usize;
        while let Some(rel) = plain[search..].find("http") {
            let start = search + rel;
            let rest = &plain[start..];
            if rest.starts_with("http://") || rest.starts_with("https://") {
                let end_rel = rest
                    .char_indices()
                    .find(|(_, ch)| {
                        ch.is_whitespace()
                            || matches!(ch, ')' | ']' | '>' | '"' | '\'' | '，' | '。')
                    })
                    .map(|(i, _)| i)
                    .unwrap_or(rest.len());
                let url = rest[..end_rel]
                    .trim_end_matches(|c: char| matches!(c, '.' | ',' | ';'));
                if !url.is_empty() {
                    let start_w = display_width(&plain[..start]) as u16;
                    let url_w = display_width(url) as u16;
                    let max_w = inner.width.saturating_sub(start_w);
                    let w = url_w.min(max_w);
                    if w > 0 {
                        let rect = Rect {
                            x: inner.x + start_w,
                            y: inner.y + offset as u16,
                            width: w,
                            height: 1,
                        };
                        let kind = app.classify_link(url, false);
                        link_rects.push((
                            rect,
                            crate::app::LinkEntry {
                                label: url.to_string(),
                                url: url.to_string(),
                                kind,
                            },
                        ));
                    }
                }
                search = start + end_rel.max(1);
            } else {
                search = start + 4;
            }
            if search >= plain.len() {
                break;
            }
        }
    }
    app.mouse.preview_links = link_rects;

    let percent = if app.preview.max_scroll > 0 {
        (scroll * 100 / app.preview.max_scroll).min(100)
    } else {
        0
    };
    let _ = full;

    // Scroll indicator in bottom-right corner of preview when scrollable
    let mut widget = Paragraph::new(lines).style(Style::default().bg(C_BG).fg(C_FG));
    widget = widget.scroll((scroll.min(u16::MAX as usize) as u16, 0));
    frame.render_widget(widget, inner);

    if app.preview.max_scroll > 0 && inner.height > 1 {
        let indicator = format!(" {}% ", percent);
        let w = display_width(&indicator) as u16;
        if w < inner.width {
            let rect = Rect {
                x: inner.x + inner.width - w,
                y: inner.y + inner.height - 1,
                width: w,
                height: 1,
            };
            frame.render_widget(
                Paragraph::new(Span::styled(
                    indicator,
                    Style::default().fg(C_GRAY).bg(C_BG),
                )),
                rect,
            );
        }
    }

    if active && !app.preview.rendered.is_empty() {
        let (cursor_line, cursor_col) = if let Some(v) = app.preview.visual {
            if v.mode == VisualMode::Char {
                (v.cursor, v.cursor_col)
            } else {
                (usize::MAX, 0)
            }
        } else {
            (app.preview.cursor, app.preview.cursor_col)
        };
        if cursor_line != usize::MAX
            && cursor_line >= scroll
            && cursor_line < scroll + view_height
            && cursor_line < app.preview.rendered.len()
        {
            let kind = app
                .preview
                .meta
                .get(cursor_line)
                .map(|m| m.kind)
                .unwrap_or(BlockKind::Other);
            let line = &app.preview.rendered[cursor_line];
            let (_, prefix_w) = rendered_line_prefix(line, kind);
            let content = rendered_line_content(line, kind);
            let chars: Vec<char> = content.chars().collect();
            let col = cursor_col.min(chars.len());
            let before: String = chars[..col].iter().collect();
            let x_off = prefix_w + display_width(&before);
            let cell_char = if col < chars.len() { chars[col] } else { ' ' };
            let cell_w = cell_char.width().unwrap_or(1).max(1) as u16;
            let x = inner.x.saturating_add(x_off as u16);
            if x < inner.x + inner.width {
                let w = cell_w.min(inner.x + inner.width - x);
                let rect = Rect {
                    x,
                    y: inner.y + (cursor_line - scroll) as u16,
                    width: w,
                    height: 1,
                };
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        cell_char.to_string(),
                        Style::default()
                            .fg(C_BG)
                            .bg(C_FG)
                            .add_modifier(Modifier::BOLD),
                    )),
                    rect,
                );
            }
        }
    }
}

fn draw_status(frame: &mut Frame, app: &App, area: Rect) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    frame.render_widget(
        Block::default().style(Style::default().bg(C_HEADER_BG)),
        area,
    );

    let (mode, mode_color): (&str, Color) = if let Some(inp) = &app.input {
        match inp.purpose {
            InputPurpose::Search
            | InputPurpose::Find
            | InputPurpose::Filter
            | InputPurpose::PreviewSearch => ("SEARCH", C_GREEN),
            _ => ("INPUT", C_YELLOW),
        }
    } else if let Some(v) = &app.preview.visual {
        if v.mode == VisualMode::Char {
            ("V-CHAR", C_PURPLE)
        } else {
            ("V-LINE", C_PURPLE)
        }
    } else if app.visual_select.is_some() {
        ("VISUAL", C_PURPLE)
    } else if app.preview.pending_yank.is_some() {
        ("YANK", C_YELLOW)
    } else {
        ("NORMAL", C_BLUE)
    };
    let badge = format!(" {} ", mode);
    let badge_w = display_width(&badge) as usize;

    let status = if app.status.is_empty() {
        "就绪".to_string()
    } else {
        app.status.clone()
    };
    let mut right_parts: Vec<String> = Vec::new();
    if let Some(level) = app.current_level() {
        if !level.items.is_empty() {
            right_parts.push(format!("{}/{}", level.selected + 1, level.items.len()));
        }
    }
    if matches!(app.focus, Focus::Preview | Focus::FullPreview)
        && !app.preview.rendered.is_empty()
    {
        let len = app.preview.rendered.len();
        let start = app.preview.content_start.min(len - 1);
        let cursor = app.preview.cursor.clamp(start, len - 1);
        right_parts.push(format!(
            "行 {}/{}",
            cursor - start + 1,
            len - start
        ));
    }
    if !app.selected_ids.is_empty() {
        right_parts.push(format!("S {}", app.selected_ids.len()));
    }
    if !app.cut_ids.is_empty() {
        right_parts.push(format!("C {}", app.cut_ids.len()));
    }
    if app.tabs.len() > 1 {
        right_parts.push(format!("T {}/{}", app.active_tab + 1, app.tabs.len()));
    }
    let right = right_parts.join("  ");
    let right_w = if right.is_empty() {
        0
    } else {
        display_width(&right) + 2
    };
    let status_avail = (area.width as usize)
        .saturating_sub(badge_w + 1 + 1 + right_w);
    let status_text = truncate_to_width(&status, status_avail);
    let status_style = if app.status_is_error {
        Style::default().fg(C_RED).bg(C_HEADER_BG)
    } else {
        Style::default().fg(C_FG).bg(C_HEADER_BG)
    };

    let mut spans: Vec<Span<'static>> = vec![
        Span::styled(
            badge,
            Style::default()
                .fg(C_BG)
                .bg(mode_color)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("", Style::default().fg(mode_color).bg(C_HEADER_BG)),
        Span::styled(" ", Style::default().bg(C_HEADER_BG)),
        Span::styled(status_text.clone(), status_style),
    ];
    let used = badge_w + 1 + 1 + display_width(&status_text);
    let gap = (area.width as usize).saturating_sub(used + right_w);
    spans.push(Span::raw(" ".repeat(gap)));
    if !right.is_empty() {
        spans.push(Span::styled(
            format!("{} ", right),
            Style::default().fg(C_GRAY).bg(C_HEADER_BG),
        ));
        spans.push(Span::styled(" ", Style::default().bg(C_HEADER_BG)));
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)).style(Style::default().bg(C_HEADER_BG)),
        area,
    );
}
fn which_key_content(
    app: &App,
) -> (&'static str, Vec<(&'static str, Vec<(&'static str, &'static str)>)>) {
    if app.preview.pending_g {
        return (
            "g · 预览",
            vec![(
                "跳转 / 复制",
                vec![
                    ("gg", "回到正文开头"),
                    ("gy", "复制整页 Markdown"),
                ],
            )],
        );
    }
    if let Some(pending) = app.preview.pending_yank {
        match pending.stage {
            YankStage::TextInner | YankStage::TextAround => {
                let title = if pending.stage == YankStage::TextInner {
                    "y i · 文本对象"
                } else {
                    "y a · 文本对象"
                };
                return (
                    title,
                    vec![(
                        "选择块",
                        vec![
                            ("ip / ap", "段落（不含 / 含空行）"),
                            ("ic / ac", "代码块（内 / 含围栏）"),
                            ("is / as", "标题小节（内 / 含标题）"),
                            ("il / al", "列表项（内 / 整项子树）"),
                            ("iw / aw", "单词（内 / 含空格）"),
                        ],
                    )],
                );
            }
            YankStage::G => {
                return (
                    "y g",
                    vec![("到开头", vec![("ygg", "复制到正文开头")])],
                );
            }
            YankStage::Operator => {
                return (
                    "y · 复制",
                    vec![
                        (
                            "行",
                            vec![
                                ("yy", "当前行"),
                                ("yj / yk", "当前行 + 下/上行（可加计数）"),
                                ("yG / ygg", "到文末 / 文首"),
                                ("y} / y{", "到下一段 / 上一段"),
                            ],
                        ),
                        (
                            "块",
                            vec![
                                ("yip / yap", "段落（不含 / 含空行）"),
                                ("yic / yac", "代码块（内 / 含围栏）"),
                                ("yis / yas", "标题小节（内 / 含标题）"),
                                ("yil / yal", "列表项（内 / 整项子树）"),
                                ("yiw / yaw", "单词（内 / 含空格）"),
                            ],
                        ),
                        ("提示", vec![("gy", "普通模式下复制整页 Markdown")]),
                    ],
                );
            }
        }
    }
    match app.pending_prefix {
        Some('g') => (
            "g 前缀",
            vec![(
                "跳转",
                vec![("gh", "返回顶层根目录")],
            )],
        ),
        Some('c') => (
            "c 前缀",
            vec![(
                "复制",
                vec![
                    ("cc", "复制地址"),
                    ("cC", "复制地址"),
                    ("cm", "复制 Markdown 全文"),
                    ("cp", "复制纯文本"),
                    ("cf", "复制标题"),
                    ("cn", "复制标题（去 .md）"),
                ],
            )],
        ),
        Some(',') => (
            ", 前缀",
            vec![(
                "排序",
                vec![
                    (",n", "自然名称升序"),
                    (",N", "自然名称倒序"),
                    (",m", "更新时间升序"),
                    (",M", "更新时间降序"),
                ],
            )],
        ),
        Some('t') => (
            "t 前缀",
            vec![(
                "标签页",
                vec![("tt", "新建标签页（当前目录）"), ("tc", "关闭当前标签页")],
            )],
        ),
        _ => ("快捷键", vec![]),
    }
}

fn draw_which_key(frame: &mut Frame, app: &App, area: Rect) {
    let (title, columns) = which_key_content(app);

    // Flatten groups into a single column layout
    #[derive(Clone)]
    enum Entry {
        Group(String),
        Item(String, String),
        Hint(String),
        Blank,
    }
    let mut entries: Vec<Entry> = Vec::new();
    for (gi, (group_title, items)) in columns.iter().enumerate() {
        if gi > 0 {
            entries.push(Entry::Blank);
        }
        entries.push(Entry::Group(format!("── {} ──", group_title)));
        for (key, desc) in items {
            if key.is_empty() {
                entries.push(Entry::Hint(desc.to_string()));
            } else {
                entries.push(Entry::Item(key.to_string(), desc.to_string()));
            }
        }
    }

    let header_w = display_width(&format!(" 快捷键 · Which-Key · {} ", title)) + 2;
    let footer_w = display_width(" Esc 关闭 ") + 2;
    let mut max_line_w = header_w.max(footer_w);
    for e in &entries {
        let w = match e {
            Entry::Group(t) => display_width(t),
            Entry::Item(k, d) => display_width(k) + 2 + 1 + display_width(d),
            Entry::Hint(d) => display_width(d),
            Entry::Blank => 0,
        };
        max_line_w = max_line_w.max(w);
    }
    let max_popup_w = area.width.saturating_sub(2).max(30);
    let popup_w = (max_line_w as u16 + 2).clamp(34, max_popup_w);
    let max_rows = area.height.saturating_sub(4).max(4) as usize;
    let shown_rows = entries.len().min(max_rows.saturating_sub(2));
    let popup_h = (shown_rows as u16 + 2).min(area.height);

    // bottom-right corner, above status/hint bars
    let x = area.x + area.width.saturating_sub(popup_w + 1);
    let y = area.y + area.height.saturating_sub(popup_h + 1);
    let popup = Rect {
        x,
        y,
        width: popup_w,
        height: popup_h,
    };
    frame.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::default().fg(C_YELLOW))
        .title(Span::styled(
            truncate_to_width(
                &format!(" 快捷键 · Which-Key · {} ", title),
                popup_w.saturating_sub(2) as usize,
            ),
            Style::default()
                .fg(C_ORANGE)
                .add_modifier(Modifier::BOLD),
        ))
        .title_bottom(Span::styled(
            " Esc 关闭 ",
            Style::default().fg(C_GRAY),
        ))
        .style(Style::default().bg(C_BG).fg(C_FG));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let inner_w = inner.width as usize;
    let mut lines: Vec<Line<'static>> = Vec::new();
    for e in entries.into_iter().take(inner.height as usize) {
        match e {
            Entry::Blank => lines.push(Line::default()),
            Entry::Group(t) => lines.push(Line::from(Span::styled(
                truncate_to_width(&t, inner_w),
                Style::default()
                    .fg(C_YELLOW)
                    .add_modifier(Modifier::BOLD),
            ))),
            Entry::Hint(d) => lines.push(Line::from(Span::styled(
                truncate_to_width(&d, inner_w),
                Style::default().fg(C_GRAY),
            ))),
            Entry::Item(k, d) => {
                let badge = format!(" {} ", k);
                let badge_w = display_width(&badge);
                let desc_max = inner_w.saturating_sub(badge_w + 1);
                let desc = truncate_to_width(&d, desc_max);
                lines.push(Line::from(vec![
                    Span::styled(
                        badge,
                        Style::default()
                            .fg(C_YELLOW)
                            .bg(Color::Rgb(80, 73, 69))
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(" "),
                    Span::styled(desc, Style::default().fg(C_FG)),
                ]));
            }
        }
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

fn input_view(text: &str, cursor_chars: usize, max_w: usize) -> (String, usize) {
    let chars: Vec<char> = text.chars().collect();
    let cursor = cursor_chars.min(chars.len());
    let total: usize = chars.iter().map(|c| c.width().unwrap_or(0)).sum();
    if total <= max_w {
        let cur_w = chars[..cursor]
            .iter()
            .map(|c| c.width().unwrap_or(0))
            .sum();
        return (text.to_string(), cur_w);
    }
    let budget = max_w.max(2);
    let mut start = cursor;
    let mut w = 0usize;
    while start > 0 {
        let cw = chars[start - 1].width().unwrap_or(0);
        if w + cw > budget.saturating_sub(1) {
            break;
        }
        w += cw;
        start -= 1;
    }
    let left_ell = start > 0;
    let mut out = String::new();
    let mut used = 0usize;
    if left_ell {
        out.push('…');
        used = 1;
    }
    let mut cur_w = used;
    let mut reached_cursor = false;
    for (idx, ch) in chars.iter().enumerate().skip(start) {
        let cw = ch.width().unwrap_or(0);
        if idx == cursor {
            cur_w = used;
            reached_cursor = true;
        }
        if used + cw > budget {
            if used + 1 <= budget {
                out.push('…');
            }
            break;
        }
        out.push(*ch);
        used += cw;
        if idx + 1 == cursor {
            cur_w = used;
            reached_cursor = true;
        }
    }
    if cursor >= chars.len() {
        cur_w = used;
    } else if !reached_cursor {
        cur_w = used;
    }
    if cur_w > budget {
        cur_w = budget;
    }
    (out, cur_w)
}

fn draw_input_popup(frame: &mut Frame, app: &App, area: Rect) {
    let Some(_input) = &app.input else {
        return;
    };
    let popup_w = area.width.saturating_sub(8).clamp(40, 92).min(area.width);
    let popup_h = 4u16.min(area.height);
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let ideal_y = area.y + area.height / 3;
    let max_y = area.y + area.height.saturating_sub(popup_h + 2);
    let y = ideal_y.min(max_y);
    let popup = Rect {
        x,
        y,
        width: popup_w,
        height: popup_h,
    };
    draw_input_box(frame, app, popup);
}

fn draw_input_box(frame: &mut Frame, app: &App, popup: Rect) {
    let Some(input) = &app.input else {
        return;
    };
    frame.render_widget(Clear, popup);

    let cache_n = app.cache().count();
    let title = match input.purpose {
        InputPurpose::Search => {
            if cache_n > 0 {
                format!(" 搜索 · 本地缓存 {} 篇 ", cache_n)
            } else {
                " 搜索 · FlowUs ".to_string()
            }
        }
        InputPurpose::Create => " 新建页面/目录 ".to_string(),
        InputPurpose::Find => " 查找（当前目录及子目录） ".to_string(),
        InputPurpose::Filter => " 过滤当前列表 ".to_string(),
        InputPurpose::Rename => " 重命名 ".to_string(),
        InputPurpose::PreviewSearch => " 页内搜索 ".to_string(),
    };
    let mode_color = C_GREEN;
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::default().fg(mode_color))
        .title(Span::styled(
            title,
            Style::default()
                .fg(C_ORANGE)
                .add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(C_BG).fg(C_FG));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let prompt = "› ";
    let max_text_w = inner.width.saturating_sub(display_width(prompt) as u16 + 1) as usize;
    let (shown, cursor_w) = input_view(&input.text, input.cursor, max_text_w);
    let line1 = Line::from(vec![
        Span::styled(
            prompt.to_string(),
            Style::default()
                .fg(mode_color)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(shown, Style::default().fg(C_FG)),
    ]);
    let hint = match input.purpose {
        InputPurpose::Search => {
            "Enter 定位 · ↑/↓ 选择并预览 · Ctrl+o 在线搜索 · Tab 预览 · Esc 取消"
        }
        InputPurpose::Create => {
            "路径示例 a/b/c（末尾 / 建目录）· Enter 创建 · Esc 取消"
        }
        InputPurpose::Find => "输入关键词在当前目录及子目录查找 · Enter 定位 · Esc 取消",
        InputPurpose::Filter => "输入关键词过滤当前列表 · Enter 保留过滤 · Esc 取消",
        InputPurpose::Rename => "修改标题 · Enter 确认重命名 · Esc 取消",
        InputPurpose::PreviewSearch => "输入关键词即时高亮定位 · Enter 确认 · Esc 取消",
    };
    let line2 = Line::from(Span::styled(
        truncate_to_width(hint, inner.width.saturating_sub(2) as usize),
        Style::default().fg(C_GRAY),
    ));
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(0)])
        .split(inner);
    frame.render_widget(Paragraph::new(line1), rows[0]);
    frame.render_widget(Paragraph::new(line2), rows[1]);
    let cursor_x = (rows[0].x + display_width(prompt) as u16 + cursor_w.min(max_text_w) as u16)
        .min(rows[0].x + rows[0].width.saturating_sub(1));
    frame.set_cursor_position((cursor_x, rows[0].y));
}

fn draw_edit_confirm_popup(frame: &mut Frame, app: &App, area: Rect) {
    let Some(p) = &app.pending_edit else {
        return;
    };
    let popup_w = area.width.saturating_sub(8).clamp(48, 74).min(area.width);
    let popup_h = if p.error.is_some() { 9u16 } else { 8u16 }.min(area.height);
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let ideal_y = area.y + area.height / 3;
    let max_y = area.y + area.height.saturating_sub(popup_h + 2);
    let y = ideal_y.min(max_y);
    let popup = Rect {
        x,
        y,
        width: popup_w,
        height: popup_h,
    };
    frame.render_widget(Clear, popup);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::default().fg(C_YELLOW))
        .title(Span::styled(
            " 回传确认 ",
            Style::default()
                .fg(C_ORANGE)
                .add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(C_BG).fg(C_FG));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let title = app
        .preview
        .item
        .as_ref()
        .filter(|i| i.id == p.page_id)
        .map(|i| i.title.clone())
        .unwrap_or_else(|| p.page_id.clone());
    let mut lines: Vec<Line<'static>> = vec![
        Line::from(Span::styled(
            truncate_to_width(&format!("笔记内容已修改: {}", title), inner.width as usize),
            Style::default().fg(C_FG).add_modifier(Modifier::BOLD),
        )),
        Line::from(vec![
            Span::styled(
                " y ",
                Style::default()
                    .fg(C_YELLOW)
                    .bg(Color::Rgb(80, 73, 69))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" 确认回传 FlowUs    "),
            Span::styled(
                " n / Esc ",
                Style::default()
                    .fg(C_YELLOW)
                    .bg(Color::Rgb(80, 73, 69))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" 放弃"),
        ]),
        Line::from(vec![
            Span::styled(
                " e ",
                Style::default()
                    .fg(C_YELLOW)
                    .bg(Color::Rgb(80, 73, 69))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" 继续编辑    "),
            Span::styled(
                " m ",
                Style::default()
                    .fg(C_YELLOW)
                    .bg(Color::Rgb(80, 73, 69))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" 三方合并（远程/本地/结果）"),
        ]),
    ];
    if let Some(err) = &p.error {
        lines.push(Line::from(Span::styled(
            truncate_to_width(&format!("上次失败: {}", err), inner.width as usize),
            Style::default().fg(C_RED),
        )));
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

fn draw_help(frame: &mut Frame, area: Rect) {
    let width = area.width.min(92).max(50);
    let height = area.height.min(36).max(14);
    let x = area.x + (area.width.saturating_sub(width)) / 2;
    let ideal_y = area.y + area.height / 3;
    let max_y = area.y + area.height.saturating_sub(height);
    let y = ideal_y.min(max_y);
    let popup = Rect { x, y, width, height };
    frame.render_widget(Clear, popup);

    let lines = vec![
        Line::from(Span::styled(
            " FlowUs TUI 快捷键（对齐 yazi 默认键位） ",
            Style::default().fg(C_ORANGE).add_modifier(Modifier::BOLD),
        )),
        Line::default(),
        Line::from(Span::styled("导航", Style::default().fg(C_YELLOW).add_modifier(Modifier::BOLD))),
        Line::from("  j/k ↓/↑ 上一项/下一项（列表仅保留这两套选择键）"),
        Line::from("  Ctrl+f / Ctrl+b 预览窗格向下/向上翻一页（列表焦点也可用）"),
        Line::from("  h/l ←/→ 列表: 上一级/进入目录 · 预览: 左右移动列   Enter/o 进入目录   K/J 滚动预览"),
        Line::from("  F 全屏预览   Tab Spot 信息弹窗   T 标题大纲   Ctrl+k 命令面板"),
        Line::from("  Ctrl+p 聚焦预览: j/k 行 · h/l 列 · 0/^/$ · PgUp/PgDn · Ctrl+f/b 翻页 · Esc 返回"),
        Line::from("  预览区: / 页内搜索 · n/N 匹配 · [ / ] 上/下一个标题"),
        Line::default(),
        Line::from(Span::styled("选择与复制", Style::default().fg(C_YELLOW).add_modifier(Modifier::BOLD))),
        Line::from("  Space 选择并下移   Ctrl+a 全选   Ctrl+r 反选"),
        Line::from("  预览普通模式: yy 当前行 · yj/yk 多行 · yG/ygg 首尾 · y}/y{ 段落边界 · 可加计数"),
        Line::from("  预览块: yip/yap 段落 · yic/yac 代码块 · yis/yas 小节 · yil/yal 列表 · yiw/yaw 单词"),
        Line::from("  预览区: v 字符可视 · V 行可视 · y 复制 · Y 地址 · c 纯文本 · gy 整页 Markdown"),
        Line::from("  v/V 可视选择（选择/取消）  Esc 清除选择/过滤/搜索"),
        Line::from("  y 导出并复制选中/当前文件到系统剪贴板   Y/X 取消选择/剪切"),
        Line::from("  x 剪切选中/当前条目   p/P 移动到当前目录（先 x 再进入目标目录按 p）"),
        Line::from("  c 前缀: cc 复制地址 · cm Markdown · cp 纯文本 · cf 标题 · cn 标题去.md"),
        Line::default(),
        Line::from(Span::styled("查找与搜索", Style::default().fg(C_YELLOW).add_modifier(Modifier::BOLD))),
        Line::from("  / 查找当前列表   ? 反向查找   n/N 下一个/上一个"),
        Line::from("  预览区 / 页内搜索 · n/N 上下匹配 · Esc 清除 · [ / ] 上/下一个标题"),
        Line::from("  f 过滤当前列表   s 搜索名称   S 搜索内容   Ctrl+s 取消搜索"),
        Line::default(),
        Line::from(Span::styled("创建、编辑与其他", Style::default().fg(C_YELLOW).add_modifier(Modifier::BOLD))),
        Line::from("  a 新建页面/目录（多级 a/b/c，末尾 / 目录）"),
        Line::from("  r 重命名   e 编辑器（默认 vim，配置 editor 可改）编辑并回传   w 同步缓存"),
        Line::from("  创建/重命名/移动/回传均为后台执行，右下角显示进度条"),
        Line::from("  配置文件 layout_ratio 可设三栏比例（默认 1:4:3）"),
        Line::from("  C 远程/本地比对与三方合并；编辑待回传时按 m 打开三方合并"),
        Line::from("  U 撤销上次移动/重命名 · B 查看并将当前页面备份载入为待回传编辑"),
        Line::from("  L 查看异步日志（同步、写操作、搜索、错误等）"),
        Line::from("  H 最近访问 · 预览区 Enter/o 打开链接列表，或直接鼠标点击预览中的 URL 打开"),
        Line::from("  标题大纲 T 快速跳转标题；命令面板 Ctrl+k 支持搜索执行所有常用命令"),
        Line::from("  标签页: tt 新建（当前目录）· tc 关闭 · [ ] 上/下一个 · 1-9 切换（列表）· { } 交换"),
        Line::from("  鼠标: 左键选择/双击进入目录 · 点击标签切换 · 滚轮滚动列表与预览"),
        Line::from("  配置 guide_style / guide_color 参考线；preview_copy_mode=rendered/markdown"),
        Line::from("  g 前缀: gh 顶层根目录"),
        Line::from("  , 前缀: ,n/,N 自然名称排序 · ,m/,M 更新时间排序"),
        Line::from("  ~ / F1 帮助   q/Q 退出"),
        Line::default(),
        Line::from(Span::styled("说明：不支持 d/D 删除；支持移动（x 剪切 → 目标目录 p）；t 标签页等暂未实现", Style::default().fg(C_GRAY))),
        Line::from(Span::styled("按任意键关闭帮助", Style::default().fg(C_GRAY))),
    ];
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Double)
        .border_style(Style::default().fg(C_YELLOW))
        .title(" 帮助 ")
        .style(Style::default().bg(C_BG).fg(C_FG));
    frame.render_widget(Paragraph::new(lines).block(block).wrap(Wrap { trim: false }), popup);
}

fn draw_spot_popup(frame: &mut Frame, app: &App, area: Rect) {
    let Some(item) = app.current_item() else {
        return;
    };
    let popup_w = area.width.saturating_sub(8).clamp(48, 78).min(area.width);
    let popup_h = 10u16.min(area.height);
    let x = area.x + (area.width.saturating_sub(popup_w)) / 2;
    let ideal_y = area.y + area.height / 3;
    let max_y = area.y + area.height.saturating_sub(popup_h + 2);
    let y = ideal_y.min(max_y);
    let popup = Rect { x, y, width: popup_w, height: popup_h };
    frame.render_widget(Clear, popup);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::default().fg(C_YELLOW))
        .title(Span::styled(" Spot · 条目信息 ", Style::default().fg(C_ORANGE).add_modifier(Modifier::BOLD)))
        .style(Style::default().bg(C_BG).fg(C_FG));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.height == 0 || inner.width == 0 {
        return;
    }
    let cached_bytes = app
        .cache()
        .markdown
        .get(&item.id)
        .map(|d| d.markdown.len())
        .unwrap_or(0);
    let selected = app.selected_ids.contains(&item.id);
    let type_label = crate::model::type_label(item);
    let lines = vec![
        Line::from(Span::styled(
            format!(" {}{}", icon_prefix(item), item.title),
            Style::default().fg(C_FG).add_modifier(Modifier::BOLD),
        )),
        Line::from(format!(" 类型: {}", type_label)),
        Line::from(format!(" ID: {}", item.id)),
        Line::from(format!(" 更新时间: {}", format_time(&item.last_edited_time))),
        Line::from(format!(" 地址: {}", item.url)),
        Line::from(format!(" 缓存正文: {} 字节", cached_bytes)),
        Line::from(format!(
            " 选择状态: {}   子页面: {}",
            if selected { "已选择" } else { "未选择" },
            if item.has_children { "有" } else { "无" }
        )),
        Line::from(Span::styled(
            " Tab/Esc 关闭 Spot",
            Style::default().fg(C_GRAY),
        )),
    ];
    frame.render_widget(Paragraph::new(lines), inner);
}
