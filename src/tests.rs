//! The whole app without a window: real shells, and a real sshd on a spare port.
#![cfg_attr(windows, allow(dead_code, unused_imports))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use rune::{Env, Key, KeyEvent, Mods, Runtime};

use crate::app::{App, Place, Tab};
use crate::{hosts, keys, theme};

/// Held by tests that read the settings back, or write the ssh config: there's one of each.
static SETTINGS: Mutex<()> = Mutex::new(());

fn elsewhere(dir: &Path) -> String {
    format!("Host *\n  UserKnownHostsFile {}/known\n", dir.display())
}

fn scratch() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sheldock-e2e-{}", std::process::id()));
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        fs::create_dir_all(&dir).unwrap();
        // Never the real known_hosts.
        fs::write(dir.join("ssh_config"), elsewhere(&dir)).unwrap();
        // Before any test starts a thread that reads them.
        unsafe {
            std::env::set_var("SHELDOCK_DATA", dir.join("data"));
            std::env::set_var("SHELDOCK_SSH_CONFIG", dir.join("ssh_config"));
            std::env::set_var("SHELL", "/bin/bash");
            std::env::set_var("SHELDOCK_KEYCHAIN", dir.join("test.keychain"));
        }
        #[cfg(target_os = "macos")]
        {
            security_framework::os::macos::keychain::CreateOptions::new().password("test").create(dir.join("test.keychain")).unwrap();
            // `ssh` runs its askpass with nothing but the question, so a script turns that into
            // running the one test that answers it.
            let run = format!("#!/bin/sh\nSHELDOCK_ASKED=\"$1\" exec '{}' --exact tests::answers_ssh --nocapture 2>/dev/null | sed -n 's/.*ANSWER://p'\n", std::env::current_exe().unwrap().display());
            fs::create_dir_all(dir.join("data")).unwrap();
            fs::write(dir.join("data/askpass"), run).unwrap();
            fs::set_permissions(dir.join("data/askpass"), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        }
    });
    dir
}

struct Ui {
    rt: Runtime<App>,
    began: Instant,
}

impl Ui {
    fn new() -> Ui {
        scratch();
        let rt = crate::build().headless_runtime((1120.0, 720.0), Env::new(true, 2.0));
        let mut ui = Ui { rt, began: Instant::now() };
        ui.frame();
        ui
    }
    fn frame(&mut self) {
        // Frames follow the clock, since shells do.
        self.rt.invalidate();
        self.rt.frame(self.began.elapsed().as_secs_f64());
    }
    #[track_caller]
    fn until(&mut self, what: &str, f: impl Fn(&App) -> bool) {
        let from = Instant::now();
        while !f(&self.rt.state) {
            assert!(from.elapsed() < Duration::from_secs(60), "never saw: {what}\n{}", self.rt.state.tab().map(screen).unwrap_or_default());
            std::thread::sleep(Duration::from_millis(15));
            self.frame();
        }
        self.frame();
    }
    fn key(&mut self, key: Key) {
        self.rt.key(KeyEvent { key, mods: Mods::default() });
        self.frame();
    }
    fn chord(&mut self, key: Key, f: impl Fn(&mut Mods)) {
        let mut mods = Mods::default();
        f(&mut mods);
        self.rt.key(KeyEvent { key, mods });
        self.frame();
    }
    fn typed(&mut self, s: &str) {
        for c in s.chars() {
            self.key(Key::Text(c.into()));
        }
    }
    fn press(&mut self, key: &str) {
        let (x, y) = self.rt.find(key).unwrap_or_else(|| panic!("no {key}"));
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.frame();
    }
    /// Presses a button that opens a menu, and picks from it.
    fn menu(&mut self, key: &str, item: &str) {
        self.press(key);
        self.rt.resolve_popup(Some(item)).unwrap();
        self.frame();
    }
    fn line(&self) -> &str {
        self.rt.state.tab().unwrap().line.text()
    }
    /// Waits for the shell's echo to make the line this.
    #[track_caller]
    fn line_is(&mut self, want: &str) {
        self.until(want, |a| a.tab().is_some_and(|t| t.line.known() && t.line.text() == want));
    }
    /// Types at a prompt, one key after another as a person would, and sees it there.
    #[track_caller]
    fn types(&mut self, s: &str) {
        self.until("a prompt", |a| a.tab().is_some_and(|t| t.line.known()));
        let want = format!("{}{s}", self.line());
        self.typed(s);
        self.line_is(&want);
    }
}

