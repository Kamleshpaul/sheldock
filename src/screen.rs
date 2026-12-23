//! Turns the terminal's cells into rows Rune can draw, and keys into the bytes a terminal sends.

use std::hash::{Hash, Hasher};
use std::rc::Rc;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::SelectionRange;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::{Term, TermMode, point_to_viewport};
use alacritty_terminal::vte::ansi::{Color as Ansi, CursorShape, NamedColor};
use rune::{Color, GridRow, Key, KeyEvent, Shape, Span, TextStyle};

use crate::session::Proxy;
use crate::theme;

/// What the terminal shows right now.
#[derive(Clone, Default)]
pub struct Frame {
    pub rows: Vec<Rc<GridRow>>,
    pub cursor: Option<(u16, u16)>,
    /// Lines scrolled up from the live screen.
    pub scrolled: usize,
    pub alt_screen: bool,
}

/// Builds frames, reusing each row that hasn't changed so only new text is shaped.
#[derive(Default)]
pub struct Painter {
    kept: Vec<(u64, Rc<GridRow>)>,
}

impl Painter {
    pub fn frame(&mut self, term: &Term<Proxy>, style: TextStyle, cell: (f32, f32)) -> Frame {
        let grid = term.grid();
        let content = term.renderable_content();
        let (offset, selection) = (content.display_offset, content.selection);
        let lines = grid.screen_lines();
        let mut rows = Vec::with_capacity(lines);
        let mut kept = Vec::with_capacity(lines);
        for i in 0..lines {
            let line = Line(i as i32 - offset as i32);
            let cells = &grid[line];
            let cells: Vec<&Cell> = (0..grid.columns()).map(|c| &cells[Column(c)]).collect();
            let selected = selected_columns(selection, line, grid.columns());
            let mut h = std::hash::DefaultHasher::new();
            (style.size.to_bits(), cell.0.to_bits(), selected, theme::is_light()).hash(&mut h);
            for c in &cells {
                (c.c, c.flags.bits(), color_key(c.fg), color_key(c.bg)).hash(&mut h);
                c.zerowidth().hash(&mut h);
            }
            let key = h.finish();
            let row = match self.kept.get(i).filter(|(k, _)| *k == key).or_else(|| self.kept.iter().find(|(k, _)| *k == key)) {
                Some((_, r)) => r.clone(),
                None => Rc::new(build_row(&cells, selected, style, cell)),
            };
            kept.push((key, row.clone()));
            rows.push(row);
        }
        self.kept = kept;
        let cursor = (content.cursor.shape != CursorShape::Hidden)
            .then(|| point_to_viewport(offset, content.cursor.point))
            .flatten()
            .filter(|p| p.line < lines)
            .map(|p| (p.column.0 as u16, p.line as u16));
        Frame { rows, cursor, scrolled: offset, alt_screen: content.mode.contains(TermMode::ALT_SCREEN) }
    }
}

fn selected_columns(sel: Option<SelectionRange>, line: Line, cols: usize) -> Option<(u16, u16)> {
    let s = sel?;
    if line < s.start.line || line > s.end.line {
        return None;
    }
    let from = if s.is_block || line == s.start.line { s.start.column.0 } else { 0 };
    let to = if s.is_block || line == s.end.line { s.end.column.0 + 1 } else { cols };
    (to > from).then_some((from as u16, to.min(cols) as u16))
}

fn color_key(c: Ansi) -> u32 {
    match c {
        Ansi::Named(n) => n as u32,
        Ansi::Indexed(i) => 0x1000 | i as u32,
        Ansi::Spec(r) => 0x0100_0000 | (r.r as u32) << 16 | (r.g as u32) << 8 | r.b as u32,
    }
}

fn resolve(c: Ansi, bold: bool) -> Color {
    match c {
        Ansi::Spec(r) => Color::srgb_u8(r.r, r.g, r.b),
        Ansi::Indexed(i) => indexed(i),
        Ansi::Named(n) => match n {
            NamedColor::Background => theme::TERM_BG(),
            NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::Cursor => theme::TERM_FG(),
            NamedColor::DimForeground => theme::TERM_FG().mix(theme::TERM_BG(), 0.4),
            // Bold brightens the basic colours, as most terminals do.
            n if (n as usize) < 8 => theme::ansi(n as usize + if bold { 8 } else { 0 }),
            n if (n as usize) < 16 => theme::ansi(n as usize),
            n => theme::ansi((n as usize).saturating_sub(NamedColor::DimBlack as usize) % 8).mix(theme::TERM_BG(), 0.4),
        },
    }
}

