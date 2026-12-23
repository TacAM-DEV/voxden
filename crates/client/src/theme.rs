//! Colors, spacing and fonts.

use std::{path::PathBuf, sync::Arc};

use ab_glyph::{Font, FontRef};
use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, RichText,
    Stroke, TextStyle, Theme, ThemePreference, Ui, Vec2, Visuals,
};

use crate::settings::Appearance;

/// Colors that egui's own style has no place for.
pub struct Palette {
    pub dim: Color32,
    pub icon: Color32,
    pub channel: Color32,
    pub idle: Color32,
    pub talking: Color32,
    pub error: Color32,
    pub warning: Color32,
    pub good: Color32,
    /// Between good and error in graphs, clearly different from both.
    pub audible: Color32,
    /// The line of the ping.
    pub ping: Color32,
    /// TacAM red: what is chosen or active.
    pub accent: Color32,
    /// Behind a chosen row, which also gets a bar in [`Palette::accent`].
    pub row_selected: Color32,
    pub row_hovered: Color32,
    /// Behind a tool that is switched off, such as the muted microphone.
    pub off: Color32,
}

pub fn palette(ui: &egui::Ui) -> Palette {
    if ui.visuals().dark_mode {
        Palette {
            dim: tacam::MUTED,
            icon: tacam::ICON,
            channel: tacam::AMBER,
            idle: tacam::BLUE,
            talking: tacam::GREEN,
            error: tacam::RED_LIGHT,
            warning: tacam::AMBER,
            good: tacam::GREEN,
            audible: Color32::from_rgb(0xff, 0x9f, 0x1c),
            ping: Color32::from_rgb(0x2e, 0xd3, 0xc6),
            accent: tacam::RED,
            row_selected: tacam::PANEL_HOVER,
            row_hovered: tacam::PANEL,
            off: Color32::from_rgb(0x5a, 0x26, 0x28),
        }
    } else {
        Palette {
            dim: Color32::from_gray(100),
            icon: Color32::from_rgb(0x4a, 0x50, 0x58),
            channel: Color32::from_rgb(200, 140, 10),
            idle: tacam::BLUE,
            talking: Color32::from_rgb(30, 150, 60),
            error: tacam::RED,
            warning: Color32::from_rgb(150, 95, 0),
            good: Color32::from_rgb(30, 130, 65),
            audible: Color32::from_rgb(0xc2, 0x5a, 0x00),
            ping: Color32::from_rgb(0x00, 0x82, 0x78),
            accent: tacam::RED,
            row_selected: Color32::from_rgb(0xdd, 0xe0, 0xe5),
            row_hovered: Color32::from_rgb(0xe8, 0xea, 0xee),
            off: Color32::from_rgb(0xf3, 0xd0, 0xd0),
        }
    }
}

/// The colors of TacAM, as in its HUD and control panel.
mod tacam {
    use eframe::egui::Color32;

    pub const RED: Color32 = Color32::from_rgb(0xc1, 0x3a, 0x3a);
    pub const RED_LIGHT: Color32 = Color32::from_rgb(0xd9, 0x54, 0x54);
    pub const BLUE: Color32 = Color32::from_rgb(0x3f, 0x7f, 0xbf);
    pub const GREEN: Color32 = Color32::from_rgb(0x4c, 0xbf, 0x6a);
    pub const AMBER: Color32 = Color32::from_rgb(0xe0, 0xa5, 0x26);
    pub const BACKGROUND: Color32 = Color32::from_rgb(0x16, 0x18, 0x1c);
    pub const RAISED: Color32 = Color32::from_rgb(0x1f, 0x22, 0x27);
    pub const PANEL: Color32 = Color32::from_rgb(0x26, 0x2a, 0x30);
    pub const PANEL_HOVER: Color32 = Color32::from_rgb(0x2e, 0x33, 0x3a);
    /// rgba(255, 255, 255, 0.08) on the panels.
    pub const BORDER: Color32 = Color32::from_rgb(0x36, 0x39, 0x3e);
    pub const TEXT: Color32 = Color32::from_rgb(0xf0, 0xf0, 0xf0);
    pub const MUTED: Color32 = Color32::from_rgb(0x9a, 0xa0, 0xa8);
    /// The HUD's muted text.
    pub const ICON: Color32 = Color32::from_rgb(0xbf, 0xbf, 0xbf);
}

/// The button for what a window is there for, in TacAM red.
pub fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(text).color(Color32::WHITE)).fill(tacam::RED)
}

