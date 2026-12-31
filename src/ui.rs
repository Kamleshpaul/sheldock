//! Drawing.

use std::collections::HashMap;

use rune::{Align, Color, Cursor, Cx, El, Icon, KeyEvent, Shadow, Side, TextEdit, Tx, col, el, grid, icon, row, spacer, text, text_input};

use crate::app::{self, App, Form, PAD, Page, Place, Switcher, Tab};
use crate::complete::Kind;
use crate::hosts::Host;
use crate::keys;
use crate::pages;
use crate::theme::{self as c, SMALL, TITLE, Theme, UI, UI_MED};
use crate::vault;

macro_rules! icons {
    ($($name:ident = $body:literal;)*) => { $( pub static $name: Icon = Icon { name: stringify!($name), view: 16.0, body: $body }; )* };
}
icons! {
    PLUS = r#"<path d="M8 3.5V12.5M3.5 8H12.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#;
    PORT = r#"<circle cx="8" cy="8" r="2" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M5 11.2A4.4 4.4 0 0 1 5 4.8M11 4.8A4.4 4.4 0 0 1 11 11.2" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" fill="none"/>"#;
    GAUGE = r#"<path d="M3 12.5V9.5M6.33 12.5V5.5M9.67 12.5V7.8M13 12.5V3.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>"#;
    CLOSE = r#"<path d="M4.5 4.5L11.5 11.5M11.5 4.5L4.5 11.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#;
    SEARCH = r#"<circle cx="7" cy="7" r="3.75" stroke="currentColor" stroke-width="1.3" fill="none"/><path d="M10 10L12.75 12.75" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#;
    PROMPT = r#"<path d="M3.5 4.5L7 8L3.5 11.5M8.5 11.5H12.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    COPY = r#"<rect x="5.5" y="5.5" width="7" height="7" rx="1.5" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M10.5 3.5H5C4.2 3.5 3.5 4.2 3.5 5V10.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" fill="none"/>"#;
    MORE = r#"<path d="M4 8H4.01M8 8H8.01M12 8H12.01" stroke="currentColor" stroke-width="1.9" stroke-linecap="round"/>"#;
    PANEL = r#"<rect x="2.5" y="3.2" width="11" height="9.6" rx="1.8" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M6.4 3.4V12.6" stroke="currentColor" stroke-width="1.2"/>"#;
    LOCK = r#"<rect x="4" y="7" width="8" height="6" rx="1.3" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M5.8 7V5.4C5.8 4.1 6.8 3.2 8 3.2S10.2 4.1 10.2 5.4V7" stroke="currentColor" stroke-width="1.2" fill="none"/>"#;
    CLOCK = r#"<circle cx="8" cy="8" r="4.7" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M8 5.5V8L9.8 9.2" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    FOLDER = r#"<path d="M2.8 4.6C2.8 4 3.2 3.6 3.8 3.6H6.2L7.6 5.2H12.2C12.8 5.2 13.2 5.6 13.2 6.2V11.4C13.2 12 12.8 12.4 12.2 12.4H3.8C3.2 12.4 2.8 12 2.8 11.4Z" stroke="currentColor" stroke-width="1.2" fill="none"/>"#;
    FILE = r#"<path d="M4.3 2.8H8.8L11.7 5.7V13.2H4.3Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="none"/>"#;
    SUN = r#"<circle cx="8" cy="8" r="2.6" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M8 2.2V3.4M8 12.6V13.8M2.2 8H3.4M12.6 8H13.8M3.9 3.9L4.75 4.75M11.25 11.25L12.1 12.1M12.1 3.9L11.25 4.75M4.75 11.25L3.9 12.1" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>"#;
    MOON = r#"<path d="M12.9 9.6A5.3 5.3 0 1 1 6.4 3.1A4.3 4.3 0 0 0 12.9 9.6Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="none"/>"#;
    SERVER = r#"<rect x="2.8" y="3" width="10.4" height="4.4" rx="1.3" stroke="currentColor" stroke-width="1.2" fill="none"/><rect x="2.8" y="8.6" width="10.4" height="4.4" rx="1.3" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M5.3 5.2H5.4M5.3 10.8H5.4M8 5.2H10.7M8 10.8H10.7" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#;
    LINK = r#"<path d="M6.8 9.2L9.2 6.8M7.4 5L8.7 3.7A2.55 2.55 0 0 1 12.3 7.3L11 8.6M8.6 11L7.3 12.3A2.55 2.55 0 0 1 3.7 8.7L5 7.4" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" fill="none"/>"#;
    REFRESH = r#"<path d="M12.6 8A4.6 4.6 0 1 1 11 4.5M11.3 2.4V4.8H8.9" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    TRASH = r#"<path d="M3.5 4.7H12.5M6.3 4.7V3.2H9.7V4.7M4.6 4.7L5.1 12.8H10.9L11.4 4.7M7 7V10.6M9 7V10.6" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    FLAG = r#"<path d="M4 8H12" stroke="currentColor" stroke-width="1.3" stroke-linecap="round"/>"#;
    VALUE = r#"<circle cx="8" cy="8" r="2.4" stroke="currentColor" stroke-width="1.2" fill="none"/>"#;
}

