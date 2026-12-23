//! Looks for a new version and replaces the program with it. Only what is signed with the
//! owner's key is ever started, wherever it was downloaded from.

use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{bail, ensure, Context, Result};
use aws_lc_rs::{digest, signature};
use eframe::egui;
use serde::Deserialize;

use crate::lang::{tf, tr};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where the files of the latest release are. Another one can be built in.
const SOURCE: &str = match option_env!("VOXDEN_UPDATE_URL") {
    Some(url) => url,
    None => "https://github.com/TacAM-DEV/voxden/releases/latest/download",
};
/// The public part of the key that signs updates, in hexadecimal.
const KEY: &str = match option_env!("VOXDEN_UPDATE_KEY") {
    Some(key) => key,
    None => include_str!("../../../release/update-key.pub"),
};
/// A line with the signature in hexadecimal, then the signed JSON.
const MANIFEST: &str = "update.txt";
const PLATFORM: &str = if cfg!(windows) { "windows" } else { "linux" };
/// The setup, for a VoxDen installed for all users: it cannot replace itself there.
const SETUP: &str = "windows-setup";
/// The whole AppImage, for a VoxDen started from one: its program inside cannot be replaced.
/// Since 0.8.0.
const APPIMAGE: &str = "linux-appimage";

const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const MAX_PROGRAM_BYTES: u64 = 200 * 1024 * 1024;
/// A new version that ends with an error within this time is taken back.
const TRIAL: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct File {
    name: String,
    size: u64,
    sha256: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
struct Manifest {
    /// So that nothing else signed with the same key can pass as an update.
    product: String,
    version: String,
    files: BTreeMap<String, File>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    pub version: String,
    file: File,
    /// Since 0.5.0; only on Windows.
    setup: Option<File>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub enum State {
    #[default]
    Idle,
    Checking,
    /// There is nothing newer.
    Current,
    Available(Offer),
    /// How much of it is there, from 0 to 1.
    Loading(f32),
    Starting,
    /// The new version runs, this one can go.
    Done,
    Failed(String),
}

pub struct Updater {
    state: Arc<Mutex<State>>,
    ctx: egui::Context,
    /// Read at the start, as the file is renamed later.
    program: Option<PathBuf>,
}

impl Updater {
    pub fn new(ctx: egui::Context) -> Self {
        let program = program();
        if let Some(program) = program.clone() {
            std::thread::spawn(move || {
                clean_up(&program);
                show_version_in_apps(&program);
            });
        }
        Self {
            state: Arc::default(),
            ctx,
            program,
        }
    }

    pub fn state(&self) -> State {
        self.state.lock().unwrap().clone()
    }

    /// The program is about to be replaced.
    pub fn is_busy(&self) -> bool {
        matches!(
            self.state(),
            State::Loading(_) | State::Starting | State::Done
        )
    }

    pub fn forget(&self) {
        *self.state.lock().unwrap() = State::Idle;
    }

    /// `quiet` = the user did not ask, so do not bother them with errors.
    pub fn check(&self, quiet: bool) {
        {
            let mut state = self.state.lock().unwrap();
            if matches!(
                *state,
                State::Checking | State::Loading(_) | State::Starting | State::Done
            ) {
                return;
            }
            *state = State::Checking;
        }
        self.work(move |_| {
            let platform = if appimage().is_some() {
                APPIMAGE
            } else {
                PLATFORM
            };
            let found = load_manifest(SOURCE, KEY).and_then(|m| offer(&m, VERSION, platform));
            match found {
                Ok(Some(offer)) => State::Available(offer),
                _ if quiet => State::Idle,
                Ok(None) => State::Current,
                Err(e) => State::Failed(tf(
                    "Could not look for a new version: {e:#}",
                    &[&format!("{:#}", e)],
                )),
            }
        });
    }

    /// Call it only while not connected: the program ends when it worked.
    pub fn install(&self, offer: Offer) {
        let Some(program) = self.program.clone() else {
            return;
        };
        *self.state.lock().unwrap() = State::Loading(0.0);
        self.work(move |show| {
            let loading = |part| show(State::Loading(part));
            let result = if may_write_beside(&program) {
                download(SOURCE, &offer.file, &beside(&program, ".new"), &loading).and_then(|new| {
                    #[cfg(unix)]
                    fs::set_permissions(&new, fs::metadata(&program)?.permissions())?;
                    show(State::Starting);
                    replace(&program, &new, start, TRIAL)
                })
            } else {
                match &offer.setup {
                    Some(setup) => {
                        let path = std::env::temp_dir().join(&setup.name);
                        download(SOURCE, setup, &path, &loading).and_then(|setup| {
                            show(State::Starting);
                            let result = run_setup(&setup, &program);
                            let _ = fs::remove_file(&setup);
                            result?;
                            start(&program).context(tr("the new version does not start"))?;
                            Ok(())
                        })
                    }
                    None => Err(anyhow::anyhow!(
                        tr("VoxDen may not write to its folder; install the new version with its setup")
                    )),
                }
            };
            match result {
                Ok(()) => State::Done,
                Err(e) => State::Failed(tf("Update failed, nothing has changed: {e:#}", &[&format!("{:#}", e)])),
            }
        });
    }

    fn work(&self, job: impl FnOnce(&dyn Fn(State)) -> State + Send + 'static) {
        let (state, ctx) = (self.state.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let show = |new| {
                *state.lock().unwrap() = new;
                ctx.request_repaint();
            };
            let end = job(&show);
            show(end);
        });
    }
}

pub fn agent(https_only: bool, timeout: Duration) -> ureq::Agent {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(provider)
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(https_only)
        .user_agent("voxden")
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(timeout))
        .build()
        .into()
}

