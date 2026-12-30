use std::fs;

use orbit_plugins::{scan, store};
use serde_json::json;
use tempfile::TempDir;
use uuid::Uuid;

use super::*;

const ORBIT: semver::Version = semver::Version::new(99, 0, 0);
const WINDOW: Size = Size::new(1280.0, 800.0);

fn png(width: u32, height: u32) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::new(width, height))
        .write_to(&mut out, image::ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

/// Installs and approves a plugin with one companion, and returns what Orbit would load.
fn install(renderer: &str, second_frame_x: u32) -> (TempDir, Vec<Source>) {
    let source = tempfile::tempdir().unwrap();
    let manifest = json!({
        "schemaVersion": 1, "id": "acme.buddy", "name": "Buddy", "version": "1.0.0",
        "engines": { "orbit": "*", "pluginApi": "1" },
        "capabilities": ["ui:companion"],
        "contributes": { "companions": [
            { "id": "buddy", "renderer": renderer, "entry": "buddy.json" }
        ]},
    });
    fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
    if renderer == "sprite" {
        let atlas = json!({
            "schemaVersion": 1, "image": "sheet.png", "frameWidth": 8, "frameHeight": 8,
            "states": { "idle": [{ "x": 0, "y": 0 }, { "x": second_frame_x, "y": 0 }] },
        });
        fs::write(source.path().join("buddy.json"), atlas.to_string()).unwrap();
        fs::write(source.path().join("sheet.png"), png(16, 8)).unwrap();
    } else {
        let map = json!({ "schemaVersion": 1, "states": { "idle": "idle.svg" } });
        fs::write(source.path().join("buddy.json"), map.to_string()).unwrap();
        fs::write(
            source.path().join("idle.svg"),
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><circle cx="4" cy="4" r="3"/></svg>"#,
        )
        .unwrap();
    }
    let config = tempfile::tempdir().unwrap();
    let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
    store::install(config.path(), source.path(), &inspected, &ORBIT).unwrap();
    let (plugins, grants) = installed(&config);
    let found = sources(&plugins, &grants);
    (config, found)
}

fn installed(config: &TempDir) -> (BTreeMap<String, Plugin>, GrantStore) {
    let plugins = scan(config.path(), &ORBIT, None)
        .plugins
        .into_iter()
        .map(|p| (p.manifest.id.clone(), p))
        .collect();
    (plugins, store::load_grants(config.path()).unwrap())
}

#[test]
fn only_approved_plugins_offer_companions() {
    let (config, found) = install("sprite", 8);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "Buddy");
    let (plugins, _) = installed(&config);
    assert!(sources(&plugins, &GrantStore::default()).is_empty());
}

#[test]
fn a_frame_outside_the_sheet_rejects_the_companion() {
    let (_config, found) = install("sprite", 9);
    assert_eq!(found.len(), 1);
    assert!(load(found).is_empty());
    let rect = |x, w| FrameRect { x, y: 0, w, h: 8 };
    assert!(fits(rect(8, 8), 16, 8));
    assert!(!fits(rect(9, 8), 16, 8));
    assert!(!fits(rect(u32::MAX, 8), 16, 8), "overflow is not a fit");
    assert!(!fits(rect(0, 0), 16, 8));
}

#[test]
fn only_a_moving_sprite_asks_for_frames() {
    let (_config, found) = install("sprite", 8);
    let sprite = load(found).remove(0);
    let tick = |art: &Art, reduced, software| {
        next_tick(art, CompanionState::Idle, Duration::ZERO, reduced, software)
    };
    assert!(tick(&sprite.art, false, false).is_some());
    assert_eq!(tick(&sprite.art, true, false), None);
    assert_eq!(tick(&sprite.art, false, true), None);

    let (_config, found) = install("svg", 0);
    let drawing = load(found).remove(0);
    assert_eq!(tick(&drawing.art, false, false), None);
}

