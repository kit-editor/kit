//! Read-only workspace process inspector, except for an explicit, confirmed signal to
//! accurately identified processes. Poll only while its bottom tab is visible.
use super::*;
use super::bottom::{BottomTab, TabParts};
use crate::processes::{self, Group, GroupKey, GroupMode, Identity, Listener};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _};
use gpui_kit::component::tooltip::Tooltip;
use std::collections::HashSet;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;
use gpui_kit::component::input::Input;
use gpui_kit::component::link::Link;

pub(super) struct ProcessView {
    rows: Vec<Listener>,
    filter_input: Entity<InputState>,
    _filter_events: Subscription,
    filter: String,
    grouping: GroupMode,
    collapsed: HashSet<GroupKey>,
    scroll: ScrollHandle,
    selected: Option<Identity>,
    stopping: HashMap<Identity, Instant>,
    pending: bool,
    polling: Option<Task<()>>,
    loaded: bool,
    error: Option<String>,
    notice: Option<String>,
}

impl ProcessView {
    pub(super) fn new(grouping: GroupMode, window: &mut Window, cx: &mut Context<KitApp>) -> Self {
        // Development aid: show a particular listener immediately for visual checks.
        let initial = if crate::launch::dev_mode() { std::env::var("KIT_PROCESS_FILTER").unwrap_or_default() } else { String::new() };
        let filter_input = cx.new(|cx| InputState::new(window, cx).placeholder(t("Filter processes…")).default_value(initial.clone()));
        let events = cx.subscribe_in(&filter_input, window, |this: &mut KitApp, input, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.processes.filter = input.read(cx).value().trim().to_lowercase();
                this.processes.reselect();
                // A new search reveals the matching processes immediately.
                this.processes.collapsed.clear();
                this.processes.scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
        });
        Self {
            rows: Vec::new(), filter_input, _filter_events: events, filter: initial.trim().to_lowercase(),
            grouping, collapsed: HashSet::new(),
            scroll: ScrollHandle::new(), selected: None, stopping: HashMap::new(), pending: false,
            polling: None, loaded: false, error: None, notice: None,
        }
    }

    fn visible(&self, row: &Listener) -> bool {
        self.filter.is_empty() || [row.title(), row.repo_name(), row.name.clone(), row.checkout.label.clone(), row.port_label(),
            row.identity.pid.to_string(), row.agent.as_ref().and_then(|a| a.thread.as_ref()).map(|t| t.title.clone()).unwrap_or_default(),
            row.agent.as_ref().and_then(|a| a.t3.as_ref().or(a.codex.as_ref())).cloned().unwrap_or_default()]
            .iter().any(|text| text.to_lowercase().contains(&self.filter))
    }

    fn groups(&self) -> Vec<Group<'_>> {
        processes::group_rows(self.rows.iter().filter(|p| self.visible(p)), self.grouping)
    }

    fn can_stop_in_group(&self, row: &Listener) -> bool {
        row.confirmed && !self.stopping.contains_key(&row.identity)
    }

    fn apply_group_stop_results(&mut self, results: Vec<(Identity, Result<(), String>)>) {
        let mut requested = 0;
        let mut failed = 0;
        let mut first_error = None;
        for (id, result) in results {
            match result {
                Ok(()) => {
                    self.stopping.insert(id, Instant::now());
                    requested += 1;
                }
                Err(error) => {
                    failed += 1;
                    first_error.get_or_insert(error);
                }
            }
        }
        self.notice = Some(if let Some(error) = first_error {
            tf!("Stop requests sent: {n}; failed: {failed} — {error}", n = requested, failed = failed, error = error)
        } else {
            tf!("Stop requests sent: {n}", n = requested)
        });
    }

    fn set_grouping(&mut self, grouping: GroupMode) {
        self.grouping = grouping;
        self.reselect();
        // Expand the selected row's group when switching views.
        if let Some(row) = self.selected.and_then(|id| self.rows.iter().find(|p| p.identity == id)) {
            self.collapsed.remove(&grouping.key(row));
        }
        self.scroll.set_offset(point(px(0.), px(0.)));
        if let Some(id) = self.selected {
            let mut index = 0;
            for group in self.groups() {
                if group.key != GroupKey::Flat {
                    index += 1;
                    if self.collapsed.contains(&group.key) { continue; }
                }
                if let Some(i) = group.rows.iter().position(|p| p.identity == id) {
                    self.scroll.scroll_to_item(index + i);
                    break;
                }
                index += group.rows.len();
            }
        }
    }

    fn set_collapsed(&mut self, key: GroupKey, collapsed: bool) {
        if collapsed { self.collapsed.insert(key); } else { self.collapsed.remove(&key); }
    }

    fn reselect(&mut self) {
        if self.selected.is_none_or(|id| !self.rows.iter().any(|p| p.identity == id && self.visible(p))) {
            self.selected = self.groups().first().and_then(|g| g.rows.first()).map(|p| p.identity);
        }
    }

    fn apply(&mut self, scan: processes::Scan) -> bool {
        let changed = !self.loaded || self.error != scan.error || (scan.error.is_none() && self.rows != scan.listeners) || !self.stopping.is_empty();
        self.loaded = true;
        self.error = scan.error;
        if self.error.is_some() { return changed; } // retain the last snapshot, but disable stopping
        self.rows = scan.listeners;
        self.collapsed.retain(|key| self.rows.iter().any(|p| GroupMode::Repository.key(p) == *key || GroupMode::Thread.key(p) == *key));
        self.reselect();
        self.stopping.retain(|id, _| self.rows.iter().any(|p| p.identity == *id));
        changed
    }
}

