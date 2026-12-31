use super::*;

impl App {
    pub(super) fn draw_picker(&mut self, frame: &mut Frame, area: Rect) {
        if let Some(mut picker) = self.picker.take() {
            self.draw_picker_content(frame, area, &mut picker);
            self.picker = Some(picker);
        }
    }

    fn draw_picker_content(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        p: &mut crate::app::PickerState,
    ) {
        let term_w = area.width.max(30);
        let term_h = area.height.max(10);
        let history = p.action == crate::types::ActionId::Log;
        let max_width = if history { 136 } else { 96 };
        let box_w = 28u16.max(max_width.min(term_w.saturating_sub(4)));
        let inner_w = box_w.saturating_sub(4) as usize;
        let visible_rows = p.items.len().clamp(1, if history { 30 } else { 12 });
        let box_h = 7u16.max(term_h.saturating_sub(2).min(visible_rows as u16 + 4));
        let left = (term_w.saturating_sub(box_w)) / 2;
        let top = (term_h.saturating_sub(box_h)) / 2;
        let box_rect = Rect::new(area.x + left, area.y + top, box_w, box_h);
        p.box_rect = box_rect;
        if self.config.menu_shadow && !self.config.low_bandwidth {
            shadow(frame, box_rect);
        }
        clear_popup(frame, box_rect);
        let blk = block(
            &p.title,
            theme::ACCENT,
            theme::OVERLAY_BG,
            BorderType::Plain,
        );
        let inner = blk.inner(box_rect);
        frame.render_widget(blk, box_rect);
        // 摘要
        let (summary, color) = self
            .toast
            .as_ref()
            .filter(|_| matches!(p.kind, crate::app::PickerKind::History(_)))
            .map_or((&p.summary, theme::ACCENT), |t| (&t.message, t.color));
        let summary = fit(&format!(" {summary}"), inner.width as usize);
        frame.render_widget(
            Paragraph::new(Line::from(vec![Span::styled(
                summary,
                Style::default()
                    .fg(color)
                    .bg(theme::PANEL_ALT)
                    .add_modifier(Modifier::BOLD),
            )]))
            .style(Style::default().bg(theme::PANEL_ALT)),
            Rect::new(inner.x, inner.y, inner.width, 1),
        );
        // 列表区域
        let list_y = inner.y + 1;
        let list_h = inner.height.saturating_sub(2) as usize;
        let list_rect = Rect::new(inner.x, list_y, inner.width, list_h as u16);
        let content_w = inner_w.saturating_sub(1);
        if p.items.is_empty() {
            let (text, color) = if p.loading {
                (" 正在加载…".to_string(), theme::YELLOW)
            } else {
                (format!(" {}", p.empty_text), theme::MUTED)
            };
            frame.render_widget(
                Paragraph::new(Line::from(vec![sp(truncate(&text, inner_w), color)]))
                    .style(Style::default().bg(theme::OVERLAY_BG)),
                Rect::new(list_rect.x, list_rect.y, inner.width, 1),
            );
        } else {
            let h = list_h.max(1);
            if h != p.list_height {
                p.list_height = h;
                p.reveal_selected();
            }
            p.scroll_max = p.items.len().saturating_sub(h);
            p.scroll = p.scroll.min(p.scroll_max);
            let scroll = p.scroll;
            for vis in 0..h {
                let idx = scroll + vis;
                let Some(item) = p.items.get(idx) else { break };
                let is_sel = idx == p.selected;
                let is_hover = self.hover == Some(HitId::PickerSlot(vis)) && !item.disabled;
                let bg = if is_hover {
                    theme::HOVER_BUTTON_BG
                } else if is_sel && !item.disabled {
                    theme::CURSOR_BG
                } else {
                    theme::OVERLAY_BG
                };
                let marker = if is_sel && !item.disabled {
                    "▸ "
                } else if item.active {
                    "● "
                } else if is_hover {
                    "› "
                } else {
                    "  "
                };
                let marker_color = if is_sel && !item.disabled {
                    theme::BRIGHT
                } else if item.active || is_hover {
                    theme::ACCENT
                } else {
                    theme::DIM
                };
                let hint_text = if item.disabled {
                    if item.reason.is_empty() {
                        &item.hint
                    } else {
                        &item.reason
                    }
                } else {
                    &item.hint
                };
                let hint_w = display_width(hint_text).min(if history {
                    content_w / 3
                } else {
                    content_w.saturating_sub(14).max(4)
                });
                let label_w = content_w
                    .saturating_sub(2 + if hint_w > 0 { hint_w + 1 } else { 0 })
                    .max(4);
                let label = fit(&truncate(&item.label, label_w), label_w);
                let label_color = if item.disabled {
                    theme::DIM
                } else if is_sel {
                    theme::BRIGHT
                } else if item.active {
                    theme::ACCENT
                } else {
                    theme::TEXT
                };
                let mut spans: Vec<Span> = vec![
                    sp_bg(marker, marker_color, bg),
                    sp_bg(label, label_color, bg),
                ];
                if hint_w > 0 {
                    let htext = fit(&truncate(hint_text, hint_w), hint_w);
                    spans.push(sp_bg(" ", theme::MUTED, bg));
                    spans.push(sp_bg(
                        htext,
                        if item.disabled {
                            theme::RED
                        } else {
                            theme::MUTED
                        },
                        bg,
                    ));
                }
                let line = Line::from(spans);
                let y = list_rect.y + vis as u16;
                frame.render_widget(
                    Paragraph::new(line).style(Style::default().bg(bg)),
                    Rect::new(list_rect.x, y, content_w as u16, 1),
                );
                self.hit_regions.push(HitRegion {
                    rect: Rect::new(list_rect.x, y, inner.width, 1),
                    id: HitId::PickerSlot(vis),
                });
            }
            if inner.width > 0 {
                let track = Rect::new(inner.x + inner.width - 1, list_rect.y, 1, list_rect.height);
                self.draw_scrollbar(frame, track, p.items.len(), h, scroll, ScrollArea::Picker);
            }
        }
        // 按钮栏
        let btn_y = inner.y + inner.height - 1;
        let compact = p
            .buttons
            .iter()
            .map(|b| display_width(&b.label) + 3)
            .sum::<usize>()
            > inner.width as usize;
        let mut bx = inner.x + u16::from(!compact);
        for btn in &p.buttons {
            let label = match (compact, btn.id.as_str()) {
                (true, "more") => "+",
                (true, "refresh") => "刷新",
                (true, "manual") => "输入",
                (true, "copy") => "复制",
                (true, "cancel") if history => "返回",
                (true, "cancel") => "取消",
                (true, "back") => "返回",
                _ => &btn.label,
            };
            let w = display_width(label) as u16 + 2;
            let hovered = matches!(&self.hover, Some(HitId::PickerBtn(id)) if id == &btn.id);
            self.draw_button(
                frame,
                Rect::new(bx, btn_y, w, 1),
                label,
                false,
                btn.danger,
                hovered,
            );
            self.hit_regions.push(HitRegion {
                rect: Rect::new(bx, btn_y, w, 1),
                id: HitId::PickerBtn(btn.id.clone()),
            });
            bx += w + 1;
        }
    }
}
