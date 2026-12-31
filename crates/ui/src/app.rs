//! Between `View` and the window: shows its state and passes on what is clicked and typed.
use crate::view::labels::{Label, Spot, Stage, cut, least_height};
use crate::view::lights::{Lamp, Swatch, rgb};
use crate::view::speed::Tick;
use crate::view::{
    self, Field, Finds, Grip, Keys, Line, Mode, News, Number, Offered, Panel, Place, Question,
    Request, Slide, Step, Tab, View, Way, drawing::Drawing,
};
use crate::window::{
    self, ButtonRow, Choice, Focus, MainWindow, Middle, NumberKind, Page, PanelKind, SlideKind,
    Slider, Tip,
};
use ratonera_model::Mouse;
// Not public in Slint, which `Cargo.toml` ties to one exact version. See `keep_keyboard` and `key`.
use slint::private_unstable_api::re_exports::{TextInput, WindowInner};
use slint::{Color, ComponentHandle, Model, SharedString, Timer, TimerMode, VecModel};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// How long Esc is held to stop a recording without the pointer.
const HOLD_ESC: Duration = Duration::from_secs(1);
/// After this long without an answer the window says that it waits.
const LATE: Duration = Duration::from_millis(500);
/// Many people click twice on everything. When the first click has moved the page or changed a
/// list, the second one would hit something else.
const SECOND_CLICK: Duration = Duration::from_millis(400);
/// Between two looks at what is under a hand that drags. The service takes ten a second.
const TRY_AGAIN: Duration = Duration::from_millis(100);
/// So many keys of a recording are in the panel.
const SHOWN: usize = 24;

pub struct App {
    pub window: MainWindow,
    view: RefCell<View>,
    news: Receiver<News>,
    ask: Box<dyn Fn(Request)>,
    start: Instant,
    /// Size of the area with the drawing and its labels, and what is taken of it at the bottom.
    area: Cell<([f32; 2], f32)>,
    labels: RefCell<Labels>,
    ruler: Cell<f32>,
    lists: Lists,
    /// By the name of the device file; "" is the one of any other mouse.
    small: RefCell<HashMap<String, Small>>,
    hold_esc: Timer,
    late: Timer,
    second_click: Timer,
    counting: Timer,
    trying: Timer,
    quits: Cell<bool>,
}

/// Kept, because looking for lines that do not cross takes a while, and much is shown again and
/// again, such as a speed that follows the hand.
#[derive(Default)]
struct Labels {
    places: Vec<Option<Label>>,
    /// What they are for.
    of: Option<(Stage, f32, Vec<Spot>)>,
}

/// The drawing beside the name.
#[derive(Clone)]
struct Small {
    body: SharedString,
    buttons: SharedString,
    width: f32,
    height: f32,
}

/// What the lists in the window show.
#[derive(Default)]
struct Lists {
    troubles: Rc<VecModel<window::Found>>,
    cards: Rc<VecModel<window::Card>>,
    profiles: Rc<VecModel<window::Profile>>,
    /// Of each profile: the same list again, so that its row is the same too.
    apps: RefCell<Vec<Rc<VecModel<SharedString>>>>,
    tabs: Rc<VecModel<SharedString>>,
    speed_steps: Rc<VecModel<window::Tick>>,
    scale: Rc<VecModel<window::Tick>>,
    dpi_steps: Rc<VecModel<Choice>>,
    rates: Rc<VecModel<Choice>>,
    buttons: Rc<VecModel<ButtonRow>>,
    details: Rc<VecModel<SharedString>>,
    sets: Rc<VecModel<Choice>>,
    other_keys: Rc<VecModel<SharedString>>,
    effects: Rc<VecModel<Choice>>,
    lamps: Rc<VecModel<window::Lamp>>,
    swatches: Rc<VecModel<window::Swatch>>,
    dark_after: Rc<VecModel<Choice>>,
    macros: Rc<VecModel<Choice>>,
    modes: Rc<VecModel<Choice>>,
    keys: Rc<VecModel<window::Step>>,
    switches: Rc<VecModel<Choice>>,
    choices: Rc<VecModel<window::Offered>>,
    heard: Rc<VecModel<SharedString>>,
    programs: Rc<VecModel<Choice>>,
    names: Rc<VecModel<Choice>>,
    start_lines: Rc<VecModel<window::StartLine>>,
}

fn show_notice(page: &Page, notice: view::Notice) {
    page.set_notice_title(notice.title.into());
    page.set_notice_text(notice.text.into());
    page.set_notice_details(notice.details.into());
    page.set_notice_command(notice.command.into());
    page.set_notice_button(notice.button.into());
    page.set_notice_has_logs(notice.has_logs);
}

/// Where the person is, as far as it matters for who has the keyboard after a click.
struct Standing {
    at: (Place, Tab),
    /// What has opened what is open: the name that it has in `Focus::back`.
    opener: Option<String>,
    is_second: bool,
    has_add_button: bool,
    profiles: usize,
}

impl Standing {
    fn of(view: &View) -> Self {
        Self {
            at: (view.place(), view.tab()),
            opener: opener(view),
            is_second: view.is_second(),
            has_add_button: view.can_add_mouse() || view.can_edit_mouse(),
            profiles: view.settings().profiles.len(),
        }
    }

    /// The name for `Focus::back`. `None`: it stays where it is.
    fn keyboard_after(self, before: Self) -> Option<String> {
        if self.at != before.at {
            return Some(String::new());
        }
        match (before.opener, self.opener) {
            (Some(opener), None) => Some(match &*opener {
                // It is described by us again, or not here.
                "add-mouse" if !self.has_add_button => "sets".into(),
                // Without a button for them there are no second actions.
                "hold" if !self.is_second => "sets".into(),
                // Whoever has added one goes on with it. It may be below the edge, and what gets the
                // keyboard comes into sight.
                "new-profile" if self.profiles > before.profiles => {
                    format!("add-app{}", before.profiles)
                }
                _ => opener,
            }),
            // Whatever had it last time may have gone before it could take the keyboard.
            (None, Some(_)) => Some(String::new()),
            _ => None,
        }
    }
}

