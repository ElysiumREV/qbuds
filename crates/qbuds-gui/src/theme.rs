//! QBuds look: a warm "paper" light theme (easy on the eyes, e-ink like) and a dark theme with
//! an orange accent. The app follows the system light/dark setting; `QBUDS_THEME=light|dark`
//! forces one.

use gpui_kit::component::{Theme, ThemeMode, ThemeRegistry};
use gpui_kit::*;

const LIGHT: &str = "QBuds Paper";
const DARK: &str = "QBuds Dark";

const THEMES: &str = r##"{
  "name": "QBuds",
  "themes": [
    {
      "name": "QBuds Paper",
      "mode": "light",
      "colors": {
        "background": "#f4f0e6",
        "foreground": "#2b2925",
        "border": "#ddd6c6",
        "input.border": "#d3cbb9",
        "ring": "#e0782a",
        "accent.background": "#ebe5d7",
        "accent.foreground": "#2b2925",
        "muted.background": "#ebe5d7",
        "muted.foreground": "#7a7466",
        "secondary.background": "#ebe5d7",
        "secondary.hover.background": "#e3dccb",
        "secondary.active.background": "#dbd3c0",
        "secondary.foreground": "#2b2925",
        "group_box.background": "#efeadf",
        "group_box.foreground": "#2b2925",
        "popover.background": "#f8f5ee",
        "popover.foreground": "#2b2925",
        "list.background": "#f8f5ee",
        "list.hover.background": "#ebe5d7",
        "list.active.background": "#e0782a26",
        "list.active.border": "#e0782a",
        "primary.background": "#d9661a",
        "primary.hover.background": "#e0782a",
        "primary.active.background": "#c2580f",
        "primary.foreground": "#fffaf2",
        "slider.bar.background": "#d9661a",
        "slider.thumb.background": "#fffaf2",
        "switch.background": "#cfc7b5",
        "selection.background": "#e0782a55",
        "caret": "#2b2925",
        "scrollbar.background": "#00000000",
        "scrollbar.thumb.background": "#b3ab98cc",
        "scrollbar.thumb.hover.background": "#b3ab98",
        "title_bar.background": "#ebe5d7",
        "title_bar.border": "#ddd6c6",
        "success.background": "#3f9a4f",
        "danger.background": "#c94a3a",
        "warning.background": "#d08a1a"
      }
    },
    {
      "name": "QBuds Dark",
      "mode": "dark",
      "colors": {
        "background": "#141414",
        "foreground": "#ededed",
        "border": "#2a2a2a",
        "input.border": "#333333",
        "ring": "#ff7a1a",
        "accent.background": "#222222",
        "accent.foreground": "#ededed",
        "muted.background": "#222222",
        "muted.foreground": "#9a9a9a",
        "secondary.background": "#1f1f1f",
        "secondary.hover.background": "#292929",
        "secondary.active.background": "#303030",
        "secondary.foreground": "#ededed",
        "group_box.background": "#1a1a1a",
        "group_box.foreground": "#ededed",
        "popover.background": "#1c1c1c",
        "popover.foreground": "#ededed",
        "list.background": "#1c1c1c",
        "list.hover.background": "#262626",
        "list.active.background": "#ff7a1a26",
        "list.active.border": "#ff7a1a",
        "primary.background": "#ff7a1a",
        "primary.hover.background": "#ff8c3a",
        "primary.active.background": "#e96a0d",
        "primary.foreground": "#141414",
        "slider.bar.background": "#ff7a1a",
        "slider.thumb.background": "#ededed",
        "switch.background": "#3a3a3a",
        "selection.background": "#ff7a1a55",
        "caret": "#ededed",
        "scrollbar.background": "#00000000",
        "scrollbar.thumb.background": "#4a4a4ae6",
        "scrollbar.thumb.hover.background": "#5a5a5a",
        "title_bar.background": "#1a1a1a",
        "title_bar.border": "#2a2a2a",
        "success.background": "#4caf63",
        "danger.background": "#e5534b",
        "warning.background": "#e3a32a"
      }
    }
  ]
}"##;

/// Registers the QBuds themes and applies the one matching the system (or `QBUDS_THEME`).
pub fn init(cx: &mut App) {
    if let Err(e) = ThemeRegistry::global_mut(cx).load_themes_from_str(THEMES) {
        tracing::warn!("bad built-in theme: {e}");
        return;
    }
    let themes = ThemeRegistry::global(cx).themes();
    let (Some(light), Some(dark)) = (themes.get(LIGHT).cloned(), themes.get(DARK).cloned()) else {
        return;
    };
    let theme = Theme::global_mut(cx);
    theme.light_theme = light;
    theme.dark_theme = dark;
    apply(None, cx);
}

/// Re-applies the theme, e.g. after the system switched between light and dark.
pub fn apply(window: Option<&mut Window>, cx: &mut App) {
    match std::env::var("QBUDS_THEME").as_deref() {
        Ok("dark") => Theme::change(ThemeMode::Dark, window, cx),
        Ok("light") => Theme::change(ThemeMode::Light, window, cx),
        _ => Theme::sync_system_appearance(window, cx),
    }
}
