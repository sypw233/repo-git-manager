use super::*;
use crate::config::RuleTemplate;
use crate::text::truncate;

// 当前编辑的值由 InputState 管理，切换焦点时与另一输入框交换。
#[derive(Debug, Clone)]
pub enum RuleInput {
    Manual { other: String, keep_focused: bool },
    Template(usize),
}

impl RuleInput {
    pub fn resolve(&self, value: &str, templates: &[RuleTemplate]) -> Result<RepoRule, String> {
        match self {
            Self::Manual {
                other,
                keep_focused: false,
            } => RepoRule::new(value, other),
            Self::Manual {
                other,
                keep_focused: true,
            } => RepoRule::new(other, value),
            Self::Template(index) => RepoRule::from_template(&templates[*index], value),
        }
    }
}

impl App {
    pub(super) fn rule_button_label(&self) -> String {
        let Some(rule) = &self.opts.rule else {
            return "仓库规则 p".into();
        };
        let label = match &rule.template {
            Some((name, value)) => format!("{name}={value}"),
            None => rule.keep.pattern(),
        };
        format!("仓库规则 {} p", truncate(&label, 16))
    }

    pub(super) fn open_rule_input(&mut self) {
        let templates = &self.config.repo_rules;
        let index = match &self.opts.rule {
            Some(rule) => rule
                .template
                .as_ref()
                .and_then(|(name, _)| templates.iter().position(|t| t.name == *name)),
            None => (!templates.is_empty()).then_some(0),
        };
        self.edit_rule(index);
    }

    fn edit_rule(&mut self, index: Option<usize>) {
        let active = self.opts.rule.as_ref();
        let (editor, value) = match index {
            Some(index) => {
                let value = active
                    .and_then(|r| r.template.as_ref())
                    .filter(|(name, _)| *name == self.config.repo_rules[index].name)
                    .map(|(_, value)| value.clone())
                    .unwrap_or_default();
                (RuleInput::Template(index), value)
            }
            None => {
                let pattern = active.map(|r| r.pattern.pattern()).unwrap_or_default();
                let keep = active.map(|r| r.keep.pattern()).unwrap_or_default();
                (
                    RuleInput::Manual {
                        other: keep,
                        keep_focused: false,
                    },
                    pattern,
                )
            }
        };
        self.input = Some(InputState {
            purpose: InputPurpose::RepoRule(editor),
            label: "仓库匹配规则".into(),
            placeholder: String::new(),
            cursor: value.chars().count(),
            value,
            error: None,
            validate: None,
        });
        self.toast = None;
        self.hover = None;
    }

    pub(super) fn next_rule_template(&mut self) {
        if self.config.repo_rules.is_empty() {
            return;
        }
        let next = match self.input.as_ref().map(|i| &i.purpose) {
            Some(InputPurpose::RepoRule(RuleInput::Template(i))) => i + 1,
            Some(InputPurpose::RepoRule(_)) => 0,
            _ => return,
        };
        self.edit_rule((next < self.config.repo_rules.len()).then_some(next));
    }

    pub(super) fn focus_rule_field(&mut self, focus_keep: bool) {
        let Some(input) = &mut self.input else { return };
        let InputPurpose::RepoRule(RuleInput::Manual {
            other,
            keep_focused,
        }) = &mut input.purpose
        else {
            return;
        };
        if *keep_focused == focus_keep {
            return;
        }
        std::mem::swap(&mut input.value, other);
        *keep_focused = focus_keep;
        input.cursor = input.value.chars().count();
        input.error = None;
    }

    pub(super) fn apply_rule(&mut self, rule: Option<RepoRule>) {
        self.input = None;
        if self.opts.rule == rule {
            self.set_status("仓库规则未变", theme::MUTED);
            return;
        }
        self.opts.rule = rule.clone();
        self.store.opts.rule = rule;
        self.start_load(true);
    }
}
