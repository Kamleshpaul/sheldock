//! Hosts: the ones Sheldock saves itself, and the ones it reads (never writes) from `~/.ssh/config`.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::theme::Theme;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Host {
    pub id: String,
    pub name: String,
    pub hostname: String,
    pub user: String,
    pub port: Option<u16>,
    pub identity: String,
    pub jump: String,
    /// Came from `~/.ssh/config`: connect by alias so every option there applies.
    #[serde(skip)]
    pub from_config: bool,
}

impl Host {
    /// `user@host:port`, leaving out what isn't set.
    pub fn address(&self) -> String {
        let mut out = String::new();
        if !self.user.is_empty() {
            out.push_str(&self.user);
            out.push('@');
        }
        match self.port.filter(|p| *p != 22) {
            Some(p) if self.hostname.contains(':') => out.push_str(&format!("[{}]:{p}", self.hostname)),
            Some(p) => out.push_str(&format!("{}:{p}", self.hostname)),
            None => out.push_str(&self.hostname),
        }
        out
    }

    /// A git server: it takes pushes and pulls, and has no shell to open.
    pub fn is_git(&self) -> bool {
        self.user == "git"
    }

    /// Two characters to know it by: its first and last words' initials, or how its one word starts.
    pub fn initials(&self) -> String {
        let words: Vec<&str> = self.name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        let two: String = match words[..] {
            [] => "?".into(),
            [one] => one.chars().take(2).collect(),
            [first, .., last] => first.chars().take(1).chain(last.chars().take(1)).collect(),
        };
        two.to_lowercase()
    }

    /// The arguments that name this host to `ssh`, destination last.
    pub fn ssh_args(&self) -> Vec<String> {
        let mut a = Vec::new();
        if self.from_config {
            a.extend(["--".into(), self.name.clone()]);
            return a;
        }
        if !self.user.is_empty() {
            a.extend(["-l".into(), self.user.clone()]);
        }
        if let Some(p) = self.port {
            a.extend(["-p".into(), p.to_string()]);
        }
        if !self.identity.is_empty() {
            a.extend(["-i".into(), expand_home(&self.identity)]);
        }
        if !self.jump.is_empty() {
            a.extend(["-J".into(), self.jump.clone()]);
        }
        a.extend(["--".into(), self.hostname.clone()]);
        a
    }

    /// Whether that's this host's whole name or address, not just part of it.
    pub fn is_called(&self, query: &str) -> bool {
        let q = query.trim();
        self.name.eq_ignore_ascii_case(q) || self.address().eq_ignore_ascii_case(q)
    }

    pub fn matches(&self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        q.is_empty()
            || self.name.to_lowercase().contains(&q)
            || self.address().to_lowercase().contains(&q)
    }
}

/// What's wrong with a form, by field, or the host it describes.
pub fn validate(name: &str, address: &str, port: &str, identity: &str, jump: &str) -> Result<Host, (&'static str, String)> {
    let address = address.trim();
    let address = address.strip_prefix("ssh ").unwrap_or(address).trim();
    let (user, rest) = match address.rsplit_once('@') {
        Some((u, h)) => (u.trim(), h.trim()),
        None => ("", address),
    };
    // `host:22` is a port, `fe80::1` is an IPv6 address, and `[fe80::1]:22` is both.
    let bracketed = rest.strip_prefix('[').and_then(|r| r.split_once(']')).filter(|(_, p)| p.is_empty() || p.starts_with(':'));
    let (hostname, inline_port) = match rest.rsplit_once(':') {
        _ if bracketed.is_some() => bracketed.map(|(h, p)| (h, p.trim_start_matches(':'))).unwrap_or_default(),
        Some((h, p)) if !h.contains(':') && !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) => (h, p),
        _ => (rest, ""),
    };
    let bad = |s: &str| s.starts_with('-') || s.chars().any(|c| c.is_whitespace() || c.is_control());
    if hostname.is_empty() {
        return Err(("address", "Enter a host, like deploy@203.0.113.7".into()));
    }
    if bad(hostname) || bad(user) {
        return Err(("address", "A host can't contain spaces or start with a dash".into()));
    }
    let port = if port.trim().is_empty() { inline_port } else { port.trim() };
    let port = match port {
        "" => None,
        p => match p.parse::<u16>() {
            Ok(n) if n > 0 => Some(n),
            _ => return Err(("port", "Use a number from 1 to 65535".into())),
        },
    };
    let identity = identity.trim();
    if !identity.is_empty() && !Path::new(&expand_home(identity)).is_file() {
        return Err(("identity", format!("No key file at {identity}")));
    }
    let jump = jump.trim();
    if bad(jump) {
        return Err(("jump", "Use user@host, with no spaces".into()));
    }
    let name = name.trim();
    Ok(Host {
        id: String::new(),
        name: if name.is_empty() { hostname.to_owned() } else { name.to_owned() },
        hostname: hostname.to_owned(),
        user: user.to_owned(),
        port,
        identity: identity.to_owned(),
        jump: jump.to_owned(),
        from_config: false,
    })
}

