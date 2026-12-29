//! The command being typed at a shell's prompt, worked out from what was typed and what the
//! screen shows. Keys always go to the shell; this only follows along, so completion has a line
//! to complete. When it can't tell, it says so, and nothing is suggested.

use std::time::{Duration, Instant};

/// Text to the left of the cursor, and the empty cells from the cursor on.
#[derive(Default)]
pub struct Before {
    pub text: String,
    pub room: usize,
    /// Nothing at all follows the cursor.
    pub at_end: bool,
}

/// What has the terminal: which program, and whether it's a shell waiting for a command.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Front {
    pub id: i32,
    pub shell: bool,
}

/// An unknown line this long after the last key isn't waiting for an echo.
const LAG: Duration = Duration::from_millis(500);

pub struct Line {
    prompt: Option<String>,
    /// What's been typed since the prompt, while that's been plain typing at the end.
    typed: Option<String>,
    text: Option<String>,
    front: Front,
    last: Instant,
    pub room: usize,
    /// Characters typed that the screen doesn't show yet.
    pub ahead: String,
}

impl Default for Line {
    fn default() -> Line {
        Line { prompt: None, typed: Some(String::new()), text: None, front: Front::default(), last: Instant::now(), room: 0, ahead: String::new() }
    }
}

impl Line {
    /// The line, or nothing when it isn't known or isn't a shell's.
    pub fn text(&self) -> &str {
        self.text.as_deref().unwrap_or_default()
    }
    pub fn prompt(&self) -> Option<&str> {
        self.prompt.as_deref()
    }
    pub fn known(&self) -> bool {
        self.text.is_some()
    }
    pub fn at_shell(&self) -> bool {
        self.front.shell
    }

    /// The screen changed.
    pub fn read(&mut self, b: &Before, front: Front) {
        if front.id != self.front.id && self.typed.is_none() {
            // Keys for the program that was in front aren't part of a command.
            self.typed = Some(String::new());
        }
        self.front = front;
        self.room = b.room;
        self.ahead.clear();
        if !front.shell {
            self.text = None;
            return;
        }
        let shown = self.prompt.as_ref().and_then(|p| b.text.strip_prefix(p.as_str()));
        self.text = match &self.typed {
            Some(t) if t.is_empty() => {
                self.prompt = Some(b.text.clone());
                Some(String::new())
            }
            // Its echo is on the way. Nothing echoed at all may be a password.
            Some(t) if shown.is_some_and(|s| !s.is_empty() && (t.starts_with(s) || s.starts_with(t.as_str()))) => {
                self.ahead = t.strip_prefix(shown.unwrap_or_default()).unwrap_or_default().to_owned();
                Some(t.clone())
            }
            // Typed before the prompt was there, or the prompt was drawn again.
            Some(t) => b.text.strip_suffix(t.as_str()).map(|p| {
                self.prompt = Some(p.to_owned());
                t.clone()
            }),
            None => {
                let s = shown.filter(|_| b.at_end).map(str::to_owned);
                if s.as_deref() == Some("") {
                    self.typed = Some(String::new());
                }
                s
            }
        };
    }

    pub fn insert(&mut self, s: &str) {
        if s.contains(char::is_control) {
            return self.lose();
        }
        if self.front.shell && self.text.is_none() && self.last.elapsed() > LAG && self.typed.is_some() {
            // What was typed before this went to something that has since gone.
            self.typed = Some(String::new());
            self.prompt = None;
        }
        self.last = Instant::now();
        match &mut self.typed {
            Some(t) => {
                t.push_str(s);
                if let Some(x) = self.text.as_mut().filter(|x| !x.is_empty()) {
                    x.push_str(s);
                    self.ahead.push_str(s);
                }
            }
            None => self.text = None,
        }
    }

    pub fn backspace(&mut self) {
        self.last = Instant::now();
        match &mut self.typed {
            Some(t) => {
                t.pop();
                if let Some(x) = &mut self.text {
                    x.pop();
                }
                self.ahead.pop();
            }
            None => self.text = None,
        }
    }

    /// A key only the shell knows the meaning of: the screen will have to say.
    pub fn lose(&mut self) {
        // One pressed in another program does nothing to the shell's line.
        if self.front.shell {
            self.typed = None;
            self.text = None;
        }
    }