fn group_mode_label(mode: GroupMode) -> &'static str {
    match mode { GroupMode::Flat => t("None"), GroupMode::Repository => t("Repository"), GroupMode::Thread => t("Thread") }
}

fn dot(color: Hsla) -> Div { div().size(px(7.)).rounded_full().bg(color).flex_none() }

fn field(label: &'static str, value: impl IntoElement, muted: Hsla) -> Div {
    h_flex().gap_2().min_w_0().items_start()
        .child(div().w(px(88.)).flex_none().text_xs().text_color(muted).child(label))
        .child(div().flex_1().min_w_0().text_xs().child(value))
}

impl KitApp {
    pub(super) fn update_process_polling(&mut self, cx: &mut Context<Self>) {
        if !self.bottom.showing(BottomTab::Processes) || self.settings_open {
            self.processes.polling = None;
            return;
        }
        if self.processes.polling.is_some() { return; }
        self.processes.polling = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok((project, previous)) = this.update(cx, |this, _| (this.project.clone(), this.processes.rows.clone())) else { break; };
                let found = cx.background_spawn(async move { processes::scan(&project, &previous) }).await;
                if this.update(cx, |this, cx| { if this.processes.apply(found) { cx.notify(); } }).is_err() { break; }
                cx.background_executor().timer(Duration::from_secs(5)).await;
            }
        }));
    }

    fn refresh_processes(&mut self, cx: &mut Context<Self>) {
        self.processes.polling = None;
        self.update_process_polling(cx);
        cx.notify();
    }

    fn confirm_stop_process(&mut self, row: Listener, force: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.processes.pending || self.processes.error.is_some() || !row.confirmed { return; }
        let title = if force { t("Force stop process?") } else { t("Stop process?") };
        let detail = tf!("Stop {repo} ({checkout}), PID {pid}, listening on {ports}? Dependent services may be affected.",
            repo = row.repo_name(), checkout = row.checkout.label, pid = row.identity.pid, ports = row.port_label());
        let action = if force { t("Force stop") } else { t("Stop process") };
        let answer = window.prompt(PromptLevel::Warning, title, Some(&detail), &[t("Cancel"), action], cx);
        let id = row.identity;
        self.processes.pending = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let approved = answer.await == Ok(1);
            let result = if approved {
                Some(cx.background_spawn(async move { processes::stop(&row, force) }).await)
            } else { None };
            _ = this.update(cx, |this, cx| {
                this.processes.pending = false;
                if let Some(result) = result {
                    match result {
                        Ok(()) => {
                            this.processes.stopping.insert(id, Instant::now());
                            this.processes.notice = Some(t("Stop requested").into());
                        }
                        Err(error) => { this.processes.notice = Some(tf!("Could not stop process: {error}", error = error)); }
                    }
                    this.refresh_processes(cx);
                }
                cx.notify();
            });
        }).detach();
    }

    fn confirm_stop_group(&mut self, key: &GroupKey, window: &mut Window, cx: &mut Context<Self>) {
        let view = &self.processes;
        if view.pending || view.error.is_some() || *key == GroupKey::Flat { return; }
        // Resolve the group from the latest scan, not the row index or title of the
        // menu trigger. The filter (but not collapse state) bounds the selection.
        let Some(group) = view.groups().into_iter().find(|g| &g.key == key) else { return; };
        let rows: Vec<_> = group.rows.iter().copied().filter(|row| view.can_stop_in_group(row)).cloned().collect();
        if rows.is_empty() { return; }
        let skipped = group.rows.len() - rows.len();
        let mut detail = tf!("Group: {group}\nShown processes to stop: {n}\nDependent services may be affected.", n = rows.len(), group = group.title);
        if skipped > 0 {
            detail.push('\n');
            detail.push_str(&tf!("Unconfirmed or already stopping processes skipped: {n}.", n = skipped));
        }
        let answer = window.prompt(PromptLevel::Warning, t("Stop group processes?"), Some(&detail), &[t("Cancel"), t("Stop processes")], cx);
        self.processes.pending = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            // Freeze the confirmed selection. New arrivals must not be stopped, and
            // each identity is independently revalidated by the regular stop path.
            let results = if answer.await == Ok(1) {
                Some(cx.background_spawn(async move { processes::stop_group(&rows) }).await)
            } else { None };
            _ = this.update(cx, |this, cx| {
                this.processes.pending = false;
                if let Some(results) = results {
                    this.processes.apply_group_stop_results(results);
                    this.refresh_processes(cx);
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn process_parts(&self, cx: &mut Context<Self>) -> TabParts {
        let view = &self.processes;
        let theme = cx.theme();
        let (muted, border, success, warning) = (theme.muted_foreground, theme.border, theme.success, theme.warning);
        let refresh = Button::new("process-refresh").ghost().xsmall().icon(Icon::new(Lucide::RefreshCw))
            .tooltip(t("Refresh")).on_click(cx.listener(|this, _, _, cx| this.refresh_processes(cx)));
        let visible = view.rows.iter().filter(|row| view.visible(row)).count();
        let info = if view.filter.is_empty() { tf!("{n} processes", n = view.rows.len()) } else { tf!("{n} of {total} processes", n = visible, total = view.rows.len()) };
        let selected = view.selected.and_then(|id| view.rows.iter().find(|p| p.identity == id));
        let confirmed = view.rows.iter().filter(|p| p.confirmed).count();
        let possible = view.rows.len() - confirmed;
        let mut list = v_flex().id("process-list").h_full().w(relative(0.40)).min_w(px(130.)).flex_none()
            .border_r_1().border_color(border).overflow_y_scroll().track_scroll(&view.scroll).p_1();
        for (index, group) in view.groups().iter().enumerate() {
            let grouped = group.key != GroupKey::Flat;
            if grouped {
                list = list.child(self.process_group_header(group, index, cx));
                if view.collapsed.contains(&group.key) { continue; }
            }
            for row in &group.rows {
                list = list.child(self.process_row(row, grouped, cx));
            }
        }
        let grouping = view.grouping;
        let owner = cx.entity().downgrade();
        let group_picker = Button::new("process-grouping").ghost().xsmall()
            .label(tf!("Group by: {mode}", mode = group_mode_label(grouping)))
            .icon(IconName::ChevronDown)
            .tooltip(t("Group processes"))
            .dropdown_menu(move |mut menu, _, _| {
                for mode in [GroupMode::Flat, GroupMode::Repository, GroupMode::Thread] {
                    let owner = owner.clone();
                    menu = menu.item(PopupMenuItem::new(group_mode_label(mode)).checked(mode == grouping).on_click(move |_, window, cx| {
                        _ = owner.update(cx, |this, cx| {
                            this.update_settings(window, cx, |settings| settings.process_grouping = mode);
                            this.processes.set_grouping(mode);
                            cx.notify();
                        });
                    }));
                }
                menu
            });
        let headline = h_flex().px_3().h(px(28.)).flex_none().gap_2().border_b_1().border_color(border)
            .child(div().flex_1())
            .child(group_picker)
            .child(div().w(px(180.)).child(Input::new(&view.filter_input).xsmall()))
            .child(h_flex().gap_1().flex_none().child(dot(success))
                .child(div().text_xs().text_color(success).child(t("Live"))));
        let body = if let Some(row) = selected {
            let detail = self.process_detail(row, cx);
            h_flex().flex_1().min_h_0().items_start().child(list).child(detail).into_any_element()
        } else {
            let hint = if let Some(err) = &view.error { tf!("Could not detect processes: {error}", error = err) }
                else if !view.loaded { t("Detecting workspace processes…").to_string() }
                else if !view.filter.is_empty() { t("No matching processes.").to_string() }
                else { t("No listening processes found in this workspace.").to_string() };
            v_flex().flex_1().min_h_0().items_center().justify_center().text_sm().text_color(muted)
                .child(hint).into_any_element()
        };
        let footer = h_flex().h(px(25.)).flex_none().px_3().gap_2().border_t_1().border_color(border).text_xs()
            .child(dot(success)).child(div().text_color(success).child(tf!("{n} confirmed", n = confirmed)))
            .when(possible > 0, |d| d.child(dot(warning)).child(div().text_color(warning).child(tf!("{n} possible", n = possible))))
            .child(div().flex_1())
            .children(view.error.as_ref().map(|e| div().text_color(warning).truncate().child(tf!("Could not detect processes: {error}", error = e))))
            .children(view.notice.as_ref().map(|n| div().text_color(muted).truncate().child(n.clone())));
        TabParts { info: Some(div().child(info).into_any_element()), actions: Some(refresh.into_any_element()),
            body: v_flex().flex_1().min_h_0().child(headline).child(body).child(footer).into_any_element() }
    }

    fn process_group_header(&self, group: &Group<'_>, index: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let view = &self.processes;
        let key = group.key.clone();
        let collapsed = view.collapsed.contains(&key);
        let icon = match group.key {
            GroupKey::Repository(_) => Lucide::FolderGit2,
            _ => Lucide::Bot,
        };
        let title = group.title.clone();
        let key_click = key.clone();
        let key_key = key.clone();
        let toggle = h_flex().id(("process-group", index)).role(Role::Button).aria_label(title.clone()).aria_expanded(!collapsed)
            .tab_index(0).focus_visible(|s| s.bg(theme.list_hover)).flex_1().min_w_0().gap_1().cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.processes.set_collapsed(key_click.clone(), !collapsed);
                cx.notify();
            }))
            .on_key_down(cx.listener(move |this, evt: &KeyDownEvent, _, cx| {
                let close = match evt.keystroke.key.as_str() { "space" | "enter" => !collapsed, "left" => true, "right" => false, _ => return };
                this.processes.set_collapsed(key_key.clone(), close);
                cx.stop_propagation();
                cx.notify();
            }))
            .child(Icon::new(if collapsed { IconName::ChevronRight } else { IconName::ChevronDown }).size(px(12.)))
            .child(Icon::new(icon).size(px(13.)))
            .child(div().flex_1().min_w_0().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(title))
            .child(div().text_xs().flex_none().child(format!("({})", group.rows.len()))).test_support();
        let link = group.link.clone();
        let memory = group.memory_label();
        let stoppable = group.rows.iter().filter(|row| view.can_stop_in_group(row)).count();
        let disabled = view.pending || view.error.is_some() || stoppable == 0;
        let stop_label = if stoppable > 0 && stoppable < group.rows.len() {
            if stoppable == 1 { t("Stop process…").into() } else { tf!("Stop {n} processes…", n = stoppable) }
        } else { t("Stop all processes…").into() };
        let owner = cx.entity().downgrade();
        // Keep an open menu attached to the same group if live polling reorders it.
        h_flex().id(SharedString::from(format!("process-group-header:{key:?}"))).w_full().flex_none().gap_1p5().px_2().py(px(3.)).rounded(px(4.))
            .bg(theme.secondary).text_color(theme.muted_foreground)
            .child(toggle)
            .children(link.map(|url| Button::new(("process-group-link", index)).ghost().xsmall().icon(Icon::new(Lucide::ExternalLink).size(px(12.)))
                .tooltip(t("Open thread")).on_click(move |_, _, cx| cx.open_url(&url))))
            .child(div().id(("process-group-memory", index)).text_xs().flex_none().child(memory)
                .tooltip(|window, cx| Tooltip::new(t("Combined process memory")).build(window, cx)))
            .context_menu(move |menu, _, _| {
                let owner = owner.clone();
                let key = key.clone();
                menu.item(PopupMenuItem::new(stop_label.clone()).icon(Icon::new(Lucide::Square)).danger().disabled(disabled)
                    .on_click(move |_, window, cx| {
                        _ = owner.update(cx, |this, cx| this.confirm_stop_group(&key, window, cx));
                    }))
            })
    }

    fn process_row(&self, row: &Listener, grouped: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let (muted, link, success, warning) = (theme.muted_foreground, theme.link, theme.success, theme.warning);
        let view = &self.processes;
        let id = row.identity;
        let is_selected = Some(id) == view.selected;
        let title = row.title();
        let branch = row.checkout.label.clone();
        let subtitle = if view.grouping == GroupMode::Repository || row.service.is_none() { row.name.clone() } else { row.repo_name() };
        h_flex().id(("process-row", id.pid as usize)).w_full().flex_none().gap_1p5().px_2().when(grouped, |d| d.pl_4()).py(px(4.))
            .rounded(px(4.)).cursor_pointer().text_sm().hover(|s| s.bg(theme.list_hover))
            .when(is_selected, |d| d.bg(theme.secondary_active).font_weight(FontWeight::MEDIUM))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.processes.selected = Some(id);
                this.processes.notice = None;
                cx.notify();
            }))
            .child(v_flex().flex_1().min_w_0()
                .child(h_flex().gap_1p5().min_w_0()
                    .child(dot(if view.stopping.contains_key(&id) || !row.confirmed { warning } else { success })
                        .id(("process-status-dot", id.pid as usize)).test_support())
                    .child(h_flex().gap_1().min_w_0()
                        .child(div().id(("process-title", id.pid as usize)).min_w_0().truncate().test_support().child(title))
                        .children(row.agent.as_ref().map(|a| Icon::new(Lucide::Bot).size(px(12.)).text_color(if a.exact { link } else { warning })))))
                .child(h_flex().gap_1p5().min_w_0()
                    .child(div().w(px(7.)).flex_none())
                    .child(div().id(("process-subtitle", id.pid as usize)).min_w_0().text_xs().text_color(muted).truncate().test_support().child(format!("{subtitle} · {branch}")))))
            .child(v_flex().flex_none().items_end().max_w(px(150.))
                .child(div().text_xs().text_color(link).truncate().child(row.port_label()))
                .child(div().id(("process-memory", id.pid as usize)).text_xs().text_color(muted)
                    .child(row.memory_label()).tooltip(|window, cx| Tooltip::new(t("Physical memory footprint")).build(window, cx)).test_support()))
    }

    fn process_detail(&self, row: &Listener, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, link, success, warning) = (theme.muted_foreground, theme.link, theme.success, theme.warning);
        let stopping = self.processes.stopping.get(&row.identity);
        let force = stopping.is_some_and(|at| at.elapsed() >= Duration::from_secs(5));
        let pending = self.processes.pending;
        let badge = if stopping.is_some() { t("Stop requested") } else if row.confirmed { t("Confirmed") } else { t("Possible match") };
        let selected = row.clone();
        let mut details = v_flex().id("process-details").flex_1().min_w_0().min_h_0().overflow_y_scroll()
            .px_3().py_1().gap_1()
            .child(h_flex().gap_1p5().child(Icon::new(Lucide::Server).size(px(14.)))
                .child(div().flex_1().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(row.title()))
                .child(div().flex_none().text_xs().text_color(if row.confirmed && stopping.is_none() { success } else { warning }).child(badge)))
            .child(field(t("Address"), v_flex().gap_0p5().children(row.ports.iter().enumerate().map(|(ix, endpoint)| {
                let url = endpoint.url();
                h_flex().id(("process-address", ix)).gap_1().text_color(link).cursor_pointer()
                    .on_click(move |_, _, cx| cx.open_url(&url))
                    .child(endpoint.address()).child(Icon::new(Lucide::ExternalLink).size(px(11.)))
            })), muted))
            .child(field(t("Process"), div().child(format!("{} · PID {}", row.name, row.identity.pid)), muted))
            .child(field(t("Memory"), div().id("process-detail-memory").child(row.memory_label())
                .tooltip(|window, cx| Tooltip::new(t("Physical memory footprint")).build(window, cx)), muted));
        if let Some(agent) = &row.agent {
            let name = if agent.t3.is_some() && agent.codex.is_some() { "T3 Code · Codex" } else if agent.t3.is_some() { "T3 Code" } else { "Codex" };
            details = details.child(field(t("Started by"), h_flex().gap_1().text_color(if agent.exact { theme.foreground } else { warning })
                .child(Icon::new(Lucide::Bot).size(px(12.))).child(name)
                .when(!agent.exact, |d| d.child(t("(possible)"))), muted));
            if let Some(thread) = &agent.thread {
                let title = thread.title.clone();
                let link_row = if let Some(url) = &thread.link {
                    let url = url.clone();
                    Link::new("process-agent-link").href(url).child(h_flex().gap_1()
                        .child(div().min_w_0().truncate().child(title))
                        .child(Icon::new(Lucide::ExternalLink).size(px(12.)))).into_any_element()
                } else { div().truncate().child(title).into_any_element() };
                details = details.child(field(t("Thread"), v_flex().child(link_row)
                    .child(div().text_xs().text_color(muted).child(thread.status.clone())), muted));
            } else if let Some(id) = agent.t3.as_ref().or(agent.codex.as_ref()) {
                let id = id.clone();
                let thread_id = if let Some(url) = agent.codex_link() {
                    Link::new("process-codex-link").href(url).child(h_flex().gap_1()
                        .child(div().truncate().child(id.clone()))
                        .child(Icon::new(Lucide::ExternalLink).size(px(12.)))).into_any_element()
                } else { div().truncate().text_color(muted).child(id.clone()).into_any_element() };
                details = details.child(field(t("Thread"), h_flex().gap_1().child(thread_id)
                    .child(Button::new("process-copy-thread").ghost().xsmall().icon(Icon::new(Lucide::Copy)).tooltip(t("Copy thread ID"))
                        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(id.clone())))), muted));
            }
        } else {
            details = details.child(field(t("Started by"), div().text_color(muted).child(t("Unknown")), muted));
        }
        details = details
            .child(field(t("Repository"), div().truncate().child(row.repo_name()), muted))
            .child(field(t("Checkout"), h_flex().gap_1().child(Icon::new(Lucide::GitBranch).size(px(12.))).child(div().truncate().child(row.checkout.label.clone())), muted))
            .child(field(t("Matched by"), div().child(if row.confirmed { t("Working directory") } else { t("Parent working directory") }), muted))
            .child(field(t("Directory"), div().truncate().child(row.cwd.to_string_lossy().into_owned()), muted));
        let first = row.ports.first().map(|e| e.url());
        let mut actions = h_flex().gap_1().px_3().py_1().flex_none().flex_wrap();
        if let Some(url) = first {
            let copy = url.clone();
            actions = actions
                .child(Button::new("process-open-url").outline().xsmall().icon(Icon::new(Lucide::ExternalLink)).label(t("Open in browser")).on_click(move |_, _, cx| cx.open_url(&url)))
                .child(Button::new("process-copy-url").outline().xsmall().icon(Icon::new(Lucide::Copy)).label(t("Copy URL")).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))));
        }
        // A force stop is never automatic: show it only if a graceful request did not
        // remove the same listener after another refresh. Both actions require confirmation.
        actions = actions.child(div().flex_1()).child(Button::new("process-stop").danger().outline().xsmall().icon(Icon::new(Lucide::Square))
            .label(if force { t("Force stop…") } else if stopping.is_some() { t("Stopping…") } else { t("Stop process…") })
            .disabled(pending || self.processes.error.is_some() || !row.confirmed || (stopping.is_some() && !force))
            .on_click(cx.listener(move |this, _, window, cx| this.confirm_stop_process(selected.clone(), force, window, cx))));
        v_flex().flex_1().h_full().min_w_0().min_h_0().child(details).child(actions).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{BottomTab, GroupMode, Identity, KitApp, Listener};
    use crate::{processes::{Agent, Checkout, Endpoint, Scan}, project::Project};
    use gpui_kit::{AppContext, TestAppContext, WindowBounds, WindowOptions, px, size, test::TestWindowExt};

    #[gpui_kit::test]
    fn grouped_process_panel_renders_and_toggles_repository_and_thread_groups(cx: &mut TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let project = Project::folder(root.clone());
        let row = |pid: i32, repo: &str, port: u16, memory_bytes: u64| {
            let path = root.join(repo);
            Listener {
                identity: Identity { pid, seconds: 1, micros: 0 }, name: "java".into(), service: None,
                memory_bytes: Some(memory_bytes), cwd: path.clone(),
                checkout: Checkout { repo: path.clone(), path, label: "main".into() },
                confirmed: true, ports: vec![Endpoint { host: "*".into(), port }],
                agent: Some(Agent { t3: Some("11111111-2222-3333-4444-555555555555".into()),
                    codex: None, exact: true, thread: Some(crate::t3::ThreadDetails {
                        title: "Shared agent thread".into(), status: "running".into(), link: Some("https://t3.example/thread".into()),
                    }) }),
            }
        };
        let rows = vec![row(100, "api", 8080, 500_000_000), row(101, "vue", 5173, 300_000_000)];
        let (window, view) = cx.update(|cx| {
            gpui_kit::init(cx);
            crate::themes::Catalog::reload(cx);
            crate::bind_keys(cx);
            cx.set_global(crate::Projects::default());
            gpui_kit::open_window(WindowOptions { window_bounds: Some(WindowBounds::centered(None, size(px(1200.), px(800.)), cx)), ..Default::default() }, cx,
                |window, cx| cx.new(|cx| KitApp::new(project, window, cx))).unwrap()
        });
        cx.run_until_parked();
        let stop_menu = |cx: &mut TestAppContext, index: usize, label: &str, disabled: bool| {
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                window.right_click(("process-group", index), cx);
            }).unwrap();
            cx.run_until_parked();
            cx.update_window(window, |_, window, cx| {
                window.render_frame(cx);
                let mut menu = window.within("popup-menu");
                assert_eq!(menu.find(0usize).label(), Some(label));
                assert_eq!(menu.find(0usize).disabled().unwrap_or(false), disabled);
                if !disabled { menu.click(0usize, cx); }
            }).unwrap();
        };
        cx.update_window(window, |_, window, cx| {
            view.update(cx, |app, cx| {
                // Open the panel with a fixture snapshot, not a real process scan or T3 call.
                app.bottom.show(BottomTab::Processes);
                app.processes.apply(Scan { listeners: rows, error: None });
                app.processes.set_grouping(GroupMode::Repository);
                cx.notify();
            });
            window.render_frame(cx);
            assert_eq!(window.find(("process-group", 0usize)).label(), Some("api"));
            assert_eq!(window.find(("process-group", 1usize)).label(), Some("vue"));
            assert!(window.try_find(("process-memory", 100usize)).is_some());
            let dot = window.find(("process-status-dot", 100usize)).bounds();
            let title = window.find(("process-title", 100usize)).bounds();
            let subtitle = window.find(("process-subtitle", 100usize)).bounds();
            assert!((dot.center().y - title.center().y).abs() <= px(1.));
            assert_eq!(title.left(), subtitle.left());

            window.click(("process-group", 0usize), cx);
            window.render_frame(cx);
            assert!(window.try_find(("process-memory", 100usize)).is_none());
            assert!(window.try_find(("process-memory", 101usize)).is_some());
        }).unwrap();

        // The right-click action also works on a collapsed group, and targets only
        // that repository rather than all workspace listeners.
        stop_menu(cx, 0usize, crate::t("Stop all processes…"), false);
        assert!(cx.pending_prompt().unwrap().1.contains("Group: api\nShown processes to stop: 1"));
        cx.simulate_prompt_answer(crate::t("Cancel"));
        cx.run_until_parked();

        cx.update_window(window, |_, window, cx| {
            view.update(cx, |app, cx| {
                assert!(!app.processes.pending);
                assert!(app.processes.stopping.is_empty());
                app.processes.set_grouping(GroupMode::Thread);
                assert_eq!(app.processes.groups()[0].memory_label(), "800.0 MB");
                cx.notify();
            });
            window.render_frame(cx);
            assert_eq!(window.find(("process-group", 0usize)).label(), Some("Shared agent thread"));
            assert!(window.try_find(("process-group", 1usize)).is_none());
            assert!(window.try_find(("process-group-link", 0usize)).is_some());
            assert!(window.try_find(("process-memory", 100usize)).is_some());
            assert!(window.try_find(("process-memory", 101usize)).is_some());
        }).unwrap();

        // Thread grouping spans repositories; one confirmation covers both.
        stop_menu(cx, 0usize, crate::t("Stop all processes…"), false);
        assert!(cx.pending_prompt().unwrap().1.contains("Group: Shared agent thread\nShown processes to stop: 2"));
        cx.simulate_prompt_answer(crate::t("Cancel"));
        cx.run_until_parked();

        // A search bounds the action to the displayed processes, even though the
        // remaining listener is in the same thread.
        cx.update_window(window, |_, _, cx| {
            view.update(cx, |app, cx| {
                app.processes.filter = "8080".into();
                app.processes.reselect();
                cx.notify();
            });
        }).unwrap();
        stop_menu(cx, 0usize, crate::t("Stop all processes…"), false);
        assert!(cx.pending_prompt().unwrap().1.contains("Group: Shared agent thread\nShown processes to stop: 1"));
        cx.simulate_prompt_answer(crate::t("Cancel"));
        cx.run_until_parked();

        // Possible matches are excluded and explicitly identified in confirmation.
        cx.update_window(window, |_, _, cx| {
            view.update(cx, |app, cx| {
                app.processes.filter.clear();
                app.processes.rows[1].confirmed = false;
                cx.notify();
            });
        }).unwrap();
        stop_menu(cx, 0usize, crate::t("Stop process…"), false);
        let detail = cx.pending_prompt().unwrap().1;
        assert!(detail.contains("Group: Shared agent thread\nShown processes to stop: 1"));
        assert!(detail.contains("Unconfirmed or already stopping processes skipped: 1"));
        cx.simulate_prompt_answer(crate::t("Cancel"));
        cx.run_until_parked();

        cx.update_window(window, |_, _, cx| {
            view.update(cx, |app, cx| {
                let id = app.processes.rows[0].identity;
                let other = app.processes.rows[1].identity;
                app.processes.apply_group_stop_results(vec![(id, Ok(())), (other, Err("stale".into()))]);
                assert!(app.processes.stopping.contains_key(&id));
                assert!(!app.processes.stopping.contains_key(&other));
                assert_eq!(app.processes.notice.as_deref(), Some("Stop requests sent: 1; failed: 1 — stale"));
                cx.notify();
            });
        }).unwrap();
        stop_menu(cx, 0usize, crate::t("Stop all processes…"), true);
        assert!(!cx.has_pending_prompt());
    }
}
