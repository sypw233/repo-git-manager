use super::*;

impl App {
    pub(super) fn draw_prompt_editor(&mut self, frame: &mut Frame, area: Rect) {
        let Some(input) = &self.input else { return };
        let rect = centered(area, 92, 19);
        clear_popup(frame, rect);
        let border = block(
            "AI 提交提示词",
            theme::ACCENT,
            theme::OVERLAY_BG,
            BorderType::Rounded,
        );
        let inner = border.inner(rect);
        frame.render_widget(border, rect);
        let width = (inner.width - 2) as usize;
        let height = (inner.height - 3) as usize;
        let hint = if width >= 52 {
            "可指定标题、语言、正文格式。自动附加已选文件的 Diff。"
        } else {
            "留空使用默认提示词"
        };
        frame.render_widget(Line::from(sp(truncate(hint, width), theme::MUTED)), inner);
        let mut lines = Vec::new();
        let mut remaining = input.cursor;
        let mut cursor = None;
        for raw in input.value.split('\n') {
            let wrapped = wrap_text(raw, width - 1);
            for (i, text) in wrapped.iter().enumerate() {
                let len = text.chars().count();
                let last = i + 1 == wrapped.len();
                if cursor.is_none() && (remaining < len || (last && remaining == len)) {
                    let prefix: String = text.chars().take(remaining).collect();
                    cursor = Some((lines.len() + i, display_width(&prefix)));
                }
                remaining = remaining.saturating_sub(len + usize::from(last));
            }
            lines.extend(wrapped);
        }
        let (row, col) = cursor.unwrap_or_default();
        let offset = (row + 1).saturating_sub(height);
        for i in 0..height {
            let text = lines.get(offset + i).map_or("", String::as_str);
            frame.render_widget(
                Paragraph::new(text).style(Style::default().bg(theme::PANEL).fg(theme::BRIGHT)),
                Rect::new(inner.x + 1, inner.y + 1 + i as u16, width as u16, 1),
            );
        }
        self.input_cursor_pos = Some((
            inner.x + 1 + col as u16,
            inner.y + 1 + (row - offset) as u16,
        ));
        let (hint, color) = match &input.error {
            Some(e) => (e.as_str(), theme::RED),
            None => (
                "Enter 换行 · Ctrl+U 清空 · Ctrl+R 恢复默认 · Ctrl+S 保存",
                theme::MUTED,
            ),
        };
        frame.render_widget(
            Line::from(sp(truncate(hint, width), color)),
            Rect::new(inner.x, inner.bottom() - 2, inner.width, 1),
        );
        let compact = width < 44;
        let mut x = inner.x;
        for (id, label, short) in [
            (HitId::InputConfirm, "保存 Ctrl+S", "保存"),
            (HitId::InputReset, "恢复默认 Ctrl+R", "默认"),
            (HitId::InputCancel, "取消 Esc", "取消"),
        ] {
            let label = if compact { short } else { label };
            let button = Rect::new(x, inner.bottom() - 1, display_width(label) as u16 + 2, 1);
            self.draw_button(
                frame,
                button,
                label,
                id == HitId::InputConfirm,
                false,
                self.hover.as_ref() == Some(&id),
            );
            self.hit_regions.push(HitRegion { rect: button, id });
            x += button.width + 1;
        }
    }