fn opener(view: &View) -> Option<String> {
    match view.panel() {
        _ if view.has_profile_menu() => Some("profiles".into()),
        Panel::Assign(i, _) => Some(i.to_string()),
        Panel::Macro(Keys::New, _) => Some("record-macro".into()),
        Panel::Macro(Keys::Again, _) => Some("record-again".into()),
        Panel::Macro(Keys::Add, _) => Some("add-key".into()),
        Panel::Timing => Some("timing".into()),
        Panel::Pointer => Some("options".into()),
        Panel::Lights => Some("light-options".into()),
        Panel::AddProgram(None) => Some("new-profile".into()),
        Panel::AddProgram(Some(id)) => {
            let place = view.settings().profiles.iter().position(|p| p.id == *id);
            place.map(|i| format!("add-app{i}"))
        }
        Panel::Share(_) if !view.can_edit_mouse() => Some("share-mouse".into()),
        Panel::Describe(_) | Panel::Share(_) => Some("add-mouse".into()),
        Panel::Logs => Some("logs".into()),
        Panel::Closed => view.is_choosing_hold().then(|| "hold".into()),
    }
}

impl App {
    /// `ask` must not wait: the window stands still meanwhile. The answers come through `news`;
    /// whoever sends one calls `Page::invoke_news` afterwards.
    pub fn new(
        news: Receiver<News>,
        ask: impl Fn(Request) + 'static,
    ) -> Result<Rc<Self>, slint::PlatformError> {
        let app = Rc::new(Self {
            window: with_a_font(MainWindow::new()?),
            view: RefCell::default(),
            news,
            ask: Box::new(ask),
            start: Instant::now(),
            area: Cell::default(),
            labels: RefCell::default(),
            ruler: Cell::default(),
            lists: Lists::default(),
            small: RefCell::default(),
            hold_esc: Timer::default(),
            late: Timer::default(),
            second_click: Timer::default(),
            counting: Timer::default(),
            trying: Timer::default(),
            quits: Cell::default(),
        });
        app.start();
        app.connect();
        app.update(|_| {});
        Ok(app)
    }

    /// What stays the same while the window is open.
    fn start(&self) {
        let page = self.window.global::<Page>();
        let lists = &self.lists;
        page.set_troubles(lists.troubles.clone().into());
        page.set_cards(lists.cards.clone().into());
        page.set_profiles(lists.profiles.clone().into());
        page.set_tabs(lists.tabs.clone().into());
        page.set_steps(lists.speed_steps.clone().into());
        page.set_scale(lists.scale.clone().into());
        page.set_dpi_steps(lists.dpi_steps.clone().into());
        page.set_rates(lists.rates.clone().into());
        page.set_buttons(lists.buttons.clone().into());
        page.set_details(lists.details.clone().into());
        page.set_sets(lists.sets.clone().into());
        page.set_other_keys(lists.other_keys.clone().into());
        page.set_effects(lists.effects.clone().into());
        page.set_lamps(lists.lamps.clone().into());
        page.set_swatches(lists.swatches.clone().into());
        page.set_dark_after(lists.dark_after.clone().into());
        page.set_macros(lists.macros.clone().into());
        page.set_modes(lists.modes.clone().into());
        page.set_keys(lists.keys.clone().into());
        page.set_switches(lists.switches.clone().into());
        page.set_choices(lists.choices.clone().into());
        page.set_heard_keys(lists.heard.clone().into());
        page.set_programs(lists.programs.clone().into());
        page.set_names(lists.names.clone().into());
        page.set_start_lines(lists.start_lines.clone().into());
    }

