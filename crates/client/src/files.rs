//! The system's dialogs to open and save files. They block, so they need their own thread.

use std::path::PathBuf;
#[cfg(windows)]
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};

use anyhow::Result;

/// What the dialog offers, such as `("Pictures", &["png", "jpg"])`.
pub type Filter = (&'static str, &'static [&'static str]);

/// The VoxDen window, so that dialogs open in front of it and in its middle.
#[cfg(windows)]
static OWNER: AtomicIsize = AtomicIsize::new(0);

/// Called once with the main window.
pub fn set_owner(window: &impl raw_window_handle::HasWindowHandle) {
    #[cfg(windows)]
    if let Ok(handle) = window.window_handle() {
        if let raw_window_handle::RawWindowHandle::Win32(win32) = handle.as_raw() {
            OWNER.store(win32.hwnd.get(), Relaxed);
        }
    }
    #[cfg(not(windows))]
    let _ = window;
}

/// The VoxDen window as a number, 0 before it exists.
#[cfg(windows)]
pub fn main_window() -> isize {
    OWNER.load(Relaxed)
}

/// `None` = cancelled.
pub fn open(title: &str, filter: Filter) -> Result<Option<PathBuf>> {
    dialog(title, filter, None)
}

/// Asks where to save, starting with `name`. `None` = cancelled.
pub fn save(title: &str, filter: Filter, name: &str) -> Result<Option<PathBuf>> {
    dialog(title, filter, Some(name))
}

#[cfg(windows)]
fn dialog(title: &str, (kind, endings): Filter, save: Option<&str>) -> Result<Option<PathBuf>> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Controls::Dialogs::{
        CommDlgExtendedError, GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST,
        OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OPENFILENAMEW,
    };
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
    let pattern = endings
        .iter()
        .map(|e| format!("*.{e}"))
        .collect::<Vec<_>>()
        .join(";");
    let filter: Vec<u16> = format!("{kind}\0{pattern}\0\0").encode_utf16().collect();
    let title = wide(title);
    let ending = wide(endings.first().copied().unwrap_or(""));
    let mut file = [0u16; 4096];
    if let Some(name) = save {
        for (slot, c) in file.iter_mut().zip(name.encode_utf16().take(4000)) {
            *slot = c;
        }
    }
    // SAFETY: all fields may be zero.
    let mut dialog: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    dialog.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    dialog.hwndOwner = OWNER.load(Relaxed) as _;
    dialog.lpstrFilter = filter.as_ptr();
    dialog.lpstrTitle = title.as_ptr();
    dialog.lpstrFile = file.as_mut_ptr();
    dialog.nMaxFile = file.len() as u32;
    dialog.lpstrDefExt = ending.as_ptr();
    dialog.Flags = OFN_HIDEREADONLY | OFN_NOCHANGEDIR;
    // SAFETY: the strings end with zeros and live until the call returns.
    let chosen = unsafe {
        if save.is_some() {
            dialog.Flags |= OFN_OVERWRITEPROMPT;
            GetSaveFileNameW(&mut dialog)
        } else {
            dialog.Flags |= OFN_FILEMUSTEXIST;
            GetOpenFileNameW(&mut dialog)
        }
    };
    if chosen == 0 {
        // SAFETY: no conditions.
        let error = unsafe { CommDlgExtendedError() };
        anyhow::ensure!(
            error == 0,
            "the dialog for files does not open (error {error})"
        );
        return Ok(None);
    }
    let end = file.iter().position(|c| *c == 0).unwrap_or(file.len());
    Ok(Some(std::ffi::OsString::from_wide(&file[..end]).into()))
}

#[cfg(not(windows))]
fn dialog(title: &str, (kind, endings): Filter, save: Option<&str>) -> Result<Option<PathBuf>> {
    let pattern = endings
        .iter()
        .map(|e| format!("*.{e}"))
        .collect::<Vec<_>>()
        .join(" ");
    let mut zenity = vec![
        "--file-selection".to_string(),
        format!("--title={title}"),
        format!("--file-filter={kind} | {pattern}"),
    ];
    let mut kdialog = vec![];
    match save {
        Some(name) => {
            zenity.extend(["--save".into(), "--confirm-overwrite".into()]);
            zenity.push(format!("--filename={name}"));
            kdialog.extend(["--getsavefilename".into(), name.to_string()]);
        }
        None => kdialog.extend(["--getopenfilename".into(), ".".into()]),
    }
    kdialog.push(pattern);
    for (program, arguments) in [("zenity", zenity), ("kdialog", kdialog)] {
        if let Ok(answer) = std::process::Command::new(program).args(arguments).output() {
            let path = String::from_utf8_lossy(&answer.stdout);
            let path = path.trim_end_matches('\n');
            return Ok((!path.is_empty()).then(|| path.into()));
        }
    }
    anyhow::bail!("install zenity or kdialog to choose a file, or drop it onto this window")
}
