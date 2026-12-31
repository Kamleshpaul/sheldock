//! Pages about this computer: its ports, and what's being used.

use rune::{Color, El, LineCap, Shape, Tx, canvas, col, el, icon, row, spacer, text, text_input};

use crate::app::{App, Ending, MINUTE};
use crate::keys;
use crate::system::{Port, Usage};
use crate::theme::{self as c, SMALL, TITLE, UI, UI_MED};
use crate::ui::{CLOSE, LOCK, SEARCH, button, icon_button, shadow};

fn page(key: &str, title: &str, about: String, tools: Option<El>, body: El) -> El {
    let names = col().grow(1.0).min_w(0.0).child(text(title.to_owned()).font(TITLE).color(c::TEXT())).child(text(about).font(SMALL).color(c::MUTED()).truncate());
    let head = row().w_full().px(20.0).pt(16.0).pb(12.0).gap(12.0).items_center().child(names).children(tools)
        .child(icon_button("close-page", &CLOSE, &format!("Close ({})", keys::label('W'))).on_press(|s: &mut App| s.close_page()));
    col().key(key.to_owned()).w_full().grow(1.0).min_h(0.0).child(head).child(body)
}

fn message(s: impl Into<String>, ink: Color) -> El {
    row().w_full().grow(1.0).center().px(20.0).child(text(s.into()).font(UI).color(ink).wrap())
}

/// A column of its own width, whatever's in it.
fn cell(w: f32, t: El) -> El {
    row().w(w).child(t)
}
fn right(w: f32, t: El) -> El {
    row().w(w).justify_end().child(t)
}

// ── Ports ───────────────────────────────────────────────────────────────────────────────────

const PORT_W: f32 = 64.0;
const REACH_W: f32 = 118.0;
const END_W: f32 = 74.0;

pub fn ports(s: &App) -> El {
    let search = row().key("port-filter-box").w(200.0).h(30.0).px(8.0).gap(6.0).radius(7.0).fill(c::FIELD()).border(1.0, c::LINE()).focus_within_ring(1.5, 0.0, c::ACCENT()).items_center().child(icon(&SEARCH, 16.0).color(c::FAINT())).child(
        text_input(&s.port_filter, UI).key("port-filter").label("Find a port or program").single_line().spellcheck(false).grow(1.0).color(c::TEXT()).placeholder("Port or program", c::FAINT()).on_edit(|s: &mut App| &mut s.port_filter),
    );
    let about = match &s.monitor.ports {
        Some(p) => format!("{} in use on this computer. Choose one to end its program.", p.len()),
        None => "Programs on this computer that are waiting for connections.".into(),
    };
    let body = match (&s.monitor.error, &s.monitor.ports) {
        (Some(e), _) => message(e.clone(), c::BAD()),
        (_, None) => message("Reading…", c::MUTED()),
        (_, Some(all)) => {
            let found: Vec<&Port> = all.iter().filter(|p| p.matches(&s.port_filter.text)).collect();
            if found.is_empty() {
                message(if all.is_empty() { "Nothing is using a port." } else { "No port or program matches." }, c::MUTED())
            } else {
                port_list(&found)
            }
        }
    };
    page("ports-page", "Ports", about, Some(search), body)
}

fn port_list(found: &[&Port]) -> El {
    let name = |s: &str| text(s.to_owned()).font(SMALL).color(c::FAINT());
    let heads = row().w_full().h(26.0).px(20.0).gap(12.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], c::LINE())
        .child(cell(PORT_W, name("Port"))).child(name("Program").grow(1.0)).child(cell(REACH_W, name("Reachable from"))).child(el().w(END_W));
    let mut list = col().key("port-list").w_full().grow(1.0).min_h(0.0).px(10.0).py(6.0).gap(1.0).scroll(Default::default());
    let mut udp = false;
    for p in found {
        if !p.tcp && !udp {
            udp = true;
            list = list.child(row().w_full().h(30.0).px(10.0).items_center().child(name("UDP")));
        }
        list = list.child(port_row(p));
    }
    if keys::MAC {
        list = list.child(row().w_full().px(10.0).pt(10.0).pb(6.0).child(text("Only programs you're running are listed. For the system's own, run sudo lsof -nP -i in a shell.").font(SMALL).color(c::FAINT()).wrap()));
    }
    col().w_full().grow(1.0).min_h(0.0).child(heads).child(list)
}

