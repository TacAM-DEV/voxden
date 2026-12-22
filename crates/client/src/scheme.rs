//! Makes the system open `voxden://` links with this VoxDen. On Windows the setup does it; this
//! is for a VoxDen that updated itself from a version without links, for one that runs without
//! installing and for Linux.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Opens {
    /// No program, or another one.
    #[default]
    No,
    Yes,
    /// Set up by the installer for all users, so not to be changed here.
    ForEveryone,
}

pub use platform::{opens, set, set_up_if_installed};

#[cfg(windows)]
mod platform {
    use std::ptr::null;

    use anyhow::{ensure, Context, Result};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY,
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ, RRF_RT_REG_SZ,
    };

    use super::Opens;
    use crate::lang::{tf, tr};

    /// The same as in `installer/voxden.nsi`.
    const KEY: &str = r"Software\Classes\voxden";
    const COMMAND: &str = r"Software\Classes\voxden\shell\open\command";

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    fn command_in(root: HKEY) -> Option<String> {
        let key = wide(COMMAND);
        let mut buffer = [0u16; 2048];
        let mut size = size_of_val(&buffer) as u32;
        // SAFETY: the key ends with a zero; the buffer and its size in bytes match.
        let status = unsafe {
            RegGetValueW(
                root,
                key.as_ptr(),
                null(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        let text = || String::from_utf16_lossy(&buffer[..size as usize / 2]);
        (status == 0).then(|| text().trim_end_matches('\0').to_string())
    }

    fn write(key: &str, name: &str, value: &str) -> Result<()> {
        let (key, name, value) = (wide(key), wide(name), wide(value));
        let mut open: HKEY = std::ptr::null_mut();
        // SAFETY: all strings end with a zero; the size is that of the value in bytes, with its
        // zero; the key is closed once, and only if it was opened.
        let status = unsafe {
            match RegCreateKeyW(HKEY_CURRENT_USER, key.as_ptr(), &mut open) {
                0 => {
                    let status = RegSetKeyValueW(
                        open,
                        null(),
                        name.as_ptr(),
                        REG_SZ,
                        value.as_ptr().cast(),
                        (value.len() * 2) as u32,
                    );
                    RegCloseKey(open);
                    status
                }
                error => error,
            }
        };
        ensure!(
            status == 0,
            tf("error {status} of the registry", &[&status])
        );
        Ok(())
    }

    fn program() -> Result<String> {
        let program = std::env::current_exe()?;
        let program = program.to_str().context(tr("the folder has an odd name"))?;
        Ok(program.to_string())
    }

    fn command(program: &str) -> String {
        format!("\"{program}\" \"%1\"")
    }

    pub fn opens() -> Opens {
        let Ok(mine) = program().map(|p| command(&p)) else {
            return Opens::No;
        };
        let is_mine = |c: &String| c.eq_ignore_ascii_case(&mine);
        // The entry of the user wins over the one for everyone.
        match &command_in(HKEY_CURRENT_USER) {
            Some(command) if is_mine(command) => Opens::Yes,
            Some(_) => Opens::No,
            None if command_in(HKEY_LOCAL_MACHINE).as_ref().is_some_and(is_mine) => {
                Opens::ForEveryone
            }
            None => Opens::No,
        }
    }

    pub fn set(on: bool) -> Result<()> {
        if !on {
            let key = wide(KEY);
            // SAFETY: the key ends with a zero.
            let status = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, key.as_ptr()) };
            ensure!(
                status == 0,
                tf("error {status} of the registry", &[&status])
            );
            return Ok(());
        }
        let program = program()?;
        write(KEY, "", "URL:VoxDen")?;
        write(KEY, "URL Protocol", "")?;
        write(
            &format!("{KEY}\\DefaultIcon"),
            "",
            &format!("\"{program}\",0"),
        )?;
        write(COMMAND, "", &command(&program))
    }

    /// Returns whether there was something to do. Not for a VoxDen without installing, and not
    /// if another program opens the links.
    pub fn set_up_if_installed() -> bool {
        let taken = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
            .into_iter()
            .any(|root| command_in(root).is_some());
        if taken || !crate::update::installed_for_me() {
            return false;
        }
        if let Err(e) = set(true) {
            crate::logfile::problem(&format!("Links will not open VoxDen: {e:#}"));
        }
        true
    }
}

