use std::fs;

use orbit_plugins::{scan, store};
use serde_json::json;
use tempfile::TempDir;
use uuid::Uuid;

use super::*;

const ORBIT: semver::Version = semver::Version::new(99, 0, 0);
/// A 1280x800 window without its 44 px top bar and 28 px status bar.
const AREA: Rectangle = Rectangle {
    x: 0.0,
    y: 44.0,
    width: 1280.0,
    height: 728.0,
};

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
    assert!(panel.view(tokens, AREA, false).is_none());
    let (_config, found) = install("svg", 0);
    panel.set_companions(load(found));
    assert!(panel.view(tokens, AREA, false).is_some());
    panel.update(Msg::ToggleHidden, AREA);
    assert!(panel.view(tokens, AREA, false).is_none());
    panel.update(Msg::ToggleHidden, AREA);
    panel.clear();
    assert!(panel.view(tokens, AREA, false).is_none());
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
    panel.update(Msg::ToggleMode, AREA);
    panel.update(Msg::Pressed, AREA);
    panel.update(Msg::Moved(Point::new(1100.0, 600.0)), AREA);
    panel.update(Msg::Moved(Point::new(100.0, 100.0)), AREA);
    assert_eq!(panel.update(Msg::Released, AREA), None);
    assert_eq!(panel.origin(AREA), Point::new(56.0, 44.0));

    panel.update(Msg::Pressed, AREA);
    assert_eq!(
        panel.update(Msg::Released, AREA),
        Some(Action::Focus(session))
    );
    assert_eq!(panel.snapshot().state, CompanionState::Idle);
}

#[test]
fn the_floating_card_stays_between_the_top_and_status_bars() {
    let mut panel = Panel {
        mode: Mode::Floating,
        position: Some(Point::new(1000.0, 500.0)),
        ..Panel::default()
    };
    let small = Rectangle {
        width: 900.0,
        height: 628.0,
        ..AREA
    };
    assert_eq!(
        panel.origin(small),
        Point::new(900.0 - CARD_WIDTH, 672.0 - CARD_HEIGHT)
    );
    panel.position = Some(Point::new(-40.0, -1.0));
    assert_eq!(panel.origin(small), Point::new(0.0, 44.0));
    let tiny = Rectangle {
        width: 100.0,
        height: 28.0,
        ..AREA
    };
    assert_eq!(panel.origin(tiny), Point::new(0.0, 44.0));
    panel.mode = Mode::Docked;
    assert_eq!(
        panel.origin(AREA),
        Point::new(1264.0 - CARD_WIDTH, 756.0 - CARD_HEIGHT)
    );
}

#[test]
fn a_result_the_user_saw_is_not_kept() {
    let session = Uuid::new_v4();
    let see = |panel: &mut Panel, look| {
        panel.observe(
            [(session, look, AgentWait::Finished)].into_iter(),
            Some(session),
        );
        panel.snapshot().state
    };
    // The user was already in the tab, so its focus does not change.
    for seen in [AgentLook::Idle, AgentLook::Finished { seen: true }] {
        let mut panel = Panel::default();
        see(&mut panel, AgentLook::Running);
        panel.hook(session, CompanionEvent::Stop);
        assert_eq!(
            see(&mut panel, AgentLook::Finished { seen: false }),
            CompanionState::Finished
        );
        assert_eq!(see(&mut panel, seen), CompanionState::Idle, "{seen:?}");
    }
    // Without a notice in between, it does not stay on "Working" or "Needs you".
    for before in [AgentLook::Running, AgentLook::NeedsYou] {
        let mut panel = Panel::default();
        see(&mut panel, before);
        assert_eq!(
            see(&mut panel, AgentLook::Finished { seen: true }),
            CompanionState::Idle
        );
    }
}

#[test]
fn a_session_closed_out_of_sight_leaves_nothing_behind() {
    let mut panel = Panel::default();
    // Its hook came, but it closed before its look was read.
    panel.hook(Uuid::new_v4(), CompanionEvent::PermissionRequest);
    panel.observe(std::iter::empty(), None);
    assert_eq!(panel.snapshot().session, None);
    panel.hook(Uuid::new_v4(), CompanionEvent::PermissionRequest);
    panel.clear();
    assert_eq!(panel.snapshot().session, None);
}

