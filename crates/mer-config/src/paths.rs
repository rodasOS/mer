//! Well-known configuration locations.

use std::path::PathBuf;

fn resolve(xdg: Option<std::ffi::OsString>, home: Option<std::ffi::OsString>) -> Option<PathBuf> {
    if let Some(x) = xdg {
        let p = PathBuf::from(x);
        if p.is_absolute() {
            return Some(p.join("mer"));
        }
    }
    let h = PathBuf::from(home?);
    if h.as_os_str().is_empty() {
        return None;
    }
    #[cfg(windows)]
    {
        Some(h.join("AppData").join("Roaming").join("mer"))
    }
    #[cfg(not(windows))]
    {
        Some(h.join(".config").join("mer"))
    }
}

/// Configuration directory: `$XDG_CONFIG_HOME/mer` (when absolute), else `%APPDATA%\mer` on
/// Windows or `$HOME/.config/mer` on Unix.
pub fn config_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            let p = PathBuf::from(xdg);
            if p.is_absolute() {
                return Some(p.join("mer"));
            }
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let p = PathBuf::from(appdata);
            if p.is_absolute() {
                return Some(p.join("mer"));
            }
        }
        resolve(None, std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")))
    }
    #[cfg(not(windows))]
    {
        resolve(std::env::var_os("XDG_CONFIG_HOME"), std::env::var_os("HOME"))
    }
}

/// Path of `config.toml`.
pub fn config_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("config.toml"))
}

/// Directory holding user theme files.
pub fn themes_dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("themes"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn xdg_absolute_wins() {
        #[cfg(windows)]
        let (xdg, home, expected) = (r"C:\x", r"C:\h", r"C:\x\mer");
        #[cfg(not(windows))]
        let (xdg, home, expected) = ("/x", "/h", "/x/mer");

        let r = resolve(Some(OsString::from(xdg)), Some(OsString::from(home)));
        assert_eq!(r, Some(PathBuf::from(expected)));
    }

    #[test]
    fn relative_xdg_ignored() {
        #[cfg(windows)]
        let (home, expected) = (r"C:\h", r"C:\h\AppData\Roaming\mer");
        #[cfg(not(windows))]
        let (home, expected) = ("/h", "/h/.config/mer");

        let r = resolve(Some(OsString::from("rel")), Some(OsString::from(home)));
        assert_eq!(r, Some(PathBuf::from(expected)));
    }

    #[test]
    fn no_home() {
        assert_eq!(resolve(None, None), None);
    }
}
