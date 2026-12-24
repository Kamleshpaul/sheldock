//! The whole app without a window: real shells, and a real sshd on a spare port.
#![cfg_attr(windows, allow(dead_code, unused_imports))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Once;
use std::time::{Duration, Instant};

use rune::{Env, Key, KeyEvent, Mods, Runtime};

use crate::app::{App, Place, Tab};
use crate::{hosts, keys, theme};

fn scratch() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sheldock-e2e-{}", std::process::id()));
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("ssh_config"), "").unwrap();
        // Before any test starts a thread that reads them.
        unsafe {
            std::env::set_var("SHELDOCK_DATA", dir.join("data"));
            std::env::set_var("SHELDOCK_SSH_CONFIG", dir.join("ssh_config"));
            std::env::set_var("SHELL", "/bin/bash");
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
    fn line(&self) -> &str {
        &self.rt.state.tab().unwrap().input.text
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
    assert_eq!(ui.line(), "", "the line clears once run");
    ui.typed("echo $((40+2))x");
    ui.key(Key::Enter);
    ui.until("output", shows("42x"));
    ui.until("the folder shown follows, with nothing typed", |a| a.tab().unwrap().cwd.ends_with("/work"));

    // Paths come from where the shell is now, a folder leading on to its contents.
    ui.typed("cat pro");
    ui.until("the folder", |a| a.tab().unwrap().suggestions.iter().any(|s| s.line == "cat projects/"));
    ui.key(Key::Tab);
    assert_eq!(ui.line(), "cat projects/");
    ui.until("its contents", |a| a.tab().unwrap().suggestions.iter().any(|s| s.line == "cat projects/notes.txt "));
    ui.typed("no");
    ui.key(Key::Tab);
    assert_eq!(ui.line(), "cat projects/notes.txt ");
    ui.chord(Key::Text("c".into()), |m| m.ctrl = true);
    assert_eq!(ui.line(), "", "Ctrl-C drops the line");

    // Grey text from history, taken with the right arrow; Up walks back.
    ui.typed("echo $");
    assert_eq!(ui.rt.state.tab().unwrap().ghost.as_deref(), Some("((40+2))x"));
    ui.key(Key::Right);
    assert_eq!(ui.line(), "echo $((40+2))x");
    ui.chord(Key::Text("u".into()), |m| m.ctrl = true);
    ui.key(Key::Up);
    assert_eq!(ui.line(), "echo $((40+2))x");
    ui.key(Key::Down);
    assert_eq!(ui.line(), "");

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
    assert!(ui.rt.find("composer").is_none());
    ui.typed("q");
    ui.until("the prompt again", |a| !a.tab().unwrap().frame.alt_screen);
    ui.typed("ec");
    assert_eq!(ui.line(), "ec", "focus came back to the line");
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

    ui.press(&format!("edit-{}", saved[0].id));
    ui.press("form-name");
    ui.typed("-2");
    ui.press("form-save");
    assert_eq!(hosts::load_saved().unwrap()[0].name, "web-2");
    ui.press(&format!("edit-{}", saved[0].id));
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
    assert_eq!(ui.line(), "");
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
    assert_eq!(ui.line(), "ec", "typing goes to the session it went to");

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
    assert_eq!((front(&ui), ui.line()), (ids[1], "ec"));
    ui.chord(Key::Command('p'), |m| (m.cmd, m.ctrl, m.shift) = (true, !keys::MAC, !keys::MAC));
    ui.typed("zz@203.0.113.9");
    ui.frame();
    assert_eq!(ui.rt.state.places(), [Place::Address("zz@203.0.113.9".into())]);
}

#[cfg(unix)]
#[test]
fn the_theme_switches_everything_and_is_kept() {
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
    fs::write(scratch().join("ssh_config"), format!("Host testbox\n  HostName 127.0.0.1\n  Port {port}\n  IdentityFile {d}/user\n  IdentitiesOnly yes\n  UserKnownHostsFile {d}/known\n  StrictHostKeyChecking ask\n")).unwrap();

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
fn hosts_still_complete_after_a_command_and_a_paste_goes_to_the_line() {
    let mut ui = Ui::new();
    ui.rt.state.saved = vec![hosts::validate("bastion", "192.0.2.9", "", "", "").unwrap()];
    ui.rt.state.connect(None);
    ui.until("the shell", |a| a.tab().is_some_and(|t| !t.cwd.is_empty()));
    ui.typed("cd /usr");
    ui.key(Key::Enter);
    ui.until("the folder", |a| a.tab().unwrap().cwd == "/usr");
    ui.typed("ssh bas");
    assert!(ui.rt.state.tab().unwrap().suggestions.iter().any(|s| s.line == "ssh bastion "));
    ui.rt.update(|s, tx| crate::app::paste(s.tab_mut().unwrap(), "tion", tx));
    ui.frame();
    assert_eq!(ui.line(), "ssh bastion");
}