fn get(source: &str, name: &str) -> Result<ureq::Body> {
    // The tests have a server of their own.
    let https_only = !cfg!(test) && !source.starts_with("http://127.0.0.1");
    let agent = agent(https_only, Duration::from_secs(15 * 60));
    let response = agent.get(format!("{source}/{name}")).call();
    Ok(response
        .with_context(|| tf("cannot load {name}", &[&name]))?
        .into_body())
}

fn load_manifest(source: &str, key: &str) -> Result<Manifest> {
    let mut body = get(source, MANIFEST)?;
    let text = body
        .with_config()
        .limit(MAX_MANIFEST_BYTES)
        .read_to_string()?;
    check_manifest(&text, key)
}

fn check_manifest(text: &str, key: &str) -> Result<Manifest> {
    let (signature, signed) = text.split_once('\n').context(tr("this is not an update"))?;
    let key = unhex(key.trim()).context(tr("no valid key for updates is built in"))?;
    let signature = unhex(signature.trim()).context(tr("the update is not signed"))?;
    signature::UnparsedPublicKey::new(&signature::ED25519, key)
        .verify(signed.as_bytes(), &signature)
        .ok()
        .context(tr("the signature of the update is wrong"))?;
    let manifest: Manifest = serde_json::from_str(signed)?;
    ensure!(
        manifest.product == "voxden",
        tr("this is for another program")
    );
    Ok(manifest)
}

/// `None` if there is nothing newer for this system.
/// `platform` names the file to take: [`PLATFORM`] or [`APPIMAGE`].
fn offer(manifest: &Manifest, current: &str, platform: &str) -> Result<Option<Offer>> {
    let new = numbers(&manifest.version).context(tr("the update has no valid version"))?;
    let current = numbers(current).context(tr("this program has no valid version"))?;
    let file = manifest.files.get(platform);
    let Some(file) = file.filter(|_| new > current) else {
        return Ok(None);
    };
    let setup = manifest.files.get(SETUP).filter(|_| cfg!(windows));
    for file in [Some(file), setup].into_iter().flatten() {
        let is_plain = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
        ensure!(file.name.chars().all(is_plain), tr("bad file name"));
        ensure!(
            file.size <= MAX_PROGRAM_BYTES,
            tr("the update is too large")
        );
    }
    Ok(Some(Offer {
        version: manifest.version.clone(),
        file: file.clone(),
        setup: setup.cloned(),
    }))
}

