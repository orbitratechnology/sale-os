//! Keyboard-wedge scans through the real engine (ADR-022).
use nsh_core::platform::Os;
use nsh_core::prelude::*;
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;
use pos_app::scan::wedge::scan_area;
use pos_app::scan::{take_keyboard, take_keyboard_soon};
use pos_app::ui::{self, Holds};

/// Counts scans and presses, with the keyboard on the scanning area to begin with.
#[component]
fn Probe() -> impl IntoElement {
    let codes = signal(Vec::<String>::new());
    let presses = signal(0_u32);
    let root = element_ref();
    nsh_core::element::desktop::window().id("main").content(move || {
        effect(move || root.focus());
        scan_area(
            Default::default,
            || false,
            move |s| codes.update(|c| c.push(s.raw)),
            |_| (),
        )
        .element_ref(&root)
        .flex_1()
        .child(text(move || format!("Scans: {}", codes.get().join(" "))))
        .child(text(move || format!("Presses: {}", presses.get())))
        .child(
            nsh_base::button()
                .on_press(move || presses.update(|p| *p += 1))
                .child(text("Pay")),
        )
    })
}

fn start() -> Headless {
    let mut config = EngineConfig::new(Root::of::<Probe>());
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

/// F2 asks for the keyboard as the till does after a press, F3 as after an item was found.
#[component]
fn Beside() -> impl IntoElement {
    ui::Typing::provide();
    let typed = signal(String::new());
    let home = element_ref();
    nsh_core::element::desktop::window().id("main").content(move || {
        scan_area(Default::default, || false, |_| (), |_| ())
            .element_ref(&home)
            .on_key_down(move |e: &KeyEvent| match e.key.as_ref() {
                "F2" => take_keyboard(home),
                "F3" => take_keyboard_soon(home),
                _ => {}
            })
            .flex_1()
            .child(text(move || format!("Typed: {}", typed.get())))
            .child(ui::text_input(|| "Name".to_owned(), Holds::Search, typed))
    })
}

#[test]
fn who_goes_into_a_field_as_the_till_takes_the_keyboard_gets_it_back() {
    let mut config = EngineConfig::new(Root::of::<Beside>());
    config.environment.os = Os::Linux;
    let mut app = Headless::start(config).unwrap();
    app.wait_for("Typed: ").unwrap();
    // Onto the area that hears scans.
    app.press_key("tab").unwrap();
    let mut typed = String::new();
    for asks in ["f2", "f3"] {
        // The second key comes before the till could answer to the first.
        app.press_keys(&[asks, "tab"]).unwrap();
        app.wait(std::time::Duration::from_millis(60)).unwrap();
        app.press_key("a").unwrap();
        typed.push('a');
        assert!(
            app.shows(&format!("Typed: {typed}")),
            "{asks}: {:?}",
            app.screen().texts()
        );
        // Nobody in between: the till has it.
        app.press_key("escape").unwrap();
        app.press_key("tab").unwrap();
        app.press_key(asks).unwrap();
        app.wait(std::time::Duration::from_millis(60)).unwrap();
        app.press_key("b").unwrap();
        assert!(
            app.shows(&format!("Typed: {typed}")),
            "{asks}: {:?}",
            app.screen().texts()
        );
        // Until the "b" cannot be the start of a scan any more, which would keep Tab.
        app.wait(std::time::Duration::from_millis(400)).unwrap();
    }
}
