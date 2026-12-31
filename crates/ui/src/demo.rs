//! Mice to test and to draw the window with. They describe themselves as the service would.
use crate::view::{News, Truth, View};
use ratonera_ipc::{MouseState, Speed, State, fake};
use ratonera_model::ipc::MouseKey;
use ratonera_model::{
    BTN_LEFT, ButtonId, Buttons, Capabilities, Lifetime, Mouse, Path, Setting, device,
};

/// The mouse of a device file, with everything it offers. `None` if there is no such file.
pub fn known(id: &str) -> Option<MouseState> {
    let spec = device::named(id)?;
    let left = { spec.buttons.iter() }.find(|b| b.code() == Some(BTN_LEFT))?;
    let others = spec.buttons.iter().filter(|b| b.id != left.id);
    let like = fake::g502_x_plus();
    // Nobody has said yet what the lights of the others can do.
    let has_lights = like.mouse.spec.as_ref() == Some(&spec);
    let capabilities = Capabilities {
        buttons: Some(Buttons {
            path: Path::Native,
            remappable: others.map(|b| b.id.clone()).collect(),
        }),
        dpi: spec.dpi.map(|range| Setting {
            values: vec![range],
            lifetime: Lifetime::Temporary,
        }),
        report_rates_hz: (!spec.report_rates_hz.is_empty()).then(|| Setting {
            values: spec.report_rates_hz.clone(),
            lifetime: Lifetime::Temporary,
        }),
        lights: like.mouse.capabilities.lights.filter(|_| has_lights),
    };
    let mouse = Mouse {
        name: spec.name.clone(),
        capabilities,
        spec: Some(spec),
        id: like.mouse.id,
    };
    Some(MouseState { mouse, ..like })
}

/// Any mouse with this many buttons and no device file, on the path that works for all.
pub fn unknown(name: &str, buttons: u16) -> MouseState {
    let mut mouse = fake::any_brand();
    mouse.mouse.name = name.into();
    // Mice of one model share their settings, and have the same buttons.
    mouse.mouse.id.product = buttons;
    mouse.mouse.capabilities.buttons = Some(Buttons {
        path: Path::Generic,
        remappable: (BTN_LEFT + 1..BTN_LEFT + buttons)
            .map(ButtonId::Linux)
            .collect(),
    });
    mouse
}

/// The page of a mouse for which nothing is changed.
pub fn view(mouse: MouseState) -> View {
    let key = MouseKey(1);
    let own = mouse.own_dpi.as_ref().map(|d| d.stages[d.active]);
    let mouse = MouseState {
        key,
        speed: Speed {
            dpi: own,
            ..mouse.speed
        },
        ..mouse
    };
    let mut view = View::default();
    let truth = Truth {
        state: State {
            mice: vec![mouse],
            ..State::default()
        },
        ..Truth::default()
    };
    view.hear(News::Now(Ok(truth)), 0);
    view.show_mouse(0);
    view.take_requests();
    view
}