pub fn icon_button(key: impl Into<String>, i: &'static Icon, name: &str) -> El {
    row().key(key.into()).role("button").label(name).help(name).focusable(true).size(24.0, 24.0).radius(6.0).center().hover(c::ACTIVE()).child(icon(i, 16.0).color(c::MUTED()))
}

pub fn button(key: &str, glyph: Option<&'static Icon>, label: &str, primary: bool) -> El {
    let (bg, fg, over) = if primary { (c::ACCENT(), c::ON_ACCENT(), c::ACCENT().mix(Color::WHITE, 0.15)) } else { (c::ACTIVE(), c::TEXT(), c::ACTIVE().mix(c::TEXT(), 0.08)) };
    row().key(key.to_owned()).role("button").label(label).focusable(true).h(30.0).px(14.0).radius(7.0).gap(6.0).center().fill(bg).hover(over).children(glyph.map(|g| icon(g, 16.0).color(fg))).child(text(label.to_owned()).font(UI_MED).color(fg))
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    if c::set_light(s.theme.is_light(cx.system_dark())) {
        // Terminals are drawn ahead of the view, so have them drawn again.
        (s.wake)();
    }
    let main = col().grow(1.0).h_full().min_w(0.0).fill(c::TERM_BG()).child(tabs(s)).child(match (s.page, s.tab()) {
        (Some(Page::Ports), _) => pages::ports(s),
        (Some(Page::Resources), _) => pages::resources(s),
        (None, Some(t)) => session(s, t),
        (None, None) => welcome(s),
    });
    let mut root = row().key("root").w_full().h_full().fill(c::SIDEBAR()).child(sidebar(s)).child(main);
    if let Some(t) = s.tab().filter(|t| s.page.is_none() && t.list_open()) {
        root = root.child(suggestions(s, t));
    }
    if let Some((m, _)) = &s.toast {
        root = root.child(
            row().key("toast-place").pin(Some(52.0), Some(0.0), None, Some(0.0)).justify_center().child(
                row().key("toast").role("status").px(14.0).h(34.0).radius(8.0).center().fill(c::RAISED()).border(1.0, c::LINE()).box_shadow(shadow()).child(text(m.clone()).font(UI).color(c::TEXT())),
            ),
        );
    }
    if let Some(f) = &s.form {
        root = root.child(form(f));
    }
    if let Some(e) = &s.ending {
        root = root.child(pages::ending(e));
    }
    if let Some(w) = &s.switcher {
        root = root.child(switcher(s, w));
    }
    root
}

pub fn shadow() -> Shadow {
    Shadow { x: 0.0, y: 8.0, blur: 28.0, spread: 0.0, color: Color::BLACK.alpha(if c::is_light() { 0.16 } else { 0.45 }), inset: false }
}

// ── Sidebar ─────────────────────────────────────────────────────────────────────────────────

/// The window's own buttons sit over the rail, so it's as wide as they need.
const RAIL: f32 = 76.0;

fn sidebar(s: &App) -> El {
    let hosts: Vec<&Host> = s.hosts().filter(|h| h.matches(&s.filter.text)).collect();
    let (git, servers): (Vec<&Host>, Vec<&Host>) = hosts.into_iter().partition(|h| h.is_git());
    let tiles = s.tiles();
    let side = col().key("sidebar").h_full().fill(c::SIDEBAR()).border_sides([0.0, 1.0, 0.0, 0.0], c::LINE());
    if s.rail { rail(s, side.w(RAIL), &servers, &git, &tiles) } else { panel(s, side.w(248.0), &servers, &git, &tiles) }
}

type Tiles<'a> = HashMap<&'a str, usize>;

