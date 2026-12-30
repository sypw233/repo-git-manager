use super::*;
use crate::app::ResultState;

impl App {
    pub(super) fn draw_result(&mut self, frame: &mut Frame, rect: Rect) {
        if rect.height < 4 {
            return;
        }
        let blk = block("执行结果", theme::BORDER, theme::PANEL, BorderType::Plain);
        let inner = blk.inner(rect);
        frame.render_widget(blk, rect);
        let Some(result) = self.result.as_ref() else {
            return;
        };
        let inner_w = inner.width as usize;
        let (ok, fail, skipped) = result.counts;
        let mut header: Vec<Span> = vec![
            sp_bold(format!(" {}  ", result.title), theme::BRIGHT),
            sp(format!("✓ {}", ok), theme::GREEN),
            sp("   ", theme::MUTED),
            sp(
                format!("✕ {}", fail),
                if fail > 0 { theme::RED } else { theme::MUTED },
            ),
        ];
        if skipped > 0 {
            header.push(sp("   ", theme::MUTED));
            header.push(sp(format!("⊘ {}", skipped), theme::YELLOW));
        }
        header.push(sp(format!("   共 {} 个仓库", result.total), theme::MUTED));
        let y_header = inner.y;
        frame.render_widget(
            Paragraph::new(Line::from(header)).style(Style::default().bg(theme::PANEL)),
            Rect::new(inner.x, y_header, inner.width, 1),
        );
        // 工具栏
        let toolbar_rect = Rect::new(inner.x, y_header + 1, inner.width, 1);
        frame.render_widget(
            Paragraph::new("").style(Style::default().bg(theme::PANEL_ALT)),
            toolbar_rect,
        );
        let labels = [
            ("pgup", "上页 PgUp".into(), false),
            ("pgdn", "下页 PgDn".into(), false),
            ("top", "顶部 g".into(), false),
            ("bottom", "底部 G".into(), false),
        ];
        let pin = ("back", "← 返回 Esc".to_string(), false);
        let avail = inner_w.saturating_sub(1);
        let (visible, more_x, hidden) = Self::layout_buttons(&labels, Some(pin.clone()), avail);
        for (key, label, danger, bx, w) in &visible {
            let hovered = matches!(&self.hover, Some(HitId::ResultBtn(k)) if k == key);
            self.draw_button(
                frame,
                Rect::new(inner.x + *bx, toolbar_rect.y, *w, 1),
                label,
                false,
                *danger,
                hovered,
            );
            self.hit_regions.push(HitRegion {
                rect: Rect::new(inner.x + *bx, toolbar_rect.y, *w, 1),
                id: HitId::ResultBtn(key),
            });
        }
        if let Some(mx) = more_x {
            let x = inner.x + mx;
            let w = (display_width("更多 ▾") + 2) as u16;
            let hovered = matches!(&self.hover, Some(HitId::ResultBtn("more")));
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
                id: HitId::ResultBtn("more"),
            });
        }
        let pin_w = display_width(&pin.1) + 2;
        let px = inner.x + avail.saturating_sub(pin_w) as u16;
        let hovered = matches!(&self.hover, Some(HitId::ResultBtn(k)) if *k == "back");
        self.draw_button(
            frame,
            Rect::new(px, toolbar_rect.y, pin_w as u16, 1),
            &pin.1,
            false,
            false,
            hovered,
        );
        self.hit_regions.push(HitRegion {
            rect: Rect::new(px, toolbar_rect.y, pin_w as u16, 1),
            id: HitId::ResultBtn("back"),
        });
        self.toolbar_hidden = hidden;
        self.toolbar_hidden_prefix = "result".to_string();

        // 内容
        let content_rect = Rect::new(
            inner.x,
            toolbar_rect.y + 1,
            inner.width,
            inner.height.saturating_sub(2),
        );
        let content_w = content_rect.width.saturating_sub(1).max(1) as usize;
        let result = self.result.as_mut().unwrap();
        if result.executing || result.width != content_w {
            result.wrapped = wrap_results(result, content_w);
            result.width = content_w;
            self.result_lines = result.wrapped.iter().map(Line::to_string).collect();
            self.result_sel = None;
        }
        let lines = &result.wrapped;
        let view_h = content_rect.height as usize;
        let line_count = lines.len();
        let max_scroll = line_count.saturating_sub(view_h);
        self.result_view_h = view_h;
        self.result_max_scroll = max_scroll;
        if self.result_scroll > max_scroll {
            self.result_scroll = max_scroll;
        }
        let scroll = self.result_scroll;
        self.result_view = Some(Rect::new(
            content_rect.x,
            content_rect.y,
            content_w as u16,
            content_rect.height,
        ));
        for vis in 0..view_h {
            let idx = scroll + vis;
            let Some(line) = lines.get(idx) else { break };
            let y = content_rect.y + vis as u16;
            frame.render_widget(
                Paragraph::new(line.clone()).style(Style::default().bg(theme::PANEL)),
                Rect::new(content_rect.x, y, content_w as u16, 1),
            );
            if let Some((start, end)) = sel_cols_from(self.result_sel, idx, content_w) {
                let buf = frame.buffer_mut();
                for col in start..end {
                    if col < content_w {
                        if let Some(cell) = buf.cell_mut((content_rect.x + col as u16, y)) {
                            cell.set_bg(theme::TEXT_SELECTED_BG);
                            cell.set_fg(theme::BRIGHT);
                        }
                    }
                }
            }
        }
        if content_rect.width > 0 {
            let track = Rect::new(
                content_rect.x + content_rect.width - 1,
                content_rect.y,
                1,
                content_rect.height,
            );
            self.draw_scrollbar(frame, track, line_count, view_h, scroll, ScrollArea::Result);
        }
    }
}