    fn connect(self: &Rc<Self>) {
        let page = self.window.global::<Page>();
        let on = |what: fn(&mut View)| {
            let app = Rc::downgrade(self);
            move || act(&app, what)
        };
        let app = Rc::downgrade(self);
        page.on_moved(move || {
            if let Some(app) = app.upgrade() {
                app.has_moved();
            }
        });
        page.on_undo(on(View::undo));
        page.on_redo(on(View::redo));
        page.on_act(on(View::act));
        page.on_look_again(on(View::look_again));
        page.on_new_profile(on(View::new_profile));
        page.on_open_profiles(on(View::open_profiles));
        page.on_switch_automatic(on(View::switch_automatic));
        page.on_show_settings(on(View::show_settings));
        page.on_act_on_service(on(View::act_on_service));
        page.on_show_logs(on(View::show_logs));
        page.on_change_hold(on(View::choose_hold));
        page.on_stop_placing(on(View::stop_placing));
        page.on_forget_hold_key(on(View::forget_hold_key));
        page.on_forget_hold_button(on(View::forget_hold_button));
        page.on_ask_for_key(on(View::ask_for_key));
        page.on_close_menu(on(View::close_menu));
        page.on_show_pointer_options(on(View::show_pointer_options));
        page.on_add_step(on(View::add_dpi_step));
        page.on_own_rate(on(View::own_rate));
        page.on_own_dpi(on(View::own_dpi));
        page.on_do_not_ask(on(|_| {}));
        // Not `on` for these: that would count what is typed first, or answer a question.
        let app = Rc::downgrade(self);
        page.on_back(move || update(&app, View::go_back));
        let app = Rc::downgrade(self);
        page.on_typed(move || update(&app, View::typed));
        let app = Rc::downgrade(self);
        page.on_forget_typed(move || update(&app, View::forget_typed));
        page.on_show_light_options(on(View::show_light_options));
        page.on_reverse(on(View::reverse));
        page.on_stop_sliding(on(View::stop_sliding));
        page.on_record_macro(on(|v| v.record_macro(false)));
        page.on_record_again(on(|v| v.record_macro(true)));
        page.on_add_key(on(View::add_step));
        page.on_remove_key(on(View::remove_step));
        page.on_even_out(on(View::even_out_macro));
        page.on_delete_macro(on(View::delete_macro));
        page.on_show_timing(on(View::show_timing));
        page.on_stop_macros(on(View::stop_macros));
        page.on_switch_mac_style(on(View::switch_mac_style));
        page.on_open_touchpad_settings(on(View::open_touchpad_settings));
        page.on_reset_touchpad(on(View::reset_touchpad));
        page.on_close(on(View::close));
        page.on_press_key(on(View::press_key));
        page.on_record(on(View::record));
        page.on_stop(on(|v| v.stop_recording(false)));
        page.on_cancel(on(View::stop_listening));
        page.on_switch_start(on(View::switch_start));
        page.on_switch_on_screen(on(View::switch_on_screen));
        page.on_save_to_file(on(View::save_to_file));
        page.on_bring_from_file(on(View::bring_from_file));
        page.on_use_path(on(View::use_path));
        page.on_use_file(on(View::use_file));
        page.on_leave_file(on(View::leave_file));
        page.on_put_all_back(on(View::put_all_back));
        page.on_reset_mouse(on(View::reset_mouse));
        page.on_remove_layout(on(View::remove_layout));
        page.on_share_mouse(on(View::share_mouse));
        page.on_add_mouse(on(View::describe));
        page.on_find_more(on(View::find_more));
        page.on_heard_key(on(View::heard_key));
        page.on_leave_marker(on(View::leave_marker));
        page.on_done_describing(on(View::finish_describing));
        page.on_save_shared(on(View::save_shared));

        // For what names a line of a list.
        let at = |what: fn(&mut View, usize)| {
            let app = Rc::downgrade(self);
            move |i: i32| act(&app, |v| what(v, index(i)))
        };
        page.on_fix(at(View::fix));
        page.on_open_card(at(View::open_card));
        page.on_reset_profile(at(View::reset_profile));
        page.on_remove_profile(at(View::remove_profile));
        page.on_add_app(at(View::add_app));
        page.on_activate_profile(at(View::activate_profile));
        page.on_turn_to(at(|v, i| {
            if let Some(tab) = v.tabs().get(i) {
                v.turn_to(*tab);
            }
        }));
        page.on_use_step(at(View::use_dpi_step));
        page.on_remove_step(at(View::remove_dpi_step));
        page.on_choose_rate(at(View::choose_rate));
        page.on_open(at(View::open));
        page.on_normal(at(|v, i| {
            v.open(i);
            v.back_to_normal();
            v.close();
        }));
        page.on_choose_set(at(View::choose_set));
        page.on_hold_other(at(View::hold_other));
        page.on_choose_effect(at(View::choose_effect));
        page.on_choose_color(at(View::choose_color));
        page.on_choose_lamp(at(View::choose_lamp));
        page.on_choose_dark_after(at(View::choose_dark_after));
        page.on_open_macro(at(View::open_macro));
        page.on_choose_mode(at(View::choose_mode));
        page.on_choose_key(at(View::choose_step));
        page.on_switch(at(View::switch));
        page.on_add_program(at(View::add_program));
        page.on_choose_name(at(View::choose_name));

        // Forwards or back.
        let to = |what: fn(&mut View, bool)| {
            let app = Rc::downgrade(self);
            move |more: bool| act(&app, |v| what(v, more))
        };
        page.on_change_speed(to(View::change_speed));

        let typing = |field: Field| {
            let app = Rc::downgrade(self);
            move |text: SharedString| update(&app, |v| v.typing(field, &text))
        };
        page.on_typing_speed(typing(Field::Speed));
        page.on_typing_scroll_speed(typing(Field::ScrollSpeed));
        page.on_typing_color(typing(Field::Color));
        page.on_typing_macro_name(typing(Field::MacroName));
        page.on_typing_mouse_name(typing(Field::MouseName));
        page.on_typing_button_name(typing(Field::ButtonName));
        page.on_typing_folder(typing(Field::Folder));
        page.on_typing_path(typing(Field::Path));
        let app = Rc::downgrade(self);
        page.on_typing_profile_name(move |i, text| {
            update(&app, |v| v.typing(Field::ProfileName(index(i)), &text));
        });
        let app = Rc::downgrade(self);
        page.on_remove_app(move |i, which| act(&app, |v| v.remove_app(index(i), index(which))));
        let app = Rc::downgrade(self);
        page.on_typing_number(move |what, text| {
            update(&app, |v| v.typing(Field::Number(number(what)), &text));
        });

        let app = Rc::downgrade(self);
        page.on_hold(move |under| {
            let what = usize::try_from(under).map_or(Grip::Handle, Grip::Step);
            act(&app, |v| v.hold(what));
        });
        let app = Rc::downgrade(self);
        page.on_drag(move |place| {
            if let Some(app) = app.upgrade() {
                app.view.borrow_mut().drag(place);
            }
        });
        let app = Rc::downgrade(self);
        page.on_let_go(move |place, moved| act(&app, |v| v.let_go(place, moved)));
        let app = Rc::downgrade(self);
        page.on_quit(move || {
            if let Some(app) = app.upgrade() {
                app.quit();
            }
        });
        let app = Rc::downgrade(self);
        page.on_nudge_step(move |i, more| {
            let mut to = index(i);
            act(&app, |v| to = v.nudge_dpi_step(to, more));
            // It may be another one in the row now.
            focus(&app, &format!("step{to}"), |_| true);
        });
        let app = Rc::downgrade(self);
        page.on_slide(move |what, to| act(&app, |v| v.slide(slide(what), to)));
        let app = Rc::downgrade(self);
        page.on_slide_to(move |what, to| act(&app, |v| v.slide_to(slide(what), to)));
        let app = Rc::downgrade(self);
        page.on_nudge_slider(move |what, more| {
            act(&app, |v| v.nudge_slider(slide(what), more));
        });
        let app = Rc::downgrade(self);
        page.on_nudge(move |what, more| act(&app, |v| v.nudge(number(what), more)));
        let app = Rc::downgrade(self);
        page.on_take_marker(move |x, y| act(&app, |v| v.take_marker(x, y)));
        let app = Rc::downgrade(self);
        page.on_move_marker(move |x, y| update(&app, |v| v.move_marker(x, y)));
        let app = Rc::downgrade(self);
        page.on_nudge_marker(move |i, right, down| {
            act(&app, |v| v.nudge_marker(index(i), right, down));
        });
        let app = Rc::downgrade(self);
        page.on_find(move |text| act(&app, |v| v.find(&text)));
        let app = Rc::downgrade(self);
        page.on_ask(move |what, of| {
            if let Some(what) = question(what) {
                act(&app, |v| v.ask(what, index(of)));
            }
        });
        let app = Rc::downgrade(self);
        page.on_show_profiles(move || {
            act(&app, View::show_profiles);
            focus(&app, "profiles", |_| true);
        });
        // These two go to another page, and the keyboard goes along.
        let app = Rc::downgrade(self);
        page.on_choose(move |i| {
            act(&app, |v| v.choose(index(i)));
            focus(&app, "macros", |v| {
                v.tab() == Tab::Macros && *v.panel() == Panel::Closed
            });
        });
        let app = Rc::downgrade(self);
        page.on_put_on_button(move || act(&app, View::put_on_button));

        let app = Rc::downgrade(self);
        page.on_news(move || {
            if let Some(app) = app.upgrade() {
                app.hear_all();
            }
        });

        // Questions
        let app = Rc::downgrade(self);
        page.on_button_at(move |x, y| place(&app, |v| v.button_at(x, y)));
        let app = Rc::downgrade(self);
        page.on_lamp_at(move |x, y| place(&app, |v| v.lamp_at(x, y)));
        let app = Rc::downgrade(self);
        page.on_under_hand(move |x, below| {
            let app = app.upgrade();
            let under = app.and_then(|a| a.view().under_hand(x, below, a.ruler.get().max(1.)));
            grip(under)
        });
        let app = Rc::downgrade(self);
        page.on_speed_at(move |at| {
            let app = app.upgrade();
            app.map_or(SharedString::default(), |app| {
                app.view.borrow().speed_at(at).into()
            })
        });

        let app = Rc::downgrade(self);
        page.on_arrange(move |width, height, foot| {
            if let Some(app) = app.upgrade() {
                app.area.set(([width, height], foot));
                app.show_buttons();
            }
        });
        let app = Rc::downgrade(self);
        page.on_arrange_ruler(move |width| {
            if let Some(app) = app.upgrade() {
                app.ruler.set(width);
                app.show_speed();
            }
        });
    }

