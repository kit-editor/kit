//! Settings › Version control: what counts as test code, and the groups that split the list
//! of changes. Every field saves when it loses focus, once all fields are valid.

use super::*;
use crate::change_groups::{ChangeGroup, GitSettings, Rule, parse_lines, parse_pattern};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, Textarea, TextareaState};

pub(super) struct GitForm {
    tests: Entity<TextareaState>,
    tests_error: Option<String>,
    groups: Vec<GroupForm>,
    _events: Vec<Subscription>,
}

struct GroupForm {
    name: Entity<InputState>,
    rules: Entity<TextareaState>,
    error: Option<String>,
}

impl KitApp {
    pub(super) fn load_git_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let git = self.settings.git.clone();
        let mut events = Vec::new();
        let tests = self.git_form_field(git.test_patterns.join("\n"), "**/src/test/**", &mut events, window, cx);
        let groups = git
            .groups
            .iter()
            .map(|g| self.group_form(g, &mut events, window, cx))
            .collect();
        self.git_form = Some(GitForm { tests, tests_error: None, groups, _events: events });
        cx.notify();
    }

    fn group_form(&mut self, group: &ChangeGroup, events: &mut Vec<Subscription>, window: &mut Window, cx: &mut Context<Self>) -> GroupForm {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder(t("Name, e.g. Controllers")).default_value(group.name.clone()));
        events.push(cx.subscribe_in(&name, window, |this: &mut Self, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                this.save_git_form(window, cx);
            }
        }));
        let rules = group.rules.iter().map(Rule::line).collect::<Vec<_>>().join("\n");
        let rules = self.git_form_field(rules, "*Controller.kt", events, window, cx);
        GroupForm { name, rules, error: None }
    }

    fn git_form_field(&mut self, text: String, placeholder: &'static str, events: &mut Vec<Subscription>, window: &mut Window, cx: &mut Context<Self>) -> Entity<TextareaState> {
        let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 16).placeholder(placeholder).default_value(text));
        events.push(cx.subscribe_in(&input, window, |this: &mut Self, _, event: &InputEvent, window, cx| {
            if matches!(event, InputEvent::Blur) {
                this.save_git_form(window, cx);
            }
        }));
        input
    }

    /// Read every field; save when all of them parse, else show what is wrong.
    fn save_git_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &mut self.git_form else { return };
        let tests = parse_lines(&form.tests.read(cx).value(), parse_pattern);
        form.tests_error = tests.as_ref().err().cloned();
        let mut groups = Vec::new();
        let mut valid = tests.is_ok();
        for g in &mut form.groups {
            let name = g.name.read(cx).value().trim().to_string();
            let text = g.rules.read(cx).value().to_string();
            g.error = None;
            if name.is_empty() && text.trim().is_empty() {
                continue;
            }
            match parse_lines(&text, Rule::parse) {
                Err(e) => g.error = Some(e),
                Ok(_) if name.is_empty() => g.error = Some(t("Give the group a name").into()),
                Ok(rules) => groups.push(ChangeGroup { name, rules }),
            }
            valid &= g.error.is_none();
        }
        cx.notify();
        let Ok(test_patterns) = tests else { return };
        let git = GitSettings { test_patterns, groups };
        if valid && git != self.settings.git {
            self.update_settings(window, cx, |s| s.git = git);
        }
    }

    fn edit_git_groups(&mut self, window: &mut Window, cx: &mut Context<Self>, f: impl FnOnce(&mut Vec<GroupForm>)) {
        let Some(form) = &mut self.git_form else { return };
        f(&mut form.groups);
        self.save_git_form(window, cx);
    }

    fn add_git_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut events = Vec::new();
        let group = self.group_form(&ChangeGroup::default(), &mut events, window, cx);
        let focus = group.name.read(cx).focus_handle(cx);
        if let Some(form) = &mut self.git_form {
            form.groups.push(group);
            form._events.extend(events);
        }
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(super) fn render_git_settings(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, danger, border) = (theme.muted_foreground, theme.danger, theme.border);
        let heading = |title: &'static str| div().pt_6().pb_1().text_sm().font_weight(FontWeight::MEDIUM).child(title);
        let note = |text: &'static str| div().pb_3().text_sm().text_color(muted).child(text);
        let error = |e: &Option<String>| e.clone().map(|e| div().text_xs().text_color(danger).child(e));
        let mut page = v_flex().child(Self::page_header(t("Version control"), t("How the list of changes is grouped"), cx));
        let Some(form) = &self.git_form else { return page };
        page = page
            .child(heading(t("Test code")))
            .child(note(t("What matches here is hidden in the list behind the test button. One pattern per line.")))
            .child(v_flex().gap_1().child(Textarea::new(&form.tests)).children(error(&form.tests_error)))
            .child(heading(t("Groups")))
            .child(note(t(
                "A file goes to the first group with a rule that matches; the rest to Other. One rule per line. A pattern without / matches the file name (*Controller.kt), one with / the path in the repo (knowledge-base/graphql/schema.graphql, **/db/migration/**). With \"contains\" the file's text must match a regex as well: **/*.kt contains @GraphType.",
            )));
        let last = form.groups.len().saturating_sub(1);
        for (i, g) in form.groups.iter().enumerate() {
            let controls = h_flex()
                .gap_1()
                .child(div().flex_1().child(Input::new(&g.name).small()))
                .child(
                    Button::new(("git-group-up", i))
                        .ghost()
                        .small()
                        .icon(Icon::new(Lucide::ArrowUp))
                        .tooltip(t("Higher: takes precedence"))
                        .disabled(i == 0)
                        .on_click(cx.listener(move |this, _, window, cx| this.edit_git_groups(window, cx, |g| g.swap(i, i - 1)))),
                )
                .child(
                    Button::new(("git-group-down", i))
                        .ghost()
                        .small()
                        .icon(Icon::new(Lucide::ArrowDown))
                        .tooltip(t("Lower"))
                        .disabled(i == last)
                        .on_click(cx.listener(move |this, _, window, cx| this.edit_git_groups(window, cx, |g| g.swap(i, i + 1)))),
                )
                .child(
                    Button::new(("git-group-remove", i))
                        .ghost()
                        .small()
                        .icon(Icon::new(Lucide::Trash))
                        .tooltip(t("Delete group"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.edit_git_groups(window, cx, |g| _ = g.remove(i))
                        })),
                );
            page = page.child(
                v_flex()
                    .mb_3()
                    .p_3()
                    .gap_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(border)
                    .child(controls)
                    .child(Textarea::new(&g.rules))
                    .children(error(&g.error)),
            );
        }
        page.child(
            h_flex().child(
                Button::new("git-group-add")
                    .small()
                    .outline()
                    .icon(Icon::new(Lucide::Plus))
                    .label(t("Add group"))
                    .on_click(cx.listener(|this, _, window, cx| this.add_git_group(window, cx))),
            ),
        )
    }
}