fn port_row(p: &Port) -> El {
    let program = row().w_full().gap(8.0).child(text(p.name.clone()).font(UI_MED).color(c::TEXT()).truncate()).child(text(p.pid.to_string()).font(UI).color(c::FAINT()));
    let mut about = col().grow(1.0).min_w(0.0).child(program);
    if !p.command.is_empty() {
        about = about.child(text(p.command.clone()).font(SMALL).color(c::MUTED()).truncate());
    }
    let end = if p.ours {
        text("End…").font(UI_MED).color(c::BAD())
    } else {
        row().gap(4.0).items_center().child(icon(&LOCK, 16.0).color(c::FAINT())).child(text(p.user.clone()).font(SMALL).color(c::FAINT()).truncate().max_w(END_W - 20.0))
    };
    let of = p.clone();
    let kind = if p.tcp { "tcp" } else { "udp" };
    row().key(format!("port-{kind}-{}-{}", p.port, p.pid)).role("button").label(format!("End {} on port {}", p.name, p.port)).focusable(true).w_full().min_h(44.0).px(10.0).gap(12.0).radius(8.0).items_center().hover(c::HOVER())
        .child(cell(PORT_W, text(p.port.to_string()).font(UI_MED).color(c::TEXT())))
        .child(about)
        .child(cell(REACH_W, text(if p.open { "Your network" } else { "This computer" }).font(UI).color(if p.open { c::TEXT() } else { c::MUTED() })))
        .child(right(END_W, end))
        .on_press(move |s: &mut App, tx: &mut Tx| s.ask_to_end(&of, tx))
}

pub fn ending(e: &Ending) -> El {
    let p = &e.port;
    let title = if p.ours { format!("End {}?", p.name) } else { format!("{} can't be ended here", p.name) };
    let mut say = Vec::new();
    if p.ours {
        say.push(format!("This frees port {}.", p.port));
        if !e.others.is_empty() {
            let more = e.others.len().saturating_sub(4);
            let mut list = e.others.iter().take(4).map(u16::to_string).collect::<Vec<_>>().join(", ");
            if more > 0 {
                list += &format!(" and {more} more");
            }
            say.push(format!("It also closes {list}."));
        }
        say.push("Anything the program hasn't saved is lost.".into());
    } else if p.user.is_empty() {
        say.push(format!("Port {} belongs to the system.", p.port));
    } else {
        say.push(format!("It runs as {}, not as you. To end it, run this in a shell: sudo kill {}", p.user, p.pid));
    }
    let mut body = col().key("ending").role("alertdialog").label(title.clone()).modal(true, |s: &mut App| s.ending = None).w(420.0).padding(22.0).gap(12.0).radius(12.0).fill(c::RAISED()).border(1.0, c::ACTIVE()).box_shadow(shadow())
        .child(text(title).font(TITLE).color(c::TEXT()).wrap())
        .child(text(say.join(" ")).font(UI).color(c::MUTED()).wrap());
    if !p.command.is_empty() {
        body = body.child(row().w_full().px(10.0).py(8.0).radius(7.0).fill(c::FIELD()).child(text(p.command.clone()).font(c::mono(11.5)).color(c::MUTED()).wrap_anywhere().max_lines(3).grow(1.0).flex_basis(0.0).min_w(0.0)));
    }
    if e.stuck {
        body = body.child(text("It was asked to end, but is still running. Forcing it gives it no chance to save.").key("stuck").role("alert").font(UI).color(c::BAD()).wrap());
    }
    if let Some(why) = &e.error {
        body = body.child(text(why.clone()).role("alert").font(UI).color(c::BAD()).wrap());
    }
    let mut actions = row().w_full().pt(6.0).gap(8.0).child(spacer()).child(button("end-cancel", None, if p.ours { "Cancel" } else { "Close" }, false).on_press(|s: &mut App| s.ending = None));
    if p.ours {
        let waiting = e.asked.is_some() && !e.stuck;
        let label = if waiting { "Ending…" } else if e.stuck { "Force end" } else { "End program" };
        actions = actions.child(
            row().key("end-confirm").role("button").label(label).focusable(true).h(30.0).px(14.0).radius(7.0).center().fill(c::BAD()).hover(c::BAD().mix(Color::WHITE, 0.15)).opacity(if waiting { 0.6 } else { 1.0 })
                .child(text(label).font(UI_MED).color(c::ON_ACCENT())).on_press(|s: &mut App| s.end_it()),
        );
    }
    el().key("ending-scrim").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).fill(Color::BLACK.alpha(if c::is_light() { 0.25 } else { 0.5 })).center().child(body.child(actions))
}

