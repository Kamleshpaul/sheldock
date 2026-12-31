//! The app's state and what happens to it. `ui` draws it; nothing here draws.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Scroll;
use alacritty_terminal::index::Point;
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use rune::{Drag, Key, KeyEvent, Phase, PopupAnchor, PopupItem, PopupMenu, TextEdit, Tray, TrayItem, Tx, Waker, WheelEvent};

use crate::complete::{self, Dialect, Facts, Kind, Need, Suggestion};
use crate::hosts::{self, Host};
use crate::keys::{self, MAC};
use crate::line::{Front, Line};
use crate::probe::{self, Answer, Ask};
use crate::screen::{self, Frame, Painter};
use crate::session::{self, Note, Session, Size};
use crate::specs::Gen;
use crate::theme::{self, Theme};
use crate::system::{self, Port, Sample, Usage, Watch};
use crate::vault;

pub struct Tab {
    pub id: u32,
    pub host: Option<Host>,
    pub title: String,
    pub session: Result<Session, String>,
    /// The exit code, once it has ended.
    pub ended: Option<Option<i32>>,
    pub connected: bool,
    pub cwd: String,
    /// The command being typed in the terminal, as far as it's known.
    pub line: Line,
    pub facts: Facts,
    /// What the shell was last asked, and whether facts predate the last command.
    asked: Option<Need>,
    stale: bool,
    /// How often the screen has changed, and that count when the shell was last asked. An answer
    /// from before the screen moved may be from before a `cd` took effect.
    outputs: u64,
    asked_at: u64,
    /// When to ask again, because of that.
    recheck: Option<Instant>,
    /// A command ran since the folder was last read, so it may have moved.
    ran: bool,
    asker: Option<Sender<Ask>>,
    pub suggestions: Vec<Suggestion>,
    pub ghost: Option<String>,
    pub picked: Option<usize>,
    /// The line suggestions were last made for.
    seen: String,
    /// The list was dismissed, until the line changes.
    pub hidden: bool,
    /// The program is asking for a password or a host key.
    pub secret: bool,
    /// It's a password, which could be the saved one: at login, or for `sudo`.
    pub wants_password: bool,
    pub frame: Frame,
    painter: Painter,
    wheel: f32,
    pub unread: bool,
    /// When it was last in front, by the app's own count.
    used: u64,
}

impl Tab {
    pub fn name(&self) -> String {
        match &self.host {
            Some(h) => h.name.clone(),
            None => "Local shell".into(),
        }
    }
    pub fn live(&self) -> bool {
        self.session.is_ok() && self.ended.is_none()
    }
    /// What's typed is no command: nothing is completed or kept.
    pub fn raw(&self) -> bool {
        self.secret || self.frame.alt_screen || !self.live()
    }
    pub fn list_open(&self) -> bool {
        !self.raw() && !self.hidden && self.frame.scrolled == 0 && self.line.known() && !self.suggestions.is_empty()
    }

    /// The grey text, where there's an empty place for it.
    pub fn ghost(&self) -> Option<&str> {
        self.ghost.as_deref().filter(|_| !self.raw() && self.frame.scrolled == 0 && self.line.known() && self.line.room > 0)
    }

    /// Recomputes suggestions, and asks the host for whatever they lack.
    fn suggest(&mut self) {
        self.picked = None;
        let line = self.line.text().to_owned();
        self.seen.clone_from(&line);
        self.suggestions = complete::suggest(&line, &self.facts);
        self.ghost = complete::ghost(&line, &self.suggestions);
        self.ask();
    }

    fn ask(&mut self) {
        let Some(need) = complete::needs(self.line.text(), self.facts.dialect) else { return };
        self.ask_for(need);
    }

    fn ask_for(&mut self, need: Need) {
        let known = match &need {
            Need::Dir(d) => self.facts.dirs.contains_key(d),
            Need::Values(g) => self.facts.values.contains_key(g),
        };
        // An answer that came too soon is asked for again by `recheck`, not at once.
        if (!known || self.stale && self.recheck.is_none()) && self.asked.as_ref() != Some(&need) && let Some(a) = &self.asker {
            a.send(Ask::Need(need.clone())).ok();
            self.asked = Some(need);
            self.asked_at = self.outputs;
            self.recheck = None;
        }
    }

    fn answer(&mut self, a: Answer) {
        match a {
            Answer::Hello { cwd, history, commands } => {
                self.cwd = cwd;
                // Keep what was run while the host was answering at the newest end.
                let since = std::mem::replace(&mut self.facts.history, history);
                self.facts.history.extend(since);
                self.facts.commands = commands;
            }
            Answer::Failed(need) => {
                if self.asked.as_ref() == Some(&need) {
                    self.asked = None;
                }
                return;
            }
            Answer::Need { need, cwd, values } => {
                if self.stale || cwd != self.cwd {
                    self.facts.dirs.clear();
                    // The hosts are this app's own, and nobody else would bring them back.
                    self.facts.values.retain(|g, _| *g == Gen::Host);
                }
                self.stale = self.outputs != self.asked_at;
                if self.stale {
                    self.recheck.get_or_insert(Instant::now() + RECHECK);
                }
                self.cwd = cwd;
                if self.asked.as_ref() == Some(&need) {
                    self.asked = None;
                }
                match need {
                    Need::Dir(d) => drop(self.facts.dirs.insert(d, values)),
                    Need::Values(g) => drop(self.facts.values.insert(g, values)),
                }
            }
        }
        let picked = self.picked;
        self.suggest();
        self.picked = picked.filter(|p| *p < self.suggestions.len());
    }

    /// Return was pressed at a prompt.
    fn ran(&mut self) {
        let line = self.line.text();
        // As in a shell, a leading space keeps a command out of history. So does not being
        // connected yet: that may be the answer to a login question worded in some new way.
        if self.connected && !line.trim().is_empty() && !line.starts_with(' ') && self.facts.history.last().is_none_or(|h| h != line) {
            self.facts.history.push(line.to_owned());
        }
        self.stale = true;
        self.ran = true;
        self.asked = None;
        self.hidden = false;
        self.line.reset();
        self.suggest();
    }

