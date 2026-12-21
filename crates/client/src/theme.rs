//! Colors, spacing and fonts.

use std::{path::PathBuf, sync::Arc};

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke,
    TextStyle, Theme, ThemePreference, Vec2, Visuals,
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
}

pub fn palette(ui: &egui::Ui) -> Palette {
    if ui.visuals().dark_mode {
        Palette {
            dim: tacam::MUTED,
            icon: Color32::from_rgb(140, 175, 215),
            channel: tacam::AMBER,
            idle: tacam::BLUE,
            talking: Color32::from_rgb(110, 200, 255),
            error: tacam::RED_LIGHT,
            warning: tacam::AMBER,
            good: tacam::GREEN,
        }
    } else {
        Palette {
            dim: Color32::from_gray(100),
            icon: tacam::NAVY,
            channel: Color32::from_rgb(200, 140, 10),
            idle: tacam::BLUE,
            talking: Color32::from_rgb(25, 150, 235),
            error: tacam::RED,
            warning: Color32::from_rgb(150, 95, 0),
            good: Color32::from_rgb(30, 130, 65),
        }
    }
}

/// The colors of TacAM, as in its HUD and control panel.
mod tacam {
    use eframe::egui::Color32;

    pub const RED: Color32 = Color32::from_rgb(0xc1, 0x3a, 0x3a);
    pub const RED_LIGHT: Color32 = Color32::from_rgb(0xd9, 0x54, 0x54);
    pub const BLUE: Color32 = Color32::from_rgb(0x3f, 0x7f, 0xbf);
    pub const NAVY: Color32 = Color32::from_rgb(0x1a, 0x3a, 0x5c);
    pub const GREEN: Color32 = Color32::from_rgb(0x4c, 0xbf, 0x6a);
    pub const AMBER: Color32 = Color32::from_rgb(0xe0, 0xa5, 0x26);
    pub const BACKGROUND: Color32 = Color32::from_rgb(0x16, 0x18, 0x1c);
    pub const RAISED: Color32 = Color32::from_rgb(0x1f, 0x22, 0x27);
    pub const PANEL: Color32 = Color32::from_rgb(0x26, 0x2a, 0x30);
    pub const PANEL_HOVER: Color32 = Color32::from_rgb(0x2e, 0x33, 0x3a);
    pub const TEXT: Color32 = Color32::from_rgb(0xf0, 0xf0, 0xf0);
    pub const MUTED: Color32 = Color32::from_rgb(0x9a, 0xa0, 0xa8);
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

pub fn install(ctx: &egui::Context) {
    let mut light = Visuals::light();
    light.panel_fill = Color32::from_rgb(240, 241, 244);
    light.window_fill = Color32::from_rgb(246, 247, 249);
    light.extreme_bg_color = Color32::WHITE;
    light.selection.bg_fill = Color32::from_rgb(205, 222, 240);
    light.selection.stroke = Stroke::new(1.0_f32, tacam::NAVY);
    light.hyperlink_color = tacam::NAVY;
    light.text_cursor.stroke.color = tacam::RED;
    let mut dark = Visuals::dark();
    dark.panel_fill = tacam::RAISED;
    dark.window_fill = tacam::PANEL;
    dark.extreme_bg_color = tacam::BACKGROUND;
    dark.faint_bg_color = Color32::from_rgb(0x23, 0x26, 0x2c);
    dark.selection.bg_fill = tacam::NAVY;
    dark.selection.stroke = Stroke::new(1.0_f32, tacam::TEXT);
    dark.hyperlink_color = Color32::from_rgb(110, 165, 220);
    dark.text_cursor.stroke.color = tacam::RED_LIGHT;
    dark.window_stroke = Stroke::new(1.0_f32, Color32::from_rgb(0x34, 0x39, 0x40));
    let w = &mut dark.widgets;
    w.noninteractive.bg_fill = tacam::RAISED;
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(0x34, 0x39, 0x40));
    (w.inactive.bg_fill, w.inactive.weak_bg_fill) = (tacam::PANEL, tacam::PANEL);
    (w.hovered.bg_fill, w.hovered.weak_bg_fill) = (tacam::PANEL_HOVER, tacam::PANEL_HOVER);
    // Pressed and open buttons in TacAM red.
    for state in [&mut w.active, &mut w.open] {
        (state.bg_fill, state.weak_bg_fill) = (tacam::RED, tacam::RED);
    }
    w.hovered.bg_stroke = Stroke::new(1.0_f32, tacam::BLUE);
    for (theme, mut visuals, text, border) in [
        (Theme::Light, light, 25, 190),
        (Theme::Dark, dark, 0xf0, 0x40),
    ] {
        let w = &mut visuals.widgets;
        for state in [
            &mut w.noninteractive,
            &mut w.inactive,
            &mut w.hovered,
            &mut w.active,
            &mut w.open,
        ] {
            state.corner_radius = CornerRadius::same(3);
            state.fg_stroke.color = Color32::from_gray(text);
        }
        if theme == Theme::Dark {
            w.noninteractive.fg_stroke.color = Color32::from_gray(0xd8);
        }
        w.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_gray(border));
        visuals.window_corner_radius = CornerRadius::same(5);
        visuals.menu_corner_radius = CornerRadius::same(3);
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

/// Windows' own interface font if there is one, egui's built-in font for the rest.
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
    fonts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_theme() {
        let answer = |n| format!("   variant       variant          uint32 {n}\n");
        assert_eq!(portal_theme(&answer(1)), Theme::Dark);
        assert_eq!(portal_theme(&answer(2)), Theme::Light);
        assert_eq!(portal_theme(&answer(0)), Theme::Light);
        assert_eq!(portal_theme(""), Theme::Dark);
    }
}
