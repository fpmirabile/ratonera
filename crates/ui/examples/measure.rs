//! Time until the window can be clicked, time of a whole new frame, and memory, without opening a
//! window. It talks to a service with simulated mice, as the program does. A real window adds the
//! connection to the desktop and its buffers, which this cannot see.
//!
//! In a bus that can start nothing: an ordinary one would start an installed Ratonera, which opens
//! the real mouse. "The window" in `agents/testing.md` makes `target/bus.conf`.
//! ```sh
//! cargo build --profile window -p ratonera-ipc --bin ratonera-simulated-service
//! cargo build --profile window -p ratonera-ui --example measure
//! dbus-run-session --config-file=target/bus.conf -- sh -c '
//!     target/window/ratonera-simulated-service & sleep 1
//!     target/window/examples/measure "$DBUS_SESSION_BUS_ADDRESS"; kill $!'
//! ```
#[path = "../tests/it/common.rs"]
mod common;

use ratonera_ipc::Bus;
use ratonera_ui::App;
use ratonera_ui::window::Page;
use ratonera_ui::worker::{OnBus, Order, work};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, Model, PhysicalSize};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

fn main() {
    let address = std::env::args().nth(1);
    let bus = Bus::At(address.expect("the address of a bus, see the top of this file"));
    let start = Instant::now();
    common::no_screen();
    let (orders, to_do) = channel();
    let (tell, news) = channel();
    let (arrive, arrived) = channel();
    let ask = orders.clone();
    let app = App::new(news, move |r| drop(ask.send(Order::Ask(r)))).expect("a window");
    let (service, again) = (OnBus::new(bus, orders.clone(), None), orders.clone());
    let worker = std::thread::spawn(move || {
        work(
            service,
            to_do,
            again,
            || Ok(()),
            |_| Ok(None),
            |news| {
                let _ = tell.send(news);
                let _ = arrive.send(());
            },
        )
    });
    let page = app.window.global::<Page>();
    let window = app.window.window();
    let scale_factor = 1.5;
    window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor });
    window.set_size(PhysicalSize::new(1920, 1200));
    let size = slint::LogicalSize::new(1280., 800.);
    window.dispatch_event(WindowEvent::Resized { size });
    app.window.show().expect("shows");
    let next_news = || {
        let arrived = arrived.recv_timeout(Duration::from_secs(5));
        arrived.expect("the service answers");
        page.invoke_news();
    };
    while page.get_cards().row_count() == 0 {
        next_news();
    }
    window.take_snapshot().expect("draws");
    println!("ready to click, 1920x1200 pixels: {:?}", start.elapsed());

    page.invoke_open_card(0);
    let frames = 60;
    let start = Instant::now();
    for i in 0..frames {
        page.invoke_open(i % 5);
        window.take_snapshot().expect("draws");
    }
    println!("a whole new frame: {:?}", start.elapsed() / frames as u32);

    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let of_memory = ["VmRSS", "VmHWM", "RssAnon", "RssFile"];
    for line in status.lines() {
        if of_memory.iter().any(|name| line.starts_with(name)) {
            println!("{line}");
        }
    }
    let start = Instant::now();
    app.finish(Duration::from_secs(1));
    let _ = orders.send(Order::End);
    let _ = worker.join();
    println!("closed: {:?}", start.elapsed());
}
