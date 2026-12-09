//! One updater for all Kit windows. Only release discovery is automatic; downloading
//! and restarting to install are user actions. Network and verification stay off the UI thread.

use crate::{release::{self, Release, Staged}, t};
use futures::{FutureExt, pin_mut, select};
use gpui_kit::*;
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::Progress;
use gpui_kit::component::{ActiveTheme, Disableable as _, Icon, Selectable as _, Sizable as _, button::{Button, ButtonVariants as _}, spinner::Spinner};
use std::{path::PathBuf, sync::{Arc, atomic::{AtomicU64, Ordering}}, time::Duration};

#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Checking,
    Current,
    Available(Release),
    Downloading { release: Release, percent: u8 },
    SimulatedDownload { percent: u8 },
    Ready { release: Release, staged: Staged },
    Installing,
    Failed { message: String, release: Option<Release> },
}

#[derive(Default)]
struct Updater { phase: Phase, manual_check: bool, development: bool }
impl Global for Updater {}

pub fn init(cx: &mut App) {
    cx.set_global(Updater { development: crate::launch::dev_mode(), ..Default::default() });
}

fn set_phase(phase: Phase, cx: &mut App) {
    cx.global_mut::<Updater>().phase = phase;
    cx.refresh_windows();
}

const DEMO_CHECK: Duration = Duration::from_millis(1500);
const DEMO_DOWNLOAD_STEP: Duration = Duration::from_millis(80);
const DEMO_VERIFY: Duration = Duration::from_millis(900);