    /// Sends what turns the line into `to`.
    fn change(&mut self, to: &str) {
        let keys = self.line.change(to);
        if let Ok(s) = &self.session {
            s.write(keys);
        }
        self.suggest();
    }

    fn accept(&mut self, i: usize) {
        let Some(s) = self.suggestions.get(i).cloned() else { return };
        self.change(&s.line);
        // A folder leads on to what's inside; anything else is an answer.
        self.hidden = matches!(s.kind, Kind::History | Kind::File);
    }

    /// Follows what was just sent to the terminal.
    fn follow(&mut self, key: &Key, sent: &[u8]) {
        if self.raw() {
            // Kept nowhere, not even here.
            return self.line.reset();
        }
        match (key, sent) {
            (_, b"\r") if self.line.at_shell() => self.ran(),
            (_, b"\r" | [3]) => {
                self.line.reset();
                self.hidden = false;
            }
            (_, b"\x7f") => {
                self.line.backspace();
                self.hidden = false;
            }
            // Clears the screen, and draws the same line again.
            (_, [0x0c]) => {}
            (Key::Text(t), _) if sent == t.as_bytes() => {
                self.line.insert(t);
                self.hidden = false;
            }
            _ => {
                self.line.lose();
                self.hidden = true;
            }
        }
    }

    fn redraw(&mut self, size: f32, cell: (f32, f32)) {
        let Ok(s) = &self.session else { return };
        s.proxy.dirty.store(false, Ordering::Release);
        s.proxy.light.store(theme::is_light(), Ordering::Relaxed);
        self.frame = self.painter.frame(&s.term.lock(), theme::mono(size), cell);
        let line = s.prompt_line();
        self.secret = session::is_secret_prompt(&line);
        self.wants_password = self.secret && line.to_lowercase().contains("password");
        let front = Front { shell: s.front().shell && !self.raw_screen(), ..s.front() };
        self.line.read(&s.before_cursor(), front);
    }

    /// A program is drawing the screen its own way: all of it, or with its own cursor.
    fn raw_screen(&self) -> bool {
        self.frame.alt_screen || self.frame.cursor.is_none() && self.frame.scrolled == 0
    }
}

/// The add/edit form.
#[derive(Default)]
pub struct Form {
    /// The saved host being edited, or none for a new one.
    pub editing: Option<String>,
    pub name: TextEdit,
    pub address: TextEdit,
    pub port: TextEdit,
    pub identity: TextEdit,
    pub jump: TextEdit,
    pub password: TextEdit,
    /// There's one saved already.
    pub has_password: bool,
    /// Only the password is asked for, for this host.
    pub password_for: Option<Host>,
    pub error: Option<(&'static str, String)>,
    pub confirm_delete: bool,
}

/// The list for getting to a session or a host by name.
#[derive(Default)]
pub struct Switcher {
    pub query: TextEdit,
    pub picked: usize,
    seen: String,
}

/// Somewhere the switcher goes.
#[derive(Clone, PartialEq, Debug)]
pub enum Place {
    Session(u32),
    Host(Host),
    Local,
    /// An address typed in full.
    Address(String),
}

/// What can be in front instead of a session.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Page {
    Ports,
    Resources,
}

/// A program about to be ended, once that's confirmed.
pub struct Ending {
    pub port: Port,
    /// The other ports it has open, which go with it.
    pub others: Vec<u16>,
    /// When it was asked to end.
    pub asked: Option<Instant>,
    /// It was asked a while ago, and is still there.
    pub stuck: bool,
    pub error: Option<String>,
}

/// What the pages show, kept only while one is open.
#[derive(Default)]
pub struct Monitor {
    watch: Option<Watch>,
    pub ports: Option<Vec<Port>>,
    /// The last minute, the latest at the back.
    pub usage: VecDeque<Usage>,
    pub error: Option<String>,
    /// Which chart is pointed at, and how far along it.
    pub at: Option<(&'static str, f32)>,
}

/// Readings a chart is wide.
pub const MINUTE: usize = 60;

pub struct App {
    pub saved: Vec<Host>,
    pub config: Vec<Host>,
    /// Saved hosts couldn't be read: say so, and don't write over them.
    pub load_error: Option<String>,
    pub filter: TextEdit,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub form: Option<Form>,
    pub switcher: Option<Switcher>,
    /// Counts changes of session, to order them by last use.
    turns: u64,
    in_front: Option<u32>,
    pub page: Option<Page>,
    pub monitor: Monitor,
    pub port_filter: TextEdit,
    pub ending: Option<Ending>,
    /// Processes are listed by memory, not CPU.
    pub by_memory: bool,
    pub toast: Option<(String, Instant)>,
    pub theme: Theme,
    /// The side panel shows only tiles.
    pub rail: bool,
    /// Which hosts have a saved password, and whose it is. See [`hosts::Settings`].
    passwords: BTreeMap<String, String>,
    /// The colours the terminals were last drawn in.
    drawn_light: bool,
    /// Ticks the theme in the menus.
    pub on_theme: Option<Box<dyn Fn(Theme)>>,
    pub font: f32,
    /// A cell's width at the current size, measured from the real font.
    pub advance: f32,
    pub area: (f32, f32),
    pub tray: Option<Tray>,
    tray_menu: Vec<TrayItem>,
    notes: (Sender<Note>, Receiver<Note>),
    pub wake: Waker,
    /// Which session's terminal last had focus given to it.
    focused: Option<u32>,
}

pub const PAD: f32 = 12.0;
/// Long enough that a program printing without end isn't chased.
const RECHECK: Duration = Duration::from_millis(400);
const TOAST: Duration = Duration::from_secs(4);
/// How long a program has to end by itself before forcing it is offered.
const PATIENCE: Duration = Duration::from_secs(3);

pub fn init() -> App {
    #[cfg(unix)]
    session::sweep_sockets();
    let (saved, load_error) = match hosts::load_saved() {
        Ok(h) => (h, None),
        Err(e) => (Vec::new(), Some(e)),
    };
    let settings = hosts::load_settings();
    App {
        saved,
        config: hosts::load_config(),
        load_error,
        filter: TextEdit::new(""),
        tabs: Vec::new(),
        active: 0,
        form: None,
        switcher: None,
        turns: 0,
        in_front: None,
        page: None,
        monitor: Monitor::default(),
        port_filter: TextEdit::new(""),
        ending: None,
        by_memory: false,
        toast: None,
        theme: settings.theme,
        rail: settings.rail,
        passwords: settings.passwords,
        drawn_light: theme::is_light(),
        on_theme: None,
        font: 13.0,
        advance: 0.0,
        area: (0.0, 0.0),
        tray: None,
        tray_menu: Vec::new(),
        notes: channel(),
        wake: std::sync::Arc::new(|| {}),
        focused: None,
    }
}

impl App {
    pub fn cell(&self) -> (f32, f32) {
        let w = if self.advance > 0.0 { self.advance } else { self.font * 0.61 };
        (w, theme::mono(self.font).line_height)
    }