    fn update(self: &Rc<Self>, what: impl FnOnce(&mut View)) {
        let before = Standing::of(&self.view.borrow());
        let panel = self.view.borrow().panel().clone();
        let lay = arrangement(&self.view.borrow());
        what(&mut self.view.borrow_mut());
        let requests = self.view.borrow_mut().take_requests();
        let has_lost_field = self.view.borrow_mut().take_lost_field();
        let now = Standing::of(&self.view.borrow());
        let is_same_panel = now.opener == before.opener && panel == *self.view.borrow().panel();
        if now.at != before.at || !is_same_panel {
            // What it speaks of may be gone.
            self.window.global::<Tip>().invoke_clear();
        }
        self.refresh();
        if lay != arrangement(&self.view.borrow()) {
            self.has_moved();
        }
        if let Some(back) = now.keyboard_after(before) {
            self.window.global::<Focus>().set_back(back.into());
        }
        if has_lost_field {
            self.window.invoke_take_keyboard();
        }
        self.watch_time();
        requests.into_iter().for_each(&self.ask);
    }

    /// The second click of two in the same place is not for what is there now.
    fn has_moved(self: &Rc<Self>) {
        self.window.global::<Page>().set_has_moved(true);
        let app = Rc::downgrade(self);
        self.second_click
            .start(TimerMode::SingleShot, SECOND_CLICK, move || {
                if let Some(app) = app.upgrade() {
                    app.window.global::<Page>().set_has_moved(false);
                }
            });
    }

    /// What has arrived from the service.
    fn hear_all(self: &Rc<Self>) {
        while let Ok(news) = self.news.try_recv() {
            let now = self.now();
            // Not the left one, which may be on its way into a field.
            let is_other = |button| {
                self.view()
                    .mouse()
                    .is_some_and(|m| !m.mouse.is_left(button))
            };
            let is_press = matches!(&news, News::Heard(e) if e.down && is_other(&e.button));
            self.update(|v| v.hear(news, now));
            if is_press && self.view().describing().is_some() {
                // The next one may be a button that types.
                self.window.global::<Focus>().set_back("finding".into());
            }
        }
    }

    /// Ends the window, and the service with it.
    fn quit(&self) {
        self.quits.set(true);
        // Without a loop, as in a test, the caller ends.
        let _ = slint::quit_event_loop();
    }

    /// The person has asked for that here.
    pub fn quits(&self) -> bool {
        self.quits.get()
    }

    /// After the window has closed: saves what is typed or in a hand, and waits until that is done.
    /// `patience`: for each answer.
    pub fn finish(&self, patience: Duration) {
        let requests = {
            let mut view = self.view.borrow_mut();
            view.finish();
            view.take_requests()
        };
        requests.into_iter().for_each(&self.ask);
        while self.view.borrow().is_saving() {
            let Ok(news) = self.news.recv_timeout(patience) else {
                return;
            };
            self.view.borrow_mut().hear(news, 0);
            let requests = self.view.borrow_mut().take_requests();
            requests.into_iter().for_each(&self.ask);
        }
    }