/// The file to start for this VoxDen: the AppImage, or the program itself.
pub fn program() -> Option<PathBuf> {
    appimage().or_else(|| std::env::current_exe().ok())
}

/// The AppImage file this VoxDen runs from, if it was started from one. Its runtime says so in
/// `APPIMAGE` and `APPDIR`, but programs started from another AppImage inherit both: only if
/// this program lies inside `APPDIR` is it ours.
fn appimage() -> Option<PathBuf> {
    if cfg!(windows) {
        return None;
    }
    let program = std::env::current_exe().ok()?;
    let inside = PathBuf::from(std::env::var_os("APPDIR")?);
    let image = PathBuf::from(std::env::var_os("APPIMAGE")?);
    is_appimage_of(&program, &inside, &image).then_some(image)
}

fn is_appimage_of(program: &Path, inside: &Path, image: &Path) -> bool {
    inside.is_absolute() && program.starts_with(inside) && image.is_absolute() && image.is_file()
}

/// Whether the program can be replaced where it is: not so in "Program Files".
fn may_write_beside(program: &Path) -> bool {
    let probe = beside(program, ".new");
    let created = fs::File::create(&probe).is_ok();
    let _ = fs::remove_file(&probe);
    created
}

/// Runs the signed setup with administrator rights, which Windows asks the user for, and
/// waits until it has put the new version in place of `program`.
#[cfg(windows)]
fn run_setup(setup: &Path, program: &Path) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE},
        UI::{
            Shell::{
                ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    };
    let wide = |text: &std::ffi::OsStr| -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        text.encode_wide().chain([0]).collect()
    };
    let folder = program.parent().context(tr("the program has no folder"))?;
    // /D= must come last and without quotes.
    let mut parameters = std::ffi::OsString::from("/S /ALLUSERS /UPDATE /D=");
    parameters.push(folder);
    let (verb, file, parameters) = (
        wide("runas".as_ref()),
        wide(setup.as_os_str()),
        wide(&parameters),
    );
    // SAFETY: all fields may be zero; the strings end with zeros and outlive the call.
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    info.hwnd = crate::files::main_window() as _;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = parameters.as_ptr();
    info.nShow = SW_SHOWNORMAL;
    // SAFETY: as above; the process handle is closed below.
    unsafe {
        ensure!(
            ShellExecuteExW(&mut info) != 0 && !info.hProcess.is_null(),
            tr("the update needs administrator rights, as VoxDen is installed for all users")
        );
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        ensure!(code == 0, tf("the setup ended with error {code}", &[&code]));
    }
    Ok(())
}

#[cfg(not(windows))]
fn run_setup(_setup: &Path, _program: &Path) -> Result<()> {
    bail!(tr(
        "VoxDen may not write to its folder; install the new version there yourself"
    ))
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version
        .split('.')
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    parts.try_into().ok()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes();
    if digits.is_empty() || !digits.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    let byte = |pair: &[u8]| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok();
    digits.chunks(2).map(byte).collect()
}