    fn size(&self) -> Size {
        let cell = self.cell();
        if self.area.0 < 1.0 {
            return Size { cols: 80, rows: 24, cell };
        }
        Size { cols: ((self.area.0 / cell.0) as u16).max(2), rows: ((self.area.1 / cell.1) as u16).max(1), cell }
    }

    pub fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }
    pub fn tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }

    pub fn hosts(&self) -> impl Iterator<Item = &Host> {
        self.saved.iter().chain(&self.config)
    }

    pub fn say(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), Instant::now() + TOAST));
    }

    /// Opens a session in a new tab; `None` is a shell on this Mac.
    pub fn connect(&mut self, host: Option<Host>) {
        let tab = self.new_tab(host);
        self.switcher = None;
        self.close_page();
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        self.filter.clear();
    }

    fn new_tab(&self, host: Option<Host>) -> Tab {
        let id = session::next_id();
        let local = host.is_none();
        let session = Session::open(id, host.as_ref(), host.as_ref().and_then(|h| self.passwords.get(&h.id)).map(String::as_str), self.size(), self.notes.0.clone(), self.wake.clone());
        let mut values = HashMap::new();
        values.insert(Gen::Host, self.hosts().map(|h| h.name.clone()).collect());
        Tab {
            id,
            host,
            title: String::new(),
            session,
            ended: None,
            connected: false,
            cwd: String::new(),
            line: Line::default(),
            facts: Facts { values, dialect: if cfg!(windows) && local { Dialect::PowerShell } else { Dialect::Posix }, ..Facts::default() },
            asked: None,
            stale: false,
            outputs: 0,
            asked_at: 0,
            recheck: None,
            ran: false,
            asker: None,
            suggestions: Vec::new(),
            ghost: None,
            picked: None,
            seen: String::new(),
            hidden: false,
            secret: false,
            wants_password: false,
            frame: Frame::default(),
            painter: Painter::default(),
            wheel: 0.0,
            unread: false,
            used: 0,
        }
    }

    pub fn reconnect(&mut self) {
        let Some(host) = self.tab().map(|t| t.host.clone()) else { return };
        self.tabs[self.active] = self.new_tab(host);
    }

    pub fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.tabs.remove(i);
        if self.active > i || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
    }

    pub fn select_tab(&mut self, i: usize) {
        if i < self.tabs.len() {
            self.close_page();
            self.active = i;
        }
    }

    /// Closes what's in front: a dialog before the session behind it.
    pub fn close_front(&mut self, tx: &mut Tx) {
        if self.form.take().is_some() || self.ending.take().is_some() || self.switcher.take().is_some() {
            return;
        }
        if self.page.is_some() {
            return self.close_page();
        }
        if self.tabs.is_empty() { tx.close_window() } else { self.close_tab(self.active) }
    }

    pub fn open_page(&mut self, page: Page, tx: &mut Tx) {
        if self.form.is_some() || self.ending.is_some() || self.page == Some(page) {
            return;
        }
        self.switcher = None;
        let wake = self.wake.clone();
        let watch = match page {
            Page::Ports => Watch::ports(wake),
            Page::Resources => Watch::usage(wake),
        };
        self.page = Some(page);
        self.monitor = Monitor { watch: Some(watch), ..Monitor::default() };
        self.port_filter.clear();
        if page == Page::Ports {
            tx.focus("port-filter", false);
        }
    }

    pub fn close_page(&mut self) {
        self.page = None;
        self.ending = None;
        self.monitor = Monitor::default();
        self.focused = None;
    }

    /// Asks whether to end the program on a port.
    pub fn ask_to_end(&mut self, port: &Port, tx: &mut Tx) {
        let mut others: Vec<u16> = self.monitor.ports.iter().flatten().filter(|p| p.pid == port.pid && p.port != port.port).map(|p| p.port).collect();
        others.sort();
        others.dedup();
        self.ending = Some(Ending { port: port.clone(), others, asked: None, stuck: false, error: None });
        // So that Return, pressed without looking, ends nothing.
        tx.focus("end-cancel", false);
    }

    pub fn end_it(&mut self) {
        let Some(e) = &mut self.ending else { return };
        if e.asked.is_some() && !e.stuck {
            return;
        }
        match system::end(&e.port, e.stuck) {
            Ok(()) => (e.asked, e.stuck, e.error) = (Some(Instant::now()), false, None),
            Err(why) => e.error = Some(why),
        }
    }

    /// Takes in a new list of ports, and sees whether what was asked to end has.
    fn new_ports(&mut self, ports: Vec<Port>) {
        if let Some(e) = &mut self.ending {
            let p = &e.port;
            if ports.iter().any(|x| x.is(p)) {
                e.stuck |= e.asked.is_some_and(|at| at.elapsed() > PATIENCE);
            } else {
                let said = match ports.iter().find(|x| (x.tcp, x.port) == (p.tcp, p.port)) {
                    // Whatever keeps it running has started it again.
                    Some(x) => format!("{} ended, but port {} was taken again by {} ({})", p.name, p.port, x.name, x.pid),
                    None => format!("{} ended. Port {} is free", p.name, p.port),
                };
                self.ending = None;
                self.say(said);
            }
        }
        self.monitor.ports = Some(ports);
    }

    fn read_monitor(&mut self) -> bool {
        let Some(new) = self.monitor.watch.as_ref().and_then(Watch::take) else { return false };
        self.monitor.error = None;
        match new {
            Sample::Ports(Ok(p)) => self.new_ports(p),
            Sample::Usage(Ok(u)) => {
                self.monitor.usage.push_back(*u);
                if self.monitor.usage.len() > MINUTE {
                    self.monitor.usage.pop_front();
                }
            }
            Sample::Ports(Err(e)) | Sample::Usage(Err(e)) => self.monitor.error = Some(e),
        }
        true
    }

    /// Return in the search field: the host called that, the first match, or the text itself as
    /// an address.
    pub fn connect_filter(&mut self) {
        if self.filter.text.trim().is_empty() {
            return;
        }
        let q = &self.filter.text;
        let found = self.hosts().find(|h| h.is_called(q)).or_else(|| self.hosts().find(|h| h.matches(q))).cloned();
        match found {
            Some(h) => self.connect(Some(h)),
            None => match hosts::validate("", &self.filter.text, "", "", "") {
                Ok(h) => self.connect(Some(h)),
                Err((_, e)) => self.say(e),
            },
        }
    }

    /// Opens the switcher, or moves along it if it's open.
    pub fn switch(&mut self, back: bool, tx: &mut Tx) {
        if self.switcher.is_some() {
            return self.move_pick(if back { -1 } else { 1 }, tx);
        }
        // The first is where the user is, so start on the one before that.
        let picked = self.tabs.len().min(1);
        self.switcher = Some(Switcher { picked, ..Switcher::default() });
        tx.focus("switch-query", false);
    }

    pub fn move_pick(&mut self, by: isize, tx: &mut Tx) {
        let n = self.places().len() as isize;
        if let Some(w) = self.switcher.as_mut().filter(|_| n > 0) {
            w.picked = (w.picked as isize + by).rem_euclid(n) as usize;
            tx.scroll_into_view(format!("place-{}", w.picked));
        }
    }

    /// What the switcher lists: sessions by last use, then hosts, then a local shell.
    pub fn places(&self) -> Vec<Place> {
        let Some(w) = &self.switcher else { return Vec::new() };
        let q = w.query.text.trim().to_lowercase();
        let mut tabs: Vec<&Tab> = self.tabs.iter().filter(|t| t.name().to_lowercase().contains(&q) || t.host.as_ref().is_some_and(|h| h.matches(&q))).collect();
        tabs.sort_by_key(|t| std::cmp::Reverse(t.used));
        let mut out: Vec<Place> = tabs.iter().map(|t| Place::Session(t.id)).collect();
        out.extend(self.hosts().filter(|h| h.matches(&q)).cloned().map(Place::Host));
        if "new local shell".contains(&q) {
            out.push(Place::Local);
        }
        // `10.0.0.1` is somewhere to go even when there's a `10.0.0.12`.
        let full = q.contains(['@', '.', ':']) && !self.hosts().any(|h| h.is_called(&q));
        if (out.is_empty() || full) && hosts::validate("", &q, "", "", "").is_ok() {
            out.push(Place::Address(w.query.text.trim().to_owned()));
        }
        out
    }

    pub fn go(&mut self, i: usize) {
        let Some(place) = self.places().get(i).cloned() else { return };
        self.switcher = None;
        match place {
            Place::Session(id) => {
                if let Some(i) = self.tabs.iter().position(|t| t.id == id) {
                    self.select_tab(i);
                }
            }
            Place::Host(h) => self.connect(Some(h)),
            Place::Local => self.connect(None),
            Place::Address(a) => match hosts::validate("", &a, "", "", "") {
                Ok(h) => self.connect(Some(h)),
                Err((_, e)) => self.say(e),
            },
        }
    }

    pub fn open_form(&mut self, host: Option<&Host>, tx: &mut Tx) {
        let mut f = Form { password: TextEdit::new("").secure(), ..Form::default() };
        if let Some(h) = host {
            f.editing = (!h.from_config).then(|| h.id.clone());
            f.has_password = f.editing.is_some() && self.has_password(h);
            f.name = TextEdit::new(h.name.as_str());
            f.address = TextEdit::new(if h.user.is_empty() { h.hostname.clone() } else { format!("{}@{}", h.user, h.hostname) });
            f.port = TextEdit::new(h.port.map(|p| p.to_string()).unwrap_or_default());
            f.identity = TextEdit::new(h.identity.as_str());
            f.jump = TextEdit::new(h.jump.as_str());
        }
        self.switcher = None;
        self.form = Some(f);
        tx.focus("form-address", false);
    }

    /// Asks for a host's password, to save it.
    pub fn open_password(&mut self, host: &Host, tx: &mut Tx) {
        self.switcher = None;
        self.form = Some(Form { password: TextEdit::new("").secure(), has_password: self.has_password(host), password_for: Some(host.clone()), ..Form::default() });
        tx.focus("form-password", false);
    }

    pub fn has_password(&self, h: &Host) -> bool {
        vault::AVAILABLE && self.passwords.contains_key(&h.id)
    }

    fn save_password(&mut self, h: &Host, password: &str) -> Result<(), String> {
        let account = session::account(h)?;
        vault::set(&account, password)?;
        if self.passwords.get(&h.id).is_some_and(|a| *a != account) {
            self.forget_password(&h.id)?;
        }
        self.passwords.insert(h.id.clone(), account);
        self.save_settings();
        Ok(())
    }

    pub fn forget_password(&mut self, id: &str) -> Result<(), String> {
        let Some(account) = self.passwords.get(id).cloned() else { return Ok(()) };
        // Two entries for one host share it.
        if !self.passwords.iter().any(|(i, a)| i != id && *a == account) {
            vault::delete(&account)?;
        }
        self.passwords.remove(id);
        self.save_settings();
        Ok(())
    }

    /// Puts a host's password on the clipboard, unseen: clipboard histories are told to skip it,
    /// and it's taken off again if it's still there after a while.
    pub fn copy_password(&mut self, h: &Host, tx: &mut Tx) {
        const FOR: Duration = Duration::from_secs(45);
        // Back to the terminal, to paste it.
        self.focused = None;
        let Some(account) = self.passwords.get(&h.id) else { return };
        match vault::get(account) {
            Ok(p) => {
                tx.copy_secret(p, FOR);
                self.say(format!("Password copied. It leaves the clipboard in {} seconds", FOR.as_secs()));
            }
            Err(e) => self.say(e),
        }
    }

    pub fn submit_form(&mut self, connect: bool) {
        let Some(f) = &mut self.form else { return };
        let password = f.password.text.to_string();
        if let Some(h) = f.password_for.clone() {
            let done = if password.is_empty() { Err("Type the password to save".into()) } else { self.save_password(&h, &password) };
            match (done, &mut self.form) {
                (Ok(()), _) => {
                    self.form = None;
                    self.say(format!("Password for {} saved in the Keychain", h.name));
                }
                (Err(e), Some(f)) => f.error = Some(("password", e)),
                _ => {}
            }
            return;
        }
        let mut host = match hosts::validate(&f.name.text, &f.address.text, &f.port.text, &f.identity.text, &f.jump.text) {
            Ok(h) => h,
            Err(e) => return f.error = Some(e),
        };
        let mut next = self.saved.clone();
        match f.editing.as_ref().and_then(|id| next.iter().position(|h| h.id == *id)) {
            Some(i) => {
                host.id = next[i].id.clone();
                next[i] = host.clone();
            }
            None => {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
                host.id = format!("h{now:x}");
                next.push(host.clone());
            }
        }
        // One for another address isn't this host's any more.
        let kept = if password.is_empty() {
            match self.passwords.get(&host.id) {
                Some(a) if session::account(&host).as_ref() != Ok(a) => self.forget_password(&host.id),
                _ => Ok(()),
            }
        } else {
            self.save_password(&host, &password)
        };
        if let Err(e) = kept {
            if let Some(f) = &mut self.form {
                f.error = Some(("password", e));
            }
            return;
        }
        if let Err(e) = self.store(next) {
            if let Some(f) = &mut self.form {
                f.error = Some(("save", e));
            }
            return;
        }
        self.form = None;
        if connect {
            self.connect(Some(host));
        }
    }

    pub fn delete_editing(&mut self) {
        let Some(f) = &mut self.form else { return };
        if !std::mem::replace(&mut f.confirm_delete, true) {
            return;
        }
        let id = f.editing.clone();
        if let Some(Err(e)) = id.as_ref().map(|id| self.forget_password(id)) {
            return self.say(e);
        }
        let next = self.saved.iter().filter(|h| Some(&h.id) != id.as_ref()).cloned().collect();
        match self.store(next) {
            Ok(()) => self.form = None,
            Err(e) => self.say(e),
        }
    }

    fn store(&mut self, next: Vec<Host>) -> Result<(), String> {
        if let Some(e) = &self.load_error {
            return Err(format!("{e}. Fix or move that file first, so nothing in it is lost."));
        }
        hosts::save(&next)?;
        self.saved = next;
        Ok(())
    }

    pub fn sync_theme(&self) {
        if let Some(f) = &self.on_theme {
            f(self.theme);
        }
    }

    pub fn set_theme(&mut self, theme: Theme, tx: &mut Tx) {
        self.theme = theme;
        self.sync_theme();
        // The button took focus; give it back to whatever is being typed into.
        self.focused = None;
        tx.set_color_scheme(theme.scheme());
        self.save_settings();
    }

    fn save_settings(&mut self) {
        if let Err(e) = hosts::save_settings(&hosts::Settings { theme: self.theme, rail: self.rail, passwords: self.passwords.clone() }) {
            self.say(e);
        }
    }

    /// Narrows the side panel to tiles, or widens it again.
    pub fn toggle_rail(&mut self) {
        self.rail = !self.rail;
        // What was being searched for would go on hiding hosts, out of sight.
        self.filter.clear();
        self.focused = None;
        self.save_settings();
    }

    /// Which tile colour each host has, by id. It follows from the host, so it stays put as others
    /// come and go, except that no two share one while there are enough.
    pub fn tiles(&self) -> HashMap<&str, usize> {
        const N: usize = theme::TILES.len();
        let mut used = [0; N];
        let mut out = HashMap::new();
        // New hosts are added last here, so they take what's left.
        for h in self.config.iter().chain(&self.saved).filter(|h| !h.is_git()) {
            let own = h.id.bytes().fold(0x811c_9dc5_u32, |a, b| (a ^ u32::from(b)).wrapping_mul(0x0100_0193)) as usize % N;
            let least = used.iter().min().copied().unwrap_or(0);
            let at = (0..N).map(|i| (own + i) % N).find(|i| used[*i] == least).unwrap_or(own);
            used[at] += 1;
            out.insert(h.id.as_str(), at);
        }
        out
    }

    /// The session to go to for a host: the last used of those that are open.
    pub fn session_on(&self, host: &str) -> Option<usize> {
        let on = |t: &Tab| t.live() && t.connected && t.host.as_ref().is_some_and(|h| h.id == host);
        self.tabs.iter().enumerate().filter(|(_, t)| on(t)).max_by_key(|(_, t)| t.used).map(|(i, _)| i)
    }

    pub fn zoom(&mut self, by: f32) {
        self.font = if by == 0.0 { 13.0 } else { (self.font + by).clamp(9.0, 24.0) };
        self.advance = 0.0;
        self.fit();
    }

    /// Gives every session the size the window has room for.
    pub fn fit(&mut self) {
        let (size, font, cell) = (self.size(), self.font, self.cell());
        for t in &mut self.tabs {
            if let Ok(s) = &mut t.session {
                s.resize(size);
            }
            t.redraw(font, cell);
        }
    }

    pub fn clear_screen(&mut self) {
        let (font, cell) = (self.font, self.cell());
        // Not one that's out of sight.
        let seen = self.page.is_none();
        if let Some(t) = self.tab_mut().filter(|t| seen && t.live()) {
            if let Ok(s) = &t.session {
                s.term.lock().grid_mut().clear_history();
                // Not into a password.
                if !t.secret {
                    s.write("\x0c");
                }
            }
            t.redraw(font, cell);
        }
    }

    fn copy_selection(&mut self, tx: &mut Tx) -> bool {
        let text = self.tab().and_then(|t| t.session.as_ref().ok()).and_then(|s| s.term.lock().selection_to_string()).filter(|s| !s.is_empty());
        text.map(|s| tx.copy(s)).is_some()
    }

    /// Copies what's selected in the terminal. False means the key is still to be handled: off a
    /// Mac, Ctrl+C with nothing selected interrupts, so copying also clears the selection.
    fn copy_or_not(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let copied = self.copy_selection(tx);
        if copied && !MAC {
            let (font, cell) = (self.font, self.cell());
            if let Some(t) = self.tab_mut() {
                if let Ok(s) = &t.session {
                    s.term.lock().selection = None;
                }
                t.redraw(font, cell);
            }
        }
        copied || MAC || ev.mods.shift
    }

    fn scroll(&mut self, by: Scroll) {
        let (font, cell) = (self.font, self.cell());
        if let Some(t) = self.tab_mut() {
            if let Ok(s) = &t.session {
                s.term.lock().scroll_display(by);
            }
            t.redraw(font, cell);
        }
    }
}

