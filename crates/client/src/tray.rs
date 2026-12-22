//! The icon in the notification area next to the clock. It shows whether you are talking,
//! muted, have the sound off or are away, and its menu has the same switches as the window.
//! It runs in its own thread, so it keeps working while the window is hidden.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        Arc,
    },
    time::Duration,
};

use eframe::egui;
use voxden_remote::Action;

use crate::{actions, controller::Phase, controller::Shared, lang::tr};

/// How often the icon looks at the state.
const TICK: Duration = Duration::from_millis(100);

/// What the icon shows, the most important first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Offline,
    Deafened,
    Muted,
    Talking,
    Away,
    Idle,
}

impl Look {
    fn png(self) -> &'static [u8] {
        match self {
            Look::Offline => include_bytes!("../../../assets/tray/offline.png"),
            Look::Deafened => include_bytes!("../../../assets/tray/deafened.png"),
            Look::Muted => include_bytes!("../../../assets/tray/muted.png"),
            Look::Talking => include_bytes!("../../../assets/tray/talking.png"),
            Look::Away => include_bytes!("../../../assets/tray/away.png"),
            Look::Idle => include_bytes!("../../../assets/tray/idle.png"),
        }
    }

    fn text(self) -> &'static str {
        match self {
            Look::Offline => tr("Not connected"),
            Look::Deafened => tr("Sound off"),
            Look::Muted => tr("Microphone muted"),
            Look::Talking => tr("Talking"),
            Look::Away => tr("Away"),
            Look::Idle => tr("Connected"),
        }
    }
}

#[cfg(windows)]
const ALL: [Look; 6] = [
    Look::Offline,
    Look::Deafened,
    Look::Muted,
    Look::Talking,
    Look::Away,
    Look::Idle,
];

/// What the icon shows and its tooltip.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Status {
    look: Look,
    /// The server, while connected.
    server: Option<String>,
}

impl Status {
    fn of(shared: &Shared) -> Self {
        let online = matches!(*shared.phase.lock().unwrap(), Phase::Online);
        let server = online.then(|| shared.room.lock().unwrap().server_name.clone());
        let look = if !online {
            Look::Offline
        } else if shared.deafened.load(Relaxed) {
            Look::Deafened
        } else if shared.muted.load(Relaxed) || !shared.may_talk() {
            Look::Muted
        } else if shared.sending.load(Relaxed) {
            Look::Talking
        } else if shared.away.lock().unwrap().is_some() {
            Look::Away
        } else {
            Look::Idle
        };
        Self { look, server }
    }

    fn tooltip(&self) -> String {
        match &self.server {
            Some(server) => format!("VoxDen – {server}\n{}", self.look.text()),
            None => format!("VoxDen\n{}", self.look.text()),
        }
    }
}

/// The entries of the menu. 0 means nothing on Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Show = 1,
    Microphone,
    Speakers,
    Away,
    Quit,
}

impl Item {
    const ALL: [Item; 5] = [
        Item::Show,
        Item::Microphone,
        Item::Speakers,
        Item::Away,
        Item::Quit,
    ];

    fn label(self) -> &'static str {
        match self {
            Item::Show => tr("Show VoxDen"),
            Item::Microphone => tr("Mute microphone"),
            Item::Speakers => tr("Turn the sound off"),
            Item::Away => tr("Away"),
            Item::Quit => tr("Quit"),
        }
    }
}

/// What the menu shows next to its entries.
struct Checks {
    muted: bool,
    deafened: bool,
    away: bool,
    may_be_away: bool,
}

impl Checks {
    fn of(shared: &Shared) -> Self {
        let online = matches!(*shared.phase.lock().unwrap(), Phase::Online);
        Self {
            muted: shared.muted.load(Relaxed),
            deafened: shared.deafened.load(Relaxed),
            away: shared.away.lock().unwrap().is_some(),
            may_be_away: online && shared.room.lock().unwrap().has_chat(),
        }
    }
}

