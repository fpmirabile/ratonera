//! `ratonera-ui`: opens the window and connects it with the service on the session bus. Everything
//! else is in the library, because a test can neither open a window nor use that bus.
use ratonera_ipc::{Bus, Call, only_window};
use ratonera_ui::window::{MainWindow, Page};
use ratonera_ui::worker::{OnBus, Order, ask_permission, choose, end, work};
use ratonera_ui::{APP_ID, App, sidebar};
use slint::ComponentHandle;
use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::platform::scancode::PhysicalKeyExtScancode;
use slint::winit_030::winit::platform::startup_notify::set_activation_token_env;
use slint::winit_030::winit::window::ActivationToken;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, OnceLock};
use std::thread;

fn main() -> Result<(), slint::PlatformError> {
    let opened: Arc<OnceLock<slint::Weak<MainWindow>>> = Arc::default();
    let window = opened.clone();
    let is_over = Arc::new(AtomicBool::new(false));
    let over = is_over.clone();
    let called = move |call| {
        if call == Call::Quit {
            over.store(true, Ordering::SeqCst);
        }
        // Without one yet, it is about to come to the front by itself, or never opens.
        if let Some(window) = window.get() {
            let _ = window.upgrade_in_event_loop(|w| match call {
                Call::Show(token) => come_to_front(&w, token),
                Call::Quit => drop(slint::quit_event_loop()),
            });
        }
    };
    // Whoever started us sets it. Slint reads it too, for the window that opens now.
    let token = std::env::var("XDG_ACTIVATION_TOKEN").ok();
    let only = match only_window(Bus::Session, token.as_deref(), Box::new(called)) {
        Ok(None) => return Ok(()),
        Ok(only) => only,
        // Without a bus nobody can tell; the page says what is wrong then.
        Err(_) => None,
    };

    let (orders, to_do) = channel();
    let (tell, news) = channel();

    let ask = orders.clone();
    let app = App::new(news, move |request| drop(ask.send(Order::Ask(request))))?;
    if let Some(folder) = sidebar::state_folder() {
        sidebar::remember(&app, folder);
    }
    // The service knows by it too that this is no game.
    slint::set_xdg_app_id(APP_ID)?;

    let window = app.window.as_weak();
    let _ = opened.set(window.clone());
    let tell = move |news| {
        let _ = tell.send(news);
        // An error means that the window has closed.
        let _ = window.upgrade_in_event_loop(|w| w.global::<Page>().invoke_news());
    };
    let service = OnBus::new(Bus::Session, orders.clone(), ratonera_ipc::downloads());
    let again = orders.clone();
    let worker = thread::spawn(move || work(service, to_do, again, ask_permission, choose, tell));

    listen(&app);
    app.window.window().on_close_requested(|| {
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });
    // Not `run`, which ends when `come_to_front` hides the window.
    let result = if is_over.load(Ordering::SeqCst) {
        Ok(())
    } else {
        let result = app.window.show();
        result.and_then(|()| slint::run_event_loop_until_quit())
    };
    let _ = app.window.hide();
    let is_over = is_over.load(Ordering::SeqCst);
    end(&app, &orders, worker, only, is_over, Bus::Session);
    result
}

/// Somebody has started the program again. A window on Wayland cannot come to the front by itself,
/// and winit 0.30 uses a token only for a new one, so this one closes and opens again with it.
fn come_to_front(window: &MainWindow, token: Option<String>) {
    let name = |var| std::env::var_os(var).is_some_and(|v| !v.is_empty());
    let is_wayland = name("WAYLAND_DISPLAY") || name("WAYLAND_SOCKET");
    let has_focus = window.window().with_winit_window(|w| {
        w.set_minimized(false);
        w.focus_window();
        w.has_focus()
    });
    if is_wayland && has_focus != Some(true) {
        if let Some(token) = token {
            set_activation_token_env(ActivationToken::from_raw(token));
        }
        // The new one knows neither by itself.
        let (size, is_maximized) = (window.window().size(), window.window().is_maximized());
        let _ = window.hide();
        window.window().set_size(size);
        window.window().set_maximized(is_maximized);
        let _ = window.show();
    }
}

/// What only the window system knows: which key it is and not which character it types, and
/// whether the window has the keyboard.
fn listen(app: &Rc<App>) {
    let weak = Rc::downgrade(app);
    app.window.window().on_winit_window_event(move |_, event| {
        let Some(app) = weak.upgrade() else {
            return EventResult::Propagate;
        };
        match event {
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => {
                let code = event.physical_key.to_scancode();
                let code = code.and_then(|c| u16::try_from(c).ok());
                let down = event.state == ElementState::Pressed;
                if code.is_some_and(|code| app.key(code, down, app.now())) {
                    return EventResult::PreventDefault;
                }
                app.keep_keyboard();
            }
            WindowEvent::Focused(has) => app.set_keyboard(*has),
            _ => {}
        }
        EventResult::Propagate
    });
}