/// Runs before each frame: takes what background threads sent.
pub fn poll(s: &mut App, _: f64, tx: &mut Tx) -> bool {
    let mut changed = s.read_monitor();
    let (font, cell) = (s.font, s.cell());
    while let Ok(n) = s.notes.1.try_recv() {
        changed = true;
        match n {
            Note::Screen => {}
            Note::Title(id, t) => {
                if let Some(tab) = s.tabs.iter_mut().find(|t| t.id == id) {
                    match tab.session.as_ref().ok().and_then(|s| s.folder_from(&t)) {
                        Some(folder) => tab.cwd = folder,
                        None => tab.title = t,
                    }
                }
            }
            Note::Exited(id, code) => {
                if let Some(tab) = s.tabs.iter_mut().find(|t| t.id == id) {
                    tab.ended = Some(code);
                    tab.asker = None;
                }
                // `exit` means done; a failure stays, to be read.
                if code == Some(0) && let Some(i) = s.tabs.iter().position(|t| t.id == id) {
                    s.close_tab(i);
                }
            }
            Note::Clipboard(t) => tx.copy(t),
            Note::Answer(id, a) => {
                if let Some(tab) = s.tabs.iter_mut().find(|t| t.id == id) {
                    tab.answer(a);
                }
            }
        }
    }
    // The view picks the colours, since only it knows what macOS is set to; terminals follow.
    if s.drawn_light != theme::is_light() {
        s.drawn_light = theme::is_light();
        s.fit();
        changed = true;
    }
    if let Some(w) = s.switcher.as_mut().filter(|w| w.query.text != w.seen) {
        w.seen.clone_from(&w.query.text);
        w.picked = 0;
        changed = true;
    }
    // Sessions can end while it's open.
    let last = s.places().len().saturating_sub(1);
    if let Some(w) = s.switcher.as_mut().filter(|w| w.picked > last) {
        w.picked = last;
        changed = true;
    }
    if let Some(t) = s.tab_mut() {
        t.unread = false;
    }
    let front = s.tab().map(|t| t.id);
    if front != s.in_front {
        s.in_front = front;
        s.turns += 1;
        let turn = s.turns;
        if let Some(t) = s.tab_mut() {
            t.used = turn;
        }
    }
    let active = s.active;
    for (i, t) in s.tabs.iter_mut().enumerate() {
        let Ok(session) = &t.session else { continue };
        if session.proxy.dirty.load(Ordering::Acquire) {
            let prompt = t.line.prompt().map(str::to_owned);
            t.redraw(font, cell);
            t.unread |= i != active;
            // The echo of typing isn't a sign that anything has happened.
            if t.ran || !t.line.known() || prompt.as_deref() != t.line.prompt() {
                t.outputs += 1;
                t.stale = true;
                t.recheck.get_or_insert(Instant::now() + RECHECK);
            }
            changed = true;
        }
        if i == active && t.line.text() != t.seen {
            t.suggest();
            changed = true;
        }
        // Only while there's a line to complete, or once after a command, for the folder shown.
        if let Some(at) = t.recheck {
            let left = at.saturating_duration_since(Instant::now());
            if i != active || t.raw() || (t.line.text().is_empty() && !t.ran) {
                t.recheck = None;
            } else if left.is_zero() {
                t.recheck = None;
                t.ran = false;
                if t.line.text().is_empty() {
                    t.ask_for(Need::Dir(String::new()));
                } else {
                    t.ask();
                }
            } else {
                tx.wake_after(left);
            }
        }
        let Ok(session) = &t.session else { continue };
        if !t.connected && t.ended.is_none() {
            if session.ready() {
                t.connected = true;
                let (id, notes, wake) = (t.id, s.notes.0.clone(), s.wake.clone());
                let asker = probe::start(session.target.clone(), move |a| {
                    notes.send(Note::Answer(id, a)).ok();
                    wake();
                });
                asker.send(Ask::Hello).ok();
                t.asker = Some(asker);
                changed = true;
            } else {
                tx.wake_after(Duration::from_millis(250));
            }
        }
    }
    if let Some((_, until)) = &s.toast {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            s.toast = None;
            changed = true;
        } else {
            tx.wake_after(left);
        }
    }
    if s.form.is_none() && s.switcher.is_none() && s.page.is_none() {
        let want = s.tab().map(|t| t.id);
        if want != s.focused {
            s.focused = want;
            if want.is_some() {
                tx.focus("terminal", false);
            }
            changed = true;
        }
    } else {
        s.focused = None;
    }
    sync_tray(s);
    changed
}

