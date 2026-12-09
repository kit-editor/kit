//! The active theme's background picture. The code view shows it dimmed; the side panels
//! show a blurred copy lined up with it (glass), made once and kept in the cache folder.

use crate::settings::Backdrop;
use gpui_kit::component::{ActiveTheme, Theme};
use gpui_kit::*;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

pub struct Active {
    /// The theme's own colours under the picture: the code view's and the side panels'.
    pub base: Hsla,
    pub panel_base: Hsla,
    pub settings: Backdrop,
    /// The blurred copy; `None` while it is being made or if the picture cannot be read.
    pub blurred: Option<PathBuf>,
}

#[derive(Default)]
struct State(Option<Active>);

impl Global for State {}

pub fn active(cx: &App) -> Option<&Active> {
    cx.try_global::<State>().and_then(|s| s.0.as_ref())
}

/// Pictures a theme comes with: theme, file name, contents, and how much shows behind the
/// code and the side panels.
const SHIPPED: &[(&str, &str, &[u8], f32, f32)] = &[
    ("Kit Night Drive", "kit-night-drive-crt.png", include_bytes!("../themes/kit/kit-night-drive-crt.png"), 0.13, 0.18),
    ("Kit Day Drive", "kit-day-drive-crt.png", include_bytes!("../themes/kit/kit-day-drive-crt.png"), 0.2, 0.3),
];

/// Where Kit keeps background pictures: copies of the user's and the ones it ships.
pub fn dir() -> Option<PathBuf> {
    Some(crate::settings::path()?.parent()?.join("backdrops"))
}

/// The picture `theme` comes with, if any.
pub fn shipped(theme: &str) -> Option<Backdrop> {
    let (_, file, _, code, panels) = SHIPPED.iter().find(|s| s.0 == theme)?;
    Some(Backdrop { image: dir()?.join(file), code: *code, panels: *panels })
}

/// Write a shipped picture to disk when `image` is one and it is missing or stale.
fn unpack(image: &Path) {
    let Some(dir) = dir() else { return };
    let Some((_, _, bytes, _, _)) = SHIPPED.iter().find(|s| dir.join(s.1) == image) else { return };
    if std::fs::metadata(image).is_ok_and(|m| m.len() == bytes.len() as u64) {
        return;
    }
    _ = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(image, bytes));
}

/// Show `backdrop` behind the windows (or nothing): the surfaces it should show through
/// become transparent.
pub fn install(backdrop: Option<Backdrop>, cx: &mut App) {
    if let Some(b) = &backdrop {
        unpack(&b.image);
    }
    let Some(settings) = backdrop.filter(|b| b.image.is_file()) else {
        cx.set_global(State(None));
        return;
    };
    let theme = cx.theme();
    let base = theme.highlight_theme.style.editor_background.unwrap_or(theme.background);
    let panel_base = theme.sidebar;
    let blurred = blurred_path(&settings.image);
    let ready = blurred.as_ref().filter(|p| p.is_file()).cloned();
    if ready.is_none()
        && let Some(out) = blurred
    {
        let src = settings.image.clone();
        cx.spawn(async move |cx| {
            let made = cx.background_spawn(async move { make_blurred(&src, &out).map(|_| out) }).await;
            _ = cx.update(|cx| {
                if let Ok(out) = made
                    && let Some(active) = cx.global_mut::<State>().0.as_mut()
                {
                    active.blurred = Some(out);
                }
                cx.refresh_windows();
            });
        })
        .detach();
    }
    Theme::update(cx, |theme| {
        let clear = theme.transparent;
        theme.background = clear;
        theme.sidebar = clear;
        theme.title_bar = clear;
        theme.tab_bar = clear;
        let mut highlight = (*theme.highlight_theme).clone();
        highlight.style.editor_background = Some(clear);
        highlight.style.editor_gutter_background = Some(clear);
        theme.highlight_theme = std::sync::Arc::new(highlight);
    });
    cx.set_global(State(Some(Active { base, panel_base, settings, blurred: ready })));
}

/// Change how much of the picture shows, without reloading the theme (slider drags).
pub fn set_visibility(code: f32, panels: f32, cx: &mut App) {
    if cx.has_global::<State>()
        && let Some(a) = cx.global_mut::<State>().0.as_mut()
    {
        a.settings.code = code;
        a.settings.panels = panels;
        cx.refresh_windows();
    }
}

/// The picture across the whole window, behind everything.
pub fn scene(cx: &App) -> Option<AnyElement> {
    let a = active(cx)?;
    Some(
        div()
            .absolute()
            .inset_0()
            .bg(a.base)
            .child(img(a.settings.image.clone()).size_full().object_fit(ObjectFit::Cover).opacity(a.settings.code))
            .into_any_element(),
    )
}

/// The glass under a side panel whose top-left corner sits at `origin` in the window.
/// Put it first in a `relative().overflow_hidden()` panel.
pub fn glass(origin: Point<Pixels>, window: &Window, cx: &App) -> Option<AnyElement> {
    let a = active(cx)?;
    let size = window.viewport_size();
    let picture = a.blurred.clone().unwrap_or_else(|| a.settings.image.clone());
    Some(
        div()
            .absolute()
            .inset_0()
            .bg(a.panel_base)
            .child(
                img(picture)
                    .absolute()
                    .left(-origin.x)
                    .top(-origin.y)
                    .w(size.width)
                    .h(size.height)
                    .object_fit(ObjectFit::Cover)
                    .opacity(a.settings.panels),
            )
            .into_any_element(),
    )
}

/// Where the blurred copy of `image` lives; it changes when the picture does.
fn blurred_path(image: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(image).ok()?;
    let mut h = std::hash::DefaultHasher::new();
    (image, meta.len(), meta.modified().ok()).hash(&mut h);
    let cache = if std::env::var_os("KIT_SETTINGS").is_some() {
        crate::settings::path()?.parent()?.join("cache/backdrops")
    } else {
        PathBuf::from(std::env::var_os("HOME")?).join("Library/Caches").join(crate::launch::app_name()).join("backdrops")
    };
    Some(cache.join(format!("{:016x}.png", h.finish())))
}

fn make_blurred(src: &Path, out: &Path) -> anyhow::Result<()> {
    // Blur a small copy: cheap, and the GPU scales it back up without visible loss.
    let small = image::open(src)?.thumbnail(640, 640).to_rgba8();
    let blurred = image::imageops::fast_blur(&small, 14.);
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = out.with_extension("tmp.png");
    blurred.save(&tmp)?;
    std::fs::rename(tmp, out)?;
    Ok(())
}
