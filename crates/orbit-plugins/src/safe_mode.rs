//! Safe Mode: run Orbit without looking at any plugin.

use std::ffi::{OsStr, OsString};

/// Command-line flag that turns Safe Mode on.
pub const FLAG: &str = "--no-plugins";
/// Environment variable that turns Safe Mode on when set to `1`.
pub const ENV_VAR: &str = "ORBIT_NO_PLUGINS";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafeModeReason {
    Flag,
    Environment,
    /// Plugins are turned off in the configuration.
    Disabled,
}

/// Returns why plugins must stay off, or `None` if they may be scanned.
///
/// `args` are the process arguments, `env` is the value of [`ENV_VAR`] and
/// `enabled` is the `[plugins] enabled` configuration value.
pub fn safe_mode(args: &[OsString], env: Option<&OsStr>, enabled: bool) -> Option<SafeModeReason> {
    if args.iter().take_while(|a| *a != "--").any(|a| a == FLAG) {
        Some(SafeModeReason::Flag)
    } else if env.is_some_and(|v| v == "1") {
        Some(SafeModeReason::Environment)
    } else if !enabled {
        Some(SafeModeReason::Disabled)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn each_switch_turns_safe_mode_on() {
        let none = args(&["orbit"]);
        assert_eq!(safe_mode(&none, None, true), None);
        assert_eq!(
            safe_mode(&args(&["orbit", "--no-plugins"]), None, true),
            Some(SafeModeReason::Flag)
        );
        assert_eq!(
            safe_mode(&none, Some(OsStr::new("1")), true),
            Some(SafeModeReason::Environment)
        );
        assert_eq!(
            safe_mode(&none, None, false),
            Some(SafeModeReason::Disabled)
        );
    }

    #[test]
    fn unrelated_values_do_not() {
        for value in ["", "0", "true"] {
            assert_eq!(
                safe_mode(&[], Some(OsStr::new(value)), true),
                None,
                "{value}"
            );
        }
        let after_separator = args(&["orbit", "--", "--no-plugins"]);
        assert_eq!(safe_mode(&after_separator, None, true), None);
    }
}