fn screen(t: &Tab) -> String {
    t.frame.rows.iter().map(|r| r.text().trim_end().to_owned()).collect::<Vec<_>>().join("\n")
}
fn shows(s: &str) -> impl Fn(&App) -> bool + '_ {
    move |a| a.tab().is_some_and(|t| screen(t).contains(s))
}

#[cfg(unix)]
#[test]
fn a_local_shell_runs_completes_and_recalls() {
    let dir = scratch().join("work");
    fs::create_dir_all(dir.join("projects/deep")).unwrap();
    fs::write(dir.join("projects/notes.txt"), "hi").unwrap();
    let mut ui = Ui::new();
    ui.press("welcome-shell");
    ui.until("the shell answers", |a| a.tab().is_some_and(|t| !t.cwd.is_empty() && !t.facts.commands.is_empty()));
    ui.typed(&format!("cd '{}'", dir.display()));
    ui.key(Key::Enter);
    ui.line_is("");
    ui.typed("echo $((40+2))x");
    ui.key(Key::Enter);
    ui.until("output", shows("42x"));
    ui.until("the folder shown follows, with nothing typed", |a| a.tab().unwrap().cwd.ends_with("/work"));

    // Paths come from where the shell is now, a folder leading on to its contents.
    ui.typed("cat pro");
    ui.until("the folder", |a| a.tab().unwrap().suggestions.iter().any(|s| s.line == "cat projects/"));
    ui.key(Key::Tab);
    ui.line_is("cat projects/");
    ui.until("its contents", |a| a.tab().unwrap().suggestions.iter().any(|s| s.line == "cat projects/notes.txt "));
    ui.typed("no");
    ui.key(Key::Tab);
    ui.line_is("cat projects/notes.txt ");
    ui.chord(Key::Text("c".into()), |m| m.ctrl = true);
    ui.line_is("");

    // Grey text from history, taken with the right arrow; Up walks back.
    ui.types("echo $");
    ui.until("grey text", |a| a.tab().unwrap().ghost() == Some("((40+2))x"));
    ui.key(Key::Right);
    ui.line_is("echo $((40+2))x");
    ui.chord(Key::Text("u".into()), |m| m.ctrl = true);
    ui.key(Key::Up);
    ui.line_is("echo $((40+2))x");
    ui.key(Key::Down);
    ui.line_is("");

    // A shell started inside this one is where completion looks next.
    ui.typed("bash");
    ui.key(Key::Enter);
    ui.typed("cd projects && echo nested");
    ui.key(Key::Enter);
    ui.until("the nested shell", shows("\nnested"));
    ui.typed("cat not");
    ui.until("its folder", |a| a.tab().unwrap().suggestions.iter().any(|s| s.line == "cat notes.txt "));
    ui.chord(Key::Text("u".into()), |m| m.ctrl = true);
    ui.typed("exit");
    ui.key(Key::Enter);

    // A full-screen program takes the keys, and gives them back.
    ui.typed("less projects/notes.txt /etc/services");
    ui.key(Key::Enter);
    ui.until("less", |a| a.tab().unwrap().frame.alt_screen);
    assert!(!ui.rt.state.tab().unwrap().line.known());
    ui.typed("q");
    ui.until("the prompt again", |a| !a.tab().unwrap().frame.alt_screen);
    ui.typed("ec");
    ui.line_is("ec");
    ui.chord(Key::Text("u".into()), |m| m.ctrl = true);

    // A password prompt is answered in the terminal and never kept.
    ui.typed("read -s -p 'Password: ' p; echo got-${#p}");
    ui.key(Key::Enter);
    ui.until("the prompt is noticed", |a| a.tab().unwrap().secret);
    ui.typed("hunter2");
    ui.key(Key::Enter);
    ui.until("it was received", shows("got-7"));
    assert!(!ui.rt.state.tab().unwrap().facts.history.iter().any(|h| h.contains("hunter2")));

    ui.until("the line is back", |a| !a.tab().unwrap().secret);
    ui.typed("exit");
    ui.key(Key::Enter);
    ui.until("a clean exit closes the tab", |a| a.tabs.is_empty());
}