/// The menu bar item's menu: open sessions, then hosts to connect to.
fn sync_tray(s: &mut App) {
    let Some(tray) = &s.tray else { return };
    let menu = tray_menu(s);
    if menu != s.tray_menu {
        tray.set_menu(menu.clone());
        s.tray_menu = menu;
    }
}

pub fn tray_menu(s: &App) -> Vec<TrayItem> {
    let mut m = vec![TrayItem::action("open", "Open Sheldock"), TrayItem::Separator];
    for t in &s.tabs {
        let state = if t.live() { "" } else { " (disconnected)" };
        m.push(TrayItem::action(format!("tab:{}", t.id), format!("{}{state}", t.name())));
    }
    if !s.tabs.is_empty() {
        m.push(TrayItem::Separator);
    }
    let hosts: Vec<TrayItem> = s.hosts().map(|h| TrayItem::action(format!("host:{}", h.id), h.name.clone())).collect();
    if !hosts.is_empty() {
        m.push(TrayItem::Submenu { label: "Connect To".into(), enabled: true, items: hosts });
    }
    m.push(TrayItem::action("shell", "New Local Shell"));
    m.push(TrayItem::action("add", "Add Host…"));
    m.push(TrayItem::Separator);
    m.push(TrayItem::action("quit", "Quit Sheldock"));
    m
}

