//! Colours and type, light and dark. Warm neutrals with one amber accent; the terminal's sixteen
//! are tuned to each.
#![allow(non_snake_case)]

use std::cell::Cell;

use rune::{Color, ColorScheme, TextStyle};
use serde::{Deserialize, Serialize};

/// What the user picked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    /// Whatever macOS is set to.
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];

    pub fn is_light(self, system_dark: bool) -> bool {
        match self {
            Theme::System => !system_dark,
            Theme::Light => true,
            Theme::Dark => false,
        }
    }
    /// For the parts macOS draws: menus, the traffic lights.
    pub fn scheme(self) -> ColorScheme {
        match self {
            Theme::System => ColorScheme::System,
            Theme::Light => ColorScheme::Light,
            Theme::Dark => ColorScheme::Dark,
        }
    }
}

thread_local! {
    /// Which set is being drawn. Only the thread that draws asks.
    static LIGHT: Cell<bool> = const { Cell::new(false) };
}

pub fn is_light() -> bool {
    LIGHT.get()
}

/// Switches the colours; true if that changed them.
pub fn set_light(on: bool) -> bool {
    LIGHT.replace(on) != on
}

macro_rules! colors {
    ($($(#[$about:meta])* $name:ident = $dark:literal, $light:literal;)*) => { $( $(#[$about])* pub fn $name() -> Color { Color::srgb(if is_light() { $light } else { $dark }) } )* };
}

colors! {
    SIDEBAR = 0x1b1b1e, 0xf0eeea;
    TERM_BG = 0x151517, 0xfcfbf9;
    RAISED = 0x232327, 0xf7f5f2;
    FIELD = 0x101012, 0xffffff;
    HOVER = 0x29292e, 0xe6e3dd;
    ACTIVE = 0x313137, 0xdcd8d0;
    LINE = 0x2e2e33, 0xdad6ce;
    TERM_FG = 0xe6e4df, 0x2a2823;
    TEXT = 0xe6e4df, 0x2a2823;
    MUTED = 0xa3a19b, 0x57544c;
    FAINT = 0x8f8d87, 0x6b675e;
    ACCENT = 0xf0a955, 0xa14f00;
    ON_ACCENT = 0x1d1306, 0xffffff;
    OK = 0x7fc48a, 0x2b7a3d;
    BAD = 0xf0857c, 0xb3342b;
    /// The two lines of a chart, told apart by anyone and clear of the background.
    LINE_A = 0xc27a1f, 0xa14f00;
    LINE_B = 0x4a86d8, 0x2560ad;
    SELECTION = 0x4a4436, 0xf5dfbd;
}

/// What hosts' tiles are filled with, in either theme, under white text.
pub const TILES: [u32; 8] = [0x4f66ad, 0xa3503a, 0x23766f, 0x85549b, 0x80600f, 0x3f7538, 0xa3446c, 0x2b7199];
/// A git server's: grey, since there's no shell on it.
pub const GIT_TILE: u32 = 0x66625a;

/// The terminal's background and text as bytes, for programs that ask which they're on.
pub fn terminal_rgb(light: bool) -> [(u8, u8, u8); 2] {
    if light { [(0xfc, 0xfb, 0xf9), (0x2a, 0x28, 0x23)] } else { [(0x15, 0x15, 0x17), (0xe6, 0xe4, 0xdf)] }
}

const DARK_16: [u32; 16] = [
    0x3a3a40, 0xe5736b, 0x7fc48a, 0xe0b05c, 0x7aa5e0, 0xc792d6, 0x6fc3c3, 0xcfccc5, //
    0x77756f, 0xf5928b, 0x9bdba5, 0xf5cb7f, 0x9cc0f2, 0xdcaeea, 0x90dcdc, 0xf7f5f0,
];
/// White is a readable grey here: programs print it as text far more than they fill with it.
const LIGHT_16: [u32; 16] = [
    0x2a2823, 0xb3342b, 0x2b7a3d, 0x8a5a00, 0x2560ad, 0x8b3f9e, 0x0f7272, 0x67645b, //
    0x716d64, 0xc23b31, 0x25803b, 0x935f00, 0x2c6bc0, 0x9a48ae, 0x127a7a, 0x4a473f,
];

pub fn ansi(i: usize) -> Color {
    Color::srgb(if is_light() { LIGHT_16 } else { DARK_16 }[i & 15])
}

pub const UI: TextStyle = TextStyle::new(13.0, 400.0).lh(18.0);
pub const UI_MED: TextStyle = TextStyle::new(13.0, 500.0).lh(18.0);
pub const SMALL: TextStyle = TextStyle::new(11.5, 400.0).lh(16.0);
pub const TITLE: TextStyle = TextStyle::new(17.0, 600.0).lh(24.0);

/// The terminal's type at a size, on rows 1.4 times as tall.
pub fn mono(size: f32) -> TextStyle {
    TextStyle::new(size, 400.0).mono().lh((size * 1.4).round())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ratio(a: Color, b: Color) -> f32 {
        let (a, b) = (a.luminance(), b.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn tiles_are_readable() {
        for t in TILES.into_iter().chain([GIT_TILE]) {
            assert!(ratio(Color::WHITE, Color::srgb(t)) >= 4.5, "{t:x}: {}", ratio(Color::WHITE, Color::srgb(t)));
        }
    }

    #[test]
    fn text_is_readable_in_both_themes() {
        for light in [false, true] {
            set_light(light);
            for (name, ink, on) in [
                ("text", TEXT(), ACTIVE()),
                ("muted", MUTED(), RAISED()),
                ("faint", FAINT(), SIDEBAR()),
                ("faint, raised", FAINT(), RAISED()),
                ("accent", ACCENT(), RAISED()),
                ("accent, sidebar", ACCENT(), SIDEBAR()),
                ("button", ON_ACCENT(), ACCENT()),
                ("bad", BAD(), RAISED()),
                ("danger button", ON_ACCENT(), BAD()),
                ("selection", TERM_FG(), SELECTION()),
            ] {
                assert!(ratio(ink, on) >= 4.4, "{name}, light={light}: {}", ratio(ink, on));
            }
            // Black on a dark terminal is meant to be dim, as everywhere.
            for i in (1..16).filter(|i| light || *i != 8) {
                assert!(ratio(ansi(i), TERM_BG()) >= 4.5, "ansi {i}, light={light}: {}", ratio(ansi(i), TERM_BG()));
            }
        }
    }
}