#[test]
fn hosts_are_added_edited_and_deleted() {
    let mut ui = Ui::new();
    ui.press("welcome-add");
    ui.press("form-save");
    assert_eq!(ui.rt.state.form.as_ref().unwrap().error.as_ref().unwrap().0, "address");
    ui.press("form-address");
    ui.typed("deploy@203.0.113.7:2200");
    ui.press("form-name");
    ui.typed("web");
    ui.press("form-save");
    assert!(ui.rt.state.form.is_none());
    let saved = hosts::load_saved().unwrap();
    assert_eq!((saved.len(), saved[0].name.as_str(), saved[0].address().as_str()), (1, "web", "deploy@203.0.113.7:2200"));
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(hosts::data_dir().join("hosts.json")).unwrap().permissions()) & 0o777, 0o600);

    ui.menu(&format!("more-{}", saved[0].id), "edit");
    ui.press("form-name");
    ui.typed("-2");
    ui.press("form-save");
    assert_eq!(hosts::load_saved().unwrap()[0].name, "web-2");
    ui.menu(&format!("more-{}", saved[0].id), "edit");
    ui.press("form-delete");
    assert_eq!(hosts::load_saved().unwrap().len(), 1, "the first press only asks");
    ui.press("form-delete");
    assert!(hosts::load_saved().unwrap().is_empty());
}

struct Sshd(Child);
impl Drop for Sshd {
    fn drop(&mut self) {
        self.0.kill().ok();
        self.0.wait().ok();
    }
}

fn keygen(path: &Path) {
    assert!(Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(path).status().unwrap().success());
}

#[cfg(windows)]
#[test]
fn powershell_runs_completes_and_is_interrupted() {
    let dir = scratch().join("work");
    fs::create_dir_all(dir.join("projects/my app")).unwrap();
    let mut ui = Ui::new();
    ui.press("welcome-shell");
    ui.until("the prompt", |a| a.tab().is_some_and(|t| !t.facts.commands.is_empty() && !t.cwd.is_empty() && screen(t).contains('>')));
    ui.typed(&format!("cd '{}'", dir.display()));
    ui.key(Key::Enter);
    ui.until("it says where it is", |a| a.tab().unwrap().cwd.ends_with("work"));
    ui.typed("echo ('4'+'2x')");
    ui.key(Key::Enter);
    ui.until("output", shows("42x"));
    ui.typed("cd pro");
    ui.until("the folder", |a| a.tab().unwrap().suggestions.iter().any(|s| s.line == "cd projects\\"));
    ui.key(Key::Tab);
    ui.until("its contents", |a| a.tab().unwrap().suggestions.iter().any(|s| s.line == "cd projects\\my` app\\"));

    // Ctrl+C as Windows sends it: the line goes, then what's running does.
    let ctrl_c = |ui: &mut Ui| ui.chord(Key::Command('c'), |m| (m.ctrl, m.cmd) = (true, true));
    ctrl_c(&mut ui);
    ui.line_is("");
    ui.typed("Start-Sleep 60; echo never");
    ui.key(Key::Enter);
    std::thread::sleep(Duration::from_secs(2));
    let from = Instant::now();
    ctrl_c(&mut ui);
    // Windows can drop what's typed in the instant of a Ctrl+C, so this waits for the prompt.
    ui.until("the prompt after Ctrl+C", |a| screen(a.tab().unwrap()).trim_end().ends_with("work>"));
    ui.typed("echo ('af'+'ter')");
    ui.key(Key::Enter);
    ui.until("the shell is free again", shows("\nafter"));
    assert!(from.elapsed() < Duration::from_secs(30), "it was interrupted, not waited for");
    assert!(!screen(ui.rt.state.tab().unwrap()).contains("\nnever"));
}

