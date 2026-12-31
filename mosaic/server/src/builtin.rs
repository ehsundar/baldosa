//! Our own apps of BUI screens (`mosaic/apps/`), compiled into the server: which of them belong to the system, and
//! what a development server has in its store. In production they are uploaded like all others (ADR-0060).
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

/// Is this one of the system's own apps?
pub fn is_system(id: &str) -> bool {
    ["home", "settings", "store"].contains(&id)
}

pub const ALL: &[Builtin] = &[
    app!("home", true),
    app!("settings", true),
    app!("store", true),
    app!("timer", false),
    app!("counter", false),
    app!("scribe", false),
];
