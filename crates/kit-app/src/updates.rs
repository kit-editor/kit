//! One updater for all Kit windows. Only release discovery is automatic; downloading
//! and restarting to install are user actions. Network and verification stay off the UI thread.

use crate::{release::{self, Release, Staged}, t};
use futures::{FutureExt, pin_mut, select};
use gpui_kit::*;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{ActiveTheme, Disableable as _, Icon, Selectable as _, button::{Button, ButtonVariants as _}, progress::ProgressCircle};
use std::{path::PathBuf, sync::{Arc, atomic::{AtomicU64, Ordering}}, time::Duration};

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Checking,
    Current,
    Available(Release),
    Downloading { release: Release, percent: u8 },
    Ready { release: Release, staged: Staged },
    Installing,
    Failed { message: String, release: Option<Release> },
}

#[derive(Default)]
struct Updater { phase: Phase, manual_check: bool }
impl Global for Updater {}

pub fn init(cx: &mut App) { cx.set_global(Updater::default()); }

fn set_phase(phase: Phase, cx: &mut App) {
    cx.global_mut::<Updater>().phase = phase;
    cx.refresh_windows();
}

/// Start with the installed bundle only, and refresh periodically without interrupting
/// a pending or in-progress update. Development binaries don't make surprise requests.
pub fn auto_check(cx: &mut App) {
    if crate::launch::bundle_path().is_none() || std::env::var_os("KIT_DISABLE_UPDATES").is_some() { return; }
    check(false, cx);
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(6 * 60 * 60)).await;
            cx.update(|cx| check(false, cx));
        }
    }).detach();
}

pub fn check(manual: bool, cx: &mut App) {
    let Some(updater) = cx.try_global::<Updater>() else { return };
    match &updater.phase {
        Phase::Checking => {
            // A Help-menu request made during the startup check still gets its result.
            if manual { cx.global_mut::<Updater>().manual_check = true; }
            return;
        }
        Phase::Downloading { .. } | Phase::Installing => return,
        Phase::Ready { .. } => { if manual { offer_restart(cx); } return; }
        _ => {},
    }
    cx.global_mut::<Updater>().manual_check = manual;
    set_phase(Phase::Checking, cx);
    cx.spawn(async move |cx| {
        let result = cx.background_spawn(async { release::check() }).await;
        _ = cx.update(|cx| {
            let manual = std::mem::take(&mut cx.global_mut::<Updater>().manual_check);
            match result {
                Ok(Some(release)) => {
                    set_phase(Phase::Available(release), cx);
                    if manual { offer_download(cx); }
                }
                Ok(None) => {
                    set_phase(Phase::Current, cx);
                    if manual { notice(t("Kit is up to date"), Some(env!("CARGO_PKG_VERSION")), PromptLevel::Info, cx); }
                }
                Err(error) => {
                    let message = error.to_string();
                    set_phase(Phase::Failed { message: message.clone(), release: None }, cx);
                    if manual { notice(t("Could not check for updates"), Some(&message), PromptLevel::Warning, cx); }
                }
            }
        });
    }).detach();
}

fn window(cx: &App) -> Option<AnyWindowHandle> { cx.active_window().or_else(|| cx.windows().first().copied()) }

fn notice(title: &str, detail: Option<&str>, level: PromptLevel, cx: &mut App) {
    if let Some(handle) = window(cx) {
        _ = handle.update(cx, |_, window, cx| { _ = window.prompt(level, title, detail, &[t("OK")], cx); });
    }
}

fn offer_download(cx: &mut App) {
    let Phase::Available(release) = &cx.global::<Updater>().phase else { return };
    let detail = tf!("Kit {version} is available.", version = release.version);
    let Some(handle) = window(cx) else { return };
    let Ok(answer) = handle.update(cx, |_, window, cx| window.prompt(PromptLevel::Info, t("Update available"), Some(&detail), &[t("Download"), t("Later")], cx)) else { return };
    cx.spawn(async move |cx| {
        if answer.await == Ok(0) { _ = cx.update(start_download); }
    }).detach();
}

