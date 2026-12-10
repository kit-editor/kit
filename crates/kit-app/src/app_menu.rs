//! Native application menus and the About window.

use crate::{AboutKit, CheckForUpdates, ExitKit, OpenProject, launch, t};
use gpui_kit::*;
use gpui_kit::component::{ActiveTheme, h_flex, v_flex};
use gpui_kit::component::link::Link;

const GITHUB: &str = "https://github.com/kit-editor/kit";

#[derive(Default)]
struct State {
    choosing_project: bool,
    about: Option<AnyWindowHandle>,
}

impl Global for State {}

pub fn init(cx: &mut App) {
    cx.set_global(State::default());
    crate::updates::init(cx);
    cx.on_action(|_: &OpenProject, cx| open_folder_dialog(cx));
    cx.on_action(|_: &ExitKit, cx| exit(cx));
    cx.on_action(|_: &AboutKit, cx| show_about(cx));
    cx.on_action(|_: &CheckForUpdates, cx| crate::updates::check(true, cx));
    set_menus(cx);
}

pub fn set_menus(cx: &App) {
    cx.set_menus([
        Menu::new(launch::app_name()).items([
            MenuItem::action(t("About Kit"), AboutKit),
            MenuItem::separator(),
            MenuItem::action(t("Quit Kit"), ExitKit),
        ]),
        Menu::new(t("File")).items([
            MenuItem::action(t("Open…"), OpenProject),
            MenuItem::separator(),
            MenuItem::action(t("Exit"), ExitKit),
        ]),
        Menu::new(t("Help")).items([MenuItem::action(t("Check for updates"), CheckForUpdates), MenuItem::separator(), MenuItem::action(t("About"), AboutKit)]),
    ]);
    #[cfg(target_os = "macos")]
    {
        use objc2::MainThreadMarker;
        use objc2_app_kit::{NSApplication, NSMenu};
        // AppKit inserts Spotlight for Help into a menu of its choosing by default.
        // Assign an off-bar menu to suppress that search while keeping Help > About.
        if let Some(mtm) = MainThreadMarker::new() {
            NSApplication::sharedApplication(mtm).setHelpMenu(Some(&NSMenu::new(mtm)));
        }
    }
}

fn exit(cx: &mut App) {
    launch::remove_socket();
    cx.quit();
}

/// The same project-folder chooser is used from File > Open and at startup.
pub fn open_folder_dialog(cx: &mut App) {
    if cx.global::<State>().choosing_project { return; }
    cx.global_mut::<State>().choosing_project = true;
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some(t("Open in Kit").into()),
    });
    cx.spawn(async move |cx| {
        let root = picked.await.ok().and_then(|r| r.ok()).flatten().and_then(|p| p.into_iter().next());
        _ = cx.update(|cx| {
            cx.global_mut::<State>().choosing_project = false;
            match root {
                Some(root) => crate::open_request(launch::Request { target: Some(dunce::canonicalize(&root).unwrap_or(root)), ..Default::default() }, cx),
                None if cx.windows().is_empty() => exit(cx),
                None => {},
            }
        });
    }).detach();
}

fn show_about(cx: &mut App) {
    if let Some(window) = cx.global::<State>().about
        && window.update(cx, |_, window, _| window.activate_window()).is_ok()
    {
        return;
    }
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(320.), px(160.)), cx)),
        titlebar: Some(TitlebarOptions { title: Some(t("About Kit").into()), ..Default::default() }),
        is_resizable: false,
        is_minimizable: false,
        ..Default::default()
    };
    match gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| About)) {
        Ok((window, _)) => cx.global_mut::<State>().about = Some(window),
        Err(error) => eprintln!("kit: cannot open About window: {error}"),
    }
}

struct About;

impl Render for About {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let background = crate::backdrop::active(cx).map_or(theme.background, |backdrop| backdrop.panel_base);
        v_flex().size_full().bg(background).text_color(theme.foreground).items_center().justify_center().gap_4()
            .child(h_flex().gap_2()
                .child(img(crate::KIT_ICON_ASSET).size(px(52.)).flex_none().object_fit(ObjectFit::Contain))
                .child(v_flex().gap_0()
                    .child(div().text_xl().line_height(relative(1.05)).font_weight(FontWeight::MEDIUM).child(launch::app_name()))
                    .child(div().text_sm().line_height(relative(1.1)).text_color(theme.muted_foreground).child(env!("CARGO_PKG_VERSION")))))
            .child(Link::new("github").href(GITHUB).text_sm().child("github.com/kit-editor/kit"))
    }
}

#[cfg(test)]
mod tests {
    use super::{AboutKit, CheckForUpdates, ExitKit, OpenProject, State, init};
    use gpui_kit::{OwnedMenuItem, TestAppContext};

    #[gpui_kit::test]
    fn menu_actions_open_the_chooser_and_reuse_the_about_window(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(cx);
            let menus = cx.get_menus().unwrap();
            assert_eq!(menus.len(), 3);
            assert!(matches!(&menus[2].items[..], [OwnedMenuItem::Action { action, .. }, OwnedMenuItem::Separator, OwnedMenuItem::Action { action: about, .. }] if action.as_any().is::<CheckForUpdates>() && about.as_any().is::<AboutKit>()));
            assert!(cx.is_action_available(&ExitKit));
            cx.dispatch_action(&AboutKit);
        });
        cx.run_until_parked();
        let first = cx.update(|cx| cx.global::<State>().about.unwrap());
        cx.update(|cx| cx.dispatch_action(&AboutKit));
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(cx.windows().len(), 1);
            assert_eq!(cx.global::<State>().about.unwrap().window_id(), first.window_id());
            cx.dispatch_action(&OpenProject);
        });
        cx.run_until_parked();
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|options| {
            assert!(options.directories && !options.files && !options.multiple);
            None
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(!cx.global::<State>().choosing_project);
            assert_eq!(cx.windows().len(), 1, "cancelling Open leaves the existing window open");
        });
    }
}