fn simulate_update(cx: &mut App) {
    set_phase(Phase::Checking, cx);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(DEMO_CHECK).await;
        for percent in (0..=100).step_by(2) {
            cx.update(|cx| set_phase(Phase::SimulatedDownload { percent }, cx));
            if percent < 100 { cx.background_executor().timer(DEMO_DOWNLOAD_STEP).await; }
        }
        cx.background_executor().timer(DEMO_VERIFY).await;
        cx.update(|cx| {
            set_phase(Phase::Idle, cx);
            notice(t("Update simulation complete"), Some(t("Updates are disabled in Kit Dev")), PromptLevel::Info, cx);
        });
    }).detach();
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
    if updater.development {
        // Let Kit Dev exercise the real loading UI without contacting GitHub or
        // staging an update. Automatic checks remain disabled in development.
        if manual && matches!(updater.phase, Phase::Idle) {
            simulate_update(cx);
        }
        return;
    }
    match &updater.phase {
        Phase::Checking => {
            // A Help-menu request made during the startup check still gets its result.
            if manual { cx.global_mut::<Updater>().manual_check = true; }
            return;
        }
        Phase::Downloading { .. } | Phase::SimulatedDownload { .. } | Phase::Installing => return,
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

/// A subtle hazard-stripe border across the bottom of the development sidebar.
pub fn sidebar_dev_stripe(cx: &App) -> Option<impl IntoElement + use<>> {
    cx.try_global::<Updater>()?.development.then(|| {
        div().id("sidebar-dev-stripe").w_full().h(px(4.)).flex_none().overflow_hidden().test_support()
            .child(canvas(|_, _, _| (), |bounds, _, window, _| {
                window.paint_quad(fill(bounds, rgb(0x0B0B0B)));
                let band = px(6.);
                let slope = bounds.size.height;
                let mut x = bounds.left() - slope;
                let mut stripes = PathBuilder::fill();
                while x < bounds.right() {
                    stripes.move_to(point(x + slope, bounds.top()));
                    stripes.line_to(point(x + slope + band, bounds.top()));
                    stripes.line_to(point(x + band, bounds.bottom()));
                    stripes.line_to(point(x, bounds.bottom()));
                    stripes.close();
                    x += band * 2.;
                }
                if let Ok(path) = stripes.build() { window.paint_path(path, rgb(0xFFC20A)); }
            }).size_full())
    })
}

/// Immediately left of Settings: a small download button, with a dot for an available
/// version, a spinner during discovery, a left-to-right download fill, and a restart action when ready.
pub fn sidebar_button(cx: &App) -> Option<impl IntoElement + use<>> {
    let updater = cx.try_global::<Updater>()?;
    let phase = &updater.phase;
    let theme = cx.theme();
    // In development, make the build type obvious. A click still previews the
    // production update control until the simulated update has finished.
    if updater.development && matches!(phase, Phase::Idle) {
        return Some(Button::new("sidebar-dev").ghost().small().rounded(px(99.)).min_w(px(44.))
            .bg(theme.warning.opacity(0.18)).border_1().border_color(theme.warning.opacity(0.5))
            .text_color(theme.foreground).font_weight(FontWeight::BOLD)
            .label(t("DEV")).tooltip(t("Simulate update in Kit Dev"))
            .on_click(|_, _, cx| check(true, cx)));
    }
    let (label, progress, busy, available, ready) = match phase {
        Phase::Idle | Phase::Current => (t("Check for updates").to_string(), None, false, false, false),
        Phase::Checking => (t("Checking for updates…").to_string(), None, true, false, false),
        Phase::Available(release) => (tf!("Download Kit {version}", version = release.version), None, false, true, false),
        Phase::Downloading { release, percent } => {
            let label = if *percent == 100 { t("Verifying update…").to_string() } else { tf!("Downloading Kit {version}: {percent}%", version = release.version, percent = percent) };
            (label, Some((*percent as f32, *percent == 100)), true, false, false)
        }
        Phase::SimulatedDownload { percent } => {
            let label = if *percent == 100 { t("Simulating verification…").to_string() } else { tf!("Simulated download: {percent}%", percent = percent) };
            (label, Some((*percent as f32, *percent == 100)), true, false, false)
        }
        Phase::Ready { .. } => (t("Restart to update").to_string(), None, false, true, true),
        Phase::Installing => (t("Installing update…").to_string(), Some((100., true)), true, false, false),
        Phase::Failed { message, .. } => (tf!("Update failed: {error}", error = message), None, false, false, false),
    };
    let icon = Icon::new(if ready { Lucide::RefreshCw } else { Lucide::Download }).size(px(16.));
    let content = if matches!(phase, Phase::Checking) {
        Progress::new("update-check-spinner").indeterminate(true).accessibility_label(label.clone())
            .size(px(28.)).flex().items_center().justify_center()
            .child(Spinner::new().color(theme.muted_foreground)).into_any_element()
    } else if let Some((value, loading)) = progress {
        // Reveal a full-size rounded surface through a variable-width rectangular
        // clip. GPUI overflow clipping alone doesn't follow a parent's corner radii.
        // Keeping the surface full-size also leaves a straight leading progress edge.
        Progress::new("update-progress").value(value).indeterminate(loading).accessibility_label(label.clone())
            .size_full().relative().rounded(theme.radius).overflow_hidden().flex().items_center().justify_center()
            .child(div().id("update-progress-fill").absolute().left(px(0.)).top(px(0.)).h_full()
                .w(relative(value / 100.)).overflow_hidden()
                .child(div().id("update-progress-surface").absolute().left(px(0.)).top(px(0.))
                    .w_8().h_full().rounded(theme.radius).bg(theme.primary.opacity(0.4)).test_support())
                .test_support())
            .child(div().relative().child(if loading {
                Spinner::new().color(theme.foreground).into_any_element()
            } else {
                icon.text_color(theme.foreground).into_any_element()
            })).into_any_element()
    } else {
        div().relative().size(px(28.)).flex().items_center().justify_center().child(icon)
            .children(available.then(|| div().absolute().top(px(2.)).right(px(2.)).size(px(7.)).rounded_full().bg(theme.primary).border_1().border_color(theme.sidebar)))
            .into_any_element()
    };
    // The custom content (badge/progress fill) would otherwise give this button
    // text-button padding. Match the neighboring medium icon buttons instead.
    Some(Button::new("sidebar-update").ghost().size_8().p_0().selected(available).disabled(busy).tooltip(label.clone()).accessibility_label(label)
        .on_click(|_, _, cx| click(cx)).child(content))
}

#[cfg(test)]
mod tests {
    use super::{DEMO_CHECK, DEMO_DOWNLOAD_STEP, DEMO_VERIFY, Phase, Updater, init, set_phase, sidebar_button, sidebar_dev_stripe};
    use gpui_kit::{AppContext, Context, IntoElement, ParentElement, Render, Role, Styled, TestAppContext, Window, WindowBounds, WindowOptions, div, px, size};
    use gpui_kit::test::TestWindowExt;

    struct Footer;
    impl Render for Footer {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().children(sidebar_button(cx)).children(sidebar_dev_stripe(cx))
        }
    }

    #[gpui_kit::test]
    fn update_button_shows_availability_and_download_progress(cx: &mut TestAppContext) {
        let (window, _) = cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            cx.global_mut::<Updater>().development = false;
            gpui_kit::open_window(WindowOptions { window_bounds: Some(WindowBounds::centered(None, size(px(400.), px(250.)), cx)), ..Default::default() }, cx, |_, cx| cx.new(|_| Footer)).unwrap()
        });
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("sidebar-update").is_some());
            assert!(window.try_find("sidebar-dev").is_none());
            assert!(window.try_find("sidebar-dev-stripe").is_none());
            set_phase(Phase::Available(crate::release::test_release()), cx);
            window.render_frame(cx);
            assert!(window.find("sidebar-update").label().unwrap().contains("1.2.3"));
            let button_bounds = window.find("sidebar-update").bounds();
            for percent in [0, 42, 75, 95, 100] {
                set_phase(Phase::Downloading { release: crate::release::test_release(), percent }, cx);
                window.render_frame(cx);
                let button = window.find("sidebar-update");
                assert_eq!(button.bounds(), button_bounds);
                assert_eq!(button.disabled(), Some(true));
                if percent == 100 {
                    assert_eq!(button.label(), Some(crate::t("Verifying update…")));
                } else {
                    assert!(button.label().unwrap().contains(&format!("{percent}%")));
                }
                let mut scope = window.within("sidebar-update");
                let progress = scope.find("update-progress");
                assert_eq!(progress.role(), Some(Role::ProgressIndicator));
                assert_eq!(progress.bounds(), button_bounds);
                let fill = scope.within("update-progress").find("update-progress-fill").bounds();
                assert_eq!(fill.origin, button_bounds.origin);
                assert_eq!(fill.size.height, button_bounds.size.height);
                assert!((fill.size.width - button_bounds.size.width * (percent as f32 / 100.)).abs() <= px(1.));
                if percent > 0 {
                    // The clip advances independently; the rounded surface behind it
                    // always retains the full button geometry.
                    assert_eq!(scope.find("update-progress-surface").bounds(), button_bounds);
                }
            }
            set_phase(Phase::Installing, cx);
            window.render_frame(cx);
            assert_eq!(window.find("update-progress-fill").bounds(), button_bounds);
        }).unwrap();
    }

    #[gpui_kit::test]
    fn clicking_update_in_dev_simulates_check_download_and_verification(cx: &mut TestAppContext) {
        let directory = tempfile::tempdir().unwrap();
        let project = crate::project::Project::folder(directory.path().canonicalize().unwrap());
        let (window, _) = cx.update(|cx| {
            gpui_kit::init(cx);
            crate::themes::Catalog::reload(cx);
            crate::bind_keys(cx);
            cx.set_global(crate::Projects::default());
            init(cx);
            cx.global_mut::<Updater>().development = true;
            super::check(false, cx);
            gpui_kit::open_window(WindowOptions { window_bounds: Some(WindowBounds::centered(None, size(px(1200.), px(800.)), cx)), ..Default::default() }, cx,
                |window, cx| cx.new(|cx| crate::app::KitApp::new(project, window, cx))).unwrap()
        });
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            let settings_size = window.find("sidebar-settings").bounds().size;
            assert_eq!(settings_size.width, settings_size.height);
            assert!(window.try_find("sidebar-update").is_none());
            let pill = window.find("sidebar-dev");
            assert_eq!(pill.label(), Some(crate::t("DEV")));
            assert!(pill.bounds().size.width > pill.bounds().size.height);
            let stripe = window.find("sidebar-dev-stripe").bounds();
            assert_eq!(stripe.size.height, px(4.));
            assert!(stripe.left() < window.find("sidebar-code").bounds().left());
            assert!(stripe.right() > window.find("sidebar-settings").bounds().right());
            assert!(stripe.top() > window.find("sidebar-settings").bounds().bottom());
            assert!(window.try_find("update-check-spinner").is_none());

            window.click("sidebar-dev", cx);
            window.render_frame(cx);
            assert!(window.try_find("sidebar-dev").is_none());
            let spinner = window.within("sidebar-update").find("update-check-spinner");
            assert_eq!(spinner.role(), Some(Role::ProgressIndicator));
            assert_eq!(spinner.label(), Some(crate::t("Checking for updates…")));
            let button_bounds = window.find("sidebar-update").bounds();
            assert_eq!(button_bounds.size, settings_size);
            assert_eq!(spinner.bounds().center(), button_bounds.center());
            assert_eq!(window.find_all("update-check-spinner").len(), 1);
            assert_eq!(window.find("sidebar-update").disabled(), Some(true));
            assert!(window.try_find("update-progress").is_none());

            window.click("toggle-sidebar", cx);
            window.render_frame(cx);
            assert!(window.try_find("sidebar-settings").is_none());
            assert!(window.try_find("update-check-spinner").is_none());
            assert!(window.try_find("sidebar-dev-stripe").is_none());
            window.click("toggle-sidebar", cx);
            window.render_frame(cx);
            window.click("sidebar-settings", cx);
            window.render_frame(cx);
            let spinner = window.within("sidebar-update").find("update-check-spinner").bounds();
            assert_eq!(spinner.center(), window.find("sidebar-update").bounds().center());
            assert_eq!(window.find("sidebar-dev-stripe").bounds(), stripe);
        }).unwrap();

        cx.run_until_parked();
        cx.background_executor.advance_clock(DEMO_CHECK / 2);
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            assert!(window.try_find("update-check-spinner").is_some());
        }).unwrap();
        cx.background_executor.advance_clock(DEMO_CHECK / 2);
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert!(matches!(cx.global::<Updater>().phase, Phase::SimulatedDownload { percent: 0 }));
            window.render_frame(cx);
            assert!(window.try_find("update-check-spinner").is_none());
            assert_eq!(window.find("update-progress-fill").bounds().size.width, px(0.));
        }).unwrap();

        for expected in [50, 100] {
            for _ in 0..25 {
                cx.background_executor.advance_clock(DEMO_DOWNLOAD_STEP);
                cx.run_until_parked();
            }
            cx.update_window(window, |_, window, cx| {
                assert!(matches!(cx.global::<Updater>().phase, Phase::SimulatedDownload { percent } if percent == expected));
                window.render_frame(cx);
                let button = window.find("sidebar-update");
                let fill = window.find("update-progress-fill").bounds();
                assert_eq!(fill.size.width, button.bounds().size.width * (expected as f32 / 100.));
                assert_eq!(button.disabled(), Some(true));
                if expected == 100 {
                    assert_eq!(button.label(), Some(crate::t("Simulating verification…")));
                } else {
                    assert!(button.label().unwrap().contains("50%"));
                }
            }).unwrap();
        }
        cx.background_executor.advance_clock(DEMO_VERIFY);
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            assert!(matches!(cx.global::<Updater>().phase, Phase::Idle));
            window.render_frame(cx);
            assert!(window.try_find("update-check-spinner").is_none());
            assert!(window.try_find("update-progress").is_none());
            assert!(window.try_find("sidebar-update").is_none());
            let pill = window.find("sidebar-dev");
            assert_ne!(pill.disabled(), Some(true));
            assert_eq!(pill.label(), Some(crate::t("DEV")));
        }).unwrap();
    }
}
