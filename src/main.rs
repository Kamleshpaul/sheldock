//! Sheldock: SSH hosts and terminals in one native window, with completion as you type.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod complete;
mod hosts;
mod keys;
mod line;
mod pages;
mod probe;
mod screen;
mod session;
mod specs;
mod system;
mod theme;
mod ui;
mod vault;

use rune::{AppSpec, Chrome, MenuItem, Shortcut, Tray, TrayEvent, TrayIcon, TraySpec, Tx};

use app::{App, Page};
use theme::Theme;

fn build() -> rune::App<App> {
    let spec = AppSpec::<App> {
        min_size: Some((760.0, 460.0)),
        setup: Some(|s, wake| s.wake = wake),
        poll: Some(app::poll),
        ..AppSpec::new("Sheldock", (1120.0, 720.0), app::init, ui::view)
    };
    let mut a = rune::App::new(spec)
        .chrome(Chrome { full_size_content: true, traffic_lights: Some((14.0, 15.0)), drag_regions: true })
        .color_scheme(hosts::load_settings().theme.scheme())
        .on_key_capture(app::on_shortcut)
        // Edits to ~/.ssh/config show up on coming back to the window.
        .on_focus(|s, on, _| if on { app::reload_config(s) })
        // Closing the window leaves sessions running; the menu bar item brings them back.
        .keep_running();
    // Elsewhere their Ctrl+C would never reach the shell.
    if keys::MAC {
        a = a.standard_menus();
    }
    for m in menu(Theme::default()) {
        a = a.menu_item(m);
    }
    a
}

/// The app's own menus, with the theme in use ticked.
fn menu(theme: Theme) -> Vec<MenuItem<App>> {
    let key = |m: MenuItem<App>, keys: String| match keys.parse::<Shortcut>() {
        Ok(k) => m.key_equivalent(k),
        Err(_) => m,
    };
    let item = |title: &str, menu: &str, keys: String, f: fn(&mut App, &mut Tx)| key(MenuItem::new(title, f).menu(menu), keys);
    let mut out = vec![
        // With no menu named, it goes in the app's own.
        key(MenuItem::new("Quit Sheldock", |_: &mut App, tx: &mut Tx| tx.quit()), keys::shortcut('q')),
        item("New Local Shell", "Shell", keys::shortcut('t'), |s, _| if s.form.is_none() { s.connect(None) }),
        item("Add Host…", "Shell", keys::shortcut('n'), |s, tx| if s.form.is_none() { s.open_form(None, tx) }),
        item("Go To…", "Shell", keys::shortcut('p'), |s, tx| if s.form.is_none() { s.switch(false, tx) }),
        item("Close Session", "Shell", keys::shortcut('w'), |s, tx| s.close_front(tx)),
        item("Clear Screen", "View", keys::shortcut('k'), |s, _| s.clear_screen()),
        item("Bigger Text", "View", keys::shortcut('='), |s, _| s.zoom(1.0)),
        item("Smaller Text", "View", keys::shortcut('-'), |s, _| s.zoom(-1.0)),
        item("Actual Size", "View", keys::shortcut('0'), |s, _| s.zoom(0.0)),
        item("Toggle Side Panel", "View", keys::shortcut('b'), |s, _| if s.form.is_none() { s.toggle_rail() }),
        MenuItem::separator().menu("View"),
        MenuItem::new("Ports", |s: &mut App, tx: &mut Tx| s.open_page(Page::Ports, tx)).menu("View"),
        MenuItem::new("Resources", |s: &mut App, tx: &mut Tx| s.open_page(Page::Resources, tx)).menu("View"),
        MenuItem::separator().menu("View"),
    ];
    out.extend(Theme::ALL.map(|t| {
        let (title, pick): (_, fn(&mut App, &mut Tx)) = match t {
            Theme::System => ("Match System Theme", |s, tx| s.set_theme(Theme::System, tx)),
            Theme::Light => ("Light Theme", |s, tx| s.set_theme(Theme::Light, tx)),
            Theme::Dark => ("Dark Theme", |s, tx| s.set_theme(Theme::Dark, tx)),
        };
        MenuItem::new(title, pick).menu("View").checked(t == theme)
    }));
    out
}

/// `❯_` as a template image: macOS tints it for a light or dark menu bar.
fn tray_icon() -> TrayIcon {
    const N: u32 = 44;
    let lines = [((11.0, 11.0), (21.0, 22.0)), ((21.0, 22.0), (11.0, 33.0)), ((24.0, 33.0), (35.0, 33.0))];
    let mut px = vec![0u8; (N * N * 4) as usize];
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = lines.iter().fold(f32::MAX, |d, &((ax, ay), (bx, by))| {
                let (dx, dy): (f32, f32) = (bx - ax, by - ay);
                let t = (((fx - ax) * dx + (fy - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                d.min((fx - ax - t * dx).hypot(fy - ay - t * dy))
            });
            px[((y * N + x) * 4 + 3) as usize] = ((2.6 - d).clamp(0.0, 1.0) * 255.0) as u8;
        }
    }
    TrayIcon::rgba(N, N, px).template(true)
}

fn main() {
    // Run by `ssh`, to be asked for a password.
    #[cfg(target_os = "macos")]
    if let Ok(account) = std::env::var(vault::ACCOUNT) {
        match vault::answer(&account, &std::env::args().nth(1).unwrap_or_default()) {
            Some(a) => println!("{a}"),
            None => std::process::exit(1),
        }
        return;
    }
    let a = build();
    if !rune::is_headless() {
        // A Mac app gets its icon from its bundle.
        #[cfg(windows)]
        rune::set_app_icon(include_bytes!("../docs/icon.png").as_slice()).ok();
        let handle = a.handle();
        a.handle().update(move |s, _| {
            let h = handle.clone();
            s.on_theme = Some(Box::new(move |t| {
                if let Err(e) = h.set_menu(menu(t)) {
                    eprintln!("sheldock: menu not updated: {e:?}");
                }
            }));
            s.sync_theme();
        });
        let handle = a.handle();
        let spec = TraySpec::new("dev.sheldock.app", "Sheldock", tray_icon()).tooltip("Sheldock").menu(app::tray_menu(&app::init())).menu_on_primary_click(true);
        let tray = Tray::new(spec, move |e| match e {
            TrayEvent::Activate { .. } => handle.open(),
            TrayEvent::Menu(id) if id == "quit" => handle.quit(),
            TrayEvent::Menu(id) => {
                handle.open();
                handle.focus();
                handle.update(move |s, tx| app::tray_pick(s, &id, tx));
            }
            _ => {}
        });
        match tray {
            Ok(t) => a.handle().update(move |s, _| s.tray = Some(t)),
            Err(e) => eprintln!("sheldock: no menu bar item: {e}"),
        }
    }
    a.run();
}

#[cfg(test)]
mod tests;
