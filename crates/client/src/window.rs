//! Bigger views open as windows of their own, next to the main one: they can be moved, also to
//! another screen, and stay open while the main window is used.

use std::sync::{Arc, OnceLock};

use eframe::egui::{self, IconData, Ui, Vec2, ViewportBuilder, ViewportClass, ViewportId};

use crate::lang::tr;

/// Shows `add` in a window of its own called `title` in English, `size` big at first. Closing it sets
/// `open` to false. Where the graphics backend cannot open another window, it is a window inside
/// the main one, as before.
pub fn show(
    ctx: &egui::Context,
    title: &str,
    size: Vec2,
    open: &mut bool,
    add: impl FnOnce(&mut Ui),
) {
    let mut add = Some(add);
    let builder = ViewportBuilder::default()
        .with_title(tr(title))
        .with_inner_size(size)
        .with_min_inner_size(size * 0.5)
        .with_icon(logo());
    // The same id for the same view, so it opens where the user left it, in any language.
    let id = ViewportId::from_hash_of(("own window", title));
    ctx.show_viewport_immediate(id, builder, |ctx, class| {
        if class == ViewportClass::Embedded {
            egui::Window::new(tr(title))
                .id(egui::Id::new(title))
                .open(&mut *open)
                .collapsible(false)
                .default_size(size)
                .show(ctx, |ui| {
                    if let Some(add) = add.take() {
                        add(ui);
                    }
                });
            return;
        }
        // The first frames may come before the system shows the window: draw again, so it is
        // not left empty.
        if ctx.cumulative_pass_nr() < 10 {
            ctx.request_repaint();
        }
        egui::CentralPanel::default().show(ctx, |ui| {
            if let Some(add) = add.take() {
                add(ui);
            }
        });
        if ctx.input(|i| i.viewport().close_requested()) {
            *open = false;
        }
    });
}

/// Decoded once: the windows ask for it on every frame.
fn logo() -> Arc<IconData> {
    static LOGO: OnceLock<Arc<IconData>> = OnceLock::new();
    LOGO.get_or_init(|| Arc::new(crate::app::logo())).clone()
}
