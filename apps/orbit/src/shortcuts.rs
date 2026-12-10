use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};

/// Global application shortcuts that take precedence over terminal PTY input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppShortcut {
    NewTab,
    ClosePane,
    SplitVertical,
    SplitHorizontal,
    NextTab,
    PrevTab,
    /// Switch to the tab at the given 0-based index (`Ctrl+1` => `0` .. `Ctrl+9` => `8`).
    SelectTab(usize),
    ToggleCommandPalette,
}

/// Match a keyboard press against Orbit's global application shortcuts.
///
/// Any shortcut matched here is handled by the application instead of being
/// forwarded to the active terminal PTY.
pub fn match_shortcut(key: &Key, modified_key: &Key, modifiers: Modifiers) -> Option<AppShortcut> {
    let ctrl = modifiers.control();
    let shift = modifiers.shift();
    let alt = modifiers.alt();
    let logo = modifiers.logo();

    if !ctrl || alt || logo {
        return None;
    }

    // Tab navigation: Ctrl+Tab / Ctrl+Shift+Tab
    if is_named_key(key, modified_key, Named::Tab) {
        return Some(if shift {
            AppShortcut::PrevTab
        } else {
            AppShortcut::NextTab
        });
    }

    // Split shortcuts: Ctrl+Shift+D (vertical / side-by-side), Ctrl+Shift+E (horizontal / stacked)
    if shift {
        if is_char_key(key, modified_key, 'd') {
            return Some(AppShortcut::SplitVertical);
        }
        if is_char_key(key, modified_key, 'e') {
            return Some(AppShortcut::SplitHorizontal);
        }
        return None;
    }

    // Plain Ctrl shortcuts (no Shift)
    if is_char_key(key, modified_key, 't') {
        return Some(AppShortcut::NewTab);
    }
    if is_char_key(key, modified_key, 'w') {
        return Some(AppShortcut::ClosePane);
    }
    if is_char_key(key, modified_key, 'k') {
        return Some(AppShortcut::ToggleCommandPalette);
    }

    // Direct tab switching: Ctrl+1 .. Ctrl+9
    if let Some(digit) = extract_tab_digit(key, modified_key) {
        return Some(AppShortcut::SelectTab((digit - 1) as usize));
    }

    None
}

fn is_named_key(key: &Key, modified_key: &Key, target: Named) -> bool {
    matches!(key, Key::Named(n) if *n == target)
        || matches!(modified_key, Key::Named(n) if *n == target)
}

fn is_char_key(key: &Key, modified_key: &Key, target: char) -> bool {
    let matches_key = |k: &Key| match k {
        Key::Character(s) => {
            let mut chars = s.chars();
            matches!(chars.next(), Some(c) if c.eq_ignore_ascii_case(&target))
                && chars.next().is_none()
        }
        _ => false,
    };
    matches_key(key) || matches_key(modified_key)
}

fn extract_tab_digit(key: &Key, modified_key: &Key) -> Option<u8> {
    for candidate in [key, modified_key] {
        if let Key::Character(s) = candidate {
            let mut chars = s.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                if ('1'..='9').contains(&c) {
                    return Some((c as u8) - b'0');
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn char_key(s: &str) -> Key {
        Key::Character(s.into())
    }

    #[test]
    fn maps_core_tab_split_and_palette_shortcuts() {
        let ctrl = Modifiers::CTRL;
        let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;

        assert_eq!(
            match_shortcut(&char_key("t"), &char_key("t"), ctrl),
            Some(AppShortcut::NewTab)
        );
        assert_eq!(
            match_shortcut(&char_key("w"), &char_key("w"), ctrl),
            Some(AppShortcut::ClosePane)
        );
        assert_eq!(
            match_shortcut(&char_key("k"), &char_key("k"), ctrl),
            Some(AppShortcut::ToggleCommandPalette)
        );
        assert_eq!(
            match_shortcut(&char_key("d"), &char_key("D"), ctrl_shift),
            Some(AppShortcut::SplitVertical)
        );
        assert_eq!(
            match_shortcut(&char_key("e"), &char_key("E"), ctrl_shift),
            Some(AppShortcut::SplitHorizontal)
        );
        assert_eq!(
            match_shortcut(&Key::Named(Named::Tab), &Key::Named(Named::Tab), ctrl),
            Some(AppShortcut::NextTab)
        );
        assert_eq!(
            match_shortcut(&Key::Named(Named::Tab), &Key::Named(Named::Tab), ctrl_shift),
            Some(AppShortcut::PrevTab)
        );
    }

    #[test]
    fn maps_ctrl_1_through_9_to_zero_based_tab_indices() {
        let ctrl = Modifiers::CTRL;
        for digit in 1..=9u8 {
            let s = digit.to_string();
            assert_eq!(
                match_shortcut(&char_key(&s), &char_key(&s), ctrl),
                Some(AppShortcut::SelectTab((digit - 1) as usize))
            );
        }
        // Ctrl+0 is not a tab shortcut
        assert_eq!(match_shortcut(&char_key("0"), &char_key("0"), ctrl), None);
        // Ctrl+Shift+1 should not match SelectTab
        assert_eq!(
            match_shortcut(
                &char_key("1"),
                &char_key("!"),
                Modifiers::CTRL | Modifiers::SHIFT
            ),
            None
        );
    }

    #[test]
    fn preserves_terminal_ctrl_sequences_and_clipboard_shortcuts() {
        let ctrl = Modifiers::CTRL;
        let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;

        // Ctrl+C (SIGINT), Ctrl+D (EOF), Ctrl+E (end-of-line), Ctrl+L (clear) must go to PTY
        for ch in ["c", "d", "e", "l", "a", "z"] {
            assert_eq!(
                match_shortcut(&char_key(ch), &char_key(ch), ctrl),
                None,
                "Ctrl+{ch} should flow to PTY"
            );
        }

        // Ctrl+Shift+C / Ctrl+Shift+V belong to terminal copy/paste
        assert_eq!(
            match_shortcut(&char_key("c"), &char_key("C"), ctrl_shift),
            None
        );
        assert_eq!(
            match_shortcut(&char_key("v"), &char_key("V"), ctrl_shift),
            None
        );

        // Plain keys, Alt combos, and AltGr (Ctrl+Alt) must never trigger app shortcuts
        assert_eq!(
            match_shortcut(&char_key("t"), &char_key("t"), Modifiers::empty()),
            None
        );
        assert_eq!(
            match_shortcut(&char_key("t"), &char_key("t"), Modifiers::ALT),
            None
        );
        assert_eq!(
            match_shortcut(
                &char_key("t"),
                &char_key("t"),
                Modifiers::CTRL | Modifiers::ALT
            ),
            None
        );
    }
}
