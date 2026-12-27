//! XDG autostart (login restore) entry management.
//!
//! One per-user entry: `$XDG_CONFIG_HOME/autostart/hk-live-wallpaper.desktop`
//! running `hk-gui --daemon --restore`. The daemon writes it on
//! Apply (unless the user opted out in `config.json`, see
//! [`crate::library::LinuxConfig::autostart`]) and removes it on
//! Stop together with the persisted assignment — Stop means fully
//! off, including next login. Packaging never installs a system
//! autostart entry; this is always per-user and removable here.

use std::fs;
use std::path::{Path, PathBuf};

use hk_core::{Error, Result};

use crate::library::config_dir;

pub fn autostart_path() -> PathBuf {
    // config_dir() is .../hk-live-wallpaper; autostart lives beside it.
    let config_home = config_dir()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("~/.config"));
    config_home
        .join("autostart")
        .join("hk-live-wallpaper.desktop")
}

/// True only when our entry exists and really is the restore entry
/// (a same-named file the user wrote for something else is not
/// claimed as ours).
pub fn is_enabled() -> bool {
    is_enabled_at(&autostart_path())
}

pub fn is_enabled_at(path: &Path) -> bool {
    fs::read_to_string(path)
        .map(|text| text.contains("--daemon") && text.contains("--restore"))
        .unwrap_or(false)
}

/// Desktop-entry Exec quoting: double-quote the program path and
/// escape the characters the spec reserves inside quotes.
fn exec_line(exe: &Path) -> String {
    let escaped = exe
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('`', "\\`")
        .replace('$', "\\$");
    format!("Exec=\"{escaped}\" --daemon --restore")
}

pub fn entry_text(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=HK Live Wallpaper\n\
         Comment=Restore the live wallpaper on login\n\
         {}\nX-GNOME-Autostart-enabled=true\n",
        exec_line(exe)
    )
}

/// Write (or refresh) the autostart entry for `exe`.
pub fn enable(exe: &Path) -> Result<PathBuf> {
    enable_at(&autostart_path(), exe)
}

pub fn enable_at(path: &Path, exe: &Path) -> Result<PathBuf> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| Error::Unsupported(format!("cannot create {}: {e}", parent.display())))?;
    }
    fs::write(path, entry_text(exe))
        .map_err(|e| Error::Unsupported(format!("cannot write {}: {e}", path.display())))?;
    Ok(path.to_path_buf())
}

/// Remove the entry. Missing is already-disabled success.
pub fn disable() -> Result<()> {
    disable_at(&autostart_path())
}

pub fn disable_at(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::Unsupported(format!(
            "cannot remove {}: {e}",
            path.display()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enable_disable_roundtrip() {
        let root = std::env::temp_dir().join(format!("hk-autostart-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let path = root.join("autostart/hk-live-wallpaper.desktop");
        assert!(!is_enabled_at(&path));
        assert!(disable_at(&path).is_ok()); // already off = success

        enable_at(&path, Path::new("/home/user/.local/bin/hk-gui")).unwrap();
        assert!(is_enabled_at(&path));
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("Exec=\"/home/user/.local/bin/hk-gui\" --daemon --restore"));

        disable_at(&path).unwrap();
        assert!(!is_enabled_at(&path));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn exec_quoting_escapes_reserved_chars() {
        let text = entry_text(Path::new("/home/a b/$hk\"gui"));
        assert!(text.contains(r#"Exec="/home/a b/\$hk\"gui" --daemon --restore"#));
    }

    #[test]
    fn foreign_entry_is_not_claimed() {
        let root =
            std::env::temp_dir().join(format!("hk-autostart-foreign-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let path = root.join("hk-live-wallpaper.desktop");
        fs::write(&path, "[Desktop Entry]\nExec=gedit\n").unwrap();
        assert!(!is_enabled_at(&path));
        let _ = fs::remove_dir_all(&root);
    }
}
