//! Saved passwords. They're kept in the Mac's Keychain and nowhere else; the app's own files only
//! say which hosts have one, and for which `user@host:port`.
//!
//! `ssh` takes a password from a program it runs, its "askpass", and that's this same program. So
//! a password is never typed into a terminal, where a host could have asked for it. It's given
//! once a session, and only to `ssh`'s own question for the user and host it was saved for. Every
//! other question is put to the user, in the terminal, as `ssh` would have.
#![cfg_attr(not(target_os = "macos"), allow(dead_code, unused_variables))]

use std::path::Path;

/// Windows has no Keychain, and its older `ssh` can't be told to use an askpass.
pub const AVAILABLE: bool = cfg!(target_os = "macos");

/// In the environment of `ssh`: whose password this is, and a file that says it has been given.
pub const ACCOUNT: &str = "SHELDOCK_ASKPASS";
const GIVEN: &str = "SHELDOCK_ASKPASS_GIVEN";

/// What `ssh` needs to be told to ask us.
pub fn env(account: &str, given: &Path) -> Vec<(String, String)> {
    #[cfg(not(test))]
    let ask = std::env::current_exe().unwrap_or_default();
    #[cfg(test)]
    let ask = crate::hosts::data_dir().join("askpass");
    let text = |p: &Path| p.to_string_lossy().into_owned();
    vec![
        ("SSH_ASKPASS".into(), text(&ask)),
        ("SSH_ASKPASS_REQUIRE".into(), "force".into()),
        (ACCOUNT.into(), account.into()),
        (GIVEN.into(), text(given)),
    ]
}

/// Whether `prompt` is `ssh` asking for this account's password: `me@host's password:`, or what
/// the host asks, which `ssh` puts `(me@host)` before.
fn is_for(prompt: &str, account: &str) -> bool {
    let Some((who, _)) = account.rsplit_once(':') else { return false };
    let p = prompt.trim();
    if p == format!("{who}'s password:") {
        return true;
    }
    p.strip_prefix(&format!("({who}) ")).is_some_and(|q| {
        let q = q.to_lowercase();
        q == "password:" || (q.starts_with("password for ") && q.ends_with(':'))
    })
}

#[cfg(target_os = "macos")]
mod keychain {
    use security_framework::os::macos::keychain::SecKeychain;

    const SERVICE: &str = "Sheldock";

    fn open() -> Result<SecKeychain, String> {
        // Tests mustn't touch the real one.
        #[cfg(any(test, debug_assertions))]
        if let Some(p) = std::env::var_os("SHELDOCK_KEYCHAIN") {
            return SecKeychain::open(p).map_err(|e| e.to_string());
        }
        SecKeychain::default().map_err(|e| format!("Can't open the Keychain: {e}"))
    }

    pub fn set(account: &str, password: &str) -> Result<(), String> {
        open()?.set_generic_password(SERVICE, account, password.as_bytes()).map_err(|e| format!("The Keychain didn't save it: {e}"))
    }

    pub fn get(account: &str) -> Result<String, String> {
        let (p, _) = open()?.find_generic_password(SERVICE, account).map_err(|e| format!("The Keychain didn't give the password: {e}"))?;
        String::from_utf8(p.to_vec()).map_err(|_| "That password isn't text".into())
    }

    pub fn delete(account: &str) -> Result<(), String> {
        const NOT_FOUND: i32 = -25300;
        match open()?.find_generic_password(SERVICE, account) {
            Ok((_, item)) => item.delete(),
            Err(e) if e.code() == NOT_FOUND => {}
            Err(e) => return Err(format!("The Keychain didn't delete it: {e}")),
        }
        Ok(())
    }
}
#[cfg(target_os = "macos")]
pub use keychain::{delete, get, set};

#[cfg(not(target_os = "macos"))]
mod none {
    const NO: &str = "Passwords can only be saved on a Mac";
    pub fn set(_: &str, _: &str) -> Result<(), String> { Err(NO.into()) }
    pub fn get(_: &str) -> Result<String, String> { Err(NO.into()) }
    pub fn delete(_: &str) -> Result<(), String> { Err(NO.into()) }
}
#[cfg(not(target_os = "macos"))]
pub use none::{delete, get, set};

/// Answers one question from `ssh`, or gives nothing when it's refused.
#[cfg(target_os = "macos")]
pub fn answer(account: &str, prompt: &str) -> Option<String> {
    use std::io::Write;
    let kind = std::env::var("SSH_ASKPASS_PROMPT").unwrap_or_default();
    if kind == "none" {
        // Something to read, like "touch your security key": `ssh` ends this when it's done.
        writeln!(std::fs::File::options().write(true).open("/dev/tty").ok()?, "{prompt}").ok()?;
        loop {
            unsafe { libc::pause() };
        }
    }
    let mut before = "";
    if is_for(prompt, account) {
        let given = std::env::var_os(GIVEN)?;
        // Once: a wrong password sent again and again gets an address banned.
        if std::fs::File::options().write(true).create_new(true).open(given).is_err() {
            before = "The saved password wasn't accepted.\n";
        } else {
            match get(account) {
                Ok(p) => return Some(p),
                Err(_) => before = "The Keychain didn't give the saved password.\n",
            }
        }
    }
    let typed = ask(&format!("{before}{prompt}"), prompt.contains("yes/no") || kind == "confirm").ok()?;
    (kind != "confirm" || typed.eq_ignore_ascii_case("yes")).then_some(typed)
}

/// Asks in the terminal `ssh` is in, showing what's typed only when it's no secret.
#[cfg(target_os = "macos")]
fn ask(prompt: &str, echo: bool) -> std::io::Result<String> {
    use std::io::{BufRead, BufReader, Write};
    use std::os::fd::AsRawFd;
    let mut tty = std::fs::File::options().read(true).write(true).open("/dev/tty")?;
    let fd = tty.as_raw_fd();
    let mut was = unsafe { std::mem::zeroed::<libc::termios>() };
    if unsafe { libc::tcgetattr(fd, &mut was) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut now = was;
    now.c_lflag |= libc::ICANON | libc::ISIG;
    if echo { now.c_lflag |= libc::ECHO } else { now.c_lflag &= !libc::ECHO }
    // Set before the question shows, so nothing typed after it can be seen.
    unsafe { libc::tcsetattr(fd, libc::TCSAFLUSH, &now) };
    let mut line = String::new();
    let read = write!(tty, "{prompt}").and_then(|()| BufReader::new(&tty).read_line(&mut line));
    unsafe { libc::tcsetattr(fd, libc::TCSAFLUSH, &was) };
    if !echo {
        writeln!(tty)?;
    }
    if read? == 0 {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    Ok(line.trim_end_matches(['\n', '\r']).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_goes_only_to_its_own_host() {
        let a = "deploy@203.0.113.7:22";
        for p in ["deploy@203.0.113.7's password: ", "(deploy@203.0.113.7) Password:", "(deploy@203.0.113.7) Password for deploy@web:"] {
            assert!(is_for(p, a), "{p}");
        }
        for p in [
            "admin@bastion's password: ",
            "root@203.0.113.7's password: ",
            "(admin@bastion) deploy@203.0.113.7's password: ",
            "(deploy@203.0.113.7) Verification code: ",
            "(deploy@203.0.113.7) New password: ",
            "Enter passphrase for key '/k': ",
            "Are you sure you want to continue connecting (yes/no/[fingerprint])? ",
            "Password:",
        ] {
            assert!(!is_for(p, a), "{p}");
        }
        assert!(is_for("me@fe80::1's password: ", "me@fe80::1:22"));
    }
}