fn panel(s: &App, side: El, servers: &[&Host], git: &[&Host], tiles: &Tiles) -> El {
    let q = &s.filter.text;
    let search = row().key("filter-box").mx(10.0).h(30.0).px(8.0).gap(6.0).radius(7.0).fill(c::FIELD()).border(1.0, c::LINE()).focus_within_ring(1.5, 0.0, c::ACCENT()).items_center().child(icon(&SEARCH, 16.0).color(c::FAINT())).child(
        text_input(&s.filter, UI)
            .key("filter")
            .label("Find a host, or type an address")
            .single_line()
            .grow(1.0)
            .color(c::TEXT())
            .placeholder("Find or user@host", c::FAINT())
            .on_edit(|s: &mut App| &mut s.filter)
            .on_submit(|s: &mut App, _: &mut Tx| s.connect_filter()),
    );
    let mut list = col().key("hosts").w_full().grow(1.0).min_h(0.0).px(8.0).pb(8.0).gap(1.0).scroll(Default::default());
    list = list.child(section("Servers").child(add_button()));
    if let Some(e) = &s.load_error {
        list = list.child(text(e.clone()).font(SMALL).color(c::BAD()).wrap().px(8.0));
    } else if s.hosts().next().is_none() {
        list = list.child(text("Hosts you add appear here.").font(SMALL).color(c::FAINT()).wrap().px(8.0));
    }
    for h in servers {
        list = list.child(host_row(s, h, tiles));
    }
    if !git.is_empty() {
        list = list.child(el().h(8.0)).child(section("Git"));
        for h in git {
            list = list.child(host_row(s, h, tiles));
        }
    }
    if servers.is_empty() && git.is_empty() && !q.trim().is_empty() {
        list = list.child(
            row().key("connect-typed").role("button").focusable(true).label(format!("Connect to {q}")).w_full().px(8.0).py(7.0).radius(7.0).hover(c::HOVER()).child(text(format!("Connect to {}", q.trim())).font(UI).color(c::ACCENT()).truncate()).on_press(|s: &mut App| s.connect_filter()),
        );
    }
    let local = row().key("local-shell").role("button").label("New local shell").focusable(true).w_full().h(34.0).px(10.0).gap(10.0).radius(7.0).items_center().hover(c::HOVER())
        .child(icon(&PROMPT, 16.0).color(c::MUTED())).child(text("New local shell").font(UI).color(c::TEXT())).child(spacer()).child(text(keys::label('T')).font(SMALL).color(c::FAINT()))
        .on_press(|s: &mut App| s.connect(None));
    side.child(row().key("drag").w_full().h(44.0).pr(10.0).gap(2.0).items_center().window_drag().child(spacer()).child(theme_button()).child(rail_button("Collapse side panel")))
        .child(search).child(el().h(8.0)).child(list)
        .child(col().w_full().padding(8.0).gap(1.0).border_sides([1.0, 0.0, 0.0, 0.0], c::LINE()).children(PAGES.map(|p| page_row(s, p))).child(local))
}

const PAGES: [(Page, &str, &Icon, &str); 2] = [(Page::Ports, "ports", &PORT, "Ports"), (Page::Resources, "resources", &GAUGE, "Resources")];

