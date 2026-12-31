//! Asks the desktop for F8, as the service does for the second actions, and prints what it tells.
//! No mouse, no settings and no keyboard is opened. A person runs it, and Ctrl+C ends it:
//! `cargo run -p ratonera-daemon --example held_key [number]`. Another number asks once more.
use ratonera_daemon::desktop::hold_key::run;
use ratonera_daemon::orders::hold_key::{Ask, Said};
use ratonera_ipc::KeyToHold;
use std::time::Instant;
use tokio::sync::mpsc::unbounded_channel;

const F8: u16 = 66;
/// Not one that the service would use.
const FIRST: u32 = 900;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let number: u32 = std::env::args().nth(1).map_or(Ok(0), |n| n.parse())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let bus = zbus::Connection::session().await?;
        let (ask, asked) = unbounded_channel();
        ask.send(Ask::Look)?;
        ask.send(Ask::Keys([(F8, FIRST + number)].into()))?;
        let start = Instant::now();
        let connect = || async { zbus::Connection::session().await.ok() };
        run(bus, connect, asked, move |said| {
            let text = match said {
                Said::IsHere(true) => "This desktop can do it.".into(),
                Said::IsHere(false) => "This desktop cannot do it.".into(),
                Said::Key(_, down) => if down { "DOWN" } else { "UP" }.into(),
                Said::Is(KeyToHold::Asking) => "Look for the question of your desktop.".into(),
                Said::Is(KeyToHold::Ready(keys)) => format!("Ready. The key is {:?}.", keys[&F8]),
                Said::Is(state) => format!("{state:?}"),
            };
            println!("{:8.2} s  {text}", start.elapsed().as_secs_f32());
        })
        .await;
        drop(ask);
        Ok(())
    })
}