#[test]
fn the_switcher_goes_back_and_finds_by_name() {
    let mut ui = Ui::new();
    ui.press("welcome-shell");
    ui.until("the first shell", |a| a.tab().is_some_and(|t| t.connected));
    ui.press("local-shell");
    ui.until("the second", |a| a.tabs.len() == 2 && a.tab().is_some_and(|t| t.connected));
    let ids: Vec<u32> = ui.rt.state.tabs.iter().map(|t| t.id).collect();
    let front = |ui: &Ui| ui.rt.state.tab().unwrap().id;
    assert_eq!(front(&ui), ids[1]);

    // Control-Tab, Return goes to the session before this one, and again comes back.
    for want in [ids[0], ids[1]] {
        ui.chord(Key::Tab, |m| m.ctrl = true);
        assert!(ui.rt.find("switch-query").is_some());
        ui.key(Key::Enter);
        assert!(ui.rt.state.switcher.is_none());
        assert_eq!(front(&ui), want);
    }
    ui.typed("ec");
    ui.line_is("ec");

    // Again and again moves along the list, and wraps; Shift goes back.
    ui.chord(Key::Tab, |m| m.ctrl = true);
    ui.chord(Key::Tab, |m| m.ctrl = true);
    let places = ui.rt.state.places();
    assert_eq!(places[..2], [Place::Session(ids[1]), Place::Session(ids[0])]);
    assert_eq!(ui.rt.state.switcher.as_ref().unwrap().picked, 2 % places.len());
    ui.chord(Key::Tab, |m| (m.ctrl, m.shift) = (true, true));
    assert_eq!(ui.rt.state.switcher.as_ref().unwrap().picked, 1);

    // Typing searches, from the top; an address nobody saved is offered as it is.
    ui.typed("new lo");
    ui.frame();
    assert_eq!(ui.rt.state.places(), [Place::Local]);
    ui.typed("zz@203.0.113.9");
    ui.frame();
    assert!(ui.rt.state.places().is_empty(), "spaces don't make an address");
    ui.key(Key::Escape);
    assert!(ui.rt.state.switcher.is_none(), "Escape leaves everything as it was");
    assert_eq!(front(&ui), ids[1]);
    ui.line_is("ec");
    ui.chord(Key::Command('p'), |m| (m.cmd, m.ctrl, m.shift) = (true, !keys::MAC, !keys::MAC));
    ui.typed("zz@203.0.113.9");
    ui.frame();
    assert_eq!(ui.rt.state.places(), [Place::Address("zz@203.0.113.9".into())]);
}

#[cfg(unix)]
#[test]
fn the_theme_switches_everything_and_is_kept() {
    let _one = SETTINGS.lock().unwrap_or_else(|e| e.into_inner());
    let mut ui = Ui::new();
    ui.press("welcome-shell");
    ui.until("the shell answers", |a| a.tab().is_some_and(|t| !t.cwd.is_empty()));
    ui.typed("printf '\\e[31mred\\e[0m\\n'");
    ui.key(Key::Enter);
    ui.until("output", |a| a.tab().is_some_and(|t| screen(t).lines().any(|l| l == "red")));
    let ink = |ui: &Ui| ui.rt.state.tab().unwrap().frame.rows.iter().find(|r| r.text().trim_end() == "red").unwrap().spans()[0].color;
    assert!(!theme::is_light(), "the test Mac is dark, and that's followed");
    assert_eq!(ink(&ui), Some(theme::ansi(1)));

    ui.press("theme");
    ui.frame();
    ui.frame();
    assert!(theme::is_light());
    assert_eq!(ink(&ui), Some(theme::ansi(1)), "text already on screen is recoloured");
    assert_eq!(hosts::load_settings().theme, theme::Theme::Light);

    // A program that asks is told the background it's really on.
    ui.typed("IFS= read -rs -d '\\' -p $'\\e]11;?\\e\\\\' r; echo \"got ${r:9:14}\"");
    ui.key(Key::Enter);
    ui.until("the background", shows("got fcfc/fbfb/f9f9"));

    ui.press("theme");
    ui.frame();
    assert!(!theme::is_light());
    assert_eq!(hosts::load_settings().theme, theme::Theme::Dark);
}