    pub fn view(&self) -> std::cell::Ref<'_, View> {
        self.view.borrow()
    }

    /// Milliseconds, for `key`.
    pub fn now(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// A key by its place on the keyboard, as a Linux code. The toolkit only tells which character
    /// it types, which is not what a button sends. Returns whether the window should ignore it.
    pub fn key(self: &Rc<Self>, code: u16, down: bool, now_ms: u64) -> bool {
        let window = WindowInner::from_pub(self.window.window());
        let item = window.focus_item.borrow().upgrade();
        let is_in_field = item.is_some_and(|item| item.downcast::<TextInput>().is_some());
        let mut ours = false;
        self.update(|v| {
            v.set_in_field(is_in_field);
            ours = v.key(code, down, now_ms);
        });
        ours
    }

    /// Before each key that goes to the window. Many things go away with their own click or with
    /// their page. If one of them had the keyboard, nothing would hear Esc and the shortcuts.
    pub fn keep_keyboard(&self) {
        let window = WindowInner::from_pub(self.window.window());
        window.ensure_tree_instantiated();
        let is_lost = window.focus_item.borrow().upgrade().is_none();
        if is_lost {
            self.window.invoke_take_keyboard();
        }
    }

    /// See `View::set_keyboard`.
    pub fn set_keyboard(self: &Rc<Self>, has: bool) {
        self.update(|v| v.set_keyboard(has));
    }

    fn watch_time(self: &Rc<Self>) {
        let view = self.view.borrow();
        let watch = |timer: &Timer, is_needed: bool, time, what: fn(&mut View)| {
            if !is_needed {
                timer.stop();
            } else if !timer.running() {
                let app = Rc::downgrade(self);
                timer.start(TimerMode::Repeated, time, move || update(&app, what));
            }
        };
        watch(&self.hold_esc, view.records_esc(), HOLD_ESC, |v| {
            v.stop_recording(true)
        });
        // Not again once it has said so.
        let is_waiting = view.is_waiting() && !view.is_known_late();
        watch(&self.late, is_waiting, LATE, View::is_late);
        let second = Duration::from_secs(1);
        watch(
            &self.counting,
            view.is_counting(),
            second,
            View::second_passed,
        );
        watch(&self.trying, view.is_trying(), TRY_AGAIN, View::try_again);
    }

    fn refresh(&self) {
        let page = self.window.global::<Page>();
        let view = self.view.borrow();
        let notice = view.notice();
        page.set_middle(match (&notice, view.place(), view.tab()) {
            (Some(_), _, _) => Middle::Notice,
            (None, Place::Settings | Place::Nothing, _) => Middle::Settings,
            (None, Place::Profiles, _) => Middle::Profiles,
            (None, Place::Touchpad, _) => Middle::Touchpad,
            (None, Place::Mouse, Tab::Buttons) => Middle::Buttons,
            (None, Place::Mouse, Tab::Lights) => Middle::Lights,
            (None, Place::Mouse, Tab::Macros) => Middle::Macros,
        });
        page.set_notice_is_of_mouse(!view.title().is_empty() && view.place() == Place::Mouse);
        show_notice(&page, notice.unwrap_or_default());
        let found = |f: view::Found| window::Found {
            found: f.found.into(),
            advice: f.advice.into(),
            command: f.command.into(),
            button: f.button.into(),
            fault: f.is_fault,
            strong: f.is_strong,
        };
        fill(&self.lists.troubles, view.troubles().into_iter().map(found));
        page.set_said(view.said().into());
        page.set_announced(view.announced().into());
        let (question, of) = view.asks().unzip();
        page.set_question(question.map_or(window::Question::Nothing, |q| match q {
            Question::ResetProfile => window::Question::ResetProfile,
            Question::RemoveProfile => window::Question::RemoveProfile,
            Question::DeleteMacro => window::Question::DeleteMacro,
            Question::ResetMouse => window::Question::ResetMouse,
            Question::ResetTouchpad => window::Question::ResetTouchpad,
            Question::RemoveLayout => window::Question::RemoveLayout,
            Question::ResetAllMice => window::Question::ResetAllMice,
        }));
        page.set_asked(of.unwrap_or_default() as i32);
        page.set_is_typing(view.is_typing());
        page.set_has_service(view.is_running());

        self.show_header(&page, &view);
        self.show_sidebar(&page, &view);
        self.show_settings(&page, &view);
        self.show_drawing(&page, &view);
        self.show_lights(&page, &view);
        self.show_macros(&page, &view);
        self.show_touchpad(&page, &view);
        self.show_panel(&page, &view);
        drop(view);
        self.show_speed();
        self.show_buttons();
    }

    fn show_header(&self, page: &Page, view: &View) {
        page.set_title(view.title().into());
        page.set_status(view.status().into());
        page.set_battery(charge(view.battery()));
        page.set_profile_menu_is_open(view.has_profile_menu());
        page.set_can_reset_mouse(view.can_reset_mouse());
        page.set_resets_speed_of_all(view.resets_speed_of_all());
        page.set_short_name(view.short_name().into());
        let tabs = view.tabs();
        let here = tabs.iter().position(|t| *t == view.tab());
        page.set_tab(here.map_or(-1, |i| i as i32));
        let names = tabs.iter().map(|tab| match tab {
            Tab::Buttons => "Buttons",
            Tab::Lights => "Lighting",
            Tab::Macros => "Macros",
        });
        fill(&self.lists.tabs, names.map(SharedString::from));
    }

    fn show_sidebar(&self, page: &Page, view: &View) {
        let card = |card: view::Card| {
            let small = card.mouse.as_ref().map(|mouse| self.small(mouse));
            let small = small.unwrap_or(Small {
                body: SharedString::default(),
                buttons: SharedString::default(),
                width: 1.,
                height: 1.,
            });
            window::Card {
                touchpad: card.mouse.is_none(),
                name: card.name.into(),
                about: card.about.into(),
                now: card.is_now,
                battery: charge(card.battery),
                body: small.body,
                buttons: small.buttons,
                view_width: small.width,
                view_height: small.height,
            }
        };
        fill(&self.lists.cards, view.cards().into_iter().map(card));
        let mut lists = self.lists.apps.borrow_mut();
        lists.resize_with(view.profiles().len(), Default::default);
        let mut lists = lists.iter();
        let profile = |p: view::Profile| window::Profile {
            name: p.name.into(),
            letter: p.letter.into(),
            tile: p.tile.into(),
            now: p.is_now,
            first: p.is_first,
            follows: p.follows,
            apps: {
                let apps = lists.next().expect("one for each");
                fill(apps, p.apps.into_iter().map(SharedString::from));
                apps.clone().into()
            },
        };
        fill(
            &self.lists.profiles,
            view.profiles().into_iter().map(profile),
        );
        let active = view.profiles().iter().position(|p| p.is_now);
        page.set_active_profile(active.unwrap_or_default() as i32);
        page.set_auto_switch(view.is_automatic().unwrap_or_default());
        page.set_only_by_hand(view.only_by_hand().into());
        page.set_is_looking(view.is_looking());
    }

    fn show_settings(&self, page: &Page, view: &View) {
        page.set_has_start(view.starts_with_system().is_some());
        page.set_starts(view.starts_with_system().unwrap_or_default());
        let by_hand = view.start_by_hand();
        page.set_start_why(by_hand.map_or("", |b| &b.why).into());
        let lines = by_hand.into_iter().flat_map(|b| &b.lines);
        let lines = lines.map(|l| window::StartLine {
            desktop: l.desktop.as_str().into(),
            line: l.line.as_str().into(),
        });
        fill(&self.lists.start_lines, lines);
        page.set_on_screen(view.settings().on_screen);
        let status = view.status_of_service();
        page.set_service(window::Status {
            word: status.word.into(),
            why: status.why.into(),
            button: status.button.into(),
            fault: status.is_fault,
        });
        let logs = view.logs();
        page.set_logs_are_read(logs.is_some());
        page.set_logs(
            logs.and_then(|l| l.as_deref().ok())
                .unwrap_or_default()
                .into(),
        );
        let why = logs.and_then(|l| l.as_ref().err());
        page.set_no_logs(why.map_or("", |why| why).into());
        page.set_can_put_all_back(view.can_put_all_back());
        page.set_puts_speed_of_all_back(view.puts_speed_of_all_back());
        self.show_one_file(page, view);
    }

    fn small(&self, mouse: &Mouse) -> Small {
        let id = mouse.spec.as_ref().map_or("", |s| &s.id);
        let mut all = self.small.borrow_mut();
        if let Some(small) = all.get(id) {
            return small.clone();
        }
        let drawing = Drawing::of_mouse(mouse);
        let small = Small {
            body: drawing.body.to_svg().into(),
            buttons: all_buttons(&drawing),
            width: drawing.width,
            height: drawing.height,
        };
        all.insert(id.into(), small.clone());
        small
    }

    fn show_drawing(&self, page: &Page, view: &View) {
        let drawing = view.drawing();
        page.set_body(drawing.body.to_svg().into());
        page.set_all_buttons(all_buttons(drawing));
        page.set_view_width(drawing.width);
        page.set_view_height(drawing.height);
        let body = drawing.bounds();
        page.set_body_place(window::Place {
            x: body.x0 as f32 / drawing.width,
            y: body.y0 as f32 / drawing.height,
            width: body.width() as f32 / drawing.width,
            height: body.height() as f32 / drawing.height,
        });
        let details = drawing.details.iter().map(|d| d.to_svg().into());
        fill(&self.lists.details, details);
        page.set_has_sets(view.has_sets() && view.describing().is_none());
        page.set_second(view.is_second());
        fill(&self.lists.sets, view.sets().into_iter().map(choice));
        page.set_placing(view.is_placing());
        page.set_choosing_hold(view.is_choosing_hold());
        page.set_when_second(view.when_second().into());
        let hold = view.second_hold();
        fill(
            &self.lists.other_keys,
            hold.others.into_iter().map(Into::into),
        );
        page.set_second_hold(window::Hold {
            key: hold.key.into(),
            button: hold.button.into(),
            problem: hold.problem.into(),
            ask: hold.ask.into(),
            takes_keys: hold.takes_keys,
        });
        page.set_has_pointer_options(view.has_pointer_options());
        let steps = view.dpi_steps().into_iter().map(choice);
        fill(&self.lists.dpi_steps, steps);
        page.set_can_add_step(view.can_add_dpi_step());
        fill(&self.lists.rates, view.rates().into_iter().map(choice));
        page.set_sets_rate(view.sets_rate());
        page.set_sets_dpi(view.sets_dpi());
        let number = |n| {
            let n = view.number(n);
            n.map_or(-1, |n| i32::try_from(n).unwrap_or(i32::MAX))
        };
        page.set_precision(number(Number::Precision));
        page.set_times(number(Number::Times));
        page.set_wait(number(Number::Wait));
        page.set_held(number(Number::Held));
        page.set_pause(number(Number::Pause));
    }

    fn show_speed(&self) {
        let page = self.window.global::<Page>();
        let (speed, held) = {
            let view = self.view.borrow();
            (view.speed(), view.held())
        };
        page.set_held_on_ruler(grip(held));
        page.set_has_speed(speed.is_some());
        let Some(speed) = speed else {
            return;
        };
        let (steps, scale) = speed.labels(self.ruler.get());
        page.set_is_dpi(self.view.borrow().has_dpi_ruler());
        page.set_speed_is_for_all(self.view.borrow().is_speed_for_all());
        page.set_speed(speed.text.into());
        page.set_speed_place(speed.place);
        let tick = |t: Tick| window::Tick {
            place: t.place,
            x: t.x,
            label: t.label.into(),
            now: false,
        };
        let steps = speed.steps.iter().zip(steps).map(|(m, t)| window::Tick {
            now: m.is_now,
            ..tick(t)
        });
        fill(&self.lists.speed_steps, steps);
        fill(&self.lists.scale, scale.into_iter().map(tick));
    }

    fn show_touchpad(&self, page: &Page, view: &View) {
        fill(
            &self.lists.switches,
            view.switches().into_iter().map(choice),
        );
        page.set_has_mac_style(view.is_mac_style().is_some());
        page.set_mac_style(view.is_mac_style().unwrap_or_default());
        page.set_scroll_speed(slider(view, Slide::ScrollSpeed));
        page.set_about_off_with_mouse(view.about_off_with_mouse().into());
        page.set_touchpad_desktop(view.touchpad_desktop().into());
        page.set_can_reset_touchpad(view.can_reset_touchpad());
    }

    fn show_lights(&self, page: &Page, view: &View) {
        fill(&self.lists.effects, view.effects().into_iter().map(choice));
        let drawing = view.drawing();
        let lamp = |lamp: Lamp| {
            let shape = drawing.lights.get(&lamp.id);
            let [x, y] = lamp.at.unwrap_or([-1., -1.]);
            window::Lamp {
                name: lamp.name.into(),
                lit: lamp.color.is_some_and(|c| c != rgb(0, 0, 0)),
                color: lamp.color.map_or(Color::default(), color),
                x,
                y,
                shape: shape.map_or_else(SharedString::default, |s| s.to_svg().into()),
            }
        };
        fill(&self.lists.lamps, view.lamps().into_iter().map(lamp));
        page.set_own_lights(view.lighting().is_none());
        page.set_glows(view.glow().is_some());
        page.set_glow(view.glow().map_or(Color::default(), color));
        page.set_lamp(view.lamp().map_or(-1, |i| i as i32));
        page.set_can_choose_lamps(view.can_choose_lamps());
        page.set_can_reverse(view.can_reverse());
        let swatch = |s: Swatch| window::Swatch {
            name: s.name.into(),
            color: color(s.color),
            now: s.is_now,
        };
        fill(
            &self.lists.swatches,
            view.swatches().into_iter().map(swatch),
        );
        page.set_brightness(slider(view, Slide::Brightness));
        page.set_pace(slider(view, Slide::Pace));
        page.set_hue(slider(view, Slide::Hue));
        page.set_strength(slider(view, Slide::Strength));
        page.set_color_name(view.color_name().into());
        page.set_color_code(view.color_code().into());
        fill(
            &self.lists.dark_after,
            view.dark_after().into_iter().map(choice),
        );
    }

    fn show_macros(&self, page: &Page, view: &View) {
        fill(&self.lists.macros, view.macros().into_iter().map(choice));
        fill(&self.lists.modes, view.modes().into_iter().map(choice));
        page.set_macro_plays(view.plays_macro());
        page.set_records_new_macro(view.records_new_macro());
        let shown = view.shown_macro();
        page.set_macro_name(shown.map(|m| m.name.as_str()).unwrap_or_default().into());
        page.set_plays_it(view.plays_it().into());
        page.set_played_by(view.played_by().into());
        page.set_also_played_by(view.also_played_by().into());
        page.set_button_title(view.button_title().into());
        page.set_mode_about(view.about_mode().into());
        page.set_has_timing(view.has_timing());
        page.set_duration(slider(view, Slide::Duration));
        page.set_key_name(view.chosen_step().unwrap_or_default().into());
        let step = |s: Step| window::Step {
            name: s.name.into(),
            hint: s.hint.into(),
            wait: s.wait.into(),
            now: s.is_now,
        };
        fill(&self.lists.keys, view.steps().into_iter().map(step));
    }

    fn show_panel(&self, page: &Page, view: &View) {
        let (mut heard, mut recorded) = (String::new(), vec![]);
        let mut of_mode = |mode: &Mode, otherwise| match mode {
            Mode::Choose => otherwise,
            Mode::OpenProgram => PanelKind::OpenProgram,
            Mode::PressKey(combination) => {
                heard = combination.heard();
                PanelKind::PressKey
            }
            Mode::Record(recording) => {
                recorded = recording.heard();
                heard = recorded.join("  ");
                PanelKind::Record
            }
        };
        let mut selected = None;
        let (kind, title) = match view.panel() {
            Panel::Closed => (PanelKind::Closed, String::new()),
            Panel::Assign(i, mode) => {
                selected = Some(*i);
                let name = view.buttons().into_iter().nth(*i).map(|b| b.name);
                (of_mode(mode, PanelKind::Choose), name.unwrap_or_default())
            }
            Panel::Macro(keys, mode) => {
                let title = match keys {
                    Keys::New => "New macro",
                    Keys::Again => "Record again",
                    Keys::Add => "Add key",
                };
                (of_mode(mode, PanelKind::AddKey), title.into())
            }
            Panel::Pointer if view.has_dpi_ruler() => (PanelKind::Pointer, "DPI options".into()),
            Panel::Pointer => (PanelKind::Pointer, "Polling rate".into()),
            Panel::Lights => (PanelKind::Lights, "Custom color".into()),
            Panel::Timing => (PanelKind::Timing, "Timing".into()),
            Panel::AddProgram(None) => (PanelKind::AddProgram, "New profile".into()),
            Panel::AddProgram(Some(id)) => {
                let profile = view.settings().profile(id);
                let name = profile.map_or("", |p| &p.name);
                (PanelKind::AddProgram, format!("Add app to {name}"))
            }
            Panel::Describe(describing) => {
                selected = describing.chosen;
                let title = match describing.is_new {
                    true => "Set up buttons",
                    false => "Edit buttons",
                };
                (PanelKind::Describe, title.into())
            }
            Panel::Share(_) => (PanelKind::Share, "Share this mouse".into()),
            Panel::Logs => (PanelKind::Logs, "Logs".into()),
        };
        page.set_heard(heard.into());
        page.set_heard_count(recorded.len() as i32);
        // More have no room, and the last ones are those that the person looks for.
        let shown = recorded.split_off(recorded.len().saturating_sub(SHOWN));
        fill(&self.lists.heard, shown.into_iter().map(SharedString::from));
        page.set_hears_buttons(view.records_buttons());
        page.set_selected(selected.map_or(-1, |i| i as i32));
        page.set_panel_title(title.into());
        page.set_does_precision(view.does() == Some(ratonera_model::Action::DpiShift));
        let choices = match view.panel() {
            Panel::Macro(..) => {
                let keys = view.keys_to_add().into_iter();
                keys.map(|(name, _)| Offered::named(name)).collect()
            }
            _ => view.choices(),
        };
        let choices = choices.into_iter().map(|c| window::Offered {
            name: c.name.into(),
            hint: c.hint.into(),
            tip: c.tip.into(),
            now: c.is_now,
            heading: c.is_heading,
        });
        fill(&self.lists.choices, choices);
        if page.get_search().is_empty() != view.search().is_empty() {
            page.set_search(view.search().into());
        }

        let programs = view.programs().into_iter().map(choice);
        fill(&self.lists.programs, programs);
        page.set_no_programs(view.no_programs().into());
        self.show_describing(page, view);
        self.show_sharing(page, view);
        page.set_panel(kind);
    }

    fn show_describing(&self, page: &Page, view: &View) {
        page.set_can_add_mouse(view.can_add_mouse());
        page.set_can_edit_mouse(view.can_edit_mouse());
        page.set_has_layout(view.has_layout());
        page.set_layout_replaces_ours(view.replaces_ours());
        let describing = view.describing();
        page.set_describing(describing.is_some());
        page.set_finds(match describing.map(|d| d.finds) {
            None | Some(Finds::Nothing) => window::Finds::Nothing,
            Some(Finds::Left) => window::Finds::Left,
            Some(Finds::Others) => window::Finds::Others,
        });
        page.set_mouse_name(describing.map_or("", |d| &d.name).into());
        page.set_button_name(describing.map_or("", |d| d.label()).into());
        let names = describing.into_iter().flat_map(|d| d.names());
        fill(&self.lists.names, names.map(choice));
    }

    fn show_sharing(&self, page: &Page, view: &View) {
        let sharing = view.sharing();
        page.set_share_how(sharing.map_or("", |s| &s.shared.how).into());
        page.set_share_text(sharing.map_or("", |s| &s.shared.text).into());
        page.set_share_folder(sharing.map_or("", |s| &s.folder).into());
        let saved = sharing.and_then(|s| s.saved.as_ref());
        page.set_share_failed(matches!(saved, Some(Err(_))));
        let (Ok(saved) | Err(saved)) = saved.cloned().unwrap_or(Ok(String::new()));
        page.set_share_saved(saved.into());
    }

    fn show_one_file(&self, page: &Page, view: &View) {
        let file = view.one_file();
        let (inside, warning) = file.and_then(|f| f.question()).unwrap_or_default();
        page.set_file_inside(inside.into());
        page.set_file_warning(warning.into());
        let (way, path) = file.and_then(|f| f.typed.clone()).unzip();
        page.set_types_path(way.is_some());
        page.set_path_saves(way == Some(Way::Save));
        page.set_file_path(path.unwrap_or_default().into());
        let said = file.and_then(|f| f.said.clone());
        page.set_file_failed(matches!(said, Some(Err(_))));
        let (Ok(said) | Err(said)) = said.unwrap_or(Ok(String::new()));
        page.set_file_said(said.into());
    }

    fn show_buttons(&self) {
        let view = self.view.borrow();
        let (area, foot) = self.area.get();
        let page = self.window.global::<Page>();
        let spots = view.spots();
        page.set_least_height(least_height(&spots, view.labels_beside()));
        let drawing = view.drawing();
        let size = [drawing.width, drawing.height];
        let stage = Stage::fit(
            area,
            size,
            drawing.bounds(),
            view.label_column(),
            view.labels_beside(),
            &spots,
        );
        let buttons = view.buttons();
        let wanted = Some((stage, foot, spots));
        if self.labels.borrow().of != wanted {
            let places = wanted.as_ref().map(|(.., spots)| stage.place(spots, foot));
            let places = places.unwrap_or_default();
            *self.labels.borrow_mut() = Labels { places, of: wanted };
        }
        let labels = self.labels.borrow().places.clone();
        let rows = buttons.into_iter().zip(labels).map(|(button, label)| {
            let shape = drawing.buttons.get(&button.id.to_string());
            let has_label = label.is_some();
            let anchor = [0, 1].map(|i| button.at[i] * stage.size()[i] + [stage.x, stage.y][i]);
            let label = label.unwrap_or(Label {
                on_left: true,
                far: 0.,
                y: 0.,
                anchor,
                leader: String::new(),
            });
            ButtonRow {
                name: button.name.into(),
                short: cut(&button.does, stage.column).into(),
                does: button.does.into(),
                about: button.about.into(),
                changed: button.changed,
                fixed: button.fixed,
                same: button.is_same,
                held: button.is_held,
                has_label,
                on_left: label.on_left,
                far: label.far,
                y: label.y,
                leader: label.leader.into(),
                anchor_x: label.anchor[0],
                anchor_y: label.anchor[1],
                shape: shape.map_or_else(SharedString::default, |s| s.to_svg().into()),
            }
        });
        fill(&self.lists.buttons, rows);
        let [width, height] = stage.size();
        page.set_stage(window::Stage {
            x: stage.x,
            y: stage.y,
            width,
            height,
            column: stage.column,
            left: stage.left,
            right: stage.right,
        });
    }
}

