//! Simulated mice, one module per family. Each connects to a `ratonera_input::fake::FakeDesktop`
//! for its native clicks, so a test can compare what programs receive over either path.
//! The generic mouse is `ratonera_input::fake::FakeMouse`.
pub mod hidpp;
pub mod temp;