fn indexed(i: u8) -> Color {
    match i {
        0..=15 => theme::ansi(i as usize),
        16..=231 => {
            let i = i - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            Color::srgb_u8(level(i / 36), level(i / 6 % 6), level(i % 6))
        }
        _ => {
            let v = 8 + (i - 232) * 10;
            Color::srgb_u8(v, v, v)
        }
    }
}

fn build_row(cells: &[&Cell], selected: Option<(u16, u16)>, style: TextStyle, cell: (f32, f32)) -> GridRow {
    let mut text = String::with_capacity(cells.len());
    let mut spans: Vec<Span> = Vec::new();
    let mut fills: Vec<(u16, u16, Color)> = Vec::new();
    let mut pinned: Vec<(u16, u16, String, TextStyle, Color)> = Vec::new();
    let mut reading: Option<String> = None;
    let mut shape: Option<Shape> = None;
    let used = cells.iter().rposition(|c| c.c != ' ' || c.flags.intersects(Flags::ALL_UNDERLINES | Flags::STRIKEOUT)).map_or(0, |i| i + 1);
    for (col, c) in cells.iter().enumerate() {
        let f = c.flags;
        let bold = f.contains(Flags::BOLD);
        let (mut fg, mut bg) = (resolve(c.fg, bold), resolve(c.bg, false));
        let mut painted = c.bg != Ansi::Named(NamedColor::Background);
        if f.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
            painted = true;
        }
        if f.contains(Flags::DIM) {
            fg = fg.mix(bg, 0.4);
        }
        let at = col as u16;
        if painted {
            match fills.last_mut() {
                Some(last) if last.1 == at && last.2 == bg => last.1 = at + 1,
                _ => fills.push((at, at + 1, bg)),
            }
        }
        if col >= used {
            continue;
        }
        let hidden = f.intersects(Flags::HIDDEN | Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER);
        let ch = if hidden || c.c.is_control() { ' ' } else { c.c };
        let start = text.len();
        let mut st = style;
        if bold {
            st.weight = 700.0;
        }
        st.italic = f.contains(Flags::ITALIC);
        if ch.is_ascii() && c.zerowidth().is_none() {
            text.push(ch);
        } else {
            text.push(' ');
            let drawn = draw_box(ch, at as f32 * cell.0, cell, fg, shape.take().unwrap_or_default());
            let (s, vector) = drawn;
            shape = Some(s);
            if vector {
                // Read aloud and copied as the character it stands for.
                reading.get_or_insert_with(|| text[..start].to_owned());
            } else {
                let mut glyph = String::from(ch);
                glyph.extend(c.zerowidth().into_iter().flatten());
                pinned.push((at, if f.contains(Flags::WIDE_CHAR) { 2 } else { 1 }, glyph, st, fg));
            }
        }
        if let Some(r) = &mut reading {
            r.push(if ch.is_ascii() || shape.is_some() { ch } else { ' ' });
        }
        let end = text.len();
        let mut span = Span::new(start, end).color(fg);
        if bold {
            span = span.weight(700.0);
        }
        span.italic = st.italic;
        if f.intersects(Flags::ALL_UNDERLINES) {
            span.underline = Some(fg);
        }
        if f.contains(Flags::STRIKEOUT) {
            let (x, y) = (at as f32 * cell.0, (cell.1 * 0.52).round());
            shape = Some(shape.take().unwrap_or_default().stroke(vec![[x, y], [x + cell.0, y]], 1.0, fg));
        }
        match spans.last_mut() {
            Some(l) if l.end as usize == start && l.color == span.color && l.weight == span.weight && l.italic == span.italic && l.underline == span.underline => l.end = end as u32,
            _ => spans.push(span),
        }
    }
    let mut row = GridRow::new(text, spans, style).byte_order(true).wraps(cells.last().is_some_and(|c| c.flags.contains(Flags::WRAPLINE)));
    for (a, b, c) in fills {
        row = row.fill(a, b, c);
    }
    if let Some((a, b)) = selected {
        row = row.fill(a, b, theme::SELECTION());
    }
    for (col, w, s, st, c) in pinned {
        row = row.cell(col, w, s, st, c);
    }
    if let Some(s) = shape {
        row = row.shape(s);
    }
    if let Some(r) = reading {
        row = row.reading_line(r);
    }
    row
}

