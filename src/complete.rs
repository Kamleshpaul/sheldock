//! The completion engine: a line and what's known about the host in, suggestions out. Pure, so
//! every rule is a unit test. Anything it lacks it names as a [`Need`], for `probe` to fetch.

use std::collections::{HashMap, HashSet};

use crate::specs::{self, Gen, Spec};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    History,
    Command,
    Sub,
    Flag,
    Dir,
    File,
    Value,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Suggestion {
    /// What the list shows.
    pub label: String,
    pub detail: String,
    pub kind: Kind,
    /// The whole line once accepted.
    pub line: String,
}

/// How the shell quotes.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Dialect {
    #[default]
    Posix,
    /// The backtick escapes, and a backslash separates folders.
    PowerShell,
}

/// Facts about the host a session is on.
#[derive(Default)]
pub struct Facts {
    pub dialect: Dialect,
    /// Oldest first.
    pub history: Vec<String>,
    pub commands: Vec<String>,
    /// Directory as typed ("" is the current one) → entries, directories ending in `/`.
    pub dirs: HashMap<String, Vec<String>>,
    pub values: HashMap<Gen, Vec<String>>,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Need {
    Dir(String),
    Values(Gen),
}

/// One word of the line, as typed and with its quoting removed.
#[derive(Debug, PartialEq)]
struct Word {
    start: usize,
    text: String,
}

/// The words of the last command on the line: what follows the last `|`, `;`, `&` or `(`.
/// The final word is the one being typed, empty after a space.
fn words(line: &str, d: Dialect) -> Vec<Word> {
    let escape = if d == Dialect::Posix { '\\' } else { '`' };
    let mut out: Vec<Word> = Vec::new();
    let mut cur: Option<Word> = None;
    let mut quote = None;
    let mut chars = line.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let mut push = |ch: char| cur.get_or_insert_with(|| Word { start: i, text: String::new() }).text.push(ch);
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('\''), c) => push(c),
            (_, c) if c == escape => {
                let next = chars.next().map(|(_, n)| n);
                push(next.unwrap_or(escape));
            }
            (Some(_), c) => push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                cur.get_or_insert_with(|| Word { start: i, text: String::new() });
            }
            (None, '|' | ';' | '&' | '(' | '\n') => {
                cur = None;
                out.clear();
            }
            (None, c) if c.is_whitespace() => out.extend(cur.take()),
            (None, c) => push(c),
        }
    }
    out.push(cur.unwrap_or(Word { start: line.len(), text: String::new() }));
    out
}

fn escape(s: &str, d: Dialect) -> String {
    let (mark, special) = match d {
        Dialect::Posix => ('\\', "'\"\\$&|;()<>*?[]{}`!#"),
        Dialect::PowerShell => ('`', "'\"$&|;()<>{}`@#,"),
    };
    let mut out = String::new();
    for c in s.chars() {
        if c.is_whitespace() || special.contains(c) {
            out.push(mark);
        }
        out.push(c);
    }
    out
}

/// What the word being typed can be.
struct Slot<'a> {
    word: &'a Word,
    /// It's in command position.
    command: bool,
    spec: Option<&'static Spec>,
    args: Gen,
}

fn is_assignment(w: &str) -> bool {
    w.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_alphanumeric() || c == '_'))
}

fn slot(words: &[Word]) -> Slot<'_> {
    let (word, before) = words.split_last().expect("words always ends with the current one");
    // `FOO=1 sudo -u me git …` runs git.
    let mut i = 0;
    let mut skip_value = false;
    let mut prefixed = false;
    while let Some(w) = before.get(i) {
        let t = w.text.as_str();
        if skip_value {
            skip_value = false;
        } else if matches!(t, "sudo" | "time" | "nohup" | "env" | "watch" | "exec" | "xargs") {
            prefixed = true;
        } else if prefixed && t.starts_with('-') {
            skip_value = matches!(t, "-u" | "-g" | "-n");
        } else if !is_assignment(t) {
            break;
        }
        i += 1;
    }
    let Some(name) = before.get(i) else {
        let spec = if prefixed && word.text.starts_with('-') { before.first().and_then(|w| specs::find(&w.text)) } else { None };
        return Slot { word, command: spec.is_none(), spec, args: Gen::Command };
    };
    let mut spec = specs::find(&name.text);
    let mut args = spec.map_or(Gen::Path, |s| s.args);
    for w in &before[i + 1..] {
        if let Some(sub) = spec.and_then(|s| s.subs.iter().find(|x| x.name == w.text)) {
            spec = Some(sub);
            args = sub.args;
        }
    }
    let last = before.last().map(|w| w.text.as_str());
    match (name.text.as_str(), last) {
        ("journalctl", Some("-u")) => args = Gen::Unit,
        ("ssh" | "scp", Some("-i")) | ("docker" | "docker-compose" | "kubectl", Some("-f")) => args = Gen::Path,
        _ => {}
    }
    Slot { word, command: false, spec, args }
}