// ── Resources ───────────────────────────────────────────────────────────────────────────────

/// `1.5 GB`, counting in thousands as disks and networks do, or 1024s as memory does.
fn size(bytes: f64, by: f64) -> String {
    let (mut n, mut unit) = (bytes, 0);
    while n >= by * 0.9995 && unit < 5 {
        n /= by;
        unit += 1;
    }
    let digits = usize::from(unit > 1 && n < 99.95 || unit == 1 && n < 9.95);
    let s = format!("{n:.digits$}");
    format!("{} {}", s.strip_suffix(".0").unwrap_or(&s), ["B", "KB", "MB", "GB", "TB", "PB"][unit])
}
fn memory(b: u64) -> String {
    size(b as f64, 1024.0)
}
fn rate(b: f64) -> String {
    format!("{}/s", size(b, 1000.0))
}
fn percent(p: f32) -> String {
    format!("{p:.0}%")
}

type Series = (&'static str, fn(&Usage) -> f64);

/// The last minute, newest at the right. `top` is what full height stands for.
fn chart(s: &App, id: &'static str, top: f64, lines: &[Series]) -> El {
    const H: f32 = 44.0;
    let end = (MINUTE - 1) as f32;
    let n = s.monitor.usage.len();
    let mut shape = Shape::new().line([0.0, H - 0.5], [end, H - 0.5], 1.0, LineCap::Butt, c::LINE());
    for (i, (_, of)) in lines.iter().enumerate() {
        let ink = [c::LINE_A(), c::LINE_B()][i];
        let points: Vec<[f32; 2]> = s.monitor.usage.iter().enumerate().map(|(i, u)| [end - (n - 1 - i) as f32, H - 1.0 - (of(u) / top.max(1.0)).clamp(0.0, 1.0) as f32 * (H - 3.0)]).collect();
        if let ([first, ..], [.., last]) = (&points[..], &points[..]) && n > 1 {
            // Two of these over each other would only be mud.
            if lines.len() == 1 {
                let mut area = points.clone();
                area.extend([[last[0], H], [first[0], H]]);
                shape = shape.fill(area, ink.alpha(0.16));
            }
            shape = shape.stroke(points, 2.0, ink);
        }
    }
    if let Some(i) = pointed(s, id) {
        let x = end - (n - 1 - i) as f32;
        shape = shape.line([x, 0.0], [x, H], 1.0, LineCap::Butt, c::FAINT());
    }
    canvas(shape.view_box(end, H)).key(format!("chart-{id}")).w_full().h(H).non_scaling_strokes(true)
        .on_pointer_move_local(move |s: &mut App, p, _| s.monitor.at = Some((id, (p.x / p.w.max(1.0)).clamp(0.0, 1.0))))
        .on_hover_change(move |s: &mut App, on, _| if !on && s.monitor.at.is_some_and(|a| a.0 == id) { s.monitor.at = None })
}

/// The reading a chart is pointed at, if it goes back that far.
fn pointed(s: &App, id: &str) -> Option<usize> {
    let (_, x) = s.monitor.at.filter(|a| a.0 == id)?;
    let back = ((1.0 - x) * (MINUTE - 1) as f32).round() as usize;
    s.monitor.usage.len().checked_sub(1 + back)
}

/// What a card tells: the reading pointed at, or the latest.
fn shown<'a>(s: &'a App, id: &str, now: &'a Usage) -> (&'a Usage, Option<String>) {
    match pointed(s, id) {
        Some(i) => (&s.monitor.usage[i], Some(format!("{} s ago", s.monitor.usage.len() - 1 - i))),
        None => (now, None),
    }
}