/// What the tray and the window share.
struct Common {
    shared: Arc<Shared>,
    ctx: egui::Context,
    /// The user wants to quit, so closing the window must not hide it in the tray.
    quit: AtomicBool,
    /// The icon is there, so the window may hide in the tray.
    shown: AtomicBool,
}

impl Common {
    fn act(&self, item: Item) {
        match item {
            Item::Show => show_window(&self.ctx),
            Item::Microphone => actions::perform(&Action::ToggleMicrophone, &self.shared),
            Item::Speakers => actions::perform(&Action::ToggleSpeakers, &self.shared),
            Item::Away => {
                let away = self.shared.away.lock().unwrap().is_some();
                self.shared.set_away((!away).then(String::new));
            }
            Item::Quit => {
                self.quit.store(true, Relaxed);
                // A hidden window gets no more frames, so it could not close.
                show_window(&self.ctx);
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        self.ctx.request_repaint();
    }
}

pub struct Tray {
    common: Arc<Common>,
}

impl Tray {
    pub fn spawn(shared: Arc<Shared>, ctx: egui::Context) -> Self {
        let common = Arc::new(Common {
            shared,
            ctx,
            quit: AtomicBool::new(false),
            shown: AtomicBool::new(false),
        });
        let thread = common.clone();
        let spawned = std::thread::Builder::new()
            .name("tray".into())
            .spawn(move || {
                if let Err(e) = platform::run(thread.clone()) {
                    thread.shown.store(false, Relaxed);
                    crate::logfile::problem(&format!("No icon in the tray: {e:#}"));
                }
            });
        if let Err(e) = spawned {
            crate::logfile::problem(&format!("No icon in the tray: {e}"));
        }
        Self { common }
    }

    /// The icon is there, so the window can hide in the tray.
    pub fn shown(&self) -> bool {
        self.common.shown.load(Relaxed)
    }

    /// Quit for real: closing the window ends VoxDen.
    pub fn quit(&self, ctx: &egui::Context) {
        self.common.quit.store(true, Relaxed);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    pub fn quitting(&self) -> bool {
        self.common.quit.load(Relaxed)
    }

    pub fn hide_window(&self, ctx: &egui::Context) {
        hide_window(ctx);
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        platform::remove();
    }
}

/// Decodes the picture of a look at the size the tray wants.
fn pixels(look: Look, size: u32) -> image::RgbaImage {
    let picture = image::load_from_memory_with_format(look.png(), image::ImageFormat::Png)
        .expect("the tray pictures are PNG")
        .into_rgba8();
    if picture.width() == size {
        return picture;
    }
    image::imageops::resize(&picture, size, size, image::imageops::FilterType::Lanczos3)
}

#[cfg(windows)]
pub fn show_window(_ctx: &egui::Context) {
    platform::show_main_window();
}

#[cfg(windows)]
fn hide_window(_ctx: &egui::Context) {
    platform::hide_main_window();
}

#[cfg(not(windows))]
pub fn show_window(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
}

#[cfg(not(windows))]
fn hide_window(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
}

#[cfg(windows)]
mod platform {
    //! `Shell_NotifyIconW` with a hidden window of its own that gets the clicks.

    use std::{
        cell::RefCell,
        ptr::{null, null_mut},
        sync::{
            atomic::{AtomicIsize, AtomicU32, Ordering::Relaxed},
            Arc,
        },
    };

    use anyhow::{bail, Result};
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        Graphics::Gdi::{
            CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
            DIB_RGB_COLORS,
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
                NOTIFYICONDATAW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
                DestroyMenu, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics,
                IsIconic, PostMessageW, RegisterClassW, RegisterWindowMessageW,
                SetForegroundWindow, SetMenuDefaultItem, SetTimer, ShowWindowAsync, TrackPopupMenu,
                TranslateMessage, HICON, ICONINFO, MF_CHECKED, MF_GRAYED, MF_SEPARATOR, MF_STRING,
                MSG, SM_CXSMICON, SW_HIDE, SW_RESTORE, SW_SHOW, TPM_NONOTIFY, TPM_RETURNCMD,
                TPM_RIGHTBUTTON, WM_APP, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
            },
        },
    };

    use super::{pixels, Checks, Common, Item, Status, ALL, TICK};

    /// The message the icon sends about clicks.
    const CLICKED: u32 = WM_APP + 1;
    const ICON_ID: u32 = 1;

    /// The hidden window of the tray, to remove the icon at the end.
    static TRAY_WINDOW: AtomicIsize = AtomicIsize::new(0);
    /// Explorer sends it after it started again; the icon must then be added again.
    static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

    struct Inner {
        common: Arc<Common>,
        icons: Vec<HICON>,
        /// `None` until the icon is there.
        status: Option<Status>,
    }

    thread_local! {
        static INNER: RefCell<Option<Inner>> = const { RefCell::new(None) };
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub fn run(common: Arc<Common>) -> Result<()> {
        let class = wide("VoxDenTray");
        // SAFETY: plain calls; the strings end with zeros and outlive the calls.
        let window = unsafe {
            let instance = GetModuleHandleW(null());
            let mut info: WNDCLASSW = std::mem::zeroed();
            info.lpfnWndProc = Some(window_proc);
            info.hInstance = instance;
            info.lpszClassName = class.as_ptr();
            RegisterClassW(&info);
            TASKBAR_CREATED.store(
                RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
                Relaxed,
            );
            // Not a message-only window: those miss "TaskbarCreated".
            let window = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if window.is_null() {
                bail!("cannot make a window for it");
            }
            window
        };
        TRAY_WINDOW.store(window as isize, Relaxed);
        // SAFETY: no arguments.
        let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64) as u32;
        let icons = ALL
            .iter()
            .map(|look| icon(*look, size))
            .collect::<Result<_>>()?;
        INNER.set(Some(Inner {
            common,
            icons,
            status: None,
        }));
        refresh(window);
        // SAFETY: the window belongs to this thread; the loop ends with the program.
        unsafe {
            SetTimer(window, 1, TICK.as_millis() as u32, None);
            let mut message: MSG = std::mem::zeroed();
            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        Ok(())
    }

    /// An icon from RGBA pixels: a 32-bit color bitmap with alpha and an empty mask.
    fn icon(look: super::Look, size: u32) -> Result<HICON> {
        let picture = pixels(look, size);
        let side = size as i32;
        // SAFETY: the header describes `size` × `size` top-down 32-bit pixels, which is what
        // `bits` points to after the call; the bitmaps are deleted once the icon has copies.
        unsafe {
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: side,
                biHeight: -side,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits = null_mut();
            let color =
                CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if color.is_null() || bits.is_null() {
                bail!("cannot make a bitmap");
            }
            let target = std::slice::from_raw_parts_mut(bits.cast::<u8>(), picture.len());
            for (to, from) in target
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(picture.pixels())
            {
                let [r, g, b, a] = from.0;
                to.copy_from_slice(&[b, g, r, a]);
            }
            // One bit per pixel, rows padded to 16 bits.
            let mask_bits = vec![0u8; size.div_ceil(16) as usize * 2 * size as usize];
            let mask = CreateBitmap(side, side, 1, 1, mask_bits.as_ptr().cast());
            let icon = CreateIconIndirect(&ICONINFO {
                fIcon: 1,
                xHotspot: 0,
                yHotspot: 0,
                hbmMask: mask,
                hbmColor: color,
            });
            DeleteObject(color);
            DeleteObject(mask);
            if icon.is_null() {
                bail!("cannot make an icon");
            }
            Ok(icon)
        }
    }

    fn data(window: HWND) -> NOTIFYICONDATAW {
        // SAFETY: all fields may be zero.
        let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = window;
        data.uID = ICON_ID;
        data
    }

    /// Adds the icon or shows a new state. Tries again on every tick until it worked.
    fn refresh(window: HWND) {
        INNER.with_borrow_mut(|inner| {
            let Some(inner) = inner else { return };
            let status = Status::of(&inner.common.shared);
            if inner.status.as_ref() == Some(&status) {
                return;
            }
            let mut data = data(window);
            data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            data.uCallbackMessage = CLICKED;
            data.hIcon = inner.icons[ALL.iter().position(|l| *l == status.look).unwrap_or(0)];
            for (to, from) in data.szTip[..127]
                .iter_mut()
                .zip(status.tooltip().encode_utf16())
            {
                *to = from;
            }
            let message = if inner.status.is_some() {
                NIM_MODIFY
            } else {
                NIM_ADD
            };
            // SAFETY: `data` is complete and lives for the call.
            if unsafe { Shell_NotifyIconW(message, &data) } != 0 {
                inner.status = Some(status);
                inner.common.shown.store(true, Relaxed);
            }
        });
    }

    fn menu(window: HWND) {
        let Some(common) = INNER.with_borrow(|inner| inner.as_ref().map(|i| i.common.clone()))
        else {
            return;
        };
        let checks = Checks::of(&common.shared);
        // SAFETY: the menu lives until it is destroyed below; the labels outlive each call.
        // Nothing is borrowed while the menu runs its own loop, which calls `window_proc`.
        let chosen = unsafe {
            let menu = CreatePopupMenu();
            for item in Item::ALL {
                let (checked, enabled) = match item {
                    Item::Microphone => (checks.muted, true),
                    Item::Speakers => (checks.deafened, true),
                    Item::Away => (checks.away, checks.may_be_away),
                    Item::Show | Item::Quit => (false, true),
                };
                if item == Item::Microphone || item == Item::Quit {
                    AppendMenuW(menu, MF_SEPARATOR, 0, null());
                }
                let mut flags = MF_STRING;
                if checked {
                    flags |= MF_CHECKED;
                }
                if !enabled {
                    flags |= MF_GRAYED;
                }
                AppendMenuW(menu, flags, item as usize, wide(item.label()).as_ptr());
            }
            SetMenuDefaultItem(menu, Item::Show as u32, 0);
            let mut point = POINT { x: 0, y: 0 };
            GetCursorPos(&mut point);
            // Without it the menu stays open when the user clicks elsewhere.
            SetForegroundWindow(window);
            let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY;
            let chosen = TrackPopupMenu(menu, flags, point.x, point.y, 0, window, null());
            PostMessageW(window, WM_NULL, 0, 0);
            DestroyMenu(menu);
            chosen
        };
        if let Some(item) = Item::ALL.into_iter().find(|i| *i as i32 == chosen) {
            common.act(item);
        }
    }

    unsafe extern "system" fn window_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_TIMER => refresh(window),
            CLICKED => match lparam as u32 {
                WM_LBUTTONUP => {
                    let common = INNER.with_borrow(|i| i.as_ref().map(|i| i.common.clone()));
                    if let Some(common) = common {
                        common.act(Item::Show);
                    }
                }
                WM_RBUTTONUP => menu(window),
                _ => {}
            },
            _ if message == TASKBAR_CREATED.load(Relaxed) && message != 0 => {
                INNER.with_borrow_mut(|inner| {
                    if let Some(inner) = inner {
                        inner.status = None;
                    }
                });
                refresh(window);
            }
            // SAFETY: passes on what it got.
            _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
        }
        0
    }

