//! "Start with the system": an XDG autostart entry that opens QBuds in the tray at login.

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
        let exe = std::env::current_exe()?;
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

#[cfg(not(target_os = "linux"))]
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