fn start_download(cx: &mut App) {
    let release = match &cx.global::<Updater>().phase {
        Phase::Available(release) | Phase::Failed { release: Some(release), .. } => release.clone(),
        _ => return,
    };
    set_phase(Phase::Downloading { release: release.clone(), percent: 0 }, cx);
    cx.spawn(async move |cx| {
        let progress = Arc::new(AtomicU64::new(0));
        let read_progress = progress.clone();
        let target = release.clone();
        let download = cx.background_spawn(async move { release::download(&target, &read_progress) }).fuse();
        pin_mut!(download);
        let result = loop {
            let timer = cx.background_executor().timer(Duration::from_millis(150)).fuse();
            pin_mut!(timer);
            select! {
                result = download => break result,
                _ = timer => {
                    let percent = (progress.load(Ordering::Relaxed).min(release.size) * 100 / release.size) as u8;
                    cx.update(|cx| {
                        let phase = &cx.global::<Updater>().phase;
                        if matches!(phase, Phase::Downloading { percent: old, .. } if *old != percent) {
                            set_phase(Phase::Downloading { release: release.clone(), percent }, cx);
                        }
                    });
                }
            }
        };
        _ = cx.update(|cx| match result {
            Ok(staged) => {
                set_phase(Phase::Ready { release, staged }, cx);
                offer_restart(cx);
            }
            Err(error) => {
                let message = error.to_string();
                set_phase(Phase::Failed { message: message.clone(), release: Some(release) }, cx);
                // An unsigned development build cannot establish an automatic update's
                // trust chain. Keep the manual, authenticated release page accessible.
                if let Some(handle) = window(cx) {
                    if let Ok(answer) = handle.update(cx, |_, window, cx| window.prompt(PromptLevel::Warning, t("Could not download update"), Some(&message), &[t("OK"), t("Open releases")], cx)) {
                        cx.spawn(async move |cx| { if answer.await == Ok(1) { _ = cx.update(|cx| cx.open_url(release::RELEASES_PAGE)); } }).detach();
                    }
                }
            }
        });
    }).detach();
}

fn offer_restart(cx: &mut App) {
    let Phase::Ready { release, .. } = &cx.global::<Updater>().phase else { return };
    let detail = tf!("Kit {version} is ready to install.", version = release.version);
    let Some(handle) = window(cx) else { return };
    let Ok(answer) = handle.update(cx, |_, window, cx| window.prompt(PromptLevel::Info, t("Restart to update"), Some(&detail), &[t("Restart"), t("Later")], cx)) else { return };
    cx.spawn(async move |cx| {
        if answer.await == Ok(0) { _ = cx.update(start_install); }
    }).detach();
}

fn active_project(cx: &App) -> Option<PathBuf> {
    let active = cx.active_window()?;
    cx.try_global::<crate::Projects>()?.0.iter().find(|(_, _, w)| w.window_id() == active.window_id()).map(|(project, _, _)| project.root.clone())
}

fn start_install(cx: &mut App) {
    if !matches!(cx.global::<Updater>().phase, Phase::Ready { .. }) { return; }
    let phase = std::mem::replace(&mut cx.global_mut::<Updater>().phase, Phase::Installing);
    let Phase::Ready { release, staged } = phase else { unreachable!() };
    cx.refresh_windows();
    let project = active_project(cx);
    cx.spawn(async move |cx| {
        let result = cx.background_spawn(async move { release::install(staged, project) }).await;
        _ = cx.update(|cx| match result {
            Ok(()) => { crate::launch::remove_socket(); cx.quit(); }
            Err(error) => {
                let message = error.to_string();
                set_phase(Phase::Failed { message: message.clone(), release: Some(release) }, cx);
                notice(t("Could not install update"), Some(&message), PromptLevel::Warning, cx);
            }
        });
    }).detach();
}