/// Something that the person does. What they have typed until then counts first, for the place that
/// they have typed it for.
fn act(app: &Weak<App>, what: impl FnOnce(&mut View)) {
    update(app, |view| {
        view.go_on();
        what(view);
    });
}

/// What decides where the things that can be clicked are.
fn arrangement(view: &View) -> impl PartialEq + use<> {
    let page = (view.notice().is_some(), view.place(), view.tab());
    // What is described changes with each letter and under a hand that drags.
    let panel = match view.panel() {
        Panel::Describe(describing) => Err(describing.arrangement()),
        panel => Ok(panel.clone()),
    };
    // "Start" comes where "Stop" was.
    let status = view.status_of_service().word;
    let holds = view.is_choosing_hold();
    // "Reset this mouse" comes and goes without moving another one.
    let of_mouse = (view.can_add_mouse(), view.can_edit_mouse());
    let beside = (view.has_profile_menu(), view.asks(), panel, of_mouse, holds);
    let lists = [
        view.troubles().len(),
        view.cards().len(),
        view.profiles().len(),
        view.profiles().iter().map(|p| p.apps.len()).sum(),
        view.macros().len(),
        view.steps().len(),
        view.dpi_steps().len(),
    ];
    // The one that a button has comes first.
    let first = view.choices().first().map(|c| c.name.clone());
    // And here the one that was in front last.
    let programs = match view.panel() {
        Panel::AddProgram(_) => view.programs(),
        _ => vec![],
    };
    (page, status, beside, lists, first, programs)
}