/// Box-drawing lines and blocks as vectors, so borders meet between rows whatever the font does.
fn draw_box(c: char, x: f32, (w, h): (f32, f32), color: Color, s: Shape) -> (Shape, bool) {
    let rect = |s: Shape, a: f32, b: f32, c2: f32, d: f32, col: Color| s.fill(vec![[x + a * w, b * h], [x + c2 * w, b * h], [x + c2 * w, d * h], [x + a * w, d * h]], col);
    // Which arms leave the centre: left, right, up, down.
    let arms = match c {
        '─' | '━' | '╌' | '┄' => [1, 1, 0, 0],
        '│' | '┃' | '╎' | '┆' => [0, 0, 1, 1],
        '┌' | '╭' | '┏' => [0, 1, 0, 1],
        '┐' | '╮' | '┓' => [1, 0, 0, 1],
        '└' | '╰' | '┗' => [0, 1, 1, 0],
        '┘' | '╯' | '┛' => [1, 0, 1, 0],
        '├' | '┣' => [0, 1, 1, 1],
        '┤' | '┫' => [1, 0, 1, 1],
        '┬' | '┳' => [1, 1, 0, 1],
        '┴' | '┻' => [1, 1, 1, 0],
        '┼' | '╋' => [1, 1, 1, 1],
        '█' => return (rect(s, 0.0, 0.0, 1.0, 1.0, color), true),
        '▀' => return (rect(s, 0.0, 0.0, 1.0, 0.5, color), true),
        '▁'..='▇' => {
            let n = (c as u32 - '▁' as u32 + 1) as f32 / 8.0;
            return (rect(s, 0.0, 1.0 - n, 1.0, 1.0, color), true);
        }
        '▉'..='▏' => {
            let n = 1.0 - (c as u32 - '▉' as u32 + 1) as f32 / 8.0;
            return (rect(s, 0.0, 0.0, n, 1.0, color), true);
        }
        '▐' => return (rect(s, 0.5, 0.0, 1.0, 1.0, color), true),
        '░' | '▒' | '▓' => {
            let a = (c as u32 - '░' as u32 + 1) as f32 * 0.25;
            return (rect(s, 0.0, 0.0, 1.0, 1.0, color.alpha(a)), true);
        }
        _ => return (s, false),
    };
    let t = if "━┃┏┓┗┛┣┫┳┻╋".contains(c) { 2.0 } else { 1.0 };
    let (cx, cy) = ((x + w * 0.5 - t * 0.5).round(), (h * 0.5 - t * 0.5).round());
    let bar = |s: Shape, x0: f32, y0: f32, x1: f32, y1: f32| s.fill(vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]], color);
    let mut s = s;
    if arms[0] + arms[1] > 0 {
        s = bar(s, if arms[0] == 1 { x } else { cx }, cy, if arms[1] == 1 { x + w } else { cx + t }, cy + t);
    }
    if arms[2] + arms[3] > 0 {
        s = bar(s, cx, if arms[2] == 1 { 0.0 } else { cy }, cx + t, if arms[3] == 1 { h } else { cy + t });
    }
    (s, true)
}

/// The cell under a point in the terminal, and which half of it.
pub fn cell_at(x: f32, y: f32, cell: (f32, f32), cols: u16, rows: u16, scrolled: usize) -> (Point, Side) {
    let fx = (x / cell.0).max(0.0);
    let col = (fx as usize).min(cols.saturating_sub(1) as usize);
    let row = ((y / cell.1).max(0.0) as usize).min(rows.saturating_sub(1) as usize);
    let side = if fx - col as f32 > 0.5 { Side::Right } else { Side::Left };
    (Point::new(Line(row as i32 - scrolled as i32), Column(col)), side)
}