pub fn home() -> PathBuf {
    std::env::home_dir().filter(|h| !h.as_os_str().is_empty()).unwrap_or_else(|| "/".into())
}

pub fn expand_home(p: &str) -> String {
    match p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\").filter(|_| cfg!(windows))) {
        Some(rest) => home().join(rest).to_string_lossy().into_owned(),
        None => p.to_owned(),
    }
}

/// Where Sheldock keeps its own files. `SHELDOCK_DATA` moves it, for tests.
pub fn data_dir() -> PathBuf {
    std::env::var_os("SHELDOCK_DATA").map(PathBuf::from).unwrap_or_else(|| match std::env::var_os("APPDATA").filter(|_| cfg!(windows)) {
        Some(d) => PathBuf::from(d).join("Sheldock"),
        None => home().join("Library/Application Support/Sheldock"),
    })
}

/// Makes a folder only its owner can open. On Windows, the user's profile already is.
pub fn private_dir(dir: &Path) -> std::io::Result<()> {
    let mut b = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.recursive(true).create(dir)
}

/// Writes a private file whole: a crash leaves the old one, not half of the new one.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        private_dir(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let mut o = fs::OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.write(true).create(true).truncate(true).open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    // Windows won't rename a file that's still open.
    drop(f);
    fs::rename(tmp, path)
}

/// The saved hosts. A file that can't be parsed is an error, so a later save can't wipe it.
pub fn load_saved() -> Result<Vec<Host>, String> {
    let path = data_dir().join("hosts.json");
    match fs::read(&path) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{} is damaged: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("Can't read {}: {e}", path.display())),
    }
}

pub fn save(hosts: &[Host]) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(hosts).map_err(|e| e.to_string())?;
    write_private(&data_dir().join("hosts.json"), &json).map_err(|e| format!("Couldn't save hosts: {e}"))
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: Theme,
    /// The side panel is narrowed to tiles.
    pub rail: bool,
    /// Which hosts have a password in the Keychain, by id, and the `user@host:port` it's for.
    pub passwords: BTreeMap<String, String>,
}