#[cfg(unix)]
#[test]
fn connects_over_ssh_and_completes_from_the_remote_side() {
    let _one = SETTINGS.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch().join("sshd");
    fs::create_dir_all(dir.join("remote/only-on-remote")).unwrap();
    keygen(&dir.join("host"));
    keygen(&dir.join("user"));
    fs::copy(dir.join("user.pub"), dir.join("authorized")).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let d = dir.display();
    fs::write(dir.join("sshd_config"), format!("Port {port}\nListenAddress 127.0.0.1\nHostKey {d}/host\nAuthorizedKeysFile {d}/authorized\nStrictModes no\nUsePAM no\nPasswordAuthentication no\nPidFile none\n")).unwrap();
    let _sshd = Sshd(Command::new("/usr/sbin/sshd").args(["-D", "-e", "-f"]).arg(dir.join("sshd_config")).stderr(Stdio::null()).spawn().unwrap());
    let from = Instant::now();
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(from.elapsed() < Duration::from_secs(5), "sshd didn't start");
        std::thread::sleep(Duration::from_millis(20));
    }
    fs::write(scratch().join("ssh_config"), format!("Host testbox\n  HostName 127.0.0.1\n  Port {port}\n  IdentityFile {d}/user\n  IdentitiesOnly yes\n  StrictHostKeyChecking ask\n{}", elsewhere(&scratch()))).unwrap();

    let mut ui = Ui::new();
    ui.press("host-config:testbox");
    ui.until("the host key question", |a| a.tab().unwrap().secret);
    ui.typed("yes");
    ui.key(Key::Enter);
    ui.until("connected", |a| a.tab().unwrap().connected);
    ui.until("the host answers", |a| !a.tab().unwrap().cwd.is_empty());
    ui.until("the command line", |a| !a.tab().unwrap().raw());
    ui.typed(&format!("cd '{d}/remote' && echo in-$(basename \"$PWD\")"));
    ui.key(Key::Enter);
    ui.until("the command ran there", shows("in-remote"));
    ui.typed("cd on");
    ui.until("the remote folder", |a| a.tab().unwrap().suggestions.iter().any(|s| s.line == "cd only-on-remote/"));
    assert!(ui.rt.state.tab().unwrap().cwd.ends_with("sshd/remote"), "its directory was read over the same connection");
    ui.chord(Key::Text("u".into()), |m| m.ctrl = true);

    // Losing the connection keeps the tab, says so, and offers a way back.
    drop(_sshd);
    ui.typed("exit 3");
    ui.key(Key::Enter);
    ui.until("the end is reported", |a| a.tab().is_some_and(|t| t.ended == Some(Some(3))));
    assert!(ui.rt.find("reconnect").is_some());
}

#[test]
fn dialogs_close_before_the_session_behind_them() {
    let mut ui = Ui::new();
    ui.press("welcome-shell");
    ui.until("the shell", |a| a.tab().is_some_and(|t| t.connected));
    let close = |ui: &mut Ui| {
        ui.rt.update(|s, tx| s.close_front(tx));
        ui.frame();
    };
    ui.chord(Key::Tab, |m| m.ctrl = true);
    close(&mut ui);
    assert!(ui.rt.state.switcher.is_none() && ui.rt.state.tabs.len() == 1);
    ui.press("add-host");
    close(&mut ui);
    assert!(ui.rt.state.form.is_none() && ui.rt.state.tabs.len() == 1);
    close(&mut ui);
    assert!(ui.rt.state.tabs.is_empty());
}

#[test]
fn an_exact_name_wins_and_a_new_address_is_always_offered() {
    let mut ui = Ui::new();
    let host = |a: &str, n: &str| hosts::validate(n, a, "", "", "").unwrap();
    ui.rt.state.saved = vec![host("192.0.2.12", "web-old"), host("192.0.2.13", "web")];
    ui.chord(Key::Tab, |m| m.ctrl = true);
    ui.typed("192.0.2.1");
    ui.frame();
    assert_eq!(ui.rt.state.places().last(), Some(&Place::Address("192.0.2.1".into())));
    ui.key(Key::Escape);
    let first = |q: &str| ui.rt.state.saved.iter().find(|h| h.is_called(q)).map(|h| h.name.clone());
    assert_eq!((first("web"), first("we")), (Some("web".into()), None));
}

#[cfg(unix)]
#[test]
fn hosts_still_complete_after_a_command_and_a_paste_adds_to_the_line() {
    let mut ui = Ui::new();
    ui.rt.state.saved = vec![hosts::validate("bastion", "192.0.2.9", "", "", "").unwrap()];
    ui.rt.state.connect(None);
    ui.until("the shell", |a| a.tab().is_some_and(|t| !t.cwd.is_empty()));
    ui.types("cd /usr");
    ui.key(Key::Enter);
    ui.until("the folder", |a| a.tab().unwrap().cwd == "/usr");
    ui.types("ssh bas");
    assert!(ui.rt.state.tab().unwrap().suggestions.iter().any(|s| s.line == "ssh bastion "));
    ui.rt.update(|s, tx| crate::app::paste(s.tab_mut().unwrap(), "tion", tx));
    ui.frame();
    ui.line_is("ssh bastion");
}

