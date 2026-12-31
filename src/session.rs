//! One terminal session: `ssh` (or a local shell) in a pseudo-terminal, and its screen.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, OnceLock};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::tty::{self, Options, Shell};
use alacritty_terminal::vte::ansi::Rgb;
use rune::Waker;

use crate::hosts::{self, Host};
use crate::line::{Before, Front};
use crate::probe::{Answer, Target};
use crate::theme;
#[cfg(unix)]
use crate::vault;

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
    /// The terminal, to ask which program is in front.
    #[cfg(unix)]
    tty: Option<std::fs::File>,
    /// The shell says when it's reading a command, by asking for bracketed pastes only then.
    says_when: AtomicBool,
}

/// The path of what a process runs, or as much as the system tells.
#[cfg(unix)]
pub fn program(pid: i32) -> String {
    #[cfg(target_os = "macos")]
    {
        let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        String::from_utf8_lossy(&buf[..n.max(0) as usize]).into_owned()
    }
    #[cfg(not(target_os = "macos"))]
    std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default()
}

/// Whether a process is a shell, by the name of what it runs.
#[cfg(unix)]
fn is_shell(pid: i32) -> bool {
    ["sh", "bash", "zsh", "fish", "ksh", "dash"].contains(&program(pid).trim().rsplit('/').next().unwrap_or_default())
}

static NEXT: AtomicU32 = AtomicU32::new(1);

pub fn next_id() -> u32 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Control sockets live here: a short path, since a socket's can't pass 104 bytes.
#[cfg(unix)]
fn socket_dir() -> PathBuf {
    hosts::home().join(".sheldock")
}

/// Removes sockets left behind by a Sheldock that's no longer running.
#[cfg(unix)]
pub fn sweep_sockets() {
    for e in std::fs::read_dir(socket_dir()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let pid = name.strip_prefix("ctl-").and_then(|n| n.split('-').next()).and_then(|p| p.parse::<i32>().ok());
        if pid.is_some_and(|p| unsafe { libc::kill(p, 0) } != 0) {
            std::fs::remove_file(e.path()).ok();
        }
    }
}

/// `-F file`, when the tests name one.
fn config_args() -> Vec<String> {
    std::env::var_os("SHELDOCK_SSH_CONFIG").map_or(Vec::new(), |f| vec!["-F".into(), f.to_string_lossy().into_owned()])
}

/// The `user@host:port` that `ssh` would really go to, with everything in its config applied.
pub fn account(h: &Host) -> Result<String, String> {
    let ssh = if cfg!(windows) { "ssh.exe" } else { "/usr/bin/ssh" };
    let out = std::process::Command::new(ssh).arg("-G").args(config_args()).args(h.ssh_args()).output().map_err(|e| format!("Couldn't run ssh: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let get = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(' ')).filter(|v| !v.is_empty());
    match (get("user"), get("hostname"), get("port")) {
        (Some(u), Some(h), Some(p)) => Ok(format!("{u}@{}:{p}", h.to_lowercase())),
        _ => Err(format!("ssh can't use this host: {}", String::from_utf8_lossy(&out.stderr).trim())),
    }
}

/// What to run, and how to ask questions of it. The process id is filled in once it has one.
#[cfg(unix)]
fn command(id: u32, host: Option<&Host>) -> Result<(Shell, Target), String> {
    let Some(h) = host else {
        let sh = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
        return Ok((Shell::new(sh, vec!["-l".into()]), Target::Local(0)));
    };
    let dir = socket_dir();
    hosts::private_dir(&dir).map_err(|e| format!("Can't create {}: {e}", dir.display()))?;
    let socket = dir.join(format!("ctl-{}-{id}", std::process::id()));
    let mut args: Vec<String> = Vec::new();
    for o in ["ControlMaster=yes".to_owned(), format!("ControlPath={}", socket.display()), "ControlPersist=no".into(), "ServerAliveInterval=30".into()] {
        args.extend(["-o".into(), o]);
    }
    let mut to_host = config_args();
    to_host.extend(h.ssh_args());
    args.extend(to_host.iter().cloned());
    Ok((Shell::new("/usr/bin/ssh".into(), args), Target::Remote { socket, args: to_host }))
}

/// A program can be started ignoring Ctrl+C, and what it starts then does too: a shell in which
/// nothing can be interrupted. This puts it back, for the sessions to inherit.
#[cfg(windows)]
fn heed_ctrl_c() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    }
    // With no handler, the flag alone: 0 is "don't ignore".
    unsafe { SetConsoleCtrlHandler(None, 0) };
}

/// Windows' OpenSSH can't share a connection, so a remote host there isn't asked anything.
/// PowerShell says where it is in its title, under a name nothing else can guess: a host the
/// user goes on to can set titles too, and mustn't choose which folders get read.
#[cfg(windows)]
fn command(_: u32, host: Option<&Host>) -> Result<(Shell, Target), String> {
    use std::hash::{BuildHasher, RandomState};
    heed_ctrl_c();
    let on_path = |exe: &str| std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).map(|d| d.join(exe)).find(|p| p.is_file());
    let text = |p: PathBuf| p.to_string_lossy().into_owned();
    let Some(h) = host else {
        let sh = on_path("pwsh.exe").map_or_else(|| "powershell.exe".to_owned(), text);
        let mark = format!("sheldock-{:016x}{:016x}:", RandomState::new().hash_one(1), RandomState::new().hash_one(2));
        let hook = format!("$global:sheldockPrompt=$function:prompt; function global:prompt {{ $Host.UI.RawUI.WindowTitle='{mark}'+$PWD.ProviderPath; & $global:sheldockPrompt }}");
        let args = ["-NoLogo", "-NoExit", "-Command", &hook].map(str::to_owned).to_vec();
        return Ok((Shell::new(sh, args), Target::Folder { mark, at: Arc::new(std::sync::Mutex::new(hosts::home())) }));
    };
    let system = std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join("System32\\OpenSSH\\ssh.exe")).filter(|p| p.is_file());
    let ssh = system.or_else(|| on_path("ssh.exe")).ok_or("Windows' OpenSSH Client isn't installed. Add it in Settings, under Optional features.")?;
    let mut args = vec!["-o".into(), "ServerAliveInterval=30".into()];
    args.extend(config_args());
    args.extend(h.ssh_args());
    Ok((Shell::new(text(ssh), args), Target::Silent))
}

