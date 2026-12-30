use super::*;

impl App {
    pub(super) fn draw_commit(&mut self, frame: &mut Frame, area: Rect) {
        if let Some(mut modal) = self.commit_modal.take() {
            self.draw_commit_content(frame, area, &mut modal);
            self.commit_modal = Some(modal);
        }
    }

    fn draw_commit_content(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        modal: &mut crate::app::CommitModal,
    ) {
        let box_w = ((area.width as usize * 84) / 100)
            .clamp(50, 110)
            .min(area.width.saturating_sub(2) as usize) as u16;
        let box_h = ((area.height as usize * 88) / 100)
            .clamp(14, 30)
            .min(area.height.saturating_sub(2) as usize) as u16;
        let left = area.x + (area.width.saturating_sub(box_w)) / 2;
        let top = area.y + (area.height.saturating_sub(box_h)) / 2;
        let box_rect = Rect::new(left, top, box_w, box_h);
        modal.box_rect = box_rect;
        clear_popup(frame, box_rect);
        let title = format!("提交改动 · {}", modal.repo_path);
        let blk = block(
            &truncate(&title, box_w.saturating_sub(4) as usize),
            theme::ACCENT,
            theme::OVERLAY_BG,
            BorderType::Double,
        );
        let inner = blk.inner(box_rect);
        frame.render_widget(blk, box_rect);
        let inner_w = inner.width as usize;
        let inner_h = inner.height as usize;
        if inner_w < 10 || inner_h < 6 {
            return;
        }
        let selected_count = modal
            .files
            .iter()
            .filter(|f| self.is_commit_file_selected(&modal.repo_abs, &f.path))
            .count();
        let all_selected = selected_count == modal.files.len() && !modal.files.is_empty();

        // 布局：0 摘要，1 文件头，2..2+fh 文件，分隔，提交信息标签，消息区，状态，按钮
        let file_rows = modal
            .files
            .len()
            .min(5)
            .min(inner_h.saturating_sub(8).max(1));
        let msg_h = inner_h.saturating_sub(file_rows + 6).clamp(1, 8);
        let mut start_f = modal
            .file_scroll
            .min(modal.files.len().saturating_sub(file_rows));
        if modal.files_focused {
            start_f = start_f.clamp(
                (modal.file_cursor + 1).saturating_sub(file_rows),
                modal.file_cursor,
            );
        }
        modal.file_view_h = file_rows;
        modal.file_scroll = start_f;
        let mut y = inner.y;
        let summary = format!(
            " 已选 {}/{} 个文件 · {}",
            selected_count,
            modal.files.len(),
            if modal.changes_truncated {
                "仅列前 200 项，其余不提交"
            } else if modal.files_focused {
                "↑↓ 移动 · 空格勾选 · a 全选 · Tab 输入"
            } else {
                "点击勾选 · Tab 切换到文件列表"
            }
        );
        frame.render_widget(
            Paragraph::new(Line::from(vec![sp_bold(
                truncate(&summary, inner_w),
                theme::BRIGHT,
            )]))
            .style(Style::default().bg(theme::OVERLAY_BG)),
            Rect::new(inner.x, y, inner.width, 1),
        );
        y += 1;
        frame.render_widget(
            Paragraph::new(Line::from(vec![sp(
                format!(
                    " 文件 ({} 个{})",
                    modal.files.len(),
                    if modal.files.len() > file_rows {
                        format!("，显示 {}–{}", start_f + 1, start_f + file_rows)
                    } else {
                        String::new()
                    }
                ),
                theme::MUTED,
            )]))
            .style(Style::default().bg(theme::OVERLAY_BG)),
            Rect::new(inner.x, y, inner.width, 1),
        );
        y += 1;
        for vis in 0..file_rows {
            let idx = start_f + vis;
            let Some(file) = modal.files.get(idx) else {
                break;
            };
            let checked = self.is_commit_file_selected(&modal.repo_abs, &file.path);
            let is_hover = matches!(&self.hover, Some(HitId::CommitCheck(i)) if *i == idx);
            let bg = if modal.files_focused && idx == modal.file_cursor {
                theme::CURSOR_BG
            } else if is_hover {
                theme::HOVER_BG
            } else {
                theme::OVERLAY_BG
            };
            let mark = if checked { "✓" } else { " " };
            let text = format!(
                " [{}] {} {}",
                mark,
                pad_right(&file.xy, 3),
                truncate(&file.path, inner_w.saturating_sub(8))
            );
            let line = Line::from(vec![Span::styled(
                fit(&text, inner_w),
                Style::default()
                    .fg(if is_hover { theme::BRIGHT } else { theme::TEXT })
                    .bg(bg),
            )]);
            frame.render_widget(
                Paragraph::new(line).style(Style::default().bg(bg)),
                Rect::new(inner.x, y, inner.width, 1),
            );
            if checked {
                let buf = frame.buffer_mut();
                if let Some(cell) = buf.cell_mut((inner.x + 2, y)) {
                    cell.set_fg(theme::GREEN);
                }
            }
            self.hit_regions.push(HitRegion {
                rect: Rect::new(inner.x, y, inner.width, 1),
                id: HitId::CommitCheck(idx),
            });
            y += 1;
        }
        // 分隔线
        frame.render_widget(
            Paragraph::new(Line::from(vec![sp("─".repeat(inner_w), theme::BORDER)]))
                .style(Style::default().bg(theme::OVERLAY_BG)),
            Rect::new(inner.x, y, inner.width, 1),
        );
        y += 1;
        // 提交信息标题 + AI 状态
        let mut title_spans = vec![sp_bold(" 提交信息", theme::BRIGHT)];
        if modal.generating {
            title_spans.push(sp(
                format!("  · AI 生成中… {}s（Ctrl+G 取消）", modal.gen_elapsed_secs),
                theme::YELLOW,
            ));
        } else {
            title_spans.push(sp("  · Ctrl+G AI 生成 · Ctrl+S 提交", theme::MUTED));
        }
        frame.render_widget(
            Paragraph::new(Line::from(title_spans)).style(Style::default().bg(theme::OVERLAY_BG)),
            Rect::new(inner.x, y, inner.width, 1),
        );
        y += 1;
        let msg_rect = Rect::new(inner.x, y, inner.width, msg_h as u16);
        modal.msg_rect = msg_rect;
        self.hit_regions.push(HitRegion {
            rect: msg_rect,
            id: HitId::CommitInput,
        });
        // 光标位置
        let mut cursor_line = 0usize;
        let mut cursor_col_chars = 0usize;
        for ch in modal.message.chars().take(modal.cursor) {
            if ch == '\n' {
                cursor_line += 1;
                cursor_col_chars = 0;
            } else {
                cursor_col_chars += 1;
            }
        }
        let mut visible_col = 0;
        let line_offset = cursor_line.saturating_sub(msg_h.saturating_sub(1));
        let text_w = inner_w.saturating_sub(2).max(1);
        let mut msg_lines = modal.message.split('\n').skip(line_offset);
        for vis in 0..msg_h {
            let idx = line_offset + vis;
            let ly = msg_rect.y + vis as u16;
            let line = msg_lines.next().unwrap_or_default();
            let content = if modal.message.is_empty() && idx == 0 {
                Line::from(vec![sp(
                    " 输入提交信息（支持多行，Enter 换行）",
                    theme::DIM,
                )])
            } else {
                let cursor = if idx == cursor_line {
                    cursor_col_chars
                } else {
                    0
                };
                let (shown, col) = input_window(line, cursor, text_w);
                if idx == cursor_line {
                    visible_col = col;
                }
                Line::from(vec![sp(format!(" {shown}"), theme::BRIGHT)])
            };
            frame.render_widget(
                Paragraph::new(content).style(Style::default().bg(theme::PANEL).fg(theme::BRIGHT)),
                Rect::new(inner.x, ly, inner.width, 1),
            );
        }
        if !modal.files_focused && cursor_line >= line_offset && cursor_line < line_offset + msg_h {
            let cx = inner.x + 1 + visible_col.min(inner_w.saturating_sub(2)) as u16;
            let cy = msg_rect.y + (cursor_line - line_offset) as u16;
            self.input_cursor_pos = Some((cx, cy));
        }
        y += msg_h as u16;
        // 状态/错误行
        let status_line = if let Some(err) = &modal.error {
            Line::from(vec![sp(
                format!(" ✕ {}", truncate(err, inner_w.saturating_sub(3))),
                theme::RED,
            )])
        } else if modal.submitting {
            Line::from(vec![sp(" 正在提交…", theme::YELLOW)])
        } else if modal.generating {
            Line::from(vec![sp(
                " 等待 AI 生成提交信息…（Esc 取消整个弹窗）",
                theme::YELLOW,
            )])
        } else {
            Line::from(vec![sp(
                " 提示：先选择文件，再输入或生成提交信息后提交",
                theme::MUTED,
            )])
        };
        frame.render_widget(
            Paragraph::new(status_line).style(Style::default().bg(theme::OVERLAY_BG)),
            Rect::new(inner.x, y, inner.width, 1),
        );
        y += 1;
        // 按钮行
        let btn_y = (y).min(inner.y + inner.height.saturating_sub(1));
        let ready = !modal.submitting && !modal.generating;
        let compact = inner_w < 60;
        let buttons = [
            ("all", "全选", !all_selected && ready),
            ("none", "全不选", selected_count > 0 && ready),
            (
                "ai",
                if modal.generating {
                    "停止 AI"
                } else if compact {
                    "AI"
                } else {
                    "AI 生成 ^G"
                },
                !modal.submitting,
            ),
            (
                "submit",
                if compact { "提交" } else { "提交 ^S" },
                ready && selected_count > 0,
            ),
            (
                "cancel",
                if compact { "取消" } else { "取消 Esc" },
                !modal.submitting,
            ),
        ];
        let gap = 1u16;
        let widths: Vec<u16> = buttons
            .iter()
            .map(|(_, l, _)| (display_width(l) + 2) as u16)
            .collect();
        let total_w: u16 = widths.iter().sum::<u16>() + gap * (buttons.len() as u16 - 1);
        let mut bx = inner.x + inner.width.saturating_sub(total_w) / 2;
        for (i, (key, label, enabled)) in buttons.iter().enumerate() {
            let w = widths[i];
            let hovered = (*key == "all" && matches!(&self.hover, Some(HitId::CommitAll)))
                || (*key == "none" && matches!(&self.hover, Some(HitId::CommitNone)))
                || (*key == "ai" && matches!(&self.hover, Some(HitId::CommitAi)))
                || (*key == "submit" && matches!(&self.hover, Some(HitId::CommitSubmit)))
                || (*key == "cancel" && matches!(&self.hover, Some(HitId::CommitCancel)));
            let active = *enabled && (*key == "submit" || *key == "ai");
            let danger = *key == "cancel";
            if *enabled {
                self.draw_button(
                    frame,
                    Rect::new(bx, btn_y, w, 1),
                    label,
                    active,
                    danger,
                    hovered,
                );
            } else {
                frame.render_widget(
                    Paragraph::new(Line::from(vec![Span::styled(
                        fit(label, w as usize),
                        Style::default().fg(theme::DIM).bg(theme::OVERLAY_BG),
                    )])),
                    Rect::new(bx, btn_y, w, 1),
                );
            }
            let id = match *key {
                "all" => HitId::CommitAll,
                "none" => HitId::CommitNone,
                "ai" => HitId::CommitAi,
                "submit" => HitId::CommitSubmit,
                _ => HitId::CommitCancel,
            };
            if *enabled {
                self.hit_regions.push(HitRegion {
                    rect: Rect::new(bx, btn_y, w, 1),
                    id,
                });
            }
            bx += w + gap;
        }
    }
}
