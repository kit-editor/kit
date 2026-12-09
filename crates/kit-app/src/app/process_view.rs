//! Read-only workspace process inspector, except for an explicit, confirmed signal to
//! one accurately identified process. Poll only while its bottom tab is visible.
use super::*;
use super::bottom::{BottomTab, TabParts};
use crate::processes::{self, Identity, Listener};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::Icon;
use gpui_kit::component::input::Input;
use gpui_kit::component::link::Link;

pub(super) struct ProcessView {
    rows: Vec<Listener>,
    filter_input: Entity<InputState>,
    _filter_events: Subscription,
    filter: String,
    scroll: ScrollHandle,
    selected: Option<Identity>,
    stopping: HashMap<Identity, Instant>,
    pending: Option<Identity>,
    polling: Option<Task<()>>,
    loaded: bool,
    error: Option<String>,
    notice: Option<String>,
}

impl ProcessView {
    pub(super) fn new(window: &mut Window, cx: &mut Context<KitApp>) -> Self {
        // Development aid: show a particular listener immediately for visual checks.
        let initial = if crate::launch::dev_mode() { std::env::var("KIT_PROCESS_FILTER").unwrap_or_default() } else { String::new() };
        let filter_input = cx.new(|cx| InputState::new(window, cx).placeholder(t("Filter processes…")).default_value(initial.clone()));
        let events = cx.subscribe_in(&filter_input, window, |this: &mut KitApp, input, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.processes.filter = input.read(cx).value().trim().to_lowercase();
                this.processes.reselect();
                this.processes.scroll.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
        });
        Self {
            rows: Vec::new(), filter_input, _filter_events: events, filter: initial.trim().to_lowercase(),
            scroll: ScrollHandle::new(), selected: None, stopping: HashMap::new(), pending: None,
            polling: None, loaded: false, error: None, notice: None,
        }
    }

    fn visible(&self, row: &Listener) -> bool {
        self.filter.is_empty() || [row.title(), row.repo_name(), row.name.clone(), row.checkout.label.clone(), row.port_label(),
            row.identity.pid.to_string(), row.agent.as_ref().and_then(|a| a.thread.as_ref()).map(|t| t.title.clone()).unwrap_or_default()]
            .iter().any(|text| text.to_lowercase().contains(&self.filter))
    }

    fn reselect(&mut self) {
        if self.selected.is_none_or(|id| !self.rows.iter().any(|p| p.identity == id && self.visible(p))) {
            self.selected = self.rows.iter().find(|p| self.visible(p)).map(|p| p.identity);
        }
    }

    fn apply(&mut self, scan: processes::Scan) -> bool {
        let changed = !self.loaded || self.error != scan.error || (scan.error.is_none() && self.rows != scan.listeners) || !self.stopping.is_empty();
        self.loaded = true;
        self.error = scan.error;
        if self.error.is_some() { return changed; } // retain the last snapshot, but disable stopping
        self.rows = scan.listeners;
        self.reselect();
        self.stopping.retain(|id, _| self.rows.iter().any(|p| p.identity == *id));
        changed
    }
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
        if self.processes.pending.is_some() || self.processes.error.is_some() || !row.confirmed { return; }
        let title = if force { t("Force stop process?") } else { t("Stop process?") };
        let detail = tf!("Stop {repo} ({checkout}), PID {pid}, listening on {ports}? Dependent services may be affected.",
            repo = row.repo_name(), checkout = row.checkout.label, pid = row.identity.pid, ports = row.port_label());
        let action = if force { t("Force stop") } else { t("Stop process") };
        let answer = window.prompt(PromptLevel::Warning, title, Some(&detail), &[t("Cancel"), action], cx);
        let id = row.identity;
        self.processes.pending = Some(id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let approved = answer.await == Ok(1);
            let result = if approved {
                Some(cx.background_spawn(async move { processes::stop(&row, force) }).await)
            } else { None };
            _ = this.update(cx, |this, cx| {
                this.processes.pending = None;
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

    pub(super) fn process_parts(&self, cx: &mut Context<Self>) -> TabParts {
        let view = &self.processes;
        let theme = cx.theme();
        let (muted, border, link, success, warning) = (theme.muted_foreground, theme.border, theme.link, theme.success, theme.warning);
        let refresh = Button::new("process-refresh").ghost().xsmall().icon(Icon::new(Lucide::RefreshCw))
            .tooltip(t("Refresh")).on_click(cx.listener(|this, _, _, cx| this.refresh_processes(cx)));
        let visible = view.rows.iter().filter(|row| view.visible(row)).count();
        let info = if view.filter.is_empty() { tf!("{n} processes", n = view.rows.len()) } else { tf!("{n} of {total} processes", n = visible, total = view.rows.len()) };
        let selected = view.selected.and_then(|id| view.rows.iter().find(|p| p.identity == id));
        let confirmed = view.rows.iter().filter(|p| p.confirmed).count();
        let possible = view.rows.len() - confirmed;
        let mut list = v_flex().id("process-list").h_full().w(relative(0.40)).min_w(px(130.)).flex_none()
            .border_r_1().border_color(border).overflow_y_scroll().track_scroll(&view.scroll).p_1();
        for row in view.rows.iter().filter(|row| view.visible(row)) {
            let id = row.identity;
            let is_selected = Some(id) == view.selected;
            let title = row.title();
            let branch = row.checkout.label.clone();
            let mut item = h_flex().id(("process-row", id.pid as usize)).w_full().gap_1p5().px_2().py(px(4.))
                .rounded(px(4.)).cursor_pointer().text_sm().hover(|s| s.bg(theme.list_hover))
                .when(is_selected, |d| d.bg(theme.secondary_active))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.processes.selected = Some(id);
                    this.processes.notice = None;
                    cx.notify();
                }))
                .child(dot(if view.stopping.contains_key(&id) || !row.confirmed { warning } else { success }))
                .child(v_flex().flex_1().min_w_0()
                    .child(h_flex().gap_1().min_w_0()
                        .child(div().truncate().child(title))
                        .children(row.agent.as_ref().map(|a| Icon::new(Lucide::Bot).size(px(12.)).text_color(if a.exact { link } else { warning }))))
                    .child(div().text_xs().text_color(muted).truncate().child(format!("{} · {}", if row.service.is_some() { row.repo_name() } else { row.name.clone() }, branch))))
                .child(div().flex_none().text_xs().text_color(link).child(row.port_label()));
            if is_selected { item = item.font_weight(FontWeight::MEDIUM); }
            list = list.child(item);
        }
        let headline = h_flex().px_3().h(px(28.)).flex_none().gap_2().border_b_1().border_color(border)
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).truncate().child(self.project.name.clone()))
            .child(div().text_xs().text_color(muted).child(t("Workspace")))
            .child(div().flex_1())
            .child(div().w(px(180.)).child(Input::new(&view.filter_input).xsmall()))
            .child(div().text_xs().text_color(muted).child(t("Live")));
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

    fn process_detail(&self, row: &Listener, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (muted, link, success, warning) = (theme.muted_foreground, theme.link, theme.success, theme.warning);
        let stopping = self.processes.stopping.get(&row.identity);
        let force = stopping.is_some_and(|at| at.elapsed() >= Duration::from_secs(5));
        let pending = self.processes.pending.is_some();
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
            .child(field(t("Process"), div().child(format!("{} · PID {}", row.name, row.identity.pid)), muted));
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