    pub(super) fn draw_settings(&mut self, frame: &mut Frame, area: Rect) {
        let term_w = area.width.max(30);
        let term_h = area.height.max(10);
        let box_w = 28u16
            .max(((term_w as usize * 82) / 100).clamp(56, 104) as u16)
            .min(term_w.saturating_sub(2));
        let box_h = (SettingField::ALL.len() as u16 + 7).min(term_h.saturating_sub(2));
        let left = area.x + (term_w.saturating_sub(box_w)) / 2;
        let top = area.y + (term_h.saturating_sub(box_h)) / 2;
        let box_rect = Rect::new(left, top, box_w, box_h);
        self.settings.box_rect = box_rect;
        clear_popup(frame, box_rect);
        let blk = block(
            concat!("设置 · v", env!("CARGO_PKG_VERSION")),
            theme::ACCENT,
            theme::OVERLAY_BG,
            BorderType::Double,
        );
        let inner = blk.inner(box_rect);
        frame.render_widget(blk, box_rect);
        let inner_w = inner.width as usize;
        let inner_h = inner.height as usize;
        if inner_w < 12 || inner_h < 6 {
            return;
        }
        let config_path = crate::config::display_config_path();
        let summary = format!(" 配置：{} · 修改立即保存生效", config_path);
        frame.render_widget(
            Paragraph::new(Line::from(vec![sp_bold(
                truncate(&summary, inner_w),
                theme::BRIGHT,
            )]))
            .style(Style::default().bg(theme::OVERLAY_BG)),
            Rect::new(inner.x, inner.y, inner.width, 1),
        );
        let header = " 设置项 · 点击或 Enter 编辑/切换 · ↑↓ 选择 · 滚轮浏览";
        frame.render_widget(
            Paragraph::new(Line::from(vec![sp(
                truncate(header, inner_w),
                theme::MUTED,
            )]))
            .style(Style::default().bg(theme::OVERLAY_BG)),
            Rect::new(inner.x, inner.y + 1, inner.width, 1),
        );
        let rows_y = inner.y + 2;
        let rows_h = inner_h.saturating_sub(5).max(1);
        let fields = SettingField::ALL;
        if self.settings.view_h != rows_h {
            self.settings.view_h = rows_h;
            self.ensure_settings_visible();
        }
        self.settings.max_scroll = fields.len().saturating_sub(rows_h);
        self.settings.scroll = self.settings.scroll.min(self.settings.max_scroll);
        let scroll = self.settings.scroll;
        let has_scrollbar = fields.len() > rows_h && inner.width > 4;
        let content_w = inner_w
            .saturating_sub(if has_scrollbar { 1 } else { 0 })
            .max(1);
        let label_w = 16usize.min(content_w.saturating_sub(6)).max(6);
        let mut hover_field = None;
        for vis in 0..rows_h {
            let idx = scroll + vis;
            let Some(&field) = fields.get(idx) else { break };
            let row_y = rows_y + vis as u16;
            let selected = idx == self.settings.selected;
            let hovered =
                self.hover == Some(HitId::SettingsSlot(vis)) && !self.setting_disabled(field);
            if hovered {
                hover_field = Some(field);
            }
            let bg = if hovered {
                theme::HOVER_BUTTON_BG
            } else if selected {
                theme::CURSOR_BG
            } else {
                theme::OVERLAY_BG
            };
            let marker = match (selected, hovered) {
                (true, _) => "▸ ",
                (_, true) => "› ",
                _ => "  ",
            };
            let label = pad_right(field.label(), label_w);
            let value = self.setting_value(field);
            let hint = self.setting_hint(field);
            let mut spans: Vec<Span> = vec![
                sp_bg(marker, theme::ACCENT, bg),
                sp_bg(
                    label,
                    if selected || hovered {
                        theme::BRIGHT
                    } else {
                        theme::TEXT
                    },
                    bg,
                ),
                sp_bg("  ", theme::MUTED, bg),
            ];
            let used = 2 + label_w + 2;
            let avail = content_w.saturating_sub(used);
            let value_w = display_width(&value).min(avail.max(1));
            let value_text = fit(&truncate(&value, avail.max(1)), value_w.max(1));
            let value_color = match field {
                SettingField::DefaultDirtyOnly | SettingField::AutoRemote | SettingField::AutoCheckUpdates => {
                    if value == "开" {
                        theme::GREEN
                    } else {
                        theme::MUTED
                    }
                }
                _ => {
                    if selected {
                        theme::ACCENT
                    } else {
                        theme::TEXT
                    }
                }
            };
            spans.push(sp_bg(value_text, value_color, bg));
            let remaining = content_w.saturating_sub(used + value_w + 2);
            if remaining >= 6 {
                let htext = truncate(&hint, remaining);
                spans.push(sp_bg(
                    format!("  {}", fit(&htext, remaining)),
                    theme::MUTED,
                    bg,
                ));
            }
            let line = Line::from(spans);
            frame.render_widget(
                Paragraph::new(line).style(Style::default().bg(bg)),
                Rect::new(inner.x, row_y, content_w as u16, 1),
            );
            self.hit_regions.push(HitRegion {
                rect: Rect::new(inner.x, row_y, content_w as u16, 1),
                id: HitId::SettingsSlot(vis),
            });
        }
        if has_scrollbar {
            let track = Rect::new(inner.x + inner.width - 1, rows_y, 1, rows_h as u16);
            self.draw_scrollbar(
                frame,
                track,
                fields.len(),
                rows_h,
                scroll,
                ScrollArea::Settings,
            );
        }
        // 底部提示行
        let hint_y = rows_y + rows_h as u16;
        let current = fields[self.settings.selected];
        let hint_text = if let Some(field) = hover_field {
            format!(" 点击：{} · {}", field.label(), self.setting_hint(field))
        } else if (scroll..scroll + rows_h).contains(&self.settings.selected) {
            format!(
                " 当前项：{} · {}",
                current.label(),
                self.setting_hint(current)
            )
        } else {
            format!(" Enter 定位：{}", current.label())
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![sp(
                truncate(&hint_text, inner_w),
                theme::MUTED,
            )]))
            .style(Style::default().bg(theme::OVERLAY_BG)),
            Rect::new(
                inner.x,
                hint_y.min(inner.y + inner.height - 1),
                inner.width,
                1,
            ),
        );
        // 按钮行
        let btn_y = inner.y + inner.height.saturating_sub(1);
        let refresh_hover = matches!(&self.hover, Some(HitId::SettingsRefreshModels));
        let close_hover = matches!(&self.hover, Some(HitId::SettingsClose));
        let (close_label, refresh_label) = if inner.width < 28 {
            ("关闭", "刷新模型")
        } else {
            (" 关闭 Esc ", " 刷新模型 r ")
        };
        let close_w = (display_width(close_label) + 2) as u16;
        let refresh_w = (display_width(refresh_label) + 2) as u16;
        let gap = 2u16;
        let total_w = refresh_w + gap + close_w;
        let mut bx = inner.x + inner.width.saturating_sub(total_w) / 2;
        if total_w <= inner.width {
            self.draw_button(
                frame,
                Rect::new(bx, btn_y, refresh_w, 1),
                refresh_label,
                false,
                false,
                refresh_hover,
            );
            self.hit_regions.push(HitRegion {
                rect: Rect::new(bx, btn_y, refresh_w, 1),
                id: HitId::SettingsRefreshModels,
            });
            bx += refresh_w + gap;
            self.draw_button(
                frame,
                Rect::new(bx, btn_y, close_w, 1),
                close_label,
                false,
                true,
                close_hover,
            );
            self.hit_regions.push(HitRegion {
                rect: Rect::new(bx, btn_y, close_w, 1),
                id: HitId::SettingsClose,
            });
        }
    }
}
