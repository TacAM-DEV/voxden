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
            dim: Color32::from_gray(150),
            icon: Color32::from_rgb(160, 185, 225),
            channel: Color32::from_rgb(242, 183, 5),
            idle: Color32::from_rgb(105, 130, 185),
            talking: Color32::from_rgb(90, 200, 255),
            error: Color32::from_rgb(240, 110, 110),
            warning: Color32::from_rgb(235, 190, 80),
            good: Color32::from_rgb(90, 205, 130),
        }
    } else {
        Palette {
            dim: Color32::from_gray(105),
            icon: Color32::from_rgb(53, 84, 154),
            channel: Color32::from_rgb(230, 165, 0),
            idle: Color32::from_rgb(95, 120, 170),
            talking: Color32::from_rgb(30, 170, 250),
            error: Color32::from_rgb(190, 35, 35),
            warning: Color32::from_rgb(150, 95, 0),
            good: Color32::from_rgb(20, 125, 60),
        }
    }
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
    light.selection.bg_fill = Color32::from_rgb(200, 224, 250);
    light.selection.stroke = Stroke::new(1.0_f32, Color32::from_rgb(40, 90, 170));
    let mut dark = Visuals::dark();
    dark.panel_fill = Color32::from_rgb(38, 41, 48);
    dark.window_fill = Color32::from_rgb(44, 47, 55);
    dark.extreme_bg_color = Color32::from_rgb(27, 29, 34);
    dark.selection.bg_fill = Color32::from_rgb(50, 80, 125);
    for (theme, mut visuals, text, border) in
        [(Theme::Light, light, 25, 190), (Theme::Dark, dark, 225, 75)]
    {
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