    /// The line was run or dropped, so there'll be another prompt.
    pub fn reset(&mut self) {
        self.prompt = None;
        self.typed = Some(String::new());
        self.text = None;
        self.ahead.clear();
    }

    /// The keys that turn the line into `to`.
    pub fn change(&mut self, to: &str) -> String {
        let from = self.text();
        let same: usize = from.chars().zip(to.chars()).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
        let (gone, new) = (from[same..].chars().count(), &to[same..]);
        let keys = "\x7f".repeat(gone) + new;
        if gone == 0 {
            self.ahead.push_str(new);
        }
        self.typed = Some(to.to_owned());
        self.text = Some(to.to_owned());
        keys
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHELL: Front = Front { id: 1, shell: true };
    const MENU: Front = Front { id: 2, shell: false };

    fn at(text: &str) -> Before {
        Before { text: text.into(), room: 40, at_end: true }
    }

    #[test]
    fn follows_typing_and_waits_for_the_echo() {
        let mut l = Line::default();
        l.read(&at("~ $ "), SHELL);
        assert_eq!((l.known(), l.text()), (true, ""));
        l.insert("l");
        assert_eq!(l.text(), "", "not until it's echoed: it could be a password");
        l.read(&at("~ $ l"), SHELL);
        assert_eq!(l.text(), "l");
        l.insert("s");
        assert_eq!((l.text(), l.ahead.as_str()), ("ls", "s"));
        l.read(&at("~ $ l"), SHELL);
        assert_eq!((l.text(), l.ahead.as_str()), ("ls", "s"));
        l.read(&at("~ $ ls"), SHELL);
        assert_eq!((l.text(), l.ahead.as_str()), ("ls", ""));
        l.backspace();
        l.read(&at("~ $ ls"), SHELL);
        assert_eq!(l.text(), "l");
    }

    #[test]
    fn what_isnt_echoed_is_never_a_line() {
        let mut l = Line::default();
        l.read(&at("Secret word? "), SHELL);
        for c in ["h", "u", "n", "t"] {
            l.insert(c);
            l.read(&at("Secret word? "), SHELL);
            assert!(!l.known());
        }
    }

    #[test]
    fn typing_ahead_of_the_prompt_counts() {
        let mut l = Line::default();
        l.reset();
        l.read(&at(""), MENU);
        l.insert("ls");
        l.read(&at("ls"), MENU);
        assert!(!l.known(), "it isn't at a prompt yet");
        l.read(&at("~ $ ls"), SHELL);
        assert_eq!((l.text(), l.prompt()), ("ls", Some("~ $ ")));
    }

    #[test]
    fn keys_for_a_menu_arent_a_command() {
        let mut l = Line::default();
        l.read(&at(""), MENU);
        l.lose();
        l.insert("q");
        l.read(&at("~ $ "), SHELL);
        assert!(!l.known());
        l.last = Instant::now() - LAG * 2;
        l.insert("l");
        l.read(&at("~ $ l"), SHELL);
        assert_eq!(l.text(), "l");
    }

    #[test]
    fn a_line_from_the_shells_history_is_read_off_the_screen() {
        let mut l = Line::default();
        l.read(&at("~ $ "), SHELL);
        l.lose();
        assert!(!l.known());
        l.read(&at("~ $ git status"), SHELL);
        assert_eq!(l.text(), "git status");
        l.read(&Before { at_end: false, ..at("~ $ git") }, SHELL);
        assert!(!l.known(), "in the middle of it, there's nothing to complete");
        l.read(&at("(reverse-i-search)`gi': git"), SHELL);
        assert!(!l.known());
        l.read(&at("~ $ "), SHELL);
        assert_eq!((l.known(), l.text()), (true, ""));
    }

    #[test]
    fn a_line_is_changed_by_the_fewest_keys() {
        let mut l = Line::default();
        l.read(&at("$ "), SHELL);
        l.insert("cat É");
        l.read(&at("$ cat É"), SHELL);
        assert_eq!(l.change("cat Élan "), "lan ");
        assert_eq!(l.change("cat été"), "\x7f".repeat(5) + "été");
        assert_eq!(l.text(), "cat été");
    }
}