fn page_row(s: &App, (page, key, glyph, name): (Page, &str, &'static Icon, &str)) -> El {
    let on = s.page == Some(page);
    row().key(key.to_owned()).role("button").label(name.to_owned()).a11y_selected(on).focusable(true).w_full().h(34.0).px(10.0).gap(10.0).radius(7.0).items_center().fill(if on { c::ACTIVE() } else { Color::TRANSPARENT }).hover(if on { c::ACTIVE() } else { c::HOVER() })
        .child(icon(glyph, 16.0).color(c::MUTED())).child(text(name.to_owned()).font(UI).color(c::TEXT()))
        .on_press(move |s: &mut App, tx: &mut Tx| s.open_page(page, tx))
}

/// The side panel at its narrowest: a tile for each host, named when pointed at.
fn rail(s: &App, side: El, servers: &[&Host], git: &[&Host], tiles: &Tiles) -> El {
    let line = || el().w(28.0).h(1.0).my(6.0).fill(c::LINE());
    let mut list = col().key("hosts").w_full().grow(1.0).min_h(0.0).pb(8.0).gap(2.0).items_center().scroll(Default::default());
    if let Some(e) = &s.load_error {
        list = list.child(
            row().key("load-error").role("button").label(e.clone()).help(e.clone()).help_side(Side::Right).focusable(true).size(36.0, 36.0).my(4.0).radius(9.0).center().border(1.5, c::BAD()).child(text("!").font(TITLE).color(c::BAD())).on_press(|s: &mut App| s.toggle_rail()),
        );
    }
    for h in servers {
        list = list.child(rail_tile(s, h, tiles));
    }
    if !git.is_empty() {
        if !servers.is_empty() {
            list = list.child(line());
        }
        for h in git {
            list = list.child(rail_tile(s, h, tiles));
        }
    }
    let list = list.child(el().h(4.0)).child(add_button().help_side(Side::Right));
    side.items_center().child(el().key("drag").w_full().h(44.0).window_drag())
        .child(rail_button("Expand side panel").help_side(Side::Right)).child(el().h(4.0))
        .child(icon_button("rail-search", &SEARCH, &format!("Go to a session or host ({})", keys::label('P'))).help_side(Side::Right).on_press(|s: &mut App, tx: &mut Tx| s.switch(false, tx)))
        .child(line()).child(list).child(line())
        .children(PAGES.map(|(page, key, glyph, name)| icon_button(key, glyph, name).help_side(Side::Right).mb(4.0).fill(if s.page == Some(page) { c::ACTIVE() } else { Color::TRANSPARENT }).on_press(move |s: &mut App, tx: &mut Tx| s.open_page(page, tx))))
        .child(theme_button().help_side(Side::Right)).child(el().h(4.0))
        .child(icon_button("local-shell", &PROMPT, &format!("New local shell ({})", keys::label('T'))).help_side(Side::Right).on_press(|s: &mut App| s.connect(None)))
        .child(el().h(12.0))
}

/// Switches to the other of light and dark. Following macOS is in the View menu.
fn theme_button() -> El {
    let (i, label, to) = if c::is_light() { (&MOON, "Use dark theme", Theme::Dark) } else { (&SUN, "Use light theme", Theme::Light) };
    icon_button("theme", i, label).on_press(move |s: &mut App, tx: &mut Tx| s.set_theme(to, tx))
}

fn rail_button(label: &str) -> El {
    icon_button("rail", &PANEL, &format!("{label} ({})", keys::label('B'))).on_press(|s: &mut App| s.toggle_rail())
}

fn add_button() -> El {
    icon_button("add-host", &PLUS, &format!("Add host ({})", keys::label('N'))).on_press(|s: &mut App, tx: &mut Tx| s.open_form(None, tx))
}

fn section(title: &str) -> El {
    row().w_full().h(28.0).pl(8.0).pr(4.0).items_center().child(text(title.to_owned()).font(SMALL).color(c::FAINT())).child(spacer())
}

/// A host's initials on its colour, with a green dot while there's a session on it.
fn tile(s: &App, h: &Host, tiles: &Tiles, size: f32) -> El {
    let fill = tiles.get(h.id.as_str()).map_or(c::GIT_TILE, |i| c::TILES[*i]);
    let mut t = row().size(size, size).radius(size * 0.25).center().fill(Color::srgb(fill)).child(text(h.initials()).font(UI_MED).color(Color::WHITE));
    if s.session_on(&h.id).is_some() {
        t = t.child(el().pin(None, None, Some(-4.0), Some(-4.0)).size(12.0, 12.0).radius(6.0).fill(c::OK()).border(2.0, c::SIDEBAR()));
    }
    t
}

fn in_front(s: &App, h: &Host) -> bool {
    s.tab().filter(|_| s.page.is_none()).and_then(|t| t.host.as_ref()).is_some_and(|x| x.id == h.id)
}

fn host_row(s: &App, h: &Host, tiles: &Tiles) -> El {
    let on = in_front(s, h);
    let address = h.address();
    let mut names = col().grow(1.0).min_w(0.0).child(text(h.name.clone()).font(UI_MED).color(c::TEXT()).truncate());
    if address != h.name {
        names = names.child(text(address).font(SMALL).color(c::MUTED()).truncate());
    }
    let (open, more, right) = (h.clone(), h.clone(), h.clone());
    let key = format!("more-{}", h.id);
    let at = key.clone();
    row().key(format!("host-{}", h.id)).role("button").label(format!("Connect to {}", h.name)).focusable(true).hover_group().w_full().min_h(46.0).pl(8.0).pr(6.0).gap(10.0).radius(8.0).items_center()
        .fill(if on { c::ACTIVE() } else { Color::TRANSPARENT }).hover(if on { c::ACTIVE() } else { c::HOVER() })
        .child(tile(s, h, tiles, 30.0))
        .child(names)
        .child(icon_button(key, &MORE, &format!("More for {}", h.name)).group_opacity(if on { 1.0 } else { 0.0 }, 1.0).on_press(move |s: &mut App, tx: &mut Tx| app::open_host_menu(s, &more, at.as_str(), tx)))
        .on_press(move |s: &mut App| s.connect(Some(open.clone())))
        .on_secondary_press(move |s: &mut App, p, tx| app::open_host_menu(s, &right, p, tx))
}

fn rail_tile(s: &App, h: &Host, tiles: &Tiles) -> El {
    let address = h.address();
    let about = if address == h.name { address } else { format!("{}\n{address}", h.name) };
    let (open, right) = (h.clone(), h.clone());
    row().key(format!("host-{}", h.id)).role("button").label(format!("Connect to {}", h.name)).help(about).help_side(Side::Right).focusable(true).size(46.0, 46.0).radius(12.0).center()
        .border(2.0, if in_front(s, h) { c::ACCENT() } else { Color::TRANSPARENT }).hover(c::HOVER())
        .child(tile(s, h, tiles, 34.0))
        .on_press(move |s: &mut App| s.connect(Some(open.clone())))
        .on_secondary_press(move |s: &mut App, p, tx| app::open_host_menu(s, &right, p, tx))
}

// ── Tabs ────────────────────────────────────────────────────────────────────────────────────

fn tabs(s: &App) -> El {
    let mut bar = row().key("tabs").role("tablist").label("Sessions").w_full().h(44.0).px(8.0).gap(4.0).items_center().window_drag().border_sides([0.0, 0.0, 1.0, 0.0], c::LINE());
    for (i, t) in s.tabs.iter().enumerate() {
        let on = i == s.active && s.page.is_none();
        let dot = if !t.live() { c::BAD() } else if !t.connected { c::ACCENT() } else { c::OK() };
        bar = bar.child(
            row().key(format!("tab-{}", t.id)).role("tab").label(t.name()).a11y_selected(on).focusable(true).h(30.0).min_w(64.0).max_w(200.0).shrink().pl(10.0).pr(4.0).gap(8.0).radius(7.0).items_center()
                .fill(if on { c::ACTIVE() } else { Color::TRANSPARENT }).hover(if on { c::ACTIVE() } else { c::HOVER() })
                .child(icon(if t.host.is_some() { &SERVER } else { &PROMPT }, 16.0).color(dot))
                .child(text(t.name()).font(if t.unread { UI_MED } else { UI }).color(if on || t.unread { c::TEXT() } else { c::MUTED() }).truncate())
                .child(icon_button(format!("close-{}", t.id), &CLOSE, &format!("Close ({})", keys::label('W'))).on_press(move |s: &mut App| s.close_tab(i)))
                .on_press(move |s: &mut App| s.select_tab(i)),
        );
    }
    bar
}

// ── Session ─────────────────────────────────────────────────────────────────────────────────

fn welcome(s: &App) -> El {
    let hint = if s.saved.is_empty() && s.config.is_empty() { "Add your first host, or open a shell on this computer." } else { "Pick a host on the left, or open a shell on this computer." };
    col().key("welcome").w_full().grow(1.0).center().gap(8.0).child(text("No open sessions").font(TITLE).color(c::TEXT())).child(text(hint).font(UI).color(c::MUTED())).child(
        row().pt(12.0).gap(8.0).child(button("welcome-add", Some(&PLUS), "Add host", true).on_press(|s: &mut App, tx: &mut Tx| s.open_form(None, tx))).child(button("welcome-shell", Some(&PROMPT), "Open local shell", false).on_press(|s: &mut App| s.connect(None))),
    )
}

fn session(s: &App, t: &Tab) -> El {
    let cell = s.cell();
    let style = c::mono(s.font);
    let mut screen = el().key("terminal").role("group").label("Terminal").focusable(true).no_focus_ring().w_full().grow(1.0).min_h(0.0).clip_soft(0.0).cursor(Cursor::Text)
        .on_layout_tx(|s: &mut App, r: [f32; 4], _: &mut Tx| {
            if (r[2], r[3]) != s.area {
                s.area = (r[2], r[3]);
                s.fit();
            }
        })
        .on_key(|s: &mut App, ev: &KeyEvent, tx: &mut Tx| app::terminal_key(s, ev, tx))
        .on_wheel(app::wheel)
        .on_drag(app::drag)
        // Fifty characters, unseen, to learn the font's real advance.
        .child(text("0".repeat(50)).key(format!("ruler-{}", s.font)).font(style).opacity(0.0).absolute(0.0, 0.0).on_layout_tx(|s: &mut App, r: [f32; 4], _: &mut Tx| {
            let w = r[2] / 50.0;
            if w > 1.0 && (w - s.advance).abs() > 0.001 {
                s.advance = w;
                s.fit();
            }
        }));
    if let Ok(p) = &t.session {
        let mut g = grid(p.size.cols, cell.0, cell.1, t.frame.rows.clone()).key("cells").font(style).color(c::TERM_FG()).absolute(0.0, 0.0);
        if let Some((x, y)) = t.frame.cursor {
            g = g.grid_caret(x, y).grid_caret_color(c::ACCENT().alpha(if t.live() { 0.65 } else { 0.25 }));
        }
        screen = screen.child(g);
        if !t.connected && t.live() && !t.secret && t.frame.rows.iter().all(|r| r.text().trim().is_empty()) {
            screen = screen.child(text("Connecting…").key("connecting").font(style).color(c::FAINT()).absolute(0.0, 0.0));
        }
        if let Some((x, y)) = t.frame.cursor {
            let (x, top) = (x as usize, y as f32 * cell.1);
            // Some shells list completions of their own below the line. One list is enough.
            if t.list_open() {
                screen = screen.child(el().key("cover").w_full().h(p.size.rows as f32 * cell.1).fill(c::TERM_BG()).absolute(0.0, top + cell.1));
            }
            // The font is monospaced, so the grey text starts exactly where typing would put it.
            if let Some(ghost) = t.ghost() {
                let ahead = columns(&t.line.ahead);
                let mut room = t.line.room.saturating_sub(ahead);
                let fits: String = ghost.chars().take_while(|ch| { let w = columns(ch.encode_utf8(&mut [0; 4])); let ok = w <= room; room = room.saturating_sub(w); ok }).collect();
                screen = screen.child(text(fits).key("ghost").font(style).color(c::FAINT()).absolute((x + ahead) as f32 * cell.0, top));
            }
            // Under the start of the command, so the list stays put as it's typed.
            let from = x.saturating_sub(columns(t.line.text()).saturating_sub(columns(&t.line.ahead)));
            screen = screen.child(el().key("command").w(cell.0).h(cell.1).absolute(from as f32 * cell.0, top));
        }
    }
    let mut out = col().key(format!("session-{}", t.id)).w_full().grow(1.0).min_h(0.0).child(col().w_full().grow(1.0).min_h(0.0).px(PAD).pt(PAD).pb(6.0).child(screen));
    if t.frame.scrolled > 0 {
        out = out.child(row().w_full().justify_center().child(
            row().key("to-bottom").role("button").focusable(true).label("Jump to the latest output").h(26.0).px(12.0).mb(4.0).radius(13.0).center().fill(c::ACTIVE()).hover(c::HOVER()).child(text(format!("{} lines up. Jump to latest", t.frame.scrolled)).font(SMALL).color(c::TEXT()))
                .on_press(|s: &mut App| {
                    if let Some(Ok(p)) = s.tab().map(|t| &t.session) {
                        p.term.lock().scroll_display(alacritty_terminal::grid::Scroll::Bottom);
                    }
                    s.fit();
                }),
        ));
    }
    out.child(footer(s, t))
}

fn notice(i: &'static Icon, ink: Color, message: String, action: Option<El>) -> El {
    let mut r = row().key("notice").role("status").w_full().min_h(46.0).px(14.0).py(8.0).gap(10.0).items_center().fill(c::RAISED()).border_sides([1.0, 0.0, 0.0, 0.0], c::LINE()).child(icon(i, 16.0).color(ink)).child(text(message).font(UI).color(c::TEXT()).wrap().grow(1.0).min_w(0.0));
    if let Some(a) = action {
        r = r.child(a);
    }
    r
}

fn footer(s: &App, t: &Tab) -> El {
    let reconnect = || Some(button("reconnect", Some(&REFRESH), "Reconnect", true).on_press(|s: &mut App| s.reconnect()));
    if let Err(e) = &t.session {
        return notice(&CLOSE, c::BAD(), e.clone(), reconnect());
    }
    if let Some(code) = t.ended {
        let why = match (&t.host, code) {
            (Some(h), Some(255)) => format!("Lost or couldn't make the connection to {}. ssh's reason is above.", h.name),
            (_, Some(n)) => format!("The session ended with exit code {n}."),
            (_, None) => "The session was stopped.".into(),
        };
        return notice(&CLOSE, c::BAD(), why, reconnect());
    }
    if t.wants_password && let Some(h) = t.host.clone().filter(|h| s.has_password(h)) {
        let copy = button("copy-password", Some(&COPY), "Copy password", false).on_press(move |s: &mut App, tx: &mut Tx| s.copy_password(&h, tx));
        return notice(&LOCK, c::ACCENT(), format!("Answer in the terminal above. The saved password can be copied, then pasted with {}.", keys::label('V')), Some(copy));
    }
    if t.secret {
        return notice(&LOCK, c::ACCENT(), "Answer in the terminal above. It goes straight to the host and isn't saved.".into(), None);
    }
    el().h(0.0)
}

/// Columns a line takes in the terminal's font, wide characters counting twice.
fn columns(s: &str) -> usize {
    s.chars().map(|ch| if matches!(ch as u32, 0x1100..=0x115f | 0x2e80..=0xa4cf | 0xac00..=0xd7a3 | 0xf900..=0xfaff | 0xfe30..=0xfe6f | 0xff00..=0xff60 | 0x1f300..=0x1faff) { 2 } else { 1 }).sum()
}

fn short_path(p: &str) -> String {
    let home = crate::hosts::home().to_string_lossy().into_owned();
    // `/Users/ann` is no part of `/Users/anna`.
    match p.strip_prefix(&home).filter(|r| r.is_empty() || r.starts_with(['/', '\\'])) {
        Some(r) => format!("~{r}"),
        None => p.to_owned(),
    }
}

fn suggestions(s: &App, t: &Tab) -> El {
    const ROW: f32 = 28.0;
    let style = c::mono(12.5);
    let shown = t.suggestions.len().min(8) as f32;
    let mut list = col().key("suggestion-list").w_full().h(shown * ROW).scroll(Default::default());
    for (i, x) in t.suggestions.iter().enumerate() {
        let on = t.picked == Some(i);
        let (glyph, ink) = match x.kind {
            Kind::History => (&CLOCK, c::MUTED()),
            Kind::Command | Kind::Sub => (&PROMPT, c::ACCENT()),
            Kind::Flag => (&FLAG, c::MUTED()),
            Kind::Dir => (&FOLDER, c::ansi(4)),
            Kind::File => (&FILE, c::MUTED()),
            Kind::Value => (&VALUE, c::OK()),
        };
        list = list.child(
            row().key(format!("suggestion-{i}")).role("option").label(format!("{}, {}", x.label, x.detail)).a11y_selected(on).w_full().h(ROW).px(8.0).gap(8.0).radius(6.0).items_center().fill(if on { c::ACTIVE() } else { Color::TRANSPARENT }).hover(c::HOVER())
                .child(icon(glyph, 16.0).color(ink))
                .child(text(x.label.clone()).font(style).color(c::TEXT()).truncate().grow(1.0).min_w(0.0))
                .child(text(x.detail.clone()).font(SMALL).color(c::FAINT()).truncate().max_w(200.0))
                .on_press(move |s: &mut App, tx: &mut Tx| app::accept(s, i, tx)),
        );
    }
    let hint = |k: &str, w: &str| row().gap(5.0).child(text(k.to_owned()).font(SMALL).color(c::MUTED())).child(text(w.to_owned()).font(SMALL).color(c::FAINT()));
    let mut hints = row().w_full().h(26.0).px(8.0).gap(14.0).items_center().child(hint("Tab", "complete")).child(hint("↑↓", "choose"));
    if t.ghost().is_some() {
        hints = hints.child(hint("→", "take grey text"));
    }
    hints = hints.child(hint("esc", "hide"));
    let _ = s;
    col().key("suggestions").role("listbox").label("Suggestions").w(480.0).padding(5.0).radius(10.0).fill(c::RAISED()).border(1.0, c::ACTIVE()).box_shadow(shadow()).anchored("command", Side::Bottom, Align::Start, 6.0).child(list).child(hints)
}

// ── Switcher ────────────────────────────────────────────────────────────────────────────────

fn switcher(s: &App, w: &Switcher) -> El {
    const ROW: f32 = 40.0;
    let places = s.places();
    let mut list = col().key("places").role("listbox").label("Sessions and hosts").w_full().h(places.len().clamp(1, 8) as f32 * ROW).scroll(Default::default());
    if places.is_empty() {
        list = list.child(row().h(ROW).px(10.0).items_center().child(text("Nothing by that name").font(UI).color(c::MUTED())));
    }
    for (i, p) in places.iter().enumerate() {
        let on = i == w.picked;
        let (glyph, ink, name, about, what) = match p {
            Place::Session(id) => {
                let Some(t) = s.tabs.iter().find(|t| t.id == *id) else { continue };
                let ink = if !t.live() { c::BAD() } else if !t.connected { c::ACCENT() } else { c::OK() };
                let about = if t.host.is_none() { short_path(&t.cwd) } else { t.host.as_ref().map(Host::address).unwrap_or_default() };
                (if t.host.is_some() { &SERVER } else { &PROMPT }, ink, t.name(), about, "Open")
            }
            Place::Host(h) => (&SERVER, c::FAINT(), h.name.clone(), h.address(), "Connect"),
            Place::Local => (&PROMPT, c::FAINT(), "New local shell".to_owned(), String::new(), "Start"),
            Place::Address(a) => (&LINK, c::ACCENT(), a.clone(), String::new(), "Connect"),
        };
        let about = if about == name { String::new() } else { about };
        list = list.child(
            row().key(format!("place-{i}")).role("option").label(format!("{what} {name} {about}")).a11y_selected(on).w_full().h(ROW).px(10.0).gap(10.0).radius(7.0).items_center().fill(if on { c::ACTIVE() } else { Color::TRANSPARENT }).hover(if on { c::ACTIVE() } else { c::HOVER() })
                .child(icon(glyph, 16.0).color(ink))
                .child(text(name).font(UI_MED).color(c::TEXT()).truncate().max_w(220.0))
                .child(text(about).font(SMALL).color(c::MUTED()).truncate().grow(1.0).min_w(0.0))
                .child(text(what).font(SMALL).color(if on { c::MUTED() } else { c::FAINT() }))
                .on_press(move |s: &mut App| s.go(i)),
        );
    }
    let search = row().w_full().h(36.0).px(10.0).gap(8.0).items_center().child(icon(&SEARCH, 16.0).color(c::FAINT())).child(
        text_input(&w.query, UI).key("switch-query").label("Go to a session or host").single_line().spellcheck(false).grow(1.0).color(c::TEXT()).placeholder("Go to a session or host", c::FAINT())
            .on_edit_opt(|s: &mut App| s.switcher.as_mut().map(|w| &mut w.query)),
    );
    let body = col().key("switcher").role("dialog").label("Go to").modal(true, |s: &mut App| s.switcher = None).w(520.0).padding(6.0).gap(6.0).radius(12.0).fill(c::RAISED()).border(1.0, c::ACTIVE()).box_shadow(shadow())
        .on_key_preview(app::switcher_key)
        .child(search)
        .child(el().w_full().h(1.0).fill(c::LINE()))
        .child(list);
    el().key("switcher-scrim").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(Color::BLACK.alpha(if c::is_light() { 0.12 } else { 0.3 })).child(col().w_full().pt(96.0).items_center().child(body))
}

// ── Host form ───────────────────────────────────────────────────────────────────────────────

type Access = fn(&mut Form) -> &mut TextEdit;

fn form(f: &Form) -> El {
    let field = |id: &'static str, label: &'static str, hint: &'static str, edit: &TextEdit, get: Access| {
        let error = f.error.as_ref().filter(|e| e.0 == id).map(|e| e.1.clone());
        let ring = if error.is_some() { c::BAD() } else { c::LINE() };
        let mut out = col().key(format!("field-{id}")).w_full().gap(5.0).child(text(label).font(UI_MED).color(c::TEXT())).child(
            row().h(32.0).w_full().px(9.0).radius(7.0).fill(c::FIELD()).border(1.0, ring).focus_within_ring(1.5, 0.0, c::ACCENT()).items_center().child(
                {
                    let input = text_input(edit, UI).key(format!("form-{id}")).label(label).single_line().spellcheck(false).grow(1.0).color(c::TEXT()).placeholder(hint, c::FAINT())
                        .on_edit_opt(move |s: &mut App| s.form.as_mut().map(get))
                        .on_submit(|s: &mut App, _: &mut Tx| s.submit_form(true));
                    if id == "password" { input.secure() } else { input }
                },
            ),
        );
        if let Some(e) = error {
            out = out.child(text(e).role("alert").font(SMALL).color(c::BAD()).wrap());
        }
        out
    };
    let hint = if f.has_password { "Saved. Type a new one to replace it" } else { "Optional. Kept in the Mac's Keychain" };
    let password = || field("password", "Password", if f.password_for.is_some() && !f.has_password { "Kept in the Mac's Keychain" } else { hint }, &f.password, |f| &mut f.password);
    let scrim = |body: El| el().key("scrim").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(Color::BLACK.alpha(if c::is_light() { 0.25 } else { 0.5 })).center().child(body);
    if let Some(h) = &f.password_for {
        let title = format!("Password for {}", h.name);
        let actions = row().w_full().pt(6.0).gap(8.0).child(spacer())
            .child(button("form-cancel", None, "Cancel", false).on_press(|s: &mut App| s.form = None))
            .child(button("form-save", None, "Save password", true).on_press(|s: &mut App| s.submit_form(false)));
        return scrim(
            col().key("form").role("dialog").label(title.clone()).modal(true, |s: &mut App| s.form = None).w(400.0).padding(22.0).gap(14.0).radius(12.0).fill(c::RAISED()).border(1.0, c::ACTIVE()).box_shadow(shadow())
                .child(text(title).font(TITLE).color(c::TEXT()).truncate())
                .child(text(format!("Used to log in to {}, and only there.", h.address())).font(UI).color(c::MUTED()).wrap())
                .child(password()).child(actions),
        );
    }
    let mut actions = row().w_full().pt(6.0).gap(8.0).items_center();
    if f.editing.is_some() {
        let label = if f.confirm_delete { "Really delete?" } else { "Delete" };
        actions = actions.child(row().key("form-delete").role("button").focusable(true).label(label).h(30.0).px(10.0).radius(7.0).gap(6.0).center().hover(c::HOVER()).child(icon(&TRASH, 16.0).color(c::BAD())).child(text(label).font(UI_MED).color(c::BAD())).on_press(|s: &mut App| s.delete_editing()));
    }
    actions = actions.child(spacer())
        .child(button("form-cancel", None, "Cancel", false).on_press(|s: &mut App| s.form = None))
        .child(button("form-save", None, "Save", false).on_press(|s: &mut App| s.submit_form(false)))
        .child(button("form-connect", Some(&LINK), "Save and connect", true).on_press(|s: &mut App| s.submit_form(true)));
    let mut body = col().key("form").role("dialog").label(if f.editing.is_some() { "Edit host" } else { "Add host" }).modal(true, |s: &mut App| s.form = None).w(440.0).padding(20.0).gap(12.0).radius(12.0).fill(c::RAISED()).border(1.0, c::ACTIVE()).box_shadow(shadow())
        .child(text(if f.editing.is_some() { "Edit host" } else { "Add host" }).font(TITLE).color(c::TEXT()))
        .child(
            row().w_full().gap(10.0)
                .child(el().grow(1.0).min_w(0.0).child(field("address", "Address", "deploy@203.0.113.7", &f.address, |f| &mut f.address)))
                .child(el().w(84.0).child(field("port", "Port", "22", &f.port, |f| &mut f.port))),
        );
    if vault::AVAILABLE {
        body = body.child(password());
    }
    body = body
        .child(field("name", "Name", "Optional", &f.name, |f| &mut f.name))
        .child(field("identity", "Key file", "Optional. ssh tries your usual keys", &f.identity, |f| &mut f.identity))
        .child(field("jump", "Jump host", "Optional, like admin@bastion", &f.jump, |f| &mut f.jump));
    if let Some((_, e)) = f.error.as_ref().filter(|e| e.0 == "save") {
        body = body.child(text(e.clone()).role("alert").font(SMALL).color(c::BAD()).wrap());
    }
    scrim(body.child(actions))
}
