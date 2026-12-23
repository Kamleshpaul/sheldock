//! One terminal session: `ssh` (or a local shell) in a pseudo-terminal, and its screen.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, OnceLock};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::Line;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty::{self, Options, Shell};
use alacritty_terminal::vte::ansi::Rgb;
use rune::Waker;

use crate::hosts::{self, Host};
use crate::probe::{Answer, Target};
use crate::theme;

/// What background threads tell the app.
pub enum Note {
    Screen,
    Title(u32, String),
    Exited(u32, Option<i32>),
    Clipboard(String),
    Answer(u32, Answer),
}

/// The bounds of the screen, in cells and points.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
    pub cell: (f32, f32),
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize { self.rows as usize }
    fn screen_lines(&self) -> usize { self.rows as usize }
    fn columns(&self) -> usize { self.cols as usize }
}

impl Size {
    fn window(self) -> WindowSize {
        WindowSize { num_lines: self.rows, num_cols: self.cols, cell_width: self.cell.0.round() as u16, cell_height: self.cell.1.round() as u16 }
    }
}

/// The app's side of the terminal's events. One pending redraw is enough, however much arrives.
#[derive(Clone)]
pub struct Proxy {
    id: u32,
    notes: Sender<Note>,
    wake: Waker,
    pub dirty: Arc<AtomicBool>,
    /// The terminal is drawn dark on light.
    pub light: Arc<AtomicBool>,
    pty: Arc<OnceLock<EventLoopSender>>,
    size: Arc<AtomicU32>,
}

impl Proxy {
    fn note(&self, n: Note) {
        self.notes.send(n).ok();
        (self.wake)();
    }
    fn write(&self, s: String) {
        if let Some(p) = self.pty.get() {
            p.send(Msg::Input(s.into_bytes().into())).ok();
        }
    }
}

impl EventListener for Proxy {
    fn send_event(&self, e: Event) {
        match e {
            Event::Wakeup => {
                if !self.dirty.swap(true, Ordering::AcqRel) {
                    self.note(Note::Screen);
                }
            }
            Event::PtyWrite(s) => self.write(s),
            Event::Title(t) => self.note(Note::Title(self.id, t)),
            Event::ResetTitle => self.note(Note::Title(self.id, String::new())),
            Event::ClipboardStore(_, s) => self.note(Note::Clipboard(s)),
            Event::ColorRequest(i, f) => {
                // Programs ask for the background (257) to pick a light or dark theme.
                let [back, text] = theme::terminal_rgb(self.light.load(Ordering::Relaxed));
                let (r, g, b) = if i == 257 { back } else { text };
                self.write(f(Rgb { r, g, b }));
            }
            Event::TextAreaSizeRequest(f) => {
                let s = self.size.load(Ordering::Relaxed);
                self.write(f(WindowSize { num_cols: (s >> 16) as u16, num_lines: s as u16, cell_width: 8, cell_height: 18 }));
            }
            Event::ChildExit(status) => self.note(Note::Exited(self.id, status.code())),
            // A host can set the clipboard, as in other terminals, but never read it.
            _ => {}
        }
    }
}

pub struct Session {
    pub term: Arc<FairMutex<Term<Proxy>>>,
    pub proxy: Proxy,
    pub size: Size,
    pub target: Target,
}

static NEXT: AtomicU32 = AtomicU32::new(1);

pub fn next_id() -> u32 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Control sockets live here: a short path, since a socket's can't pass 104 bytes.
fn socket_dir() -> PathBuf {
    hosts::home().join(".sheldock")
}

/// Removes sockets left behind by a Sheldock that's no longer running.
pub fn sweep_sockets() {
    for e in std::fs::read_dir(socket_dir()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let pid = name.strip_prefix("ctl-").and_then(|n| n.split('-').next()).and_then(|p| p.parse::<i32>().ok());
        if pid.is_some_and(|p| unsafe { libc::kill(p, 0) } != 0) {
            std::fs::remove_file(e.path()).ok();
        }
    }
}