pub fn set_appearance(ctx: &egui::Context, appearance: Appearance) {
    ctx.set_theme(match appearance {
        Appearance::System => ThemePreference::System,
        Appearance::Light => ThemePreference::Light,
        Appearance::Dark => ThemePreference::Dark,
    });
}

/// Windows tells egui whether it is light or dark, X11 does not: ask the desktop's
/// settings portal there. Without an answer it is dark.
pub fn ask_desktop(ctx: &egui::Context) {
    if cfg!(windows) {
        return;
    }
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let answer = std::process::Command::new("dbus-send")
            .args(["--session", "--print-reply=literal", "--reply-timeout=2000"])
            .arg("--dest=org.freedesktop.portal.Desktop")
            .arg("/org/freedesktop/portal/desktop")
            .arg("org.freedesktop.portal.Settings.Read")
            .args(["string:org.freedesktop.appearance", "string:color-scheme"])
            .output();
        let Ok(answer) = answer else { return };
        let theme = portal_theme(&String::from_utf8_lossy(&answer.stdout));
        if ctx.options(|o| o.fallback_theme) != theme {
            ctx.options_mut(|o| o.fallback_theme = theme);
            ctx.request_repaint();
        }
    });
}

/// 1 = prefers dark, 2 = prefers light, 0 = no preference, which desktops show as light.
fn portal_theme(answer: &str) -> Theme {
    match answer.split_whitespace().last() {
        Some("0" | "2") => Theme::Light,
        _ => Theme::Dark,
    }
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

/// For text that stands out. egui's own `strong` takes the white of pressed buttons, which nobody
/// can read on the light window.
pub fn strong_color(visuals: &Visuals) -> Color32 {
    match visuals.dark_mode {
        true => visuals.strong_text_color(),
        false => Color32::BLACK,
    }
}

pub fn strong(ui: &Ui, text: impl Into<String>) -> RichText {
    RichText::new(text).color(strong_color(ui.visuals()))
}

pub fn install(ctx: &egui::Context) {
    let mut light = Visuals::light();
    light.panel_fill = Color32::from_rgb(240, 241, 244);
    light.window_fill = Color32::from_rgb(246, 247, 249);
    light.extreme_bg_color = Color32::WHITE;
    light.hyperlink_color = tacam::BLUE;
    let mut dark = Visuals::dark();
    dark.panel_fill = tacam::RAISED;
    dark.window_fill = tacam::PANEL;
    dark.extreme_bg_color = tacam::BACKGROUND;
    dark.faint_bg_color = Color32::from_rgb(0x23, 0x26, 0x2c);
    dark.hyperlink_color = Color32::from_rgb(110, 165, 220);
    dark.window_stroke = Stroke::new(1.0_f32, tacam::BORDER);
    let w = &mut dark.widgets;
    w.noninteractive.bg_fill = tacam::RAISED;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, tacam::BORDER);
    (w.inactive.bg_fill, w.inactive.weak_bg_fill) = (tacam::PANEL_HOVER, tacam::PANEL_HOVER);
    (w.hovered.bg_fill, w.hovered.weak_bg_fill) = (tacam::PANEL_HOVER, tacam::PANEL_HOVER);
    w.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_gray(0x5a));
    for (theme, mut visuals, text, border) in [
        (Theme::Light, light, 25, 190),
        (Theme::Dark, dark, tacam::TEXT.r(), 0x3c),
    ] {
        // Chosen tabs, toggles and selected text: TacAM red with white writing.
        visuals.selection.bg_fill = tacam::RED;
        visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
        visuals.text_cursor.stroke.color = tacam::RED_LIGHT;
        let w = &mut visuals.widgets;
        for state in [
            &mut w.noninteractive,
            &mut w.inactive,
            &mut w.hovered,
            &mut w.active,
            &mut w.open,
        ] {
            state.corner_radius = CornerRadius::same(5);
            state.fg_stroke.color = Color32::from_gray(text);
        }
        // Pressed and open: TacAM red.
        for state in [&mut w.active, &mut w.open] {
            (state.bg_fill, state.weak_bg_fill) = (tacam::RED, tacam::RED);
            state.fg_stroke.color = Color32::WHITE;
            state.bg_stroke = Stroke::new(1.0_f32, tacam::RED_LIGHT);
        }
        if theme == Theme::Dark {
            w.noninteractive.fg_stroke.color = Color32::from_gray(0xd8);
        }
        w.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_gray(border));
        visuals.window_corner_radius = CornerRadius::same(6);
        visuals.menu_corner_radius = CornerRadius::same(5);
        ctx.set_visuals_of(theme, visuals);
    }
    ctx.all_styles_mut(|s| {
        s.text_styles
            .insert(TextStyle::Small, FontId::proportional(11.5));
        s.spacing.interact_size.y = 24.0;
        s.spacing.item_spacing = Vec2::new(6.0, 6.0);
        s.spacing.window_margin = Margin::same(14);
        s.spacing.button_padding = Vec2::new(8.0, 4.0);
    });
    ctx.set_fonts(fonts());
}

