//! Our own apps (`mosaic/apps/`), compiled into the server and published when it starts (ADR-0050 §10).
//! The system ones are also flashed with the firmware, which reads the same files.

pub struct Builtin {
    pub json: &'static str,
    pub icon: &'static [u8],
    pub system: bool,
}

macro_rules! app {
    ($id:literal, $system:literal) => {
        Builtin {
            json: include_str!(concat!("../../apps/", $id, "/app.json")),
            icon: include_bytes!(concat!("../../apps/", $id, "/icon.png")),
            system: $system,
        }
    };
}

pub const ALL: &[Builtin] = &[
    app!("home", true),
    app!("settings", true),
    app!("store", true),
    app!("timer", false),
    app!("counter", false),
    app!("pomodoro", false),
];