/// Missing or damaged settings are the defaults: there's nothing in them to lose.
pub fn load_settings() -> Settings {
    fs::read(data_dir().join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save_settings(s: &Settings) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(s).map_err(|e| e.to_string())?;
    write_private(&data_dir().join("settings.json"), &json).map_err(|e| format!("Couldn't save settings: {e}"))
}

pub fn config_path() -> PathBuf {
    std::env::var_os("SHELDOCK_SSH_CONFIG").map(PathBuf::from).unwrap_or_else(|| home().join(".ssh/config"))
}

pub fn load_config() -> Vec<Host> {
    let mut out = Vec::new();
    read_config(&config_path(), 0, &mut out);
    out
}

fn read_config(path: &Path, depth: usize, out: &mut Vec<Host>) {
    if depth > 8 {
        return;
    }
    let Ok(text) = fs::read_to_string(path) else { return };
    // The hosts the current `Host` line opened.
    let mut open: Vec<usize> = Vec::new();
    for line in text.lines() {
        let Some((key, args)) = directive(line) else { continue };
        let first = args.first().cloned().unwrap_or_default();
        match key.as_str() {
            "include" => {
                for a in &args {
                    for p in expand_include(a) {
                        read_config(&p, depth + 1, out);
                    }
                }
            }
            "match" => open.clear(),
            "host" => {
                open.clear();
                for a in args {
                    if a.contains(['*', '?', '!']) || a.starts_with('-') || out.iter().any(|h| h.name == a) {
                        continue;
                    }
                    open.push(out.len());
                    out.push(Host { id: format!("config:{a}"), hostname: a.clone(), name: a, from_config: true, ..Host::default() });
                }
            }
            _ => {
                for &i in &open {
                    let h = &mut out[i];
                    // ssh keeps the first value it sees for each option.
                    match key.as_str() {
                        "hostname" if h.hostname == h.name => h.hostname = first.replace("%h", &h.name),
                        "user" if h.user.is_empty() => h.user = first.clone(),
                        "port" if h.port.is_none() => h.port = first.parse().ok(),
                        "identityfile" if h.identity.is_empty() => h.identity = first.clone(),
                        "proxyjump" if h.jump.is_empty() => h.jump = first.clone(),
                        _ => {}
                    }
                }
            }
        }
    }
}

/// `Key value "quoted value"` or `Key=value`.
fn directive(line: &str) -> Option<(String, Vec<String>)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let end = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let rest = line[end..].trim_start().trim_start_matches('=').trim();
    let (mut args, mut cur, mut quoted) = (Vec::new(), String::new(), false);
    for c in rest.chars() {
        match c {
            '"' => quoted = !quoted,
            '#' if !quoted && cur.is_empty() => break,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    Some((line[..end].to_lowercase(), args))
}

/// Includes are relative to `~/.ssh`, and may glob their last component.
fn expand_include(pattern: &str) -> Vec<PathBuf> {
    let p = expand_home(pattern);
    let p = if Path::new(&p).is_absolute() { PathBuf::from(p) } else { home().join(".ssh").join(p) };
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !name.contains(['*', '?']) {
        return vec![p];
    }
    let Some(dir) = p.parent() else { return Vec::new() };
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| glob(name.as_bytes(), e.file_name().to_string_lossy().as_bytes()))
        .map(|e| e.path())
        .collect();
    found.sort();
    found
}

fn glob(p: &[u8], s: &[u8]) -> bool {
    match (p.first(), s.first()) {
        (None, None) => true,
        (Some(b'*'), _) => glob(&p[1..], s) || (!s.is_empty() && glob(p, &s[1..])),
        (Some(b'?'), Some(_)) => glob(&p[1..], &s[1..]),
        (Some(a), Some(b)) if a == b => glob(&p[1..], &s[1..]),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_ssh_config() {
        let dir = std::env::temp_dir().join(format!("sheldock-cfg-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let extra = dir.join("extra.conf");
        fs::write(&extra, "Host inc\n  HostName 10.0.0.9\n").unwrap();
        let main = dir.join("config");
        fs::write(
            &main,
            format!(
                "Include {}\nHost web web2 *.corp\n  HostName=203.0.113.7\n  User deploy\n  Port 2200\n  User ignored\n# note\nHost *\n  User root\nHost \"db\"\n  ProxyJump web\n",
                dir.join("*.conf").display()
            ),
        )
        .unwrap();
        let mut out = Vec::new();
        read_config(&main, 0, &mut out);
        let names: Vec<_> = out.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names, ["inc", "web", "web2", "db"]);
        assert_eq!(out[1].address(), "deploy@203.0.113.7:2200");
        assert_eq!(out[1].ssh_args(), ["--", "web"]);
        assert_eq!((out[3].jump.as_str(), out[3].user.as_str()), ("web", ""));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn initials_tell_hosts_apart() {
        let of = |n: &str| Host { name: n.into(), ..Host::default() }.initials();
        assert_eq!(["view", "web-1", "web-2", "github.com", "github.com-work", "Ünal", "x", "--"].map(of), ["vi", "w1", "w2", "gc", "gw", "ün", "x", "?"]);
    }

    #[test]
    fn a_form_becomes_ssh_arguments() {
        let h = validate("", "ssh deploy@203.0.113.7:2222", "", "", "bastion").unwrap();
        assert_eq!(h.name, "203.0.113.7");
        assert_eq!(h.ssh_args(), ["-l", "deploy", "-p", "2222", "-J", "bastion", "--", "203.0.113.7"]);
        assert_eq!(validate("", "fe80::1", "", "", "").unwrap().hostname, "fe80::1");
        let six = validate("", "me@[fe80::1]:2222", "", "", "").unwrap();
        assert_eq!((six.hostname.as_str(), six.port, six.address().as_str()), ("fe80::1", Some(2222), "me@[fe80::1]:2222"));
        assert_eq!(validate("", "[::1]", "", "", "").unwrap().hostname, "::1");
        assert_eq!(validate("", "", "", "", "").unwrap_err().0, "address");
        assert_eq!(validate("", "-oProxyCommand=evil", "", "", "").unwrap_err().0, "address");
        assert_eq!(validate("", "h", "99999", "", "").unwrap_err().0, "port");
        assert_eq!(validate("", "h", "", "/no/such/key", "").unwrap_err().0, "identity");
    }
}
