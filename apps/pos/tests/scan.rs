//! Keyboard-wedge scans through the real engine (ADR-022).
use nsh_core::platform::Os;
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

fn start() -> Headless {
    let mut config = EngineConfig::new(Root::of::<pos_app::App>());
    config.environment.os = Os::Linux;
    let mut app = Headless::start(config).unwrap();
    app.wait_for("Scans: ").unwrap();
    app
}

/// Tabs to the Pay button and proves Enter would press it.
fn focus_pay(app: &mut Headless) {
    for _ in 0..3 {
        app.press_key("tab").unwrap();
        app.press_key("enter").unwrap();
        if app.shows("Presses: 1") {
            return;
        }
    }
    panic!("Tab never reached Pay: {:?}", app.screen().texts());
}

#[test]
fn a_scan_with_a_button_focused_is_a_scan_and_presses_nothing() {
    let mut app = start();
    focus_pay(&mut app);
    let code: Vec<String> = "4006381333931".chars().map(String::from).collect();
    for c in &code {
        app.press_key(c).unwrap();
    }
    app.press_key("enter").unwrap();
    assert!(app.shows("Scans: 4006381333931"), "{:?}", app.screen().texts());
    assert!(app.shows("Presses: 1"));
}

#[test]
fn enter_works_again_after_a_stray_letter() {
    let mut app = start();
    focus_pay(&mut app);
    app.press_key("a").unwrap();
    app.wait(std::time::Duration::from_millis(400)).unwrap();
    app.press_key("enter").unwrap();
    assert!(app.shows("Presses: 2"), "{:?}", app.screen().texts());
}
