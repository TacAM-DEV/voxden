#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod actions;
mod admin;
mod app;
mod audio;
mod badges;
mod banner;
mod bbcode;
mod chat;
mod controller;
mod description;
mod drag;
mod files;
mod german;
mod graph;
mod hotkey;
mod icons;
mod identity;
#[cfg(windows)]
mod inherited;
mod keys;
mod lang;
mod licenses;
mod link;
mod logfile;
mod permissions;
mod profile;
mod remote;
mod scheme;
mod settings;
mod soundpack;
mod sounds;
mod speech;
mod theme;
mod tray;
mod ts3;
mod ts3_hotkeys;
mod update;
mod window;

use std::{io::Write, process::ExitCode};

use eframe::egui;
use voxden_proto::APP_NAME;

fn main() -> ExitCode {
    // First of all, before the program has connections of its own.
    #[cfg(windows)]
    inherited::close_sockets();
    let first = std::env::args_os().nth(1);
    let first = first.map(|a| a.to_string_lossy().into_owned());
    if first.as_deref() == Some("--list-audio") {
        print!("{}", audio::describe_devices());
        return ExitCode::SUCCESS;
    }
    if first.as_deref() == Some("--take-over-ts3") {
        let parts = std::env::args().nth(2).unwrap_or_default();
        return ts3::run(&parts);
    }
    // Everything behind the link is ignored: a link must not be able to add options.
    let link = first.filter(|a| link::is_link(a));
    if link.as_deref().is_some_and(link::hand_over) {
        return ExitCode::SUCCESS;
    }
    log_panics();
    logfile::open();
    ts3::take_over_if_asked();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_icon(app::logo())
            .with_inner_size([860.0, 600.0])
            .with_min_inner_size([560.0, 400.0]),
        ..Default::default()
    };
    let result = eframe::run_native(
        APP_NAME,
        options,
        Box::new(|cc| {
            files::set_owner(cc);
            Ok(Box::new(app::App::new(&cc.egui_ctx, link)?))
        }),
    );
    if let Err(e) = result {
        fatal(&format!("{APP_NAME} could not start: {e}"));
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

/// The release build has no console, so a crash would otherwise leave no trace.
fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let path = voxden_remote::config_dir().join("crash.log");
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(file, "{} {info}", env!("CARGO_PKG_VERSION"));
        }
        logfile::problem(&format!("crashed: {info}"));
        default(info);
    }));
}

fn fatal(text: &str) {
    eprintln!("{text}");
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (text, title) = (wide(text), wide(APP_NAME));
        // SAFETY: both strings are NUL-terminated and live until the call returns.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                MB_ICONERROR,
            )
        };
    }
}
