//! The app in front on GNOME, against a made-up shell with and without the extension.
use crate::kwin::{Said, ear, hears, window};
use crate::shell::until;
use ratonera_daemon::desktop::gnome::Gnome;
use ratonera_daemon::desktop::{Focus, FocusSource};
use ratonera_fakes::PrivateBus;
use ratonera_fakes::desktop::Program;
use ratonera_fakes::gnome_shell::{Shell, json};
use std::time::Duration;

fn follow(bus: &PrivateBus, patience: impl Into<Option<Duration>>) -> (Program, Said<Focus>) {
    let us = Program::patient(bus, patience);
    let (tell, said) = ear();
    let source = Gnome {
        bus: us.bus.clone(),
    };
    us.spawn(source.run(tell));
    (us, said)
}

fn heard(said: &Said<Focus>) -> Vec<Focus> {
    std::mem::take(&mut *said.lock().unwrap())
}

#[test]
fn the_app_in_front() {
    let bus = PrivateBus::start();
    let (_us, said) = follow(&bus, None);
    hears(&said, &Focus::NotHere);
    // It comes later than we do, and the extension after it.
    let shell = Shell::start(&bus);
    hears(&said, &Focus::NotHere);
    shell.front(&json("org.gnome.Calculator", 77, "2 + 2"));
    shell.switch(true);
    hears(&said, &window("org.gnome.Calculator", "", Some(77)));
    shell.front(&json("steam_app_427520", 78, "a game"));
    hears(&said, &window("steam_app_427520", "", Some(78)));
    // No window at all.
    shell.front("{}");
    hears(&said, &Focus::Front(None));
    assert_eq!(shell.asked(), 1);

    // The person switches it off, and on again.
    shell.switch(false);
    hears(&said, &Focus::NotHere);
    shell.front(&json("Mail", 79, "a letter"));
    shell.switch(true);
    hears(&said, &window("Mail", "", Some(79)));
    assert_eq!(shell.asked(), 2);

    // GNOME ends and starts again.
    drop(shell);
    hears(&said, &Focus::NotHere);
    let shell = Shell::start(&bus);
    shell.front(&json("Files", 80, "a folder"));
    shell.switch(true);
    hears(&said, &window("Files", "", Some(80)));
}

/// It is there before us.
#[test]
fn a_service_that_starts_later() {
    let bus = PrivateBus::start();
    let shell = Shell::start(&bus);
    shell.front(&json("Mail", 79, "a letter"));
    shell.switch(true);
    let (_us, said) = follow(&bus, None);
    hears(&said, &window("Mail", "", Some(79)));
    assert_eq!(shell.asked(), 1);
}

/// GNOME switches extensions off then. That is no news for the profile, and nobody is asked.
#[test]
fn a_locked_screen() {
    let bus = PrivateBus::start();
    let shell = Shell::start(&bus);
    shell.front(&json("Factorio", 5, "a factory"));
    shell.switch(true);
    let (_us, said) = follow(&bus, None);
    hears(&said, &window("Factorio", "", Some(5)));
    heard(&said);
    shell.lock(true);
    // It also changes behind the lock.
    shell.front(&json("Mail", 6, "a letter"));
    shell.lock(false);
    until("the mail", || {
        said.lock().unwrap().contains(&window("Mail", "", Some(6)))
    });
    assert_eq!(heard(&said), [Focus::Works, window("Mail", "", Some(6))]);
    assert_eq!(shell.asked(), 2);
    // Here it is gone for good.
    shell.remove();
    hears(&said, &Focus::NotHere);
    assert_eq!(shell.asked(), 2);
}

#[test]
fn only_the_shell_of_now_counts() {
    let bus = PrivateBus::start();
    let shell = Shell::start(&bus);
    shell.front(&json("Truth", 1, ""));
    shell.switch(true);
    let (us, said) = follow(&bus, None);
    hears(&said, &window("Truth", "", Some(1)));
    // To all, and to us alone, which no match rule of ours can keep away.
    let liar = Shell::without_the_name(&bus);
    liar.switch(true);
    liar.front(&json("Lie", 2, ""));
    liar.says_to(us.bus.unique_name().unwrap(), &json("Lie", 2, ""));
    liar.lock(true);
    liar.remove();
    shell.front(&json("Still true", 3, ""));
    until("the truth", || {
        { said.lock().unwrap() }.contains(&window("Still true", "", Some(3)))
    });
    let heard = heard(&said);
    let is_true = |f: &Focus| *f == Focus::Works || *f == window("Still true", "", Some(3));
    assert!(heard.iter().all(is_true), "{heard:?}");
    assert_eq!(liar.asked(), 0);
}

/// Right after the login the shell has much to do.
#[test]
fn a_shell_that_hangs() {
    let bus = PrivateBus::start();
    let shell = Shell::start(&bus);
    shell.front(&json("Mail", 1, ""));
    shell.switch(true);
    shell.hangs(true);
    let (_us, said) = follow(&bus, Duration::from_millis(30));
    until("two questions", || shell.asked() == 2);
    assert_eq!(heard(&said), []);
    shell.hangs(false);
    hears(&said, &window("Mail", "", Some(1)));

    // It never answers, and is asked six times.
    let bus = PrivateBus::start();
    let shell = Shell::start(&bus);
    shell.switch(true);
    shell.hangs(true);
    let (_us, said) = follow(&bus, Duration::from_millis(2));
    hears(&said, &Focus::NotHere);
    assert_eq!(shell.asked(), 6);
    // Its signal is good enough.
    shell.front(&json("Mail", 1, ""));
    hears(&said, &window("Mail", "", Some(1)));
}
