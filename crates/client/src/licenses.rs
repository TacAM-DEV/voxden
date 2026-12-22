//! The license of VoxDen and those of the libraries in it: the program is also handed out as a
//! single file, without texts beside it.

use eframe::egui::{Label, RichText, ScrollArea, TextStyle, TextWrapMode, Ui};

use crate::lang::tr;

const OWN: &str = include_str!("../../../LICENSE");
const LIBRARIES: &str = include_str!(concat!(env!("OUT_DIR"), "/third-party.txt"));

pub struct Licenses {
    pub open: bool,
    libraries: bool,
    /// Cut once: there are thousands of lines, and only the visible ones are drawn.
    lines: [Vec<&'static str>; 2],
}

impl Default for Licenses {
    fn default() -> Self {
        Self {
            open: false,
            libraries: false,
            lines: [OWN, LIBRARIES].map(|text| text.lines().collect()),
        }
    }
}

impl Licenses {
    pub fn ui(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.libraries, false, "VoxDen");
            ui.selectable_value(&mut self.libraries, true, tr("Libraries"));
        });
        ui.separator();
        let lines = &self.lines[usize::from(self.libraries)];
        let height = ui.text_style_height(&TextStyle::Monospace);
        ScrollArea::both()
            .id_salt(self.libraries)
            .auto_shrink(false)
            .show_rows(ui, height, lines.len(), |ui, rows| {
                for line in &lines[rows] {
                    let text = RichText::new(*line).monospace();
                    ui.add(Label::new(text).wrap_mode(TextWrapMode::Extend));
                }
            });
    }
}