/// `src/ma` → (`src/`, `ma`).
fn split_path(w: &str, d: Dialect) -> (&str, &str) {
    w.rfind(|c| c == '/' || c == '\\' && d == Dialect::PowerShell).map_or(("", w), |i| w.split_at(i + 1))
}

fn looks_like_path(w: &str, d: Dialect) -> bool {
    d == Dialect::PowerShell && w.contains('\\') || w.contains('/') || w.starts_with('~') || w.starts_with('.')
}

/// What the line needs from the host before [`suggest`] can answer in full.
pub fn needs(line: &str, d: Dialect) -> Option<Need> {
    if line.trim().is_empty() {
        return None;
    }
    let words = words(line, d);
    let s = slot(&words);
    let w = &s.word.text;
    if w.starts_with('-') {
        return None;
    }
    if looks_like_path(w, d) || (!s.command && matches!(s.args, Gen::Path | Gen::Dir)) {
        let dir = if w == "~" { "~/" } else { split_path(w, d).0 };
        return Some(Need::Dir(dir.to_owned()));
    }
    match s.args {
        Gen::None | Gen::Command | Gen::Host => None,
        g if s.command || s.spec.is_some_and(|x| !x.subs.is_empty()) => {
            let _ = g;
            None
        }
        g => Some(Need::Values(g)),
    }
}

pub const LIMIT: usize = 40;