pub fn tray_pick(s: &mut App, id: &str, tx: &mut Tx) {
    if let Some(id) = id.strip_prefix("tab:") {
        if let Some(i) = s.tabs.iter().position(|t| t.id.to_string() == id) {
            s.select_tab(i);
        }
    } else if let Some(id) = id.strip_prefix("host:") {
        let found = s.hosts().find(|h| h.id == id).cloned();
        if let Some(h) = found {
            s.connect(Some(h));
        }
    } else if id == "shell" {
        s.connect(None);
    } else if id == "add" && s.form.is_none() {
        s.open_form(None, tx);
    }
}

/// Shortcuts that work wherever focus is.
pub fn on_shortcut(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.form.is_some() || s.ending.is_some() {
        return false;
    }
    if ev.key == Key::Tab && ev.mods.ctrl {
        s.switch(ev.mods.shift, tx);
        return true;
    }
    let Some(c) = keys::app_command(ev, MAC) else { return false };
    if c == 'p' {
        s.switch(false, tx);
        return true;
    }
    // In the switcher, the rest belong to its search field.
    if s.switcher.is_some() {
        return false;
    }
    match c {
        't' => s.connect(None),
        'n' => s.open_form(None, tx),
        'w' => s.close_front(tx),
        'b' => s.toggle_rail(),
        'k' => s.clear_screen(),
        '=' | '+' => s.zoom(1.0),
        '-' => s.zoom(-1.0),
        '0' => s.zoom(0.0),
        '[' | '{' if ev.mods.shift && !s.tabs.is_empty() => s.select_tab((s.active + s.tabs.len() - 1) % s.tabs.len()),
        ']' | '}' if ev.mods.shift && !s.tabs.is_empty() => s.select_tab((s.active + 1) % s.tabs.len()),
        '1'..='9' => s.select_tab(c as usize - '1' as usize),
        _ => return false,
    }
    true
}

