use super::*;
use crate::refs::PushRefs;

#[derive(Debug, Clone)]
pub(super) struct PushPicker {
    lists: Vec<Result<PushRefs, String>>,
    remote: String,
    source: String,
}

impl PushPicker {
    fn check(&self, refs: &Result<PushRefs, String>) -> Option<String> {
        match refs {
            Err(err) => Some(err.trim().to_string()),
            Ok(r) if !self.remote.is_empty() && !r.remotes.contains(&self.remote) => {
                Some("缺少所选远端".into())
            }
            Ok(r) if !self.source.is_empty() && !r.local.contains(&self.source) => {
                Some("缺少本地分支".into())
            }
            _ => None,
        }
    }
}

impl PickerState {
    pub(super) fn set_push_refs(&mut self, lists: Vec<Result<PushRefs, String>>) {
        self.loading = false;
        self.push = Some(PushPicker {
            lists,
            remote: String::new(),
            source: String::new(),
        });
        self.update_push_items();
    }

    fn update_push_items(&mut self) {
        let Some(push) = &self.push else { return };
        let first = push.remote.is_empty();
        let last = !push.source.is_empty();
        self.title = if first {
            "推送 1/3 · 选择远端"
        } else if last {
            "推送 3/3 · 目标分支"
        } else {
            "推送 2/3 · 本地分支"
        }
        .into();
        let mut counts = HashMap::new();
        let mut names = Vec::new();
        let mut add = |name: &str, n| {
            let count = counts.entry(name.to_owned()).or_insert_with(|| {
                names.push(name.to_owned());
                0usize
            });
            *count += n;
        };
        if last {
            add(&push.source, 0);
        }
        let prefix = format!("{}/", push.remote);
        let mut eligible = 0;
        for list in &push.lists {
            if push.check(list).is_some() {
                continue;
            }
            let Ok(refs) = list else { continue };
            eligible += 1;
            if last {
                for name in refs.tracking.iter().filter_map(|s| s.strip_prefix(&prefix)) {
                    if crate::actions::validate_branch_name(name).is_none() {
                        add(name, 1);
                    }
                }
            } else {
                for name in if first { &refs.remotes } else { &refs.local } {
                    add(name, 1);
                }
            }
        }
        let total = self.targets.len();
        self.summary = if first {
            picker_target_summary(&self.targets)
        } else if last {
            format!(
                "{} → {} · {eligible}/{total} · 本地缓存",
                push.source, push.remote
            )
        } else {
            format!("远端 {} · 选择要推送的本地分支", push.remote)
        };
        if names.is_empty() {
            if let Some(e) = push.lists.iter().find_map(|r| r.as_ref().err()) {
                self.empty_text = e.trim().into();
            }
        }
        self.items = names
            .into_iter()
            .map(|name| {
                let n = counts[&name];
                let hint = if !last {
                    format!("{n}/{total} 可用")
                } else if name == push.source {
                    "同名推送".into()
                } else {
                    format!("{n}/{eligible} 已跟踪")
                };
                PickerItem {
                    value: name.clone(),
                    label: name,
                    active: false,
                    disabled: false,
                    reason: String::new(),
                    hint,
                }
            })
            .collect();
        self.selected = 0;
        self.scroll = 0;
        self.buttons.clear();
        let mut button = |id: &str, label: &str| {
            self.buttons.push(PickerButton {
                id: id.into(),
                label: label.into(),
                danger: id == "cancel",
            })
        };
        if first {
            button("refresh", "刷新 r");
        } else {
            button("back", "返回 ←");
        }
        if last {
            button("manual", "输入目标 i");
        }
        button("cancel", "取消 Esc");
    }
}

impl App {
    pub(super) fn push_back(&mut self) {
        let Some(p) = &mut self.picker else { return };
        let Some(push) = &mut p.push else { return };
        if push.source.is_empty() {
            push.remote.clear();
        } else {
            push.source.clear();
        }
        p.update_push_items();
        self.hover = None;
    }

    pub(super) fn choose_push(&mut self, value: String) {
        let Some(p) = &mut self.picker else { return };
        let Some(push) = &mut p.push else { return };
        self.hover = None;
        if push.remote.is_empty() {
            push.remote = value;
        } else if push.source.is_empty() {
            push.source = value;
        } else {
            let mapping = format!("{} {}:{}", push.remote, push.source, value);
            let checks = push.lists.iter().map(|list| push.check(list)).collect();
            let p = self.picker.take().unwrap();
            self.mode = if p.origin_batch {
                Mode::Batch
            } else {
                Mode::List
            };
            self.open_confirm(ActionId::Push, mapping, p.targets, true);
            self.confirm.as_mut().unwrap().prechecked = checks;
            return;
        }
        p.update_push_items();
    }

    pub(super) fn manual_push_target(&mut self) {
        let Some(push) = self
            .picker
            .as_ref()
            .and_then(|p| p.push.as_ref())
            .filter(|s| !s.source.is_empty())
        else {
            return;
        };
        let label = format!("目标分支 · {} → {}", push.source, push.remote);
        self.input = Some(InputState {
            purpose: InputPurpose::PushTarget(Box::new(self.picker.take().unwrap())),
            label,
            placeholder: "分支名，如 review/feature".into(),
            value: String::new(),
            cursor: 0,
            error: None,
            validate: None,
        });
        self.hover = None;
    }

    pub(super) fn submit_push_target(&mut self) {
        let value = self.input.as_ref().unwrap().value.trim().to_string();
        if let Some(err) = crate::actions::validate_branch_name(&value) {
            return self.set_input_error(&err);
        }
        if value.starts_with("refs/") {
            return self.set_input_error("请输入分支短名，不带 refs/heads/ 前缀");
        }
        self.cancel_input();
        self.choose_push(value);
    }
}
