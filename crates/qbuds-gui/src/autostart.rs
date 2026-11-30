//! "Start with the system": opens QBuds in the tray at login. Linux: an XDG autostart entry.
//! Windows: a value under `HKCU\…\CurrentVersion\Run`.

#[cfg(target_os = "linux")]
mod imp {
    use std::path::PathBuf;

    fn entry() -> Option<PathBuf> {
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(config.join("autostart/io.github.qbuds.desktop"))
    }

    pub fn supported() -> bool {
        entry().is_some()
    }

    pub fn enabled() -> bool {
        entry().is_some_and(|p| p.exists())
    }

    pub fn set(on: bool) -> std::io::Result<()> {
        let path = entry().ok_or_else(|| std::io::Error::other("no config directory"))?;
        if !on {
            return match std::fs::remove_file(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                r => r,
            };
        }
        // Inside an AppImage the binary runs from a temporary mount; start the AppImage itself.
        let exe = match std::env::var_os("APPIMAGE") {
            Some(p) => PathBuf::from(p),
            None => std::env::current_exe()?,
        };
        std::fs::create_dir_all(path.parent().expect("autostart dir"))?;
        std::fs::write(
            &path,
            format!(
                "[Desktop Entry]\nType=Application\nName=QBuds\nExec=\"{}\" --hidden\n\
                 Icon=io.github.qbuds\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
                exe.display()
            ),
        )
    }
}

#[cfg(windows)]
mod imp {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "QBuds";

    pub fn supported() -> bool {
        true
    }

    pub fn enabled() -> bool {
        RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags(RUN, KEY_READ)
            .and_then(|k| k.get_value::<String, _>(NAME))
            .is_ok()
    }

    pub fn set(on: bool) -> std::io::Result<()> {
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey_with_flags(RUN, KEY_SET_VALUE)?;
        if !on {
            return match key.delete_value(NAME) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                r => r,
            };
        }
        let exe = std::env::current_exe()?;
        key.set_value(NAME, &format!("\"{}\" --hidden", exe.display()))
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    pub fn supported() -> bool {
        false
    }
    pub fn enabled() -> bool {
        false
    }
    pub fn set(_on: bool) -> std::io::Result<()> {
        Err(std::io::Error::other("not supported on this platform yet"))
    }
}

pub use imp::{enabled, set, supported};