/// Keys in the switcher, before its search field has them.
pub fn switcher_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match ev.key {
        Key::Down => s.move_pick(1, tx),
        Key::Up => s.move_pick(-1, tx),
        Key::Tab => s.move_pick(if ev.mods.shift { -1 } else { 1 }, tx),
        Key::Enter => {
            let i = s.switcher.as_ref().map_or(0, |w| w.picked);
            s.go(i);
        }
        _ => return false,
    }
    true
}

/// Keys that work the suggestions. The shell has all the others, and these too when there's
/// nothing to suggest.
fn completion_key(t: &mut Tab, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let m = ev.mods;
    let (open, count) = (t.list_open(), t.suggestions.len());
    let plain = !m.shift && !m.alt && !m.ctrl && !m.cmd;
    match &ev.key {
        Key::Tab if open && m.shift && !m.ctrl => pick(t, t.picked.map_or(count - 1, |p| (p + count - 1) % count), tx),
        Key::Tab if open && plain => t.accept(t.picked.unwrap_or(0)),
        Key::Down if open && plain => pick(t, t.picked.map_or(0, |p| (p + 1) % count), tx),
        Key::Up if open && plain && t.picked == Some(0) => t.picked = None,
        Key::Up if open && plain && t.picked.is_some() => pick(t, t.picked.unwrap_or(1) - 1, tx),
        Key::Enter if open && plain && t.picked.is_some() => t.accept(t.picked.unwrap_or(0)),
        Key::Escape if open && plain => t.hidden = true,
        Key::Right | Key::End if plain && t.ghost().is_some() => accept_ghost(t, false),
        Key::Text(c) if m.ctrl && !m.alt && matches!(c.as_str(), "f" | "F" | "\x06") && t.ghost().is_some() => accept_ghost(t, false),
        // Option-Right takes one word of it.
        Key::Right if m.alt && !m.shift && !m.ctrl && t.ghost().is_some() => accept_ghost(t, true),
        _ => return false,
    }
    true
}

fn accept_ghost(t: &mut Tab, word: bool) {
    let g = t.ghost.clone().unwrap_or_default();
    let lead = g.len() - g.trim_start().len();
    let n = if word { g[lead..].find(' ').map_or(g.len(), |i| lead + i) } else { g.len() };
    let line = format!("{}{}", t.line.text(), &g[..n]);
    t.change(&line);
    t.hidden = true;
}

fn pick(t: &mut Tab, i: usize, tx: &mut Tx) {
    t.picked = Some(i);
    tx.scroll_into_view(format!("suggestion-{i}"));
}

pub fn accept(s: &mut App, i: usize, tx: &mut Tx) {
    if let Some(t) = s.tab_mut() {
        t.accept(i);
    }
    tx.focus("terminal", false);
}

pub fn paste(t: &mut Tab, text: &str, tx: &mut Tx) {
    let Ok(p) = &t.session else { return };
    p.term.lock().scroll_display(Scroll::Bottom);
    p.paste(text);
    if !t.raw() {
        t.line.insert(text);
        t.hidden = false;
    }
    tx.focus("terminal", false);
}

/// Keys in the terminal.
pub fn terminal_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.is_command('c') && s.copy_or_not(ev, tx) {
        return true;
    }
    if ev.is_command('v') {
        let id = s.tab().map(|t| t.id);
        tx.read_clipboard(move |s: &mut App, c, tx| {
            if let Some(t) = s.tabs.iter_mut().find(|t| Some(t.id) == id) {
                paste(t, c.text(), tx);
            }
        });
        return true;
    }
    let ev = &keys::for_terminal(ev, MAC);
    let Some(t) = s.tab_mut() else { return false };
    if !t.live() {
        if ev.key == Key::Enter {
            s.reconnect();
            return true;
        }
        return false;
    }
    if !t.raw() && t.line.at_shell() {
        match ev.key {
            Key::PageUp => {
                s.scroll(Scroll::PageUp);
                return true;
            }
            Key::PageDown => {
                s.scroll(Scroll::PageDown);
                return true;
            }
            _ if completion_key(t, ev, tx) => return true,
            _ => {}
        }
    }
    let Ok(p) = &t.session else { return false };
    let Some(bytes) = keys::mac_editing(ev, MAC).map(|b| vec![b]).or_else(|| screen::encode(ev, p.mode())) else { return false };
    p.term.lock().scroll_display(Scroll::Bottom);
    p.write(bytes.clone());
    t.follow(&ev.key, &bytes);
    true
}