fn click(cx: &mut App) {
    match cx.try_global::<Updater>().map(|state| &state.phase) {
        Some(Phase::Available(_) | Phase::Failed { release: Some(_), .. }) => start_download(cx),
        Some(Phase::Ready { .. }) => offer_restart(cx),
        Some(Phase::Idle | Phase::Current | Phase::Failed { release: None, .. }) => check(true, cx),
        _ => {},
    }
}

/// Immediately left of Settings: a small download button, with a dot for an available
/// version, a circular determinate download indicator, and a restart action when ready.
pub fn sidebar_button(cx: &App) -> Option<impl IntoElement + use<>> {
    let phase = &cx.try_global::<Updater>()?.phase;
    let theme = cx.theme();
    let (label, progress, busy, available, ready) = match phase {
        Phase::Idle | Phase::Current => (t("Check for updates").to_string(), None, false, false, false),
        Phase::Checking => (t("Checking for updates…").to_string(), Some((0., true)), true, false, false),
        Phase::Available(release) => (tf!("Download Kit {version}", version = release.version), None, false, true, false),
        Phase::Downloading { release, percent } => {
            let label = if *percent == 100 { t("Verifying update…").to_string() } else { tf!("Downloading Kit {version}: {percent}%", version = release.version, percent = percent) };
            (label, Some((*percent as f32, *percent == 100)), true, false, false)
        }
        Phase::Ready { .. } => (t("Restart to update").to_string(), None, false, true, true),
        Phase::Installing => (t("Installing update…").to_string(), Some((100., true)), true, false, false),
        Phase::Failed { message, .. } => (tf!("Update failed: {error}", error = message), None, false, false, false),
    };
    let icon = Icon::new(if ready { Lucide::RefreshCw } else { Lucide::Download }).size(px(16.));
    let content = if let Some((value, loading)) = progress {
        ProgressCircle::new("update-progress").size(px(28.)).color(theme.foreground).value(value).loading(loading).accessibility_label(label.clone()).child(icon).into_any_element()
    } else {
        div().relative().size(px(28.)).flex().items_center().justify_center().child(icon)
            .children(available.then(|| div().absolute().top(px(2.)).right(px(2.)).size(px(7.)).rounded_full().bg(theme.primary).border_1().border_color(theme.sidebar)))
            .into_any_element()
    };
    Some(Button::new("sidebar-update").ghost().rounded(px(99.)).selected(available).disabled(busy).tooltip(label.clone()).accessibility_label(label)
        .on_click(|_, _, cx| click(cx)).child(content))
}

#[cfg(test)]
mod tests {
    use super::{Phase, init, set_phase, sidebar_button};
    use gpui_kit::{AppContext, Context, IntoElement, ParentElement, Render, Styled, TestAppContext, Window, WindowBounds, WindowOptions, div, px, size};
    use gpui_kit::test::TestWindowExt;

    struct Footer;
    impl Render for Footer {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().children(sidebar_button(cx))
        }
    }

    #[gpui_kit::test]
    fn update_button_shows_availability_and_download_progress(cx: &mut TestAppContext) {
        let (window, _) = cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            gpui_kit::open_window(WindowOptions { window_bounds: Some(WindowBounds::centered(None, size(px(400.), px(250.)), cx)), ..Default::default() }, cx, |_, cx| cx.new(|_| Footer)).unwrap()
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("sidebar-update").is_some());
            set_phase(Phase::Available(crate::release::test_release()), cx);
            window.render_frame(cx);
            assert!(window.find("sidebar-update").label().unwrap().contains("1.2.3"));
            set_phase(Phase::Downloading { release: crate::release::test_release(), percent: 42 }, cx);
            window.render_frame(cx);
            assert!(window.find("sidebar-update").label().unwrap().contains("42%"));
            assert!(window.try_find("update-progress").is_some());
        }).unwrap();
    }
}