    /// Takes the icon away, so that none stays behind after VoxDen ended.
    pub fn remove() {
        let window = TRAY_WINDOW.swap(0, Relaxed);
        if window != 0 {
            // SAFETY: deleting needs only the window and the id.
            unsafe { Shell_NotifyIconW(NIM_DELETE, &data(window as HWND)) };
        }
    }

    fn main_window() -> HWND {
        crate::files::main_window() as HWND
    }

    pub fn show_main_window() {
        let window = main_window();
        if window.is_null() {
            return;
        }
        // SAFETY: async, so it never waits for the window's thread.
        unsafe {
            let how = if IsIconic(window) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            };
            ShowWindowAsync(window, how);
            SetForegroundWindow(window);
        }
    }

    pub fn hide_main_window() {
        let window = main_window();
        if !window.is_null() {
            // SAFETY: as above.
            unsafe { ShowWindowAsync(window, SW_HIDE) };
        }
    }
}

#[cfg(not(windows))]
mod platform {
    //! A StatusNotifierItem over D-Bus, as KDE, GNOME with AppIndicator and most others show.

    use std::sync::{atomic::Ordering::Relaxed, Arc};

    use anyhow::{Context, Result};
    use ksni::{blocking::TrayMethods, menu::StandardItem, MenuItem};