pub fn suggest(line: &str, facts: &Facts) -> Vec<Suggestion> {
    if line.trim().is_empty() || line.contains('\n') {
        return Vec::new();
    }
    let d = facts.dialect;
    let words = words(line, d);
    let s = slot(&words);
    // PowerShell's commands don't mind their case.
    let begins = |c: &str, w: &str| if d == Dialect::Posix { c.starts_with(w) } else { c.get(..w.len()).is_some_and(|c| c.eq_ignore_ascii_case(w)) };
    let word = s.word.text.as_str();
    let head = &line[..s.word.start];
    let mut out: Vec<Suggestion> = Vec::new();
    let mut add = |label: &str, detail: &str, kind: Kind, insert: String| {
        if insert.trim_end() != &line[s.word.start..] {
            out.push(Suggestion { label: label.into(), detail: detail.into(), kind, line: format!("{head}{insert}") });
        }
    };

    if word.starts_with('-') || word.starts_with('+') {
        for (flag, about) in s.spec.map_or(&[][..], |x| x.flags) {
            if flag.starts_with(word) {
                add(flag, about, Kind::Flag, format!("{flag} "));
            }
        }
    } else if looks_like_path(word, d) || (!s.command && matches!(s.args, Gen::Path | Gen::Dir)) {
        let (dir, base) = if word == "~" { ("~/", "") } else { split_path(word, d) };
        // The directory keeps the quoting it was typed with only if it had none to lose.
        let lead = if let Some(rest) = dir.strip_prefix("~/") { format!("~/{}", escape(rest, d)) } else { escape(dir, d) };
        let only_dirs = s.args == Gen::Dir;
        for name in ranked(facts.dirs.get(dir).map_or(&[][..], |v| v), base) {
            let is_dir = name.ends_with('/');
            if (only_dirs && !is_dir) || (name.starts_with('.') && !base.starts_with('.')) {
                continue;
            }
            let end = if is_dir { "" } else { " " };
            let own = if d == Dialect::PowerShell && is_dir { format!("{}\\", name.trim_end_matches('/')) } else { name.to_owned() };
            add(&own, if is_dir { "Folder" } else { "File" }, if is_dir { Kind::Dir } else { Kind::File }, format!("{lead}{}{end}", escape(&own, d)));
        }
    } else if s.command {
        // Known commands first, then everything else on the host's PATH.
        for x in specs::SPECS.iter().filter(|x| !word.is_empty() && x.name.starts_with(word)) {
            if facts.commands.is_empty() || x.subs.is_empty() || facts.commands.iter().any(|c| c == x.name) {
                add(x.name, x.about, Kind::Command, format!("{} ", x.name));
            }
        }
        for c in facts.commands.iter().filter(|c| !word.is_empty() && begins(c, word) && specs::find(c).is_none()) {
            add(c, "Command", Kind::Command, format!("{c} "));
        }
    } else if let Some(spec) = s.spec {
        for x in spec.subs.iter().filter(|x| x.name.starts_with(word)) {
            add(x.name, x.about, Kind::Sub, format!("{} ", x.name));
        }
        let what = match s.args {
            Gen::Branch => "Branch",
            Gen::Container => "Container",
            Gen::Image => "Image",
            Gen::Unit => "Service",
            Gen::Service => "Compose service",
            Gen::Script => "Script",
            Gen::Target => "Target",
            Gen::Process => "Process",
            Gen::Host => "Host",
            _ => "",
        };
        if s.args == Gen::Command {
            for c in facts.commands.iter().filter(|c| !word.is_empty() && begins(c, word)) {
                add(c, "Command", Kind::Command, format!("{c} "));
            }
        }
        for v in ranked(facts.values.get(&s.args).map_or(&[][..], |v| v), word) {
            // `1234 nginx`: the value, then what it is.
            let (value, about) = v.split_once('\t').unwrap_or((v, what));
            add(value, about, Kind::Value, format!("{} ", escape(value, d)));
        }
        if word.is_empty() {
            for (flag, about) in spec.flags {
                add(flag, about, Kind::Flag, format!("{flag} "));
            }
        }
    }

    // Lines run before that begin with this one, newest first, ahead of the rest.
    let mut seen = HashSet::new();
    let mut all: Vec<Suggestion> = facts
        .history
        .iter()
        .rev()
        .filter(|h| h.len() > line.len() && h.starts_with(line) && !h.contains('\n') && seen.insert(h.as_str()))
        .take(4)
        .map(|h| Suggestion { label: h.clone(), detail: "History".into(), kind: Kind::History, line: h.clone() })
        .collect();
    let mut lines: HashSet<String> = all.iter().map(|x| x.line.trim_end().to_owned()).collect();
    all.extend(out.into_iter().filter(|x| lines.insert(x.line.trim_end().to_owned())));
    all.truncate(LIMIT);
    all
}

/// Entries starting with `base`, then those containing it, ignoring case.
fn ranked<'a>(entries: &'a [String], base: &str) -> Vec<&'a str> {
    let b = base.to_lowercase();
    let mut starts = Vec::new();
    let mut contains = Vec::new();
    for e in entries {
        let l = e.to_lowercase();
        if l.starts_with(&b) {
            starts.push(e.as_str());
        } else if b.len() > 1 && l.contains(&b) {
            contains.push(e.as_str());
        }
    }
    starts.extend(contains);
    starts
}