fn card(id: &str, name: &str, note: String, value: El, body: El) -> El {
    col().key(format!("card-{id}")).grow(1.0).flex_basis(0.0).min_w(0.0).h(144.0).padding(14.0).gap(4.0).radius(10.0).fill(c::RAISED()).border(1.0, c::LINE())
        .child(row().w_full().gap(8.0).child(text(name.to_owned()).font(UI_MED).color(c::TEXT())).child(spacer()).child(text(note).font(SMALL).color(c::MUTED()).truncate()))
        .child(row().w_full().h(34.0).items_center().child(value)).child(spacer()).child(body)
}

fn big(s: String) -> El {
    text(s).font(TITLE).color(c::TEXT())
}

/// Two rates, each named beside a dab of its line's colour.
fn pair(s: &App, id: &'static str, name: &str, now: &Usage, lines: [Series; 2]) -> El {
    let (u, ago) = shown(s, id, now);
    let peak = s.monitor.usage.iter().flat_map(|u| lines.map(|l| l.1(u))).fold(0.0, f64::max);
    let mut values = row().w_full().gap(16.0);
    for (i, (what, of)) in lines.iter().enumerate() {
        let ink = [c::LINE_A(), c::LINE_B()][i];
        values = values.child(
            col().grow(1.0).flex_basis(0.0).min_w(0.0).child(row().gap(6.0).items_center().child(el().size(10.0, 3.0).radius(1.5).fill(ink)).child(text((*what).to_owned()).font(SMALL).color(c::MUTED()))).child(text(rate(of(u))).font(UI_MED).color(c::TEXT()).truncate()),
        );
    }
    card(id, name, ago.unwrap_or_else(|| format!("Peak {}", rate(peak))), values, chart(s, id, peak, &lines))
}

/// How full something is.
fn bar(part: f64, whole: f64, h: f32) -> El {
    let f = if whole > 0.0 { (part / whole).clamp(0.0, 1.0) as f32 } else { 0.0 };
    row().w_full().h(h).radius(h / 2.0).fill(c::ACTIVE()).child(el().h(h).radius(h / 2.0).fill(if f > 0.9 { c::BAD() } else { c::LINE_A() }).flex_basis_frac(f))
}

pub fn resources(s: &App) -> El {
    let about = "This computer over the last minute, read every second.".to_owned();
    let Some(now) = s.monitor.usage.back() else {
        let body = match &s.monitor.error {
            Some(e) => message(e.clone(), c::BAD()),
            None => message("Reading…", c::MUTED()),
        };
        return page("resources-page", "Resources", about, None, body);
    };
    let mut cards = Vec::new();

    let (u, ago) = shown(s, "cpu", now);
    let mut cores = row().key("cores").h(26.0).gap(2.0).items_end().help("How busy each core is");
    for p in &u.cores {
        cores = cores.child(el().w(if u.cores.len() > 16 { 3.0 } else { 6.0 }).h((p / 100.0 * 26.0).max(2.0)).radius(1.5).fill(c::LINE_A()));
    }
    cards.push(card("cpu", "CPU", ago.unwrap_or_else(|| format!("{} cores", u.cores.len())), row().w_full().items_center().child(big(percent(u.cpu))).child(spacer()).child(cores), chart(s, "cpu", 100.0, &[("CPU", |u| u.cpu.into())])));

    let (u, ago) = shown(s, "memory", now);
    let note = ago.unwrap_or_else(|| if u.swap_total > 0 { format!("{} swapped to disk", memory(u.swap)) } else { String::new() });
    cards.push(card("memory", "Memory", note, big(format!("{} of {}", memory(u.memory), memory(u.memory_total))), chart(s, "memory", 100.0, &[("Memory", |u| u.memory as f64 / u.memory_total.max(1) as f64 * 100.0)])));

    if now.gpu.is_some() {
        let (u, ago) = shown(s, "gpu", now);
        cards.push(card("gpu", "GPU", ago.unwrap_or_default(), big(percent(u.gpu.unwrap_or(0.0))), chart(s, "gpu", 100.0, &[("GPU", |u| u.gpu.unwrap_or(0.0).into())])));
    }
    cards.push(pair(s, "network", "Network", now, [("Down", |u| u.down), ("Up", |u| u.up)]));
    cards.push(pair(s, "disk", "Disk", now, [("Read", |u| u.read), ("Written", |u| u.written)]));

    let mut disks = col().w_full().gap(8.0);
    for d in now.disks.iter().take(3) {
        disks = disks.child(
            col().w_full().gap(4.0)
                .child(row().w_full().gap(8.0).child(text(d.name.clone()).font(SMALL).color(c::TEXT()).truncate()).child(spacer()).child(text(format!("{} free of {}", size((d.total - d.used) as f64, 1000.0), size(d.total as f64, 1000.0))).font(SMALL).color(c::MUTED())))
                .child(bar(d.used as f64, d.total as f64, 5.0)),
        );
    }
    let more = now.disks.len().saturating_sub(3);
    cards.push(
        col().key("card-storage").grow(1.0).flex_basis(0.0).min_w(0.0).h(144.0).padding(14.0).gap(10.0).radius(10.0).fill(c::RAISED()).border(1.0, c::LINE())
            .child(row().w_full().child(text("Storage").font(UI_MED).color(c::TEXT())).child(spacer()).children((more > 0).then(|| text(format!("{more} more")).font(SMALL).color(c::MUTED())))).child(disks),
    );

    let mut body = col().key("resources-body").w_full().grow(1.0).min_h(0.0).px(20.0).pb(20.0).gap(10.0).scroll(Default::default());
    let mut cards = cards.into_iter().peekable();
    while let Some(a) = cards.next() {
        let r = row().w_full().gap(10.0).child(a);
        body = body.child(match cards.next() {
            Some(b) => r.child(b),
            None => r.child(el().grow(1.0).flex_basis(0.0)),
        });
    }
    page("resources-page", "Resources", about, None, body.child(processes(s, now)))
}