    use super::{pixels, Checks, Common, Item, Look, Status, TICK};

    struct Sni {
        common: Arc<Common>,
        status: Status,
    }

    fn pixmap(look: Look) -> ksni::Icon {
        let picture = pixels(look, 64);
        let mut data = Vec::with_capacity(picture.len());
        for pixel in picture.pixels() {
            let [r, g, b, a] = pixel.0;
            data.extend_from_slice(&[a, r, g, b]);
        }
        ksni::Icon {
            width: picture.width() as i32,
            height: picture.height() as i32,
            data,
        }
    }

    impl ksni::Tray for Sni {
        fn id(&self) -> String {
            "voxden".into()
        }

        fn title(&self) -> String {
            "VoxDen".into()
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            vec![pixmap(self.status.look)]
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            let tooltip = self.status.tooltip();
            let (title, description) = tooltip.split_once('\n').unwrap_or((&tooltip, ""));
            ksni::ToolTip {
                title: title.into(),
                description: description.into(),
                ..Default::default()
            }
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            self.common.act(Item::Show);
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            let checks = Checks::of(&self.common.shared);
            let mut menu = Vec::new();
            for item in Item::ALL {
                if item == Item::Microphone || item == Item::Quit {
                    menu.push(MenuItem::Separator);
                }
                let activate = Box::new(move |tray: &mut Self| tray.common.act(item));
                let checked = match item {
                    Item::Microphone => Some(checks.muted),
                    Item::Speakers => Some(checks.deafened),
                    Item::Away => Some(checks.away),
                    Item::Show | Item::Quit => None,
                };
                let enabled = item != Item::Away || checks.may_be_away;
                menu.push(match checked {
                    Some(checked) => ksni::menu::CheckmarkItem {
                        label: item.label().into(),
                        checked,
                        enabled,
                        activate,
                        ..Default::default()
                    }
                    .into(),
                    None => StandardItem {
                        label: item.label().into(),
                        enabled,
                        activate,
                        ..Default::default()
                    }
                    .into(),
                });
            }
            menu
        }
    }

    pub fn run(common: Arc<Common>) -> Result<()> {
        let status = Status::of(&common.shared);
        let handle = Sni {
            common: common.clone(),
            status: status.clone(),
        }
        .spawn()
        .context("the desktop shows no StatusNotifierItem")?;
        common.shown.store(true, Relaxed);
        let mut shown = status;
        while !handle.is_closed() {
            std::thread::sleep(TICK);
            let status = Status::of(&common.shared);
            if status != shown {
                shown = status.clone();
                handle.update(|tray| tray.status = status);
            }
        }
        common.shown.store(false, Relaxed);
        Ok(())
    }

    /// The icon goes with the connection to D-Bus when VoxDen ends.
    pub fn remove() {}
}