/// The grey text after the caret: the rest of the newest matching line, else of the first
/// suggestion that simply carries on what's typed.
pub fn ghost(line: &str, suggestions: &[Suggestion]) -> Option<String> {
    suggestions
        .iter()
        .find_map(|s| s.line.strip_prefix(line))
        .map(|r| r.trim_end().to_owned())
        .filter(|r| !r.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        Facts {
            history: v(&["git status", "git push origin main", "ls", "git push origin main"]),
            dialect: Dialect::Posix,
            commands: v(&["git", "gitk", "nginx", "ls"]),
            dirs: [
                (String::new(), v(&["src/", "my file.txt", "setup.sh", ".env"])),
                ("src/".into(), v(&["main.rs", "ui/"])),
            ]
            .into(),
            values: [(Gen::Branch, v(&["main", "feat/menu"])), (Gen::Unit, v(&["nginx.service"]))].into(),
        }
    }
    fn lines(l: &str) -> Vec<String> {
        suggest(l, &facts()).into_iter().map(|s| s.line).collect()
    }

    #[test]
    fn history_leads_and_fills_the_ghost() {
        let s = suggest("git pu", &facts());
        assert_eq!(s[0].line, "git push origin main");
        assert_eq!(s.iter().filter(|x| x.kind == Kind::History).count(), 1, "repeats collapse");
        assert_eq!(ghost("git pu", &s).as_deref(), Some("sh origin main"));
        assert!(s.iter().any(|x| x.line == "git pull "));
    }

    #[test]
    fn commands_subcommands_flags_and_values() {
        assert!(lines("gi").contains(&"gitk ".to_owned()));
        assert!(lines("git chec").contains(&"git checkout ".to_owned()));
        assert_eq!(lines("git checkout ma"), ["git checkout main "]);
        assert_eq!(lines("git checkout menu"), ["git checkout feat/menu "]);
        assert_eq!(lines("git commit --am"), ["git commit --amend "]);
        assert_eq!(lines("sudo systemctl restart ng"), ["sudo systemctl restart nginx.service "]);
        assert_eq!(lines("journalctl -u ng"), ["journalctl -u nginx.service "]);
        assert_eq!(lines("ls && git checkout ma"), ["ls && git checkout main "]);
        assert!(lines("").is_empty());
    }

    #[test]
    fn paths_escape_hide_dotfiles_and_descend() {
        assert_eq!(lines("cat my"), ["cat my\\ file.txt "]);
        assert_eq!(lines("cd s"), ["cd src/"], "cd offers folders only");
        assert_eq!(lines("vim src/ma"), ["vim src/main.rs "]);
        assert!(!lines("cat ").iter().any(|l| l.contains(".env")));
        assert_eq!(lines("cat .e"), ["cat .env "]);
        assert_eq!(lines("unknowncmd set"), ["unknowncmd setup.sh "]);
    }

    #[test]
    fn asks_for_what_it_lacks() {
        assert_eq!(needs("cat src/m", Dialect::Posix), Some(Need::Dir("src/".into())));
        assert_eq!(needs("cd ", Dialect::Posix), Some(Need::Dir(String::new())));
        assert_eq!(needs("./se", Dialect::Posix), Some(Need::Dir("./".into())));
        assert_eq!(needs("git checkout ", Dialect::Posix), Some(Need::Values(Gen::Branch)));
        assert_eq!(needs("git ", Dialect::Posix), None);
        assert_eq!(needs("gi", Dialect::Posix), None);
        assert_eq!(needs("ls -l", Dialect::Posix), None);
    }

    #[test]
    fn powershell_has_its_own_quoting_and_separator() {
        let mut f = facts();
        f.dialect = Dialect::PowerShell;
        f.commands.push("Get-ChildItem".into());
        f.dirs.insert("src\\".into(), vec!["my app/".into(), "main.rs".into()]);
        let lines = |l: &str| suggest(l, &f).into_iter().map(|s| s.line).collect::<Vec<_>>();
        assert_eq!(lines("cat my"), ["cat my` file.txt "]);
        assert_eq!(lines("cd s"), ["cd src\\"]);
        assert_eq!(lines("cat src\\my"), ["cat src\\my` app\\"]);
        assert_eq!(lines("get-ch"), ["Get-ChildItem "]);
        assert_eq!(needs("cat C:\\Users\\me\\no", f.dialect), Some(Need::Dir("C:\\Users\\me\\".into())));
        for l in ["`", "a`", "'C:\\", "\\", "é`"] {
            suggest(l, &f);
        }
    }

    #[test]
    fn odd_lines_dont_panic() {
        for l in ["'", "\"a b", "a\\", "|", "é", "sudo -", "a 'b c' d\\ e", "&& ", "FOO=1 ", "~", "日本 "] {
            suggest(l, &facts());
            needs(l, Dialect::Posix);
        }
    }
}