const LISTED: usize = 15;
const SORT_W: f32 = 84.0;

fn processes(s: &App, now: &Usage) -> El {
    let mut list: Vec<_> = now.processes.iter().collect();
    if s.by_memory {
        list.sort_by_key(|p| (std::cmp::Reverse(p.memory), p.pid));
    } else {
        list.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.memory.cmp(&a.memory)));
    }
    let sort = |key: &str, name: &str, on: bool, to: bool| {
        row().key(key.to_owned()).role("button").label(format!("Sort by {name}")).focusable(true).w(SORT_W).h(24.0).px(6.0).radius(5.0).items_center().justify_end().hover(c::HOVER()).child(text(if on { format!("{name} ↓") } else { name.to_owned() }).font(SMALL).color(if on { c::TEXT() } else { c::FAINT() }))
            .on_press(move |s: &mut App| s.by_memory = to)
    };
    let mut out = col().key("processes").w_full().pt(8.0)
        .child(row().w_full().h(30.0).items_center().border_sides([0.0, 0.0, 1.0, 0.0], c::LINE()).child(text(format!("Busiest of {} processes", list.len())).font(UI_MED).color(c::TEXT()).grow(1.0)).child(sort("sort-cpu", "CPU", !s.by_memory, false).help("Share of all cores together")).child(sort("sort-memory", "Memory", s.by_memory, true)));
    for p in list.into_iter().take(LISTED) {
        out = out.child(
            row().w_full().h(28.0).items_center()
                .child(row().grow(1.0).min_w(0.0).gap(8.0).items_center().child(text(p.name.clone()).font(UI).color(c::TEXT()).truncate()).child(text(p.pid.to_string()).font(SMALL).color(c::FAINT())))
                .child(right(SORT_W, text(format!("{:.1}%", p.cpu)).font(UI).color(c::TEXT())).pr(6.0)).child(right(SORT_W, text(memory(p.memory)).font(UI).color(c::TEXT())).pr(6.0)),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_as_the_system_writes_them() {
        assert_eq!(memory(8 << 30), "8 GB");
        assert_eq!(memory(1536 << 20), "1.5 GB");
        assert_eq!(rate(0.0), "0 B/s");
        assert_eq!(rate(1_234.0), "1.2 KB/s");
        assert_eq!(rate(999_900.0), "1 MB/s");
        assert_eq!(size(245_100_000_000.0, 1000.0), "245 GB");
    }
}