/// What a key sends to the program in the terminal, or `None` for one the app should have.
pub fn encode(ev: &KeyEvent, mode: TermMode) -> Option<Vec<u8>> {
    let m = ev.mods;
    if m.cmd {
        return None;
    }
    let bits = 1 + m.shift as u8 + 2 * m.alt as u8 + 4 * m.ctrl as u8;
    let app = mode.contains(TermMode::APP_CURSOR);
    let arrow = |c: char| match bits {
        1 => format!("\x1b{}{c}", if app { 'O' } else { '[' }),
        _ => format!("\x1b[1;{bits}{c}"),
    };
    let tilde = |n: u8| if bits == 1 { format!("\x1b[{n}~") } else { format!("\x1b[{n};{bits}~") };
    let s: String = match &ev.key {
        Key::Text(t) if m.ctrl => {
            let c = t.chars().next()?;
            let b = match c.to_ascii_lowercase() {
                c @ 'a'..='z' => c as u8 & 0x1f,
                ' ' | '@' | '2' => 0,
                '[' | '3' => 0x1b,
                '\\' | '4' => 0x1c,
                ']' | '5' => 0x1d,
                '^' | '6' => 0x1e,
                '_' | '-' | '/' | '7' => 0x1f,
                // Already a control character.
                c if (c as u32) < 32 => c as u8,
                _ => return None,
            };
            return Some(if m.alt { vec![0x1b, b] } else { vec![b] });
        }
        Key::Text(t) => t.clone(),
        Key::Enter => if m.alt { "\x1b\r" } else { "\r" }.into(),
        Key::Backspace if m.alt => "\x1b\x7f".into(),
        Key::Backspace => "\x7f".into(),
        Key::Escape => "\x1b".into(),
        Key::Tab => if m.shift { "\x1b[Z" } else { "\t" }.into(),
        // Option with an arrow moves by word, as shells on a Mac expect.
        Key::Left if m.alt && !m.shift && !m.ctrl => "\x1bb".into(),
        Key::Right if m.alt && !m.shift && !m.ctrl => "\x1bf".into(),
        Key::Up => arrow('A'),
        Key::Down => arrow('B'),
        Key::Right => arrow('C'),
        Key::Left => arrow('D'),
        Key::Home => arrow('H'),
        Key::End => arrow('F'),
        Key::Insert => tilde(2),
        Key::Delete => tilde(3),
        Key::PageUp => tilde(5),
        Key::PageDown => tilde(6),
        Key::Function(n @ 1..=4) => {
            let c = (b'P' + n - 1) as char;
            if bits == 1 { format!("\x1bO{c}") } else { format!("\x1b[1;{bits}{c}") }
        }
        Key::Function(n @ 5..=12) => tilde([15, 17, 18, 19, 20, 21, 23, 24][*n as usize - 5]),
        _ => return None,
    };
    Some(s.into_bytes())
}

/// A mouse event for a program that asked for them. `button` is 0 for left, 64/65 for the wheel.
pub fn mouse(button: u8, col: usize, row: usize, down: bool, mode: TermMode) -> Vec<u8> {
    if mode.contains(TermMode::SGR_MOUSE) {
        return format!("\x1b[<{button};{};{}{}", col + 1, row + 1, if down { 'M' } else { 'm' }).into_bytes();
    }
    let at = |v: usize| (v.min(222) + 33) as u8;
    vec![0x1b, b'[', b'M', 32 + if down { button } else { 3 }, at(col), at(row)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    fn key(key: Key, f: impl Fn(&mut Mods)) -> KeyEvent {
        let mut mods = Mods::default();
        f(&mut mods);
        KeyEvent { key, mods }
    }

    #[test]
    fn keys_send_what_xterm_sends() {
        let n = TermMode::NONE;
        let t = |s: &str| Key::Text(s.into());
        assert_eq!(encode(&key(t("c"), |m| m.ctrl = true), n).unwrap(), [3]);
        assert_eq!(encode(&key(t("é"), |_| ()), n).unwrap(), "é".as_bytes());
        assert_eq!(encode(&key(Key::Up, |_| ()), n).unwrap(), b"\x1b[A");
        assert_eq!(encode(&key(Key::Up, |_| ()), TermMode::APP_CURSOR).unwrap(), b"\x1bOA");
        assert_eq!(encode(&key(Key::Left, |m| m.alt = true), n).unwrap(), b"\x1bb");
        assert_eq!(encode(&key(Key::Right, |m| m.ctrl = true), n).unwrap(), b"\x1b[1;5C");
        assert_eq!(encode(&key(Key::Function(5), |_| ()), n).unwrap(), b"\x1b[15~");
        assert_eq!(encode(&key(Key::Command('w'), |m| m.cmd = true), n), None);
    }

    #[test]
    fn points_map_to_cells() {
        let (p, side) = cell_at(17.0, 40.0, (8.0, 18.0), 80, 24, 5);
        assert_eq!((p.line.0, p.column.0, side), (-3, 2, Side::Left));
        let (p, _) = cell_at(9999.0, -5.0, (8.0, 18.0), 80, 24, 0);
        assert_eq!((p.line.0, p.column.0), (0, 79));
    }
}
