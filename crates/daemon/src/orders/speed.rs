//! The pointer speed, which belongs to the desktop: who keeps it, what is asked of them, and what they
//! say.
use ratonera_model::ipc::MouseKey;

/// Which desktop keeps the speed. With two of them on one bus the first one here counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SpeedKeeper {
    Kde,
    Gnome,
    Cinnamon,
    Mate,
}

impl SpeedKeeper {
    pub const ALL: [SpeedKeeper; 4] = [
        SpeedKeeper::Kde,
        SpeedKeeper::Gnome,
        SpeedKeeper::Cinnamon,
        SpeedKeeper::Mate,
    ];

    /// It has one speed for all mice, also for those that we do not know.
    pub fn is_for_all(self) -> bool {
        match self {
            SpeedKeeper::Kde => false,
            SpeedKeeper::Gnome | SpeedKeeper::Cinnamon | SpeedKeeper::Mate => true,
        }
    }
}

/// In all of these no mouse stands for the one speed that all of them have, where a desktop has only
/// that.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// All mice, each with the name of its input node, like `event5`.
    Mice(Vec<(MouseKey, String)>),
    /// The second is our virtual mouse in place of the first. Gives it the same settings, now and
    /// whenever one of them comes back. `None`: there is none any more.
    SameAs(String, Option<String>),
    /// From -1 to 1. The person has chosen it.
    Speed(Option<MouseKey>, f64),
    /// The same, but it is what the desktop had before we changed it.
    Back(Option<MouseKey>, f64),
    /// The person may have changed something in the settings of the desktop.
    Look,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Speed {
    /// From -1 to 1. `None` when it cannot be changed.
    Is(Option<MouseKey>, Option<f64>),
    /// What was asked for this mouse with `Ask::Speed` or `Ask::Back` is over, whether it worked or not.
    /// What came of it is said afterwards.
    Done(Option<MouseKey>),
    /// Whether this desktop is there and can do it at all.
    CanChange(bool),
}