/// Windows' own interface font if there is one, egui's built-in fonts for the rest, and fonts
/// of the system for what those lack: names of channels are full of lines, stars and brackets.
fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let dir = std::env::var_os("WINDIR").map(|d| PathBuf::from(d).join("Fonts"));
    let mut add = |family: FontFamily, file: &str| {
        let mut names = fallback.clone();
        if let Some(data) = dir.as_ref().and_then(|d| std::fs::read(d.join(file)).ok()) {
            fonts
                .font_data
                .insert(file.into(), Arc::new(FontData::from_owned(data)));
            names.insert(0, file.into());
        }
        fonts.families.insert(family, names);
    };
    add(FontFamily::Proportional, "segoeui.ttf");
    add(FontFamily::Name("bold".into()), "segoeuib.ttf");
    for (path, index, sample) in more_fonts() {
        let name = format!("{} {index}", path.display());
        if fonts.font_data.contains_key(&name) {
            continue;
        }
        let Ok(data) = std::fs::read(&path) else {
            continue;
        };
        if !has_character(&data, index, sample) {
            continue;
        }
        let mut font = FontData::from_owned(data);
        font.index = index;
        fonts.font_data.insert(name.clone(), Arc::new(font));
        for names in fonts.families.values_mut() {
            names.push(name.clone());
        }
    }
    fonts
}

/// Whether egui can read the font and gets this character from it.
fn has_character(data: &[u8], index: u32, character: char) -> bool {
    FontRef::try_from_slice_and_index(data, index).is_ok_and(|f| f.glyph_id(character).0 != 0)
}

/// File, number of the font in it, and a character it is there for.
#[cfg(windows)]
fn more_fonts() -> Vec<(PathBuf, u32, char)> {
    let Some(dir) = std::env::var_os("WINDIR") else {
        return Vec::new();
    };
    let dir = PathBuf::from(dir).join("Fonts");
    vec![
        (dir.join("seguisym.ttf"), 0, '╠'),
        (dir.join("msgothic.ttc"), 0, '《'),
    ]
}

/// Every desktop has fontconfig, but not the same fonts.
#[cfg(not(windows))]
fn more_fonts() -> Vec<(PathBuf, u32, char)> {
    let find = |character: char| {
        let output = std::process::Command::new("fc-match")
            .args(["-f", "%{index} %{file}"])
            .arg(format!(":charset={:x}", character as u32))
            .output()
            .ok()?;
        let text = String::from_utf8(output.stdout).ok()?;
        let (index, file) = text.split_once(' ')?;
        // The upper half says which style of a variable font: egui takes the normal one.
        let index = index.parse::<u32>().ok()? & 0xffff;
        Some((file.into(), index, character))
    };
    ['╠', '《', '٠'].into_iter().filter_map(find).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_fonts_are_left_out() {
        let fonts = FontDefinitions::default();
        let font = &fonts.font_data["Ubuntu-Light"].font;
        assert!(has_character(font, 0, 'ä'));
        assert!(!has_character(font, 0, '╠'), "the reason for more fonts");
        assert!(!has_character(font, 1, 'ä'));
        assert!(!has_character(b"no font", 0, 'ä'));
    }

    #[test]
    fn strong_text_can_be_read_in_both_themes() {
        let ctx = egui::Context::default();
        install(&ctx);
        for theme in [Theme::Light, Theme::Dark] {
            let visuals = &ctx.style_of(theme).visuals;
            let text = i32::from(strong_color(visuals).r());
            for back in [visuals.panel_fill, visuals.window_fill] {
                let distance = (text - i32::from(back.r())).abs();
                assert!(distance > 150, "{theme:?}: {text} on {back:?}");
            }
        }
    }

    #[test]
    fn desktop_theme() {
        let answer = |n| format!("   variant       variant          uint32 {n}\n");
        assert_eq!(portal_theme(&answer(1)), Theme::Dark);
        assert_eq!(portal_theme(&answer(2)), Theme::Light);
        assert_eq!(portal_theme(&answer(0)), Theme::Light);
        assert_eq!(portal_theme(""), Theme::Dark);
    }
}
