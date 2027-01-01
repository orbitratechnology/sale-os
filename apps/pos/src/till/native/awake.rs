//! Keeping the screen on while it is needed: a till that goes dark between two customers costs each
//! of them a moment, and a customer's screen that is dark shows nothing. The system is asked in its
//! own way and lets the screen go dark again as soon as the till no longer asks.

use nsh_core::element::run_on_main_thread;
use nsh_core::prelude::*;

/// What must stay awake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Awake {
    /// Nothing: the screen goes dark as the system is set.
    Nothing,
    /// The computer, with its screen dark if it likes: the other tills send their sales to it.
    Computer,
    Screen,
}

/// Asks the system for it, in place of what was asked before.
pub(super) fn keep(what: Awake) {
    spawn(async move {
        let kept = run_on_main_thread(move || here::keep(what)).await;
        if !matches!(kept, Ok(Ok(()))) {
            tracing::warn!("the system does not keep the screen on");
        }
    });
}

#[cfg(any(windows, target_os = "macos"))]
mod here {
    use super::Awake;
    use std::cell::RefCell;

    thread_local! {
        // It holds for as long as it is kept, and on Windows only on the thread that asked.
        static KEPT: RefCell<Option<keepawake::KeepAwake>> = const { RefCell::new(None) };
    }

    pub(super) fn keep(what: Awake) -> Result<(), String> {
        KEPT.with(|kept| {
            let mut kept = kept.borrow_mut();
            // What was asked before is taken back first: Windows remembers only one.
            *kept = None;
            if what == Awake::Nothing {
                return Ok(());
            }
            let asked = keepawake::Builder::default()
                .display(what == Awake::Screen)
                .idle(true)
                .reason("A till is open")
                .app_name("Sale OS")
                .app_reverse_domain("dev.saleos.pos")
                .create()
                .map_err(|e| e.to_string())?;
            *kept = Some(asked);
            Ok(())
        })
    }
}

#[cfg(target_os = "linux")]
mod here {
    use super::Awake;
    use gtk4::prelude::*;
    use std::cell::Cell;

    thread_local! {
        static KEPT: Cell<u32> = const { Cell::new(0) };
    }

    pub(super) fn keep(what: Awake) -> Result<(), String> {
        let app = gtk4::gio::Application::default().and_downcast::<gtk4::Application>();
        // Without an application (the tests) there is no session to ask.
        let Some(app) = app else { return Ok(()) };
        let before = KEPT.replace(0);
        if before != 0 {
            app.uninhibit(before);
        }
        let flags = match what {
            Awake::Nothing => return Ok(()),
            Awake::Computer => gtk4::ApplicationInhibitFlags::SUSPEND,
            Awake::Screen => gtk4::ApplicationInhibitFlags::SUSPEND | gtk4::ApplicationInhibitFlags::IDLE,
        };
        let window = app.active_window().or_else(|| app.windows().into_iter().next());
        // 0: the desktop has nobody who listens; there the screen goes dark as before.
        KEPT.set(app.inhibit(window.as_ref(), flags, Some("A till is open")));
        Ok(())
    }
}

#[cfg(target_os = "android")]
mod here {
    use super::Awake;
    use nsh::jni::objects::JValue;

    /// `WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON`: Android drops it by itself when the app is
    /// not in front.
    const KEEP_SCREEN_ON: i32 = 0x80;

    pub(super) fn keep(what: Awake) -> Result<(), String> {
        nsh::with_env(|env| {
            let Some(activity) = nsh::presenting_activity(env)? else {
                return Ok(());
            };
            let window = env
                .call_method(&activity, "getWindow", "()Landroid/view/Window;", &[])?
                .l()?;
            let change = if what == Awake::Screen {
                "addFlags"
            } else {
                "clearFlags"
            };
            env.call_method(&window, change, "(I)V", &[JValue::Int(KEEP_SCREEN_ON)])?;
            Ok(())
        })
        .map_err(|e| e.to_string())
    }
}

#[cfg(target_os = "ios")]
mod here {
    use super::Awake;
    use objc2::MainThreadMarker;
    use objc2_ui_kit::UIApplication;

    pub(super) fn keep(what: Awake) -> Result<(), String> {
        let here = MainThreadMarker::new().ok_or("not on the main thread")?;
        UIApplication::sharedApplication(here).setIdleTimerDisabled(what == Awake::Screen);
        Ok(())
    }
}