/// Like many menus, this one draws in place rather than taking over the screen.
#[cfg(unix)]
const MENU: &str = r#"#!/bin/bash
at=1; printf '\e[?25l'
while :; do
  printf '\rpicked %s ' $at
  IFS= read -rsn1 k
  if [ "$k" = $'\e' ]; then read -rsn2 r; [ "$r" = '[B' ] && at=$((at+1)); [ "$r" = '[A' ] && at=$((at-1))
  elif [ -z "$k" ]; then printf '\e[?25h\nchose %s\n' $at; exit; fi
done
"#;

#[cfg(unix)]
#[test]
fn a_menu_drawn_in_place_has_every_key() {
    let menu = scratch().join("menu.sh");
    fs::write(&menu, MENU).unwrap();
    let mut ui = Ui::new();
    ui.press("welcome-shell");
    ui.until("the shell answers", |a| a.tab().is_some_and(|t| !t.facts.commands.is_empty()));
    ui.types(&format!("bash '{}'", menu.display()));
    ui.key(Key::Enter);
    ui.until("the menu", shows("picked 1"));
    for (key, n) in [(Key::Down, 2), (Key::Down, 3), (Key::Up, 2)] {
        ui.key(key);
        ui.until("the arrow", shows(&format!("picked {n}")));
    }
    assert!(!ui.rt.state.tab().unwrap().list_open() && ui.rt.find("suggestions").is_none());
    ui.key(Key::Enter);
    ui.until("Return", shows("chose 2"));

    // Completion is back at once, beside the cursor.
    ui.types("ec");
    ui.until("the list", |a| a.tab().unwrap().list_open());
    assert!(ui.rt.find("suggestions").is_some());
    ui.key(Key::Escape);
    assert!(ui.rt.find("suggestions").is_none());
    ui.typed("ho o");
    ui.key(Key::Backspace);
    ui.typed("k-$((1+1))");
    ui.line_is("echo k-$((1+1))");
    ui.key(Key::Enter);
    ui.until("it ran as typed", shows("\nk-2"));
}

#[test]
fn the_side_panel_narrows_to_tiles_and_stays_that_way() {
    let _one = SETTINGS.lock().unwrap_or_else(|e| e.into_inner());
    let mut ui = Ui::new();
    let host = |a: &str, n: &str| hosts::Host { id: n.into(), ..hosts::validate(n, a, "", "", "").unwrap() };
    let mut all: Vec<_> = (0..theme::TILES.len()).map(|i| host("192.0.2.12", &format!("web-{i}"))).collect();
    all.push(host("git@example.com", "forge"));
    ui.rt.state.saved = all;
    ui.frame();
    let tiles = ui.rt.state.tiles();
    let mut seen: Vec<_> = tiles.values().collect();
    seen.sort();
    seen.dedup();
    assert_eq!((seen.len(), tiles.contains_key("forge")), (theme::TILES.len(), false), "a colour each, and none for git");

    ui.press("filter");
    ui.typed("web-3");
    assert!(ui.rt.find("host-web-3").is_some() && ui.rt.find("host-web-1").is_none());
    let wide = ui.rt.state.area.0;
    ui.press("rail");
    ui.frame();
    assert!(ui.rt.find("host-web-1").is_some() && ui.rt.find("filter").is_none(), "the search doesn't go on, unseen");
    assert!(hosts::load_settings().rail);

    // A message in front of the buttons doesn't take their clicks.
    ui.rt.state.say("Password copied");
    ui.frame();
    ui.press("rail-search");
    assert!(ui.rt.state.switcher.is_some(), "toast {:?}, at {:?}, form {}, rail {}", ui.rt.state.toast, ui.rt.find("rail-search"), ui.rt.state.form.is_some(), ui.rt.state.rail);
    ui.key(Key::Escape);
    ui.press("local-shell");
    ui.until("the shell", |a| a.tab().is_some_and(|t| t.connected));
    let narrow = ui.rt.state.area.0;
    ui.chord(Key::Command('b'), |m| (m.cmd, m.ctrl, m.shift) = (true, !keys::MAC, !keys::MAC));
    ui.frame();
    assert!(!ui.rt.state.rail && !hosts::load_settings().rail);
    assert!(narrow > ui.rt.state.area.0 && wide <= narrow, "the terminal has the room");
    ui.typed("ec");
    ui.line_is("ec");
}