fn wrap_results(result: &ResultState, content_w: usize) -> Vec<Line<'static>> {
    let mut lines: Vec<Line<'static>> = Vec::new();
    if result.executing {
        lines.push(Line::from(vec![sp(
            format!(" 正在执行…（{}/{}）", result.done, result.total),
            theme::YELLOW,
        )]));
    }
    for r in &result.results {
        if r.skipped {
            let first = vec![
                sp(" ⊘", theme::YELLOW),
                sp_bold(format!(" {}", r.repo_path), theme::BRIGHT),
                sp("  跳过", theme::YELLOW),
            ];
            lines.push(Line::from(first));
            for line in r.output.lines().take(3) {
                lines.push(Line::from(vec![sp(
                    format!("   {}", truncate(line, content_w.saturating_sub(3))),
                    theme::MUTED,
                )]));
            }
            lines.push(Line::from(vec![sp("─".repeat(40), theme::BORDER)]));
        } else {
            let (icon, color) = if r.ok {
                ("✓", theme::GREEN)
            } else {
                ("✕", theme::RED)
            };
            lines.push(Line::from(vec![
                sp(format!(" {}", icon), color),
                sp_bold(format!(" {}", r.repo_path), theme::BRIGHT),
                sp(format!("  {}ms", r.duration_ms), theme::MUTED),
            ]));
            let mut out_lines = r.output.lines();
            let out_color = if r.ok { theme::TEXT } else { theme::RED };
            for line in out_lines.by_ref().take(12) {
                for wrapped in wrap_text(&format!("   {}", line), content_w.max(1)) {
                    lines.push(Line::from(vec![sp(wrapped, out_color)]));
                }
            }
            let omitted = out_lines.count();
            if omitted > 0 {
                lines.push(Line::from(vec![sp(
                    format!("   … ({} 行已省略)", omitted),
                    theme::MUTED,
                )]));
            }
            lines.push(Line::from(vec![sp("─".repeat(40), theme::BORDER)]));
        }
    }
    lines
}