#[test]
fn big_frames_are_scaled_down() {
    let atlas = |side: u32| {
        let dir = tempfile::tempdir().unwrap();
        let json = json!({
            "schemaVersion": 1, "image": "sheet.png", "frameWidth": side, "frameHeight": side / 2,
            "states": { "idle": [{ "x": 0, "y": 0 }] },
        });
        fs::write(dir.path().join("a.json"), json.to_string()).unwrap();
        fs::write(dir.path().join("sheet.png"), png(side, side / 2)).unwrap();
        let declared =
            serde_json::from_value(json!({ "id": "a", "renderer": "sprite", "entry": "a.json" }))
                .unwrap();
        let Art::Sprite { frames, .. } = load_art(dir.path(), &declared).unwrap() else {
            panic!("not a sprite");
        };
        match &frames[&(0, 0, side, side / 2)] {
            renderer_image::Handle::Rgba { width, height, .. } => (*width, *height),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(atlas(1024), (256, 128));
    assert_eq!(atlas(64), (64, 32));
}

#[test]
fn plugin_names_are_cleaned_and_capped() {
    assert_eq!(short("Bud\u{202e}dy\n"), "Buddy");
    assert_eq!(short("\u{061c}\u{2066}\u{e0041}"), "Companion");
    assert_eq!(short("A very long companion name"), "A very long com…");
}

#[test]
fn capability_renderer_and_safe_mode_gate_companions() {
    // Approved plugin without ui:companion offers no companions.
    let source = tempfile::tempdir().unwrap();
    let manifest = json!({
        "schemaVersion": 1, "id": "acme.other", "name": "Other", "version": "1.0.0",
        "engines": { "orbit": "*", "pluginApi": "1" },
        "capabilities": ["commands"],
        "contributes": {
            "commands": [{ "id": "ping", "title": "Ping" }]
        },
    });
    fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
    let config = tempfile::tempdir().unwrap();
    let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
    store::install(config.path(), source.path(), &inspected, &ORBIT).unwrap();
    let (plugins, grants) = installed(&config);
    assert!(sources(&plugins, &grants).is_empty());

    // Unsupported renderer (e.g. webview/live2d) is skipped by native companion discovery.
    let source2 = tempfile::tempdir().unwrap();
    let manifest2 = json!({
        "schemaVersion": 1, "id": "acme.live", "name": "Live", "version": "1.0.0",
        "engines": { "orbit": "*", "pluginApi": "1" },
        "capabilities": ["ui:companion"],
        "contributes": { "companions": [
            { "id": "live", "renderer": "live2d", "entry": "model.json" }
        ]},
    });
    fs::write(source2.path().join("plugin.json"), manifest2.to_string()).unwrap();
    fs::write(source2.path().join("model.json"), "{}").unwrap();
    let config2 = tempfile::tempdir().unwrap();
    let inspected2 = orbit_plugins::inspect(source2.path(), &ORBIT).unwrap();
    store::install(config2.path(), source2.path(), &inspected2, &ORBIT).unwrap();
    let (plugins2, grants2) = installed(&config2);
    assert!(sources(&plugins2, &grants2).is_empty());

    // Safe Mode disables plugins via config, flag, or environment variable.
    let no_args: [std::ffi::OsString; 0] = [];
    let flag_args = [
        std::ffi::OsString::from("orbit"),
        std::ffi::OsString::from("--no-plugins"),
    ];
    assert!(orbit_plugins::safe_mode(&no_args, None, false).is_some());
    assert!(orbit_plugins::safe_mode(&flag_args, None, true).is_some());
    assert!(orbit_plugins::safe_mode(&no_args, Some(std::ffi::OsStr::new("1")), true).is_some());
}

#[test]
fn single_frame_sprite_never_schedules_a_redraw() {
    let source = tempfile::tempdir().unwrap();
    let manifest = json!({
        "schemaVersion": 1, "id": "acme.still", "name": "Still", "version": "1.0.0",
        "engines": { "orbit": "*", "pluginApi": "1" },
        "capabilities": ["ui:companion"],
        "contributes": { "companions": [
            { "id": "still", "renderer": "sprite", "entry": "still.json" }
        ]},
    });
    let atlas = json!({
        "schemaVersion": 1, "image": "sheet.png", "frameWidth": 8, "frameHeight": 8,
        "states": { "idle": [{ "x": 0, "y": 0 }] },
    });
    fs::write(source.path().join("plugin.json"), manifest.to_string()).unwrap();
    fs::write(source.path().join("still.json"), atlas.to_string()).unwrap();
    fs::write(source.path().join("sheet.png"), png(8, 8)).unwrap();
    let config = tempfile::tempdir().unwrap();
    let inspected = orbit_plugins::inspect(source.path(), &ORBIT).unwrap();
    store::install(config.path(), source.path(), &inspected, &ORBIT).unwrap();
    let (plugins, grants) = installed(&config);
    let still = load(sources(&plugins, &grants)).remove(0);
    assert_eq!(
        next_tick(
            &still.art,
            CompanionState::Idle,
            Duration::ZERO,
            false,
            false
        ),
        None
    );
}

#[test]
fn wait_reasons_and_tool_events_update_copy_and_state() {
    let session = Uuid::new_v4();
    let mut panel = Panel::default();

    // Upgrading wait reason while look remains NeedsYou reaches the reducer.
    panel.observe(
        [(session, AgentLook::NeedsYou, AgentWait::Quiet)].into_iter(),
        None,
    );
    assert_eq!(panel.snapshot().reason, Some(WaitReason::Input));
    assert_eq!(
        copy(panel.snapshot().state, panel.snapshot().reason).headline,
        "Waiting for you"
    );

    panel.observe(
        [(session, AgentLook::NeedsYou, AgentWait::Question)].into_iter(),
        None,
    );
    assert_eq!(panel.snapshot().reason, Some(WaitReason::Question));
    assert_eq!(
        copy(panel.snapshot().state, panel.snapshot().reason).headline,
        "Has a question"
    );

    panel.observe(
        [(session, AgentLook::NeedsYou, AgentWait::Plan)].into_iter(),
        None,
    );
    assert_eq!(panel.snapshot().reason, Some(WaitReason::PlanApproval));
    assert_eq!(
        copy(panel.snapshot().state, panel.snapshot().reason).headline,
        "Plan ready to review"
    );

    // PreToolUse -> Working, PostToolUse / ToolDenied -> Thinking.
    panel.hook(session, CompanionEvent::PreToolUse);
    assert_eq!(panel.snapshot().state, CompanionState::Working);
    panel.hook(session, CompanionEvent::PostToolUse);
    assert_eq!(panel.snapshot().state, CompanionState::Thinking);
    panel.hook(session, CompanionEvent::PreToolUse);
    panel.hook(session, CompanionEvent::ToolDenied);
    assert_eq!(panel.snapshot().state, CompanionState::Thinking);
}

#[test]
fn an_svg_is_drawn_when_loaded_and_a_broken_one_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let load = |body: &str| {
        let text =
            format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 4">{body}</svg>"#);
        fs::write(dir.path().join("a.svg"), text).unwrap();
        let declared =
            serde_json::from_value(json!({ "id": "a", "renderer": "svg", "entry": "a.svg" }))
                .unwrap();
        load_art(dir.path(), &declared)
    };
    let Ok(Art::Svg(pictures)) = load(r#"<rect width="8" height="4" fill="red"/>"#) else {
        panic!("not drawn");
    };
    assert_eq!(pictures.len(), STATES.len());
    let renderer_image::Handle::Rgba { width, pixels, .. } = &pictures[0].1 else {
        panic!("not pixels");
    };
    assert_eq!(*width, SVG_RASTER);
    let at = |x: usize, y: usize| &pixels[(y * SVG_RASTER as usize + x) * 4..][..4];
    // Wide drawings are centered, with nothing above or below.
    assert_eq!(at(120, 120), [255, 0, 0, 255]);
    assert_eq!(at(120, 10)[3], 0);

    // The deepest accepted file fits in the stack of a plain thread.
    let (open, close) = (r#"<g opacity="0.9">"#.repeat(60), "</g>".repeat(60));
    assert!(load(&format!(r#"{open}<rect width="8" height="4"/>{close}"#)).is_ok());
    assert!(load("<g></b>").is_err());

    // Single-SVG companions share one rasterized handle across all states.
    assert!(pictures
        .iter()
        .all(|(_, handle)| handle.id() == pictures[0].1.id()));

    // Subnormal dimensions that would produce non-finite scale are refused cleanly.
    let tiny = r#"<svg xmlns="http://www.w3.org/2000/svg" width="1e-38" height="1e-38"><rect width="1" height="1"/></svg>"#;
    assert!(crate::mermaid::raster_square(tiny, SVG_RASTER).is_err());
}

#[test]
fn leaving_the_window_cancels_press_without_clicking() {
    let session = Uuid::new_v4();
    let mut panel = Panel::default();
    panel.hook(session, CompanionEvent::Stop);
    panel.update(Msg::ToggleMode, AREA);

    // Press and immediately leave the window without moving: must not focus or acknowledge.
    panel.update(Msg::Pressed, AREA);
    assert_eq!(panel.update(Msg::CancelDrag, AREA), None);
    assert_eq!(panel.snapshot().state, CompanionState::Finished);
    assert_eq!(panel.update(Msg::Released, AREA), None);

    // Drag, then leave the window: keeps the dragged position and does not click.
    panel.update(Msg::Pressed, AREA);
    panel.update(Msg::Moved(Point::new(1100.0, 600.0)), AREA);
    panel.update(Msg::Moved(Point::new(900.0, 400.0)), AREA);
    assert_eq!(panel.update(Msg::CancelDrag, AREA), None);
    assert_eq!(panel.snapshot().state, CompanionState::Finished);
    assert_eq!(panel.origin(AREA), Point::new(856.0, 286.0));
}