/// Not a test by itself: `ssh` runs it, in the tests that log in with a password.
#[cfg(target_os = "macos")]
#[test]
fn answers_ssh() {
    let (Ok(account), Ok(asked)) = (std::env::var(crate::vault::ACCOUNT), std::env::var("SHELDOCK_ASKED")) else { return };
    if let Some(a) = crate::vault::answer(&account, &asked) {
        println!("ANSWER:{a}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_saved_password_is_given_once_and_never_written_down() {
    use crate::vault;
    let _one = SETTINGS.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch().join("sshd-password");
    fs::create_dir_all(&dir).unwrap();
    keygen(&dir.join("host"));
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let d = dir.display();
    // Not being root it can check nobody's password, so it turns every one down.
    fs::write(dir.join("sshd_config"), format!("Port {port}\nListenAddress 127.0.0.1\nHostKey {d}/host\nStrictModes no\nUsePAM no\nPubkeyAuthentication no\nKbdInteractiveAuthentication no\nPasswordAuthentication yes\nPidFile none\n")).unwrap();
    let _sshd = Sshd(Command::new("/usr/sbin/sshd").args(["-D", "-e", "-f"]).arg(dir.join("sshd_config")).stderr(Stdio::null()).spawn().unwrap());
    let from = Instant::now();
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(from.elapsed() < Duration::from_secs(5), "sshd didn't start");
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut ui = Ui::new();
    let host = hosts::Host { id: "pw".into(), ..hosts::validate("box", &format!("someone@127.0.0.1:{port}"), "", "", "").unwrap() };
    ui.rt.state.saved = vec![host.clone()];
    ui.frame();
    ui.menu("more-pw", "password");
    ui.press("form-save");
    assert_eq!(ui.rt.state.form.as_ref().unwrap().error.as_ref().unwrap().0, "password", "it wants one");
    ui.press("form-password");
    ui.typed("hunter2 é");
    ui.key(Key::Enter);
    assert!(ui.rt.state.form.is_none() && ui.rt.state.has_password(&host));
    let account = format!("someone@127.0.0.1:{port}");
    assert_eq!(vault::get(&account).as_deref(), Ok("hunter2 é"));
    let settings = fs::read_to_string(hosts::data_dir().join("settings.json")).unwrap();
    assert!(settings.contains(&account) && !settings.contains("hunter2"), "only whose it is is written down");

    ui.press("host-pw");
    ui.until("the host key question, in the terminal", |a| a.tab().unwrap().secret);
    assert!(!ui.rt.state.tab().unwrap().wants_password && ui.rt.find("copy-password").is_none());
    ui.typed("yes");
    ui.key(Key::Enter);
    ui.until("being asked, once the saved one is refused", |a| a.tab().unwrap().wants_password);
    let seen = screen(ui.rt.state.tab().unwrap());
    assert!(seen.contains("The saved password wasn't accepted.") && !seen.contains("hunter2"), "{seen}");
    assert_eq!(seen.matches("'s password:").count(), 1, "{seen}");
    ui.press("copy-password");
    assert!(ui.rt.state.toast.as_ref().is_some_and(|t| t.0.starts_with("Password copied")));
    // Focus is back in the terminal, to paste or type there.
    ui.typed("typed-one");
    ui.key(Key::Enter);
    ui.until("being asked again", |a| screen(a.tab().unwrap()).matches("'s password:").count() == 2);
    assert!(!screen(ui.rt.state.tab().unwrap()).contains("typed-one"), "what's typed doesn't show");
    assert!(ui.rt.find("copy-password").is_some());

    ui.menu("more-pw", "forget");
    assert!(!ui.rt.state.has_password(&host) && vault::get(&account).is_err() && ui.rt.find("copy-password").is_none());
}

/// A program listening on a port of its own, which can be deaf to being asked to end.
struct Listener(Child, u16);

impl Listener {
    fn new(deaf: bool) -> Listener {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let (exe, code) = if cfg!(windows) {
            ("powershell.exe", format!("$l=[Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,{port});$l.Start();Start-Sleep 300"))
        } else {
            ("/usr/bin/perl", format!("use IO::Socket::INET; $SIG{{TERM}}='IGNORE' if {}; my $l=IO::Socket::INET->new(LocalAddr=>'127.0.0.1',LocalPort=>{port},Listen=>1) or die; sleep 300", u8::from(deaf)))
        };
        let child = Command::new(exe).args([if cfg!(windows) { "-Command" } else { "-e" }, &code]).stdin(Stdio::null()).spawn().unwrap();
        Listener(child, port)
    }
    fn key(&self) -> String {
        format!("port-tcp-{}-{}", self.1, self.0.id())
    }
    fn listed(&self, a: &App) -> bool {
        a.monitor.ports.iter().flatten().any(|p| p.port == self.1 && p.pid == self.0.id())
    }
    fn runs(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.0.kill().ok();
        self.0.wait().ok();
    }
}

#[test]
fn a_port_is_freed_once_confirmed() {
    let mut l = Listener::new(false);
    let mut ui = Ui::new();
    ui.press("ports");
    ui.until("the port", |a| l.listed(a));
    // Rows can be scrolled out of reach, so leave only this one.
    ui.typed(&l.1.to_string());
    let p = ui.rt.state.monitor.ports.iter().flatten().find(|p| p.port == l.1).unwrap().clone();
    assert!(p.ours && !p.open && p.command.contains(&l.1.to_string()), "{p:?}");

    // Return, pressed without looking, Escape and Cancel all end nothing.
    ui.press(&l.key());
    ui.key(Key::Enter);
    assert!(l.runs() && ui.rt.state.ending.as_ref().is_none_or(|e| e.asked.is_none()));
    ui.key(Key::Escape);
    assert!(ui.rt.state.ending.is_none() && l.runs());
    ui.press(&l.key());
    ui.press("end-cancel");
    assert!(ui.rt.state.ending.is_none() && l.runs());

    ui.press(&l.key());
    ui.press("end-confirm");
    ui.until("it ended", |a| a.ending.is_none());
    assert!(!l.listed(&ui.rt.state));
    assert_eq!(ui.rt.state.toast.as_ref().unwrap().0, format!("{} ended. Port {} is free", p.name, l.1));
    l.0.wait().unwrap();
}

#[cfg(unix)]
#[test]
fn a_program_that_wont_end_is_only_forced_when_asked_again() {
    let mut l = Listener::new(true);
    let mut ui = Ui::new();
    ui.press("ports");
    ui.until("the port", |a| l.listed(a));
    ui.typed(&l.1.to_string());
    ui.press(&l.key());
    ui.press("end-confirm");
    ui.until("it won't", |a| a.ending.as_ref().is_some_and(|e| e.stuck));
    assert!(l.runs());
    ui.press("end-confirm");
    ui.until("it's gone", |a| a.ending.is_none());
    l.0.wait().unwrap();
}

#[test]
fn resources_are_read_until_the_page_is_left() {
    let mut ui = Ui::new();
    ui.press("welcome-shell");
    ui.until("the shell", |a| a.tab().is_some_and(|t| t.connected));
    ui.press("resources");
    ui.until("readings", |a| a.monitor.usage.len() > 2);
    let now = ui.rt.state.monitor.usage.back().unwrap().clone();
    assert!(now.memory > 0 && now.memory_total >= now.memory && now.processes.len() > 5);
    for card in ["card-cpu", "card-memory", "card-network", "card-disk", "card-storage"] {
        assert!(ui.rt.find(card).is_some(), "{card}");
    }
    // Command-W leaves the page, not the session under it, which then has the keys again.
    ui.chord(Key::Command('w'), |m| (m.cmd, m.shift) = (true, !keys::MAC));
    assert!(ui.rt.state.page.is_none() && ui.rt.state.monitor.usage.is_empty());
    assert_eq!(ui.rt.state.tabs.len(), 1);
    #[cfg(unix)]
    ui.types("ls");
}