impl Session {
    /// Runs `ssh` to `host`, or the user's shell when there's none. `account` is whose saved
    /// password it may use.
    pub fn open(id: u32, host: Option<&Host>, account: Option<&str>, size: Size, notes: Sender<Note>, wake: Waker) -> Result<Session, String> {
        let (shell, target) = command(id, host)?;
        let mut env = HashMap::from([
            ("TERM".to_owned(), "xterm-256color".to_owned()),
            ("COLORTERM".to_owned(), "truecolor".to_owned()),
            ("TERM_PROGRAM".to_owned(), "Sheldock".to_owned()),
            // A Mac app launched from Finder has no locale, and shells then mangle UTF-8.
            ("LANG".to_owned(), std::env::var("LANG").unwrap_or_else(|_| "en_US.UTF-8".into())),
        ]);
        #[cfg(unix)]
        if let Some(a) = account.filter(|_| host.is_some()) {
            // Beside the sockets, and named like them, so it's cleared away with them.
            env.extend(vault::env(a, &socket_dir().join(format!("ctl-{}-{id}-given", std::process::id()))));
        }
        #[cfg(windows)]
        let _ = (account, &mut env);
        let options = Options { shell: Some(shell), working_directory: Some(hosts::home()), drain_on_exit: true, env, #[cfg(windows)] escape_args: true };
        let pty = tty::new(&options, size.window(), id as u64).map_err(|e| format!("Couldn't start: {e}"))?;
        #[cfg(unix)]
        let target = match target {
            Target::Local(_) => Target::Local(pty.child().id()),
            t => t,
        };
        #[cfg(unix)]
        let tty = pty.file().try_clone().ok();
        let proxy = Proxy { id, notes, wake, dirty: Arc::default(), light: Arc::new(theme::is_light().into()), pty: Arc::default(), size: Arc::new(AtomicU32::new((size.cols as u32) << 16 | size.rows as u32)) };
        let config = Config { scrolling_history: 10_000, ..Config::default() };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, proxy.clone())));
        let events = EventLoop::new(term.clone(), proxy.clone(), pty, true, false).map_err(|e| format!("Couldn't start: {e}"))?;
        proxy.pty.set(events.channel()).ok();
        events.spawn();
        Ok(Session { term, proxy, size, target, #[cfg(unix)] tty, says_when: AtomicBool::new(false) })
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
            Target::Local(_) | Target::Folder { .. } => true,
            Target::Remote { socket, .. } => socket.exists(),
            // Nothing says so outright; a line waiting for something other than a password does.
            Target::Silent => {
                let line = self.prompt_line();
                !line.trim().is_empty() && !is_secret_prompt(&line)
            }
        }
    }

    /// The folder a title reports, if it's this shell's way of saying where it is.
    pub fn folder_from(&self, title: &str) -> Option<String> {
        let Target::Folder { mark, at } = &self.target else { return None };
        let path = title.strip_prefix(mark.as_str())?;
        *at.lock().unwrap_or_else(|e| e.into_inner()) = path.into();
        Some(path.to_owned())
    }

    /// The text up to the cursor on its line: where a password prompt would be.
    pub fn prompt_line(&self) -> String {
        let term = self.term.lock();
        let grid = term.grid();
        let p = grid.cursor.point;
        let row = &grid[Line(p.line.0)];
        (0..p.column.0).map(|c| row[Column(c)].c).collect()
    }

    /// The text up to the cursor, back to where its line began even if it has wrapped.
    pub fn before_cursor(&self) -> Before {
        let term = self.term.lock();
        let grid = term.grid();
        let (p, last) = (grid.cursor.point, Column(grid.columns() - 1));
        let mut from = p.line;
        while from > grid.topmost_line() && p.line.0 - from.0 < 40 && grid[Line(from.0 - 1)][last].flags.contains(Flags::WRAPLINE) {
            from -= 1;
        }
        let mut text = String::new();
        for line in from.0..=p.line.0 {
            let end = if line == p.line.0 { p.column.0 } else { grid.columns() };
            let row = &grid[Line(line)];
            for c in (0..end).map(|c| &row[Column(c)]).filter(|c| !c.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)) {
                text.push(c.c);
                text.extend(c.zerowidth().into_iter().flatten());
            }
        }
        let row = &grid[p.line];
        let room = (p.column.0..grid.columns()).take_while(|c| row[Column(*c)].c == ' ').count();
        Before { text, room, at_end: p.column.0 + room == grid.columns() }
    }

    /// Who the keys go to. On a host that doesn't say, it's taken to be the shell.
    pub fn front(&self) -> Front {
        #[cfg(unix)]
        if let (Target::Local(pid), Some(tty)) = (&self.target, &self.tty) {
            let id = unsafe { libc::tcgetpgrp(std::os::fd::AsRawFd::as_raw_fd(tty)) };
            return Front { id, shell: id == *pid as i32 || is_shell(id) };
        }
        let on = self.mode().contains(TermMode::BRACKETED_PASTE);
        let says = self.says_when.fetch_or(on, Ordering::Relaxed) || on;
        Front { id: on as i32, shell: on || !says }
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