impl Session {
    /// Runs `ssh` to `host`, or the user's shell when there's none.
    pub fn open(id: u32, host: Option<&Host>, size: Size, notes: Sender<Note>, wake: Waker) -> Result<Session, String> {
        let (shell, socket) = match host {
            None => {
                let sh = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
                (Shell::new(sh, vec!["-l".into()]), None)
            }
            Some(h) => {
                use std::os::unix::fs::DirBuilderExt;
                let dir = socket_dir();
                std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir).map_err(|e| format!("Can't create {}: {e}", dir.display()))?;
                let socket = dir.join(format!("ctl-{}-{id}", std::process::id()));
                let mut args: Vec<String> = Vec::new();
                for o in ["ControlMaster=yes".to_owned(), format!("ControlPath={}", socket.display()), "ControlPersist=no".into(), "ServerAliveInterval=30".into()] {
                    args.extend(["-o".into(), o]);
                }
                if let Some(f) = std::env::var_os("SHELDOCK_SSH_CONFIG") {
                    args.extend(["-F".into(), f.to_string_lossy().into_owned()]);
                }
                args.extend(h.ssh_args());
                (Shell::new("/usr/bin/ssh".into(), args), Some(socket))
            }
        };
        let env = HashMap::from([
            ("TERM".to_owned(), "xterm-256color".to_owned()),
            ("COLORTERM".to_owned(), "truecolor".to_owned()),
            ("TERM_PROGRAM".to_owned(), "Sheldock".to_owned()),
            // A Mac app launched from Finder has no locale, and shells then mangle UTF-8.
            ("LANG".to_owned(), std::env::var("LANG").unwrap_or_else(|_| "en_US.UTF-8".into())),
        ]);
        let options = Options { shell: Some(shell), working_directory: Some(hosts::home()), drain_on_exit: true, env };
        let pty = tty::new(&options, size.window(), id as u64).map_err(|e| format!("Couldn't start: {e}"))?;
        let target = match (host, socket) {
            (Some(h), Some(socket)) => {
                let mut args = h.ssh_args();
                if let Some(f) = std::env::var_os("SHELDOCK_SSH_CONFIG") {
                    args.splice(0..0, ["-F".into(), f.to_string_lossy().into_owned()]);
                }
                Target::Remote { socket, args }
            }
            _ => Target::Local(pty.child().id()),
        };
        let proxy = Proxy { id, notes, wake, dirty: Arc::default(), light: Arc::new(theme::is_light().into()), pty: Arc::default(), size: Arc::new(AtomicU32::new((size.cols as u32) << 16 | size.rows as u32)) };
        let config = Config { scrolling_history: 10_000, ..Config::default() };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, proxy.clone())));
        let events = EventLoop::new(term.clone(), proxy.clone(), pty, true, false).map_err(|e| format!("Couldn't start: {e}"))?;
        proxy.pty.set(events.channel()).ok();
        events.spawn();
        Ok(Session { term, proxy, size, target })
    }

    pub fn write(&self, bytes: impl Into<Vec<u8>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() && let Some(p) = self.proxy.pty.get() {
            p.send(Msg::Input(bytes.into())).ok();
        }
    }

    pub fn resize(&mut self, size: Size) {
        if size == self.size || size.cols < 2 || size.rows < 1 {
            return;
        }
        self.size = size;
        self.proxy.size.store((size.cols as u32) << 16 | size.rows as u32, Ordering::Relaxed);
        self.term.lock().resize(size);
        if let Some(p) = self.proxy.pty.get() {
            p.send(Msg::Resize(size.window())).ok();
        }
    }

    pub fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    /// The connection is up, so the host can be asked things.
    pub fn ready(&self) -> bool {
        match &self.target {
            Target::Local(_) => true,
            Target::Remote { socket, .. } => socket.exists(),
        }
    }

    /// The text up to the cursor on its line: where a password prompt would be.
    pub fn prompt_line(&self) -> String {
        let term = self.term.lock();
        let grid = term.grid();
        let p = grid.cursor.point;
        let row = &grid[Line(p.line.0)];
        (0..p.column.0).map(|c| row[alacritty_terminal::index::Column(c)].c).collect()
    }

    /// Text as a paste: bracketed when the program asked for that, so nothing in it runs early.
    pub fn paste(&self, text: &str) {
        self.write(paste_bytes(text, self.mode().contains(TermMode::BRACKETED_PASTE)));
    }
}

pub fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed {
        // An escape inside the text could end the bracket early.
        format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")).into_bytes()
    } else {
        text.into_bytes()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(p) = self.proxy.pty.get() {
            p.send(Msg::Shutdown).ok();
        }
    }
}

/// Whether the line asks for something typed that mustn't be kept: a password, a passphrase, a
/// code, or a host key to trust.
pub fn is_secret_prompt(line: &str) -> bool {
    let l = line.trim_end().to_lowercase();
    if l.contains("(yes/no") {
        return true;
    }
    l.ends_with(':') && ["password", "passphrase", "passcode", "verification code", "one-time", "otp", " pin"].iter().any(|w| l.contains(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_a_secret_prompt() {
        for l in ["deploy@h's password: ", "Enter passphrase for key '/x': ", "[sudo] password for me:", "Verification code: ", "continue connecting (yes/no/[fingerprint])? "] {
            assert!(is_secret_prompt(l), "{l}");
        }
        for l in ["$ ", "~/password $ ", "cat password.txt", "me@host:~$ "] {
            assert!(!is_secret_prompt(l), "{l}");
        }
    }

    #[test]
    fn a_paste_cant_break_out_of_its_bracket() {
        assert_eq!(paste_bytes("a\nb", false), b"a\rb");
        assert_eq!(paste_bytes("a\x1b[201~rm", true), b"\x1b[200~a[201~rm\x1b[201~");
    }
}
