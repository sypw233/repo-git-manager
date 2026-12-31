use super::*;

impl App {
    pub(super) fn draw_diff(&mut self, frame: &mut Frame, rect: Rect) {
        if rect.height < 4 {
            return;
        }
        let width = rect.width.max(40) as usize;
        // 工具栏
        let toolbar_rect = Rect::new(rect.x, rect.y, rect.width, 1);
        frame.render_widget(
            Paragraph::new("").style(Style::default().bg(theme::PANEL_ALT)),
            toolbar_rect,
        );
        let history = self.in_history_diff();
        let full = self.diff.as_ref().is_some_and(|d| d.full);
        let mut labels = vec![
            (
                "back",
                if history {
                    "← 历史 Esc"
                } else {
                    "← 返回 Esc"
                }
                .into(),
                false,
            ),
            (
                "full",
                if full {
                    "仅差异 f"
                } else {
                    "完整文件 f"
                }
                .into(),
                false,
            ),
            ("prev", "文件↑ k".into(), false),
            ("next", "文件↓ j".into(), false),
            ("prev_change", "上一处 [".into(), false),
            ("next_change", "下一处 ]".into(), false),
            ("pgup", "上页 PgUp".into(), false),
            ("pgdn", "下页 PgDn".into(), false),
            ("top", "顶部 g".into(), false),
            ("bottom", "底部 G".into(), false),
        ];
        if history {
            labels.insert(6, ("copy", "复制哈希 y".into(), false));
        } else {
            labels.extend([
                ("all", "全选 a".into(), false),
                ("commit", "提交… c".into(), false),
            ]);
        }
        let avail = (rect.width as usize).saturating_sub(2);
        let (visible, more_x, hidden) = Self::layout_buttons(&labels, None, avail);
        let base_x = rect.x + 1;
        for (key, label, danger, bx, w) in &visible {
            let hovered = matches!(&self.hover, Some(HitId::DiffBtn(k)) if k == key);
            self.draw_button(
                frame,
                Rect::new(base_x + *bx, toolbar_rect.y, *w, 1),
                label,
                false,
                *danger,
                hovered,
            );
            self.hit_regions.push(HitRegion {
                rect: Rect::new(base_x + *bx, toolbar_rect.y, *w, 1),
                id: HitId::DiffBtn(key),
            });
        }
        if let Some(mx) = more_x {
            let x = base_x + mx;
            let w = (display_width("更多 ▾") + 2) as u16;
            let hovered = matches!(&self.hover, Some(HitId::DiffBtn("more")));
            self.draw_button(
                frame,
                Rect::new(x, toolbar_rect.y, w, 1),
                "更多 ▾",
                false,
                false,
                hovered,
            );
            self.more_button_x = x;
            self.hit_regions.push(HitRegion {
                rect: Rect::new(x, toolbar_rect.y, w, 1),
                id: HitId::DiffBtn("more"),
            });
        }
        self.toolbar_hidden = hidden;
        self.toolbar_hidden_prefix = "diff".to_string();

        let body = Rect::new(rect.x, rect.y + 1, rect.width, rect.height - 1);
        let left_w = ((width * 30) / 100).clamp(24, 42) as u16;
        let left_w = left_w.min(body.width.saturating_sub(20));
        let left_rect = Rect::new(body.x, body.y, left_w, body.height);
        let right_rect = Rect::new(
            body.x + left_w,
            body.y,
            body.width.saturating_sub(left_w),
            body.height,
        );

        let Some(diff) = self.diff.as_ref() else {
            return;
        };
        // 左侧文件列表
        let comparing = diff.history.as_ref().is_some_and(|h| h.comparing);
        let file_title = if comparing {
            format!("区间差异 ({})", diff.files.len())
        } else if history {
            format!("提交文件 ({})", diff.files.len())
        } else {
            let selected_files_count = diff
                .files
                .iter()
                .filter(|f| self.is_commit_file_selected(&diff.repo.abs_path, &f.path))
                .count();
            format!(
                "变更文件 ({}{}) · 已选 {}",
                diff.files.len(),
                if diff.repo.changes_truncated { "+" } else { "" },
                selected_files_count
            )
        };
        let left_blk = block(&file_title, theme::BORDER, theme::PANEL, BorderType::Plain);
        let left_inner = left_blk.inner(left_rect);
        frame.render_widget(left_blk, left_rect);
        self.diff_view_h = right_rect.height.saturating_sub(2) as usize;
        let d = self.diff.as_mut().unwrap();
        let resized = d.files_view.height != left_inner.height;
        d.files_view = left_inner;
        if resized {
            d.reveal_file();
        }
        let file_h = left_inner.height as usize;
        if file_h > 0 && left_inner.width > 0 {
            let files_len = d.files.len();
            let selected = d.selected;
            let fscroll = d.file_scroll;
            let hover_idx = match &self.hover {
                Some(HitId::DiffFile(i)) | Some(HitId::DiffCheck(i)) => Some(*i),
                _ => None,
            };
            for vis in 0..file_h {
                let idx = fscroll + vis;
                if idx >= files_len {
                    break;
                }
                let (file, is_sel, is_hover) = {
                    let d = self.diff.as_ref().unwrap();
                    let f = d.files[idx].clone();
                    (f, idx == selected, hover_idx == Some(idx))
                };
                let bg = if is_sel {
                    theme::CURSOR_BG
                } else if is_hover {
                    theme::HOVER_BG
                } else {
                    theme::PANEL
                };
                let marker = if is_sel {
                    "▸"
                } else if is_hover {
                    "›"
                } else {
                    " "
                };
                let xy_color = if history {
                    match file.xy.as_str() {
                        "A" => theme::GREEN,
                        "D" => theme::RED,
                        "R" => theme::ACCENT,
                        _ => theme::YELLOW,
                    }
                } else if file.xy == "??" {
                    theme::MUTED
                } else if file.xy.chars().next().map(|c| c != '.').unwrap_or(false) {
                    theme::GREEN
                } else {
                    theme::YELLOW
                };
                let path_color = if is_sel || is_hover {
                    theme::BRIGHT
                } else {
                    theme::TEXT
                };
                let inner_w = left_inner.width as usize - usize::from(files_len > file_h);
                let xy_x = if history { 2 } else { 6 };
                let path_w = inner_w.saturating_sub(xy_x + 3);
                let checked = !history
                    && self
                        .diff
                        .as_ref()
                        .map(|d| self.is_commit_file_selected(&d.repo.abs_path, &file.path))
                        .unwrap_or(true);
                let mark = if checked { "✓" } else { " " };
                let check_hover = matches!(&self.hover, Some(HitId::DiffCheck(i)) if *i == idx);
                let check_fg = if check_hover {
                    theme::ACCENT
                } else if checked {
                    theme::GREEN
                } else {
                    theme::MUTED
                };
                let check = if history {
                    String::new()
                } else {
                    format!("[{mark}] ")
                };
                let text = format!(
                    "{marker} {check}{} {}",
                    pad_right(&file.xy, 2),
                    self.config.path_display.format(&file.path, path_w)
                );
                let text = fit(&text, inner_w);
                let line = Line::from(vec![sp_bg(text, path_color, bg)]);
                let y = left_inner.y + vis as u16;
                frame.render_widget(
                    Paragraph::new(line).style(Style::default().bg(bg)),
                    Rect::new(left_inner.x, y, inner_w as u16, 1),
                );
                // 复选框单独着色
                if !history && inner_w >= 5 {
                    let buf = frame.buffer_mut();
                    for col in 2..5usize {
                        if let Some(cell) = buf.cell_mut((left_inner.x + col as u16, y)) {
                            cell.set_fg(check_fg);
                            cell.set_bg(bg);
                        }
                    }
                }
                if inner_w >= xy_x + 2 {
                    for col in xy_x..xy_x + 2 {
                        if let Some(cell) =
                            frame.buffer_mut().cell_mut((left_inner.x + col as u16, y))
                        {
                            cell.set_fg(xy_color);
                        }
                    }
                }
                self.hit_regions.push(HitRegion {
                    rect: Rect::new(left_inner.x, y, inner_w as u16, 1),
                    id: HitId::DiffFile(idx),
                });
                if !history && inner_w >= 5 {
                    self.hit_regions.push(HitRegion {
                        rect: Rect::new(left_inner.x + 2, y, 3, 1),
                        id: HitId::DiffCheck(idx),
                    });
                }
            }
            let track = Rect::new(
                left_inner.x + left_inner.width - 1,
                left_inner.y,
                1,
                left_inner.height,
            );
            self.draw_scrollbar(
                frame,
                track,
                files_len,
                file_h,
                fscroll,
                ScrollArea::DiffFiles,
            );
        }

        // 右侧 diff 内容
        let title = match self.diff.as_ref().and_then(|d| d.files.get(d.selected)) {
            Some(file) => self.config.path_display.with_prefix(
                if full { "全文 · " } else { "Diff · " },
                &file.path,
                right_rect.width.saturating_sub(4) as usize,
            ),
            None => "Diff".to_string(),
        };
        let right_blk = block(&title, theme::BORDER, theme::PANEL, BorderType::Plain);
        let right_inner = right_blk.inner(right_rect);
        frame.render_widget(right_blk, right_rect);
        let view_h = right_inner.height as usize;
        let right_w = right_inner.width.saturating_sub(1) as usize;
        if right_w == 0 {
            return;
        }
        let d = self.diff.as_mut().unwrap();
        let reflow = self.diff_view.is_some_and(|r| r.width as usize != right_w);
        if reflow || d.wrapped.is_empty() {
            if reflow {
                self.diff_sel = None;
            }
            let mut lines: Vec<Line<'static>> = Vec::new();
            d.changes.clear();
            if let Some(rev) = d.history.as_ref().and_then(|h| h.revision.as_ref()) {
                for line in wrap_text(&rev.description, right_w) {
                    lines.push(Line::from(sp(line, theme::ACCENT)));
                }
                lines.push(Line::from(sp("─".repeat(right_w.min(80)), theme::BORDER)));
            }
            if d.loading {
                lines.push(Line::from(vec![sp(" 正在加载 diff…", theme::YELLOW)]));
            } else if let Some(err) = &d.error {
                for line in wrap_text(&format!(" 加载失败: {err}"), right_w) {
                    lines.push(Line::from(sp(line, theme::RED)));
                }
            } else if history && d.files.is_empty() {
                let message = if comparing {
                    "两个提交的文件内容相同"
                } else {
                    "该提交没有文件改动"
                };
                for line in wrap_text(message, right_w) {
                    lines.push(Line::from(sp(line, theme::MUTED)));
                }
            } else if let Some(fd) = &d.diff {
                if let Some(err) = &fd.error {
                    lines.push(Line::from(vec![sp(
                        format!(" 加载失败: {}", err),
                        theme::RED,
                    )]));
                } else {
                    lines.push(Line::from(vec![sp_bold(
                        self.config
                            .path_display
                            .with_prefix(" ", &fd.file.path, right_w),
                        theme::BRIGHT,
                    )]));
                    let mut summary: Vec<Span> = vec![sp(format!(" {}", fd.file.xy), theme::MUTED)];
                    summary.push(sp(format!("+{}", fd.added), theme::GREEN));
                    summary.push(sp(format!("-{}", fd.removed), theme::RED));
                    if fd.binary {
                        summary.push(sp("   [二进制文件]", theme::YELLOW));
                    }
                    if fd.truncated {
                        summary.push(sp("   [内容过长，已截断]", theme::YELLOW));
                    }
                    summary.push(sp(format!("   {} 行", fd.lines.len()), theme::MUTED));
                    lines.push(Line::from(summary));
                    let rule_len = right_w.clamp(12, 80);
                    lines.push(Line::from(vec![sp("─".repeat(rule_len), theme::BORDER)]));
                    if full && fd.lines.is_empty() {
                        lines.push(Line::from(sp("空文件", theme::MUTED)));
                    }
                    let mut changing = false;
                    for dl in &fd.lines {
                        let changed = matches!(dl.kind, DiffLineKind::Add | DiffLineKind::Del);
                        if changed && !changing {
                            d.changes.push(lines.len());
                        }
                        changing = changed;
                        let color = match dl.kind {
                            DiffLineKind::Add => theme::GREEN,
                            DiffLineKind::Del => theme::RED,
                            DiffLineKind::Hunk => theme::ACCENT,
                            DiffLineKind::Meta => theme::MUTED,
                            DiffLineKind::Context => theme::TEXT,
                            DiffLineKind::Plain => theme::MUTED,
                        };
                        for wrapped in wrap_text(&dl.text, right_w.max(1)) {
                            lines.push(Line::from(vec![sp(wrapped, color)]));
                        }
                    }
                }
            } else {
                lines.push(Line::from(vec![sp(" 正在加载 diff…", theme::YELLOW)]));
            }
            self.diff_lines = lines.iter().map(Line::to_string).collect();
            d.wrapped = lines;
        }
        let lines = &d.wrapped;
        let line_count = lines.len();
        let max_scroll = line_count.saturating_sub(view_h);
        if !d.loading {
            if let Some(index) = d.focus_change.take() {
                if let Some(row) = d.changes.get(index) {
                    d.scroll = row.saturating_sub(2);
                }
            }
        }
        let scroll = d.scroll.min(max_scroll);
        d.max_scroll = max_scroll;
        d.view_h = view_h;
        d.scroll = scroll;
        self.diff_max_scroll = max_scroll;
        self.diff_scroll = scroll;
        self.diff_view = Some(Rect::new(
            right_inner.x,
            right_inner.y,
            right_w as u16,
            right_inner.height,
        ));
        for vis in 0..view_h {
            let idx = scroll + vis;
            let Some(line) = lines.get(idx) else { break };
            let y = right_inner.y + vis as u16;
            frame.render_widget(
                Paragraph::new(line.clone()).style(Style::default().bg(theme::PANEL)),
                Rect::new(right_inner.x, y, right_w as u16, 1),
            );
            if let Some((start, end)) = sel_cols_from(self.diff_sel, idx, right_w) {
                let buf = frame.buffer_mut();
                for col in start..end {
                    if col < right_w {
                        if let Some(cell) = buf.cell_mut((right_inner.x + col as u16, y)) {
                            cell.set_bg(theme::TEXT_SELECTED_BG);
                            cell.set_fg(theme::BRIGHT);
                        }
                    }
                }
            }
        }
        if right_inner.width > 0 {
            let track = Rect::new(
                right_inner.x + right_inner.width - 1,
                right_inner.y,
                1,
                right_inner.height,
            );
            self.draw_scrollbar(frame, track, line_count, view_h, scroll, ScrollArea::Diff);
        }
    }
}
