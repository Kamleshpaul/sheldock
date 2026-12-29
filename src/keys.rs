//! Which keys are the app's and which are the shell's. On a Mac that's ⌘ against ⌃. Elsewhere
//! both are Ctrl, so the app takes Ctrl+Shift with a letter, as other terminals do.
//!
//! The rules take the platform as an argument, so both are tested on either.

use rune::{Key, KeyEvent};

pub const MAC: bool = cfg!(target_os = "macos");

/// The app shortcut a key is, by its character.
pub fn app_command(ev: &KeyEvent, mac: bool) -> Option<char> {
    let Key::Command(c) = ev.key else { return None };
    // Text size and tab numbers have no meaning to a shell, so they need no Shift.
    (mac || ev.mods.shift || matches!(c, '=' | '+' | '-' | '0'..='9')).then_some(c)
}

/// The key as the shell knows it: off a Mac, Ctrl+C arrives as a command.
pub fn for_terminal(ev: &KeyEvent, mac: bool) -> KeyEvent {
    let mut ev = ev.clone();
    if mac || !ev.mods.cmd {
        return ev;
    }
    match ev.key {
        Key::Command(_) if ev.mods.shift => return ev,
        Key::Command(c) => ev.key = Key::Text(c.into()),
        // AltGr is Ctrl+Alt on Windows, and types a character.
        Key::Text(_) if ev.mods.ctrl && ev.mods.alt => (ev.mods.ctrl, ev.mods.alt) = (false, false),
        _ => {}
    }
    ev.mods.cmd = false;
    ev
}

/// ⌘ with an arrow or Delete edits a line anywhere on a Mac; this is what does so in a shell.
pub fn mac_editing(ev: &KeyEvent, mac: bool) -> Option<u8> {
    if !mac || !ev.mods.cmd || ev.mods.alt || ev.mods.ctrl {
        return None;
    }
    match ev.key {
        Key::Left => Some(0x01),
        Key::Right => Some(0x05),
        Key::Backspace => Some(0x15),
        _ => None,
    }
}

/// A shortcut as Rune's menus spell it.
pub fn shortcut(c: char) -> String {
    if MAC || !c.is_ascii_alphabetic() { format!("mod+{c}") } else { format!("mod+shift+{c}") }
}

/// A shortcut as people read it.
pub fn label(c: char) -> String {
    if MAC { format!("⌘{c}") } else { format!("Ctrl+Shift+{c}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    fn ctrl(key: Key, shift: bool, alt: bool) -> KeyEvent {
        KeyEvent { key, mods: Mods { cmd: true, ctrl: true, shift, alt, ..Mods::default() } }
    }

    #[test]
    fn off_a_mac_ctrl_is_the_shells_and_ctrl_shift_the_apps() {
        let w = ctrl(Key::Command('w'), false, false);
        assert_eq!(app_command(&w, false), None);
        let to_shell = for_terminal(&w, false);
        assert_eq!((to_shell.key.clone(), to_shell.mods.ctrl, to_shell.mods.cmd), (Key::Text("w".into()), true, false));
        let w = ctrl(Key::Command('w'), true, false);
        assert_eq!(app_command(&w, false), Some('w'));
        assert!(for_terminal(&w, false).mods.cmd, "and the shell never sees it");
        assert_eq!(app_command(&ctrl(Key::Command('='), false, false), false), Some('='));
        let left = for_terminal(&ctrl(Key::Left, false, false), false);
        assert!(left.mods.ctrl && !left.mods.cmd);
    }

    #[test]
    fn altgr_types() {
        let at = for_terminal(&ctrl(Key::Text("@".into()), false, true), false);
        assert_eq!((at.key.clone(), at.mods), (Key::Text("@".into()), Mods::default()));
    }

    #[test]
    fn on_a_mac_nothing_changes() {
        let k = KeyEvent { key: Key::Command('w'), mods: Mods { cmd: true, ..Mods::default() } };
        assert_eq!(app_command(&k, true), Some('w'));
        assert_eq!(for_terminal(&k, true).key, k.key);
    }
}