#[cfg(not(windows))]
mod platform {
    use std::{
        fs,
        path::{Path, PathBuf},
        process::Command,
    };

    use anyhow::{ensure, Context, Result};

    use super::Opens;
    use crate::lang::tr;

    const FILE: &str = "voxden-links.desktop";

    fn folder() -> Option<PathBuf> {
        let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
        let data = data.filter(|d| d.is_absolute()).or_else(|| {
            let home = std::env::var_os("HOME")?;
            Some(PathBuf::from(home).join(".local/share"))
        })?;
        Some(data.join("applications"))
    }

    /// The entry that says which program opens the links; the menu does not show it.
    pub(super) fn entry(program: &Path) -> Option<String> {
        let mut quoted = String::new();
        for c in program.to_str()?.chars() {
            match c {
                // Escaped for the quotes, and the backslash once more for the file.
                '\\' => quoted += r"\\\\",
                '"' | '`' | '$' => quoted.extend(['\\', '\\', c]),
                '%' => quoted += "%%",
                c if c.is_control() => return None,
                c => quoted.push(c),
            }
        }
        // Only where needed: `xdg-open` without a big desktop cannot read quotes.
        let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+".contains(c);
        if !quoted.chars().all(plain) {
            quoted = format!("\"{quoted}\"");
        }
        Some(format!(
            "[Desktop Entry]\nType=Application\nName=VoxDen\nExec={quoted} %u\n\
             NoDisplay=true\nTerminal=false\nMimeType=x-scheme-handler/voxden;\n"
        ))
    }

    fn mine() -> Option<String> {
        entry(&crate::update::program()?)
    }

    pub fn opens() -> Opens {
        let found = folder().and_then(|f| fs::read_to_string(f.join(FILE)).ok());
        if found.is_some() && found == mine() {
            Opens::Yes
        } else {
            Opens::No
        }
    }

    pub fn set(on: bool) -> Result<()> {
        let folder = folder().context(tr("there is no home folder"))?;
        let path = folder.join(FILE);
        if !on {
            return Ok(fs::remove_file(path)?);
        }
        let entry = mine().context(tr("the folder of VoxDen has an odd name"))?;
        fs::create_dir_all(&folder)?;
        fs::write(&path, entry)?;
        let result = Command::new("xdg-mime")
            .args(["default", FILE, "x-scheme-handler/voxden"])
            .status()
            .context(tr("xdg-mime does not start"))
            .and_then(|status| {
                ensure!(status.success(), tr("xdg-mime failed"));
                Ok(())
            });
        if result.is_err() {
            // Otherwise it would look as if it had worked.
            let _ = fs::remove_file(&path);
        }
        // Some desktops only look into this list; it is fine if there is no such program.
        let _ = Command::new("update-desktop-database")
            .arg(&folder)
            .status();
        result
    }

    /// An AppImage puts nothing into the system without being asked.
    pub fn set_up_if_installed() -> bool {
        false
    }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use std::path::Path;

    use super::platform::entry;

    #[test]
    fn quotes_the_program() {
        let exec = |path: &str| {
            let entry = entry(Path::new(path)).unwrap();
            let line = entry.lines().find_map(|l| l.strip_prefix("Exec="));
            line.unwrap().to_string()
        };
        assert_eq!(exec("/opt/VoxDen-1.AppImage"), "/opt/VoxDen-1.AppImage %u");
        assert_eq!(exec("/opt/My Apps/VoxDen"), "\"/opt/My Apps/VoxDen\" %u");
        assert_eq!(exec("/a/100%"), "\"/a/100%%\" %u");
        assert_eq!(exec(r#"/a/$b"c"#), r#""/a/\\$b\\"c" %u"#);
        assert_eq!(exec(r"/a\b"), r#""/a\\\\b" %u"#);
        assert_eq!(entry(Path::new("/a\nExec=evil")), None);
    }
}