fn update(app: &Weak<App>, what: impl FnOnce(&mut View)) {
    if let Some(app) = app.upgrade() {
        app.update(what);
    }
}

/// -1 for none, as a list in the window has it.
fn place(app: &Weak<App>, find: impl FnOnce(&View) -> Option<usize>) -> i32 {
    let found = app.upgrade().and_then(|app| find(&app.view()));
    found.map_or(-1, |i| i as i32)
}

/// As the window has it: a step, -1 for the handle, -2 for nothing.
fn grip(what: Option<Grip>) -> i32 {
    match what {
        None => -2,
        Some(Grip::Handle) => -1,
        Some(Grip::Step(i)) => i as i32,
    }
}

/// In one shape, where none can be clicked.
fn all_buttons(drawing: &Drawing) -> SharedString {
    let shapes: Vec<String> = drawing.buttons.values().map(|b| b.to_svg()).collect();
    shapes.join(" ").into()
}

/// Gives the keyboard to the place of this name; see `Focus::back`.
fn focus(app: &Weak<App>, place: &str, is_there: fn(&View) -> bool) {
    if let Some(app) = app.upgrade()
        && is_there(&app.view())
    {
        app.window.global::<Focus>().set_back(place.into());
    }
}

fn slide(kind: SlideKind) -> Slide {
    match kind {
        SlideKind::Brightness => Slide::Brightness,
        SlideKind::Pace => Slide::Pace,
        SlideKind::Hue => Slide::Hue,
        SlideKind::Strength => Slide::Strength,
        SlideKind::ScrollSpeed => Slide::ScrollSpeed,
        SlideKind::Duration => Slide::Duration,
    }
}