/// "voxden.exe" to "voxden.exe.new", in the same folder so that it can be renamed.
fn beside(program: &Path, suffix: &str) -> PathBuf {
    let mut name = program.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Saves the file at `path` and returns it only if its content is the signed one.
fn download(source: &str, file: &File, path: &Path, show: &dyn Fn(f32)) -> Result<PathBuf> {
    let path = path.to_path_buf();
    let result = (|| {
        let mut out =
            fs::File::create(&path).with_context(|| tf("cannot write {}", &[&path.display()]))?;
        let mut body = get(source, &file.name)?.into_reader();
        let mut digest = digest::Context::new(&digest::SHA256);
        let mut buffer = vec![0; 64 * 1024];
        let mut size = 0;
        loop {
            let count = body
                .read(&mut buffer)
                .context(tr("the download broke off"))?;
            if count == 0 {
                break;
            }
            size += count as u64;
            ensure!(
                size <= file.size,
                tr("the download is larger than announced")
            );
            digest.update(&buffer[..count]);
            out.write_all(&buffer[..count])?;
            show(size as f32 / file.size as f32);
        }
        let is_signed = unhex(&file.sha256).is_some_and(|h| h == digest.finish().as_ref());
        ensure!(is_signed, tr("the download is damaged"));
        out.sync_all()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&path);
    }
    result.map(|()| path)
}

/// Puts `new` in the place of `program` and starts it. If any of that fails, everything is
/// as before. A running program can be renamed on Windows too, but not deleted: the new
/// version does that.
fn replace(
    program: &Path,
    new: &Path,
    start: impl Fn(&Path) -> std::io::Result<Child>,
    trial: Duration,
) -> Result<()> {
    let old = beside(program, ".old");
    let _ = fs::remove_file(&old);
    fs::rename(program, &old).context(tr("cannot rename the program"))?;
    let result = (|| {
        fs::rename(new, program).context(tr("cannot put the new version in place"))?;
        let mut child = start(program).context(tr("the new version does not start"))?;
        let begin = Instant::now();
        while begin.elapsed() < trial {
            // Ending without an error is what it does when the user closes it at once.
            if child.try_wait()?.is_some_and(|status| !status.success()) {
                bail!(tr("the new version ended right after the start"));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    })();
    if result.is_err() {
        // Over the new one, if it got that far.
        if cfg!(windows) {
            let _ = fs::remove_file(program);
        }
        fs::rename(&old, program).with_context(|| {
            tf(
                "the old version is now called {}, rename it",
                &[&old.display()],
            )
        })?;
        let _ = fs::remove_file(new);
    }
    result
}

fn start(program: &Path) -> std::io::Result<Child> {
    Command::new(program)
        .args(std::env::args_os().skip(1))
        .spawn()
}

/// Deletes the version before this one as soon as it has ended.
fn clean_up(program: &Path) {
    let old = beside(program, ".old");
    // Just updated: the new version may bring a new icon. Once per version, as an update for
    // everyone leaves the old program until the next setup.
    let marker = voxden_remote::config_dir().join("icons-renewed.txt");
    if old.exists() && needs_icon_refresh(fs::read_to_string(&marker).ok().as_deref()) {
        refresh_icons();
        let _ = fs::write(&marker, VERSION);
    }
    for _ in 0..20 {
        if !old.exists() || fs::remove_file(&old).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// `renewed`: the version the icons were renewed for last, if any.
fn needs_icon_refresh(renewed: Option<&str>) -> bool {
    renewed.map(str::trim) != Some(VERSION)
}

/// Windows keeps the icons of shortcuts in a cache: without this, the desktop and the start
/// menu showed the icon of the version before until a restart. Windows' own `ie4uinit -show`
/// renews it; `SHChangeNotify` did not (checked in Windows Sandbox).
#[cfg(windows)]
fn refresh_icons() {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Some(windows) = std::env::var_os("SystemRoot") else {
        return;
    };
    let program = PathBuf::from(windows).join(r"System32\ie4uinit.exe");
    if let Err(e) = Command::new(program)
        .arg("-show")
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        crate::logfile::problem(&format!("Could not renew the icons: {e}"));
    }
}

#[cfg(not(windows))]
fn refresh_icons() {}

/// The entry of a VoxDen installed only for this user, under HKEY_CURRENT_USER. The setup
/// writes it; one installed for everyone has its entry under HKEY_LOCAL_MACHINE, which the
/// setup renews on every update.
#[cfg(windows)]
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\VoxDen";

/// A value of that entry.
#[cfg(windows)]
fn read_entry(name: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
    let (key, name) = (wide(UNINSTALL_KEY), wide(name));
    let mut buffer = [0u16; 1024];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: the strings end with zeros; the buffer and its size in bytes match.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    (status == 0).then(|| {
        let text = &buffer[..size as usize / 2];
        String::from_utf16_lossy(text)
            .trim_end_matches('\0')
            .to_string()
    })
}

/// Whether this program is the one that the setup installed only for this user.
#[cfg(windows)]
pub fn installed_for_me() -> bool {
    let program = std::env::current_exe().ok();
    let folder = program.as_deref().and_then(Path::parent);
    let (Some(location), Some(folder)) = (read_entry("InstallLocation"), folder) else {
        return false;
    };
    is_same_folder(&location, &folder.to_string_lossy())
}

/// A VoxDen installed only for this user replaces itself on an update, so Windows would
/// still show the version the setup wrote under *Settings > Apps*: renew it there.
#[cfg(windows)]
fn show_version_in_apps(program: &Path) {
    use windows_sys::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
    let key = wide(UNINSTALL_KEY);
    let (Some(location), Some(folder)) = (read_entry("InstallLocation"), program.parent()) else {
        return;
    };
    let shown = read_entry("DisplayVersion");
    if !needs_version_in_apps(&location, &folder.to_string_lossy(), shown.as_deref()) {
        return;
    }
    let (name, value) = (wide("DisplayVersion"), wide(VERSION));
    // SAFETY: as above; the size is that of the value in bytes, with its zero.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_SZ,
            value.as_ptr().cast(),
            (value.len() * 2) as u32,
        )
    };
    if status != 0 {
        crate::logfile::problem(&format!(
            "Could not show version {VERSION} under Apps: error {status}"
        ));
    }
}

#[cfg(not(windows))]
fn show_version_in_apps(_program: &Path) {}

/// Whether the entry the setup wrote belongs to the program in `folder` and shows another
/// version. Windows paths: case and a closing backslash do not count.
#[cfg_attr(not(windows), allow(dead_code))]
fn needs_version_in_apps(location: &str, folder: &str, shown: Option<&str>) -> bool {
    is_same_folder(location, folder) && shown != Some(VERSION)
}

#[cfg_attr(not(windows), allow(dead_code))]
fn is_same_folder(location: &str, folder: &str) -> bool {
    let plain = |path: &str| path.trim_end_matches(['\\', '/']).to_lowercase();
    !location.is_empty() && plain(location) == plain(folder)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
    use std::net::TcpListener;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn sha256(content: &[u8]) -> String {
        hex(digest::digest(&digest::SHA256, content).as_ref())
    }

    fn signed(key: &Ed25519KeyPair, version: &str, name: &str, content: &[u8]) -> String {
        let file = format!(
            r#"{{"name":"{name}","size":{},"sha256":"{}"}}"#,
            content.len(),
            sha256(content)
        );
        let json = format!(
            r#"{{"product":"voxden","version":"{version}","files":{{"windows":{file},"linux":{file}}}}}"#
        );
        format!("{}\n{json}", hex(key.sign(json.as_bytes()).as_ref()))
    }

    /// Serves files over HTTP until the test ends.
    fn serve(files: Vec<(&'static str, Vec<u8>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = [0; 2048];
                let count = stream.read(&mut request).unwrap();
                let request = String::from_utf8_lossy(&request[..count]).into_owned();
                let path = request.split(' ').nth(1).unwrap_or_default();
                let found = files.iter().find(|(name, _)| path[1..] == **name);
                let (status, body) = match found {
                    Some((_, body)) => ("200 OK", body.as_slice()),
                    None => ("404 Not Found", &b""[..]),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(&[head.as_bytes(), body].concat());
            }
        });
        address
    }

    fn key() -> (Ed25519KeyPair, String) {
        let key = Ed25519KeyPair::generate().unwrap();
        let public = hex(key.public_key().as_ref());
        (key, public)
    }

    #[test]
    fn only_signed_updates_count() {
        let (key, public) = key();
        let text = signed(&key, "0.2.0", "voxden-0.2.0", b"program");
        assert_eq!(check_manifest(&text, &public).unwrap().version, "0.2.0");
        let changed = text.replace("0.2.0", "0.9.0");
        assert!(check_manifest(&changed, &public).is_err());
        let (_, other) = self::key();
        assert!(check_manifest(&text, &other).is_err());
        assert!(check_manifest(&text, "").is_err());
        assert!(check_manifest("nothing", &public).is_err());
        assert!(check_manifest(text.split_once('\n').unwrap().1, &public).is_err());
    }

    #[test]
    fn the_built_in_key_is_valid() {
        assert_eq!(
            unhex(include_str!("../../../release/update-key.pub").trim())
                .unwrap()
                .len(),
            32
        );
    }

    #[test]
    fn the_version_under_apps_is_renewed_for_this_program_only() {
        let folder = r"C:\Users\me\AppData\Local\VoxDen";
        let old = Some("0.1.0");
        assert!(needs_version_in_apps(folder, folder, old));
        assert!(needs_version_in_apps(folder, folder, None));
        assert!(needs_version_in_apps(
            r"c:\users\me\appdata\local\voxden\",
            folder,
            old
        ));
        assert!(!needs_version_in_apps(folder, folder, Some(VERSION)));
        assert!(!needs_version_in_apps(r"D:\Portable\VoxDen", folder, old));
        assert!(!needs_version_in_apps("", folder, old));
    }

    #[test]
    fn only_newer_versions_are_offered() {
        let (key, public) = key();
        let offered = |version: &str, current: &str| {
            let text = signed(&key, version, "voxden", b"program");
            offer(&check_manifest(&text, &public).unwrap(), current, PLATFORM)
        };
        assert!(offered("0.2.0", "0.1.9").unwrap().is_some());
        assert!(offered("0.10.0", "0.9.0").unwrap().is_some());
        assert!(offered("0.2.0", "0.2.0").unwrap().is_none());
        assert!(offered("0.1.0", "0.2.0").unwrap().is_none(), "no way back");
        assert!(offered("new", "0.2.0").is_err());
    }

    #[test]
    fn the_setup_is_offered_on_windows_only() {
        let manifest = |setup: &str| {
            let file = r#"{"name":"voxden-0.5.0","size":10,"sha256":"00"}"#;
            let setup = format!(r#"{{"name":"{setup}","size":10,"sha256":"00"}}"#);
            let json = format!(
                r#"{{"product":"voxden","version":"0.5.0","files":{{"windows":{file},"linux":{file},"windows-setup":{setup}}}}}"#
            );
            serde_json::from_str::<Manifest>(&json).unwrap()
        };
        let found = offer(&manifest("VoxDen-0.5.0-setup.exe"), "0.4.1", PLATFORM)
            .unwrap()
            .unwrap();
        assert_eq!(found.setup.is_some(), cfg!(windows));
        assert_eq!(
            offer(&manifest("../evil.exe"), "0.4.1", PLATFORM).is_err(),
            cfg!(windows)
        );
        // Manifests of 0.4 have no setup.
        let (key, public) = key();
        let old = signed(&key, "0.5.0", "voxden", b"program");
        let found = offer(&check_manifest(&old, &public).unwrap(), "0.4.1", PLATFORM).unwrap();
        assert_eq!(found.unwrap().setup, None);
    }

    #[test]
    fn the_icons_are_renewed_once_per_version() {
        assert!(needs_icon_refresh(None));
        assert!(needs_icon_refresh(Some("0.8.1")));
        assert!(!needs_icon_refresh(Some(VERSION)));
        assert!(!needs_icon_refresh(Some(&format!("{VERSION}\n"))));
    }

    #[test]
    fn an_inherited_appimage_is_not_ours() {
        let image = std::env::current_exe().unwrap();
        let mount = Path::new("/tmp/.mount_VoxDenAb12");
        let ours = mount.join("usr/bin/voxden");
        assert!(is_appimage_of(&ours, mount, &image));
        // Started from another AppImage, e.g. a launcher: its variables came along.
        assert!(!is_appimage_of(Path::new("/home/me/voxden"), mount, &image));
        assert!(!is_appimage_of(&ours, Path::new(""), &image));
        assert!(!is_appimage_of(
            &ours,
            mount,
            Path::new("relative.AppImage")
        ));
    }

    #[test]
    fn an_appimage_takes_only_an_appimage() {
        let manifest = |appimage: bool| {
            let file = r#"{"name":"voxden-0.8.0-linux","size":10,"sha256":"00"}"#;
            let image = r#","linux-appimage":{"name":"VoxDen-0.8.0-x86_64.AppImage","size":10,"sha256":"00"}"#;
            let image = if appimage { image } else { "" };
            let json = format!(
                r#"{{"product":"voxden","version":"0.8.0","files":{{"linux":{file}{image}}}}}"#
            );
            serde_json::from_str::<Manifest>(&json).unwrap()
        };
        let found = offer(&manifest(true), "0.7.0", APPIMAGE).unwrap().unwrap();
        assert_eq!(found.file.name, "VoxDen-0.8.0-x86_64.AppImage");
        let found = offer(&manifest(true), "0.7.0", PLATFORM).unwrap().unwrap();
        assert_eq!(found.file.name, "voxden-0.8.0-linux");
        // Never the bare program into an AppImage.
        assert_eq!(offer(&manifest(false), "0.7.0", APPIMAGE).unwrap(), None);
    }

    #[test]
    fn downloads_are_checked() {
        let (key, public) = key();
        let content = vec![7; 200_000];
        let text = signed(&key, "0.2.0", "voxden-new", &content);
        let files = |program: Vec<u8>| {
            serve(vec![
                (MANIFEST, text.clone().into_bytes()),
                ("voxden-new", program),
            ])
        };
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("voxden");
        fs::write(&program, "old").unwrap();
        let load = |source: &str| {
            let found = offer(&load_manifest(source, &public)?, "0.1.0", PLATFORM)?;
            download(
                source,
                &found.unwrap().file,
                &beside(&program, ".new"),
                &|_| {},
            )
        };
        let new = load(&files(content.clone())).unwrap();
        assert_eq!(fs::read(&new).unwrap(), content);
        let mut other = content.clone();
        other[5] = 8;
        for wrong in [other, content[1..].to_vec(), [content, vec![1]].concat()] {
            assert!(load(&files(wrong)).is_err());
            assert!(!new.exists());
        }
        assert!(load(&serve(vec![])).is_err());
        assert_eq!(fs::read(&program).unwrap(), b"old");
    }

    #[cfg(unix)]
    #[test]
    fn a_broken_version_is_taken_back() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("voxden");
        let new = beside(&program, ".new");
        let script = |path: &Path, text: &str| {
            fs::write(path, text).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        };
        let run = || {
            // Starting a shell avoids "text file busy" while other tests fork.
            let start = |p: &Path| Command::new("sh").arg(p).spawn();
            replace(&program, &new, start, Duration::from_millis(500))
        };
        script(&program, "old");
        script(&new, "exit 3");
        assert!(run().is_err());
        assert_eq!(fs::read(&program).unwrap(), b"old");
        assert!(!new.exists() && !beside(&program, ".old").exists());

        script(&new, "sleep 1");
        run().unwrap();
        assert_eq!(fs::read(&program).unwrap(), b"sleep 1");
        clean_up(&program);
        assert!(!beside(&program, ".old").exists());

        // Without a new file everything stays.
        assert!(run().is_err());
        assert_eq!(fs::read(&program).unwrap(), b"sleep 1");
    }
}
