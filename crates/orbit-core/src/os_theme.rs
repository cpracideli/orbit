//! Detection of the operating system light/dark preference.
//!
//! Every failure path answers "dark" so that environments without a desktop
//! (CI, Xvfb, containers) behave predictably and never error.

/// Returns `true` when the OS prefers a dark appearance (or when it cannot be detected).
pub fn system_prefers_dark() -> bool {
    detect().unwrap_or(true)
}

#[cfg(windows)]
fn detect() -> Option<bool> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let value: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
    let mut data: u32 = 1;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    // SAFETY: pointers reference live, correctly sized locals; read-only registry query.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut data as *mut u32).cast(),
            &mut size,
        )
    };
    if status == 0 {
        Some(data == 0)
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn detect() -> Option<bool> {
    let out = run("defaults", &["read", "-g", "AppleInterfaceStyle"]);
    // Key is absent in light mode (command fails), "Dark" in dark mode.
    Some(
        out.map(|s| s.trim().eq_ignore_ascii_case("dark"))
            .unwrap_or(false),
    )
}

#[cfg(all(unix, not(target_os = "macos")))]
fn detect() -> Option<bool> {
    // Portal (works on GNOME/KDE/etc.): 1 = dark, 2 = light, 0 = no preference.
    if let Some(out) = run(
        "gdbus",
        &[
            "call",
            "--session",
            "--timeout",
            "2",
            "--dest",
            "org.freedesktop.portal.Desktop",
            "--object-path",
            "/org/freedesktop/portal/desktop",
            "--method",
            "org.freedesktop.portal.Settings.Read",
            "org.freedesktop.appearance",
            "color-scheme",
        ],
    ) {
        if let Some(v) = parse_portal_color_scheme(&out) {
            return Some(v);
        }
    }
    let out = run(
        "gsettings",
        &["get", "org.gnome.desktop.interface", "color-scheme"],
    )?;
    parse_gsettings_color_scheme(&out)
}

#[cfg(not(any(windows, unix)))]
fn detect() -> Option<bool> {
    None
}

#[cfg(unix)]
fn run(cmd: &str, args: &[&str]) -> Option<String> {
    use std::process::{Command, Stdio};
    let out = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Parses `(<<uint32 1>,>,)` style output; `Some(true)` = dark, `Some(false)` = light.
pub fn parse_portal_color_scheme(raw: &str) -> Option<bool> {
    let digits: String = raw
        .rsplit("uint32")
        .next()?
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    match digits.as_str() {
        "1" => Some(true),
        "2" => Some(false),
        _ => None,
    }
}

/// Parses `'prefer-dark'` / `'prefer-light'` / `'default'`.
pub fn parse_gsettings_color_scheme(raw: &str) -> Option<bool> {
    let v = raw.trim().trim_matches('\'').to_ascii_lowercase();
    match v.as_str() {
        "prefer-dark" => Some(true),
        "prefer-light" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_values() {
        assert_eq!(parse_portal_color_scheme("(<<uint32 1>>,)"), Some(true));
        assert_eq!(parse_portal_color_scheme("(<<uint32 2>>,)"), Some(false));
        assert_eq!(parse_portal_color_scheme("(<<uint32 0>>,)"), None);
        assert_eq!(parse_portal_color_scheme(""), None);
    }

    #[test]
    fn gsettings_values() {
        assert_eq!(parse_gsettings_color_scheme("'prefer-dark'\n"), Some(true));
        assert_eq!(parse_gsettings_color_scheme("'prefer-light'"), Some(false));
        assert_eq!(parse_gsettings_color_scheme("'default'"), None);
    }

    #[test]
    fn detection_never_panics() {
        let _ = system_prefers_dark();
    }
}