pub fn wheel(s: &mut App, e: WheelEvent, _: &mut Tx) -> bool {
    let cell = s.cell();
    let Some(t) = s.tab_mut() else { return false };
    t.wheel += e.dy;
    let lines = (t.wheel / cell.1).trunc();
    t.wheel -= lines * cell.1;
    let lines = lines as i32;
    let Ok(p) = &t.session else { return false };
    if lines == 0 {
        return true;
    }
    let mode = p.mode();
    let n = lines.unsigned_abs() as usize;
    if mode.intersects(TermMode::MOUSE_MODE) && !e.mods.shift {
        let (col, row) = ((e.x / cell.0).max(0.0) as usize, (e.y / cell.1).max(0.0) as usize);
        p.write(screen::mouse(if lines > 0 { 64 } else { 65 }, col, row, true, mode).repeat(n));
    } else if mode.contains(TermMode::ALT_SCREEN) {
        // `less` and `man` don't take the mouse; arrows scroll them.
        let app = mode.contains(TermMode::APP_CURSOR);
        let key = match (lines > 0, app) {
            (true, true) => "\x1bOA",
            (true, false) => "\x1b[A",
            (false, true) => "\x1bOB",
            (false, false) => "\x1b[B",
        };
        p.write(key.repeat(n));
    } else {
        s.scroll(Scroll::Delta(lines));
    }
    true
}

/// Presses and drags on the terminal: a selection, or the mouse for a program that wants it.
pub fn drag(s: &mut App, d: &mut Drag, tx: &mut Tx) {
    let (font, cell) = (s.font, s.cell());
    let Some(t) = s.tab_mut() else { return };
    let scrolled = t.frame.scrolled;
    let Ok(p) = &t.session else { return };
    let (point, side) = screen::cell_at(d.x, d.y, cell, p.size.cols, p.size.rows, scrolled);
    let mode = p.mode();
    if mode.intersects(TermMode::MOUSE_MODE) && !d.press_mods.shift {
        let row = (point.line.0 + scrolled as i32).max(0) as usize;
        match d.phase {
            Phase::Down => p.write(screen::mouse(0, point.column.0, row, true, mode)),
            Phase::Up => p.write(screen::mouse(0, point.column.0, row, false, mode)),
            Phase::Move if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) => p.write(screen::mouse(32, point.column.0, row, true, mode)),
            Phase::Move => {}
        }
        return;
    }
    {
        let mut term = p.term.lock();
        match d.phase {
            Phase::Down => {
                let kind = match d.clicks {
                    0 | 1 => SelectionType::Simple,
                    2 => SelectionType::Semantic,
                    _ => SelectionType::Lines,
                };
                let mut sel = Selection::new(kind, Point::new(point.line, point.column), side);
                if d.clicks > 1 {
                    sel.include_all();
                }
                term.selection = Some(sel);
            }
            Phase::Move => {
                if let Some(sel) = &mut term.selection {
                    sel.update(point, side);
                }
            }
            Phase::Up => {
                if term.selection.as_ref().is_some_and(Selection::is_empty) {
                    term.selection = None;
                }
            }
        }
    }
    let plain_click = d.phase == Phase::Up && p.term.lock().selection.is_none();
    t.redraw(font, cell);
    if plain_click {
        tx.focus("terminal", false);
    }
}

/// What else can be done with a host.
pub fn host_menu(s: &App, h: &Host) -> PopupMenu {
    let open = s.session_on(&h.id).is_some();
    let mut m = PopupMenu::new();
    if open {
        m = m.item(PopupItem::new("go", "Go to Session"));
    }
    m = m.item(PopupItem::new("connect", if open { "Open Another Session" } else { "Connect" })).item(PopupItem::new("copy", "Copy Address")).separator();
    if s.has_password(h) {
        m = m.item(PopupItem::new("copy-password", "Copy Password")).item(PopupItem::new("password", "Change Password…")).item(PopupItem::new("forget", "Forget Password")).separator();
    } else if vault::AVAILABLE && !h.is_git() {
        m = m.item(PopupItem::new("password", "Save Password…")).separator();
    }
    if h.from_config { m.item(PopupItem::new("edit", "Save an Editable Copy…")).item(PopupItem::new("config", "Edit ~/.ssh/config")) } else { m.item(PopupItem::new("edit", "Edit…")) }
}

pub fn open_host_menu(s: &App, h: &Host, at: impl Into<PopupAnchor>, tx: &mut Tx) {
    let h = h.clone();
    tx.popup_menu(host_menu(s, &h), at, move |s: &mut App, picked, tx| {
        // The button took focus.
        s.focused = None;
        match picked {
            Some("go") => {
                if let Some(i) = s.session_on(&h.id) {
                    s.select_tab(i);
                }
            }
            Some("connect") => s.connect(Some(h)),
            Some("copy") => {
                tx.copy(h.address());
                s.say("Address copied");
            }
            Some("copy-password") => s.copy_password(&h, tx),
            Some("password") => s.open_password(&h, tx),
            Some("forget") => {
                let done = s.forget_password(&h.id);
                s.say(done.err().unwrap_or_else(|| format!("Password for {} deleted", h.name)));
            }
            Some("edit") => s.open_form(Some(&h), tx),
            Some("config") => edit_config(s, tx),
            _ => {}
        }
    });
}

pub fn edit_config(_: &mut App, tx: &mut Tx) {
    // A plain editor, not the default app: a file with no extension may have none.
    let path = hosts::config_path();
    let (editor, args): (_, &[&str]) = if cfg!(windows) { ("notepad.exe", &[]) } else { ("/usr/bin/open", &["-t"]) };
    if std::process::Command::new(editor).args(args).arg(&path).spawn().is_err() {
        tx.reveal_path(&path).ok();
    }
}

pub fn reload_config(s: &mut App) {
    s.config = hosts::load_config();
}