#[test]
fn nothing_is_drawn_when_hidden_or_empty() {
    let tokens = theme::tokens_from_theme(&Theme::Dark);
    let mut panel = Panel::default();
    assert!(panel.view(tokens, WINDOW, 24.0, false).is_none());
    let (_config, found) = install("svg", 0);
    panel.set_companions(load(found));
    assert!(panel.view(tokens, WINDOW, 24.0, false).is_some());
    panel.update(Msg::ToggleHidden, WINDOW, 24.0);
    assert!(panel.view(tokens, WINDOW, 24.0, false).is_none());
    panel.update(Msg::ToggleHidden, WINDOW, 24.0);
    panel.clear();
    assert!(panel.view(tokens, WINDOW, 24.0, false).is_none());
}

#[test]
fn hooks_and_look_changes_drive_the_state() {
    let session = Uuid::new_v4();
    let mut panel = Panel::default();
    let see = |panel: &mut Panel, look| {
        panel.observe([(session, look, AgentWait::Permission)].into_iter(), None);
        panel.snapshot().state
    };
    panel.hook(session, CompanionEvent::UserPromptSubmit);
    assert_eq!(
        see(&mut panel, AgentLook::Running),
        CompanionState::Thinking
    );
    panel.hook(session, CompanionEvent::PermissionRequest);
    assert_eq!(
        see(&mut panel, AgentLook::NeedsYou),
        CompanionState::NeedsApproval
    );
    panel.hook(session, CompanionEvent::PreToolUse);
    panel.hook(session, CompanionEvent::StopFailure);
    // The screen saying "finished" does not hide the failure.
    assert_eq!(
        see(&mut panel, AgentLook::Finished { seen: false }),
        CompanionState::Error
    );
    // Focusing the tab acknowledges it.
    panel.observe(
        [(
            session,
            AgentLook::Finished { seen: false },
            AgentWait::Finished,
        )]
        .into_iter(),
        Some(session),
    );
    assert_eq!(panel.snapshot().state, CompanionState::Idle);
    // A closed session is forgotten.
    panel.hook(session, CompanionEvent::PermissionRequest);
    panel.observe(std::iter::empty(), None);
    assert_eq!(panel.snapshot().session, None);
}

#[test]
fn a_click_focuses_the_session_and_a_drag_does_not() {
    let session = Uuid::new_v4();
    let mut panel = Panel::default();
    panel.hook(session, CompanionEvent::Stop);
    panel.update(Msg::ToggleMode, WINDOW, 24.0);
    panel.update(Msg::Pressed, WINDOW, 24.0);
    panel.update(Msg::Moved(Point::new(1100.0, 600.0)), WINDOW, 24.0);
    panel.update(Msg::Moved(Point::new(100.0, 100.0)), WINDOW, 24.0);
    assert_eq!(panel.update(Msg::Released, WINDOW, 24.0), None);
    assert_eq!(panel.origin(WINDOW, 24.0), Point::new(56.0, 0.0));

    panel.update(Msg::Pressed, WINDOW, 24.0);
    assert_eq!(
        panel.update(Msg::Released, WINDOW, 24.0),
        Some(Action::Focus(session))
    );
    assert_eq!(panel.snapshot().state, CompanionState::Idle);
}

#[test]
fn the_floating_card_stays_inside_a_smaller_window() {
    let mut panel = Panel {
        mode: Mode::Floating,
        position: Some(Point::new(1000.0, 500.0)),
        ..Panel::default()
    };
    let small = Size::new(900.0, 700.0);
    assert_eq!(
        panel.origin(small, 24.0),
        Point::new(900.0 - CARD_WIDTH, 700.0 - CARD_HEIGHT)
    );
    panel.position = Some(Point::new(-40.0, -1.0));
    assert_eq!(panel.origin(small, 24.0), Point::ORIGIN);
    assert_eq!(panel.origin(Size::new(100.0, 100.0), 24.0), Point::ORIGIN);
}

#[test]
fn plugin_names_are_cleaned_and_capped() {
    assert_eq!(short("Bud\u{202e}dy\n"), "Buddy");
    assert_eq!(short("A very long companion name"), "A very long com…");
}