fn question(asked: window::Question) -> Option<Question> {
    match asked {
        window::Question::Nothing => None,
        window::Question::ResetProfile => Some(Question::ResetProfile),
        window::Question::RemoveProfile => Some(Question::RemoveProfile),
        window::Question::DeleteMacro => Some(Question::DeleteMacro),
        window::Question::ResetMouse => Some(Question::ResetMouse),
        window::Question::ResetTouchpad => Some(Question::ResetTouchpad),
        window::Question::RemoveLayout => Some(Question::RemoveLayout),
        window::Question::ResetAllMice => Some(Question::ResetAllMice),
    }
}

fn number(kind: NumberKind) -> Number {
    match kind {
        NumberKind::Times => Number::Times,
        NumberKind::Wait => Number::Wait,
        NumberKind::Held => Number::Held,
        NumberKind::Pause => Number::Pause,
        NumberKind::Precision => Number::Precision,
    }
}

fn color(rgb: ratonera_model::Rgb) -> Color {
    Color::from_rgb_u8(rgb.r, rgb.g, rgb.b)
}

fn charge(charge: Option<view::Charge>) -> window::Charge {
    charge.map_or(window::Charge::default(), |c| window::Charge {
        text: c.text.into(),
        short: c.short.into(),
        part: c.part,
        low: c.is_low,
        charging: c.is_charging,
    })
}

/// Below 0 when there is nothing to set.
fn slider(view: &View, what: Slide) -> Slider {
    let (place, words) = view.slider(what).unwrap_or((-1., String::new()));
    Slider {
        place,
        words: words.into(),
    }
}

/// Slint asks for the general font of the system where a text is on its way out of the window, and
/// ends the program if there is none. Ours is in the window already.
fn with_a_font(window: MainWindow) -> MainWindow {
    use slint::fontique_012::{fontique::GenericFamily, shared_collection};
    let mut fonts = shared_collection();
    let is_missing = fonts
        .generic_families(GenericFamily::SansSerif)
        .next()
        .is_none();
    if let Some(ours) = fonts.family_id("Noto Sans").filter(|_| is_missing) {
        fonts.append_generic_families(GenericFamily::SansSerif, [ours].into_iter());
    }
    window
}

fn choice(line: Line) -> Choice {
    Choice {
        name: line.name.into(),
        hint: line.hint.into(),
        now: line.is_now,
        removable: line.is_removable,
    }
}

/// -1, "none", becomes a place that no list has.
fn index(i: i32) -> usize {
    usize::try_from(i).unwrap_or(usize::MAX)
}

/// Changes only the rows that differ: a new row would lose the keyboard focus.
fn fill<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: impl Iterator<Item = T>) {
    let mut count = 0;
    for row in rows {
        match model.row_data(count) {
            Some(old) if old == row => {}
            Some(_) => model.set_row_data(count, row),
            None => model.push(row),
        }
        count += 1;
    }
    while model.row_count() > count {
        model.remove(model.row_count() - 1);
    }
}
