//! The language of the core messages before any host picks one. It lives in its own test
//! binary because the library is built here as a host sees it, not as in its unit tests.

use orbit_core::i18n;
use orbit_core::ui_language::Language;

#[test]
fn core_messages_are_english_until_a_language_is_set() {
    assert_eq!(i18n::language(), Language::English);
    assert_eq!(
        i18n::tr("Esta pasta não está em um repositório git"),
        "This folder is not in a git repository"
    );
}
