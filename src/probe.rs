//! Asks the machine a session is on what completion needs: its directory, files, commands,
//! history, branches, containers. On a remote host the questions go over the session's own
//! connection (an OpenSSH control socket), so there's no second login and nothing installed.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use crate::complete::Need;
use crate::specs::Gen;

#[derive(Clone, Debug)]
pub enum Target {
    /// A shell on this Mac, by its process id.
    Local(u32),
    /// `socket` is the control socket, `args` name the host.
    Remote { socket: PathBuf, args: Vec<String> },
}

#[derive(Debug)]
pub enum Ask {
    /// History and the commands on PATH. Asked once, when the session opens.
    Hello,
    Need(Need),
}

#[derive(Debug)]
pub enum Answer {
    Hello { cwd: String, history: Vec<String>, commands: Vec<String> },
    /// `cwd` is where the shell was when it answered.
    Need { need: Need, cwd: String, values: Vec<String> },
}

/// Starts the session's prober. It ends when the returned sender is dropped.
pub fn start(target: Target, report: impl Fn(Answer) + Send + 'static) -> Sender<Ask> {
    let (tx, rx): (Sender<Ask>, Receiver<Ask>) = channel();
    std::thread::spawn(move || {
        while let Ok(mut ask) = rx.recv() {
            // Only the newest question matters; an unanswered one before it was for an older line.
            while let Ok(next) = rx.try_recv() {
                if matches!(ask, Ask::Hello) && let Some(a) = answer(&target, ask) {
                    report(a);
                }
                ask = next;
            }
            if let Some(a) = answer(&target, ask) {
                report(a);
            }
        }
    });
    tx
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Finds the interactive shell's directory. Over a control socket this script and that shell
/// are children of the same sshd process, so its siblings are searched for one.
const FIND_CWD: &str = r#"
kids() { pgrep -P "$1" 2>/dev/null || ps -o pid= --ppid "$1" 2>/dev/null; }
cwd_of() { readlink "/proc/$1/cwd" 2>/dev/null || lsof -a -p "$1" -d cwd -Fn 2>/dev/null | sed -n 's/^n//p'; }
is_shell() { case "$(ps -o comm= -p "$1" 2>/dev/null)" in *bash|*zsh|*fish|*ksh|*dash|sh|-sh|*/sh|*ash) return 0;; esac; return 1; }
# A shell the user started inside another leads the terminal's foreground group. A prompt's
# background workers are shells too, but don't.
in_front() { set -- "$1" $(ps -o pgid=,tpgid= -p "$1" 2>/dev/null); [ "$1" = "$2" ] && [ "$1" = "$3" ]; }
shell=$SHELL_PID
if [ -z "$shell" ]; then
  for p in $(kids "$PPID"); do
    [ "$p" = "$$" ] && continue
    is_shell "$p" && shell=$p && break
  done
fi
n=0
while [ -n "$shell" ] && [ $n -lt 5 ]; do
  deeper=
  for p in $(kids "$shell"); do is_shell "$p" && in_front "$p" && deeper=$p && break; done
  [ -z "$deeper" ] && break
  [ -z "$(cwd_of "$deeper")" ] && break
  shell=$deeper; n=$((n+1))
done
[ -n "$shell" ] && cwd=$(cwd_of "$shell")
[ -n "$cwd" ] || cwd=$HOME
cd "$cwd" 2>/dev/null || cwd=$HOME
printf '%s\n' "$cwd"
"#;

const HELLO: &str = r#"
echo '--history'
for f in "$HOME/.bash_history" "$HOME/.zsh_history" "$HOME/.local/share/fish/fish_history"; do
  [ -r "$f" ] && tail -n 3000 "$f"
done
echo '--commands'
IFS=:
for d in $PATH:/usr/local/bin:/usr/local/sbin:/usr/sbin:/sbin; do [ -d "$d" ] && ls -1 "$d"; done 2>/dev/null | sort -u | head -n 6000
"#;

fn script_for(need: &Need) -> String {
    match need {
        Need::Dir(d) => {
            let target = match d.strip_prefix("~/") {
                Some(rest) => format!("\"$HOME\"/{}", quote(rest)),
                None if d.is_empty() => ".".into(),
                None => quote(d),
            };
            format!("cd -- {target} 2>/dev/null && ls -1Ap 2>/dev/null | head -n 2000\n")
        }
        Need::Values(g) => match g {
            Gen::Branch => "git for-each-ref --sort=-committerdate --format='%(refname:short)' refs/heads refs/remotes refs/tags 2>/dev/null | head -n 300",
            Gen::Container => "docker ps -a --format '{{.Names}}\t{{.Status}}' 2>/dev/null",
            Gen::Image => "docker images --format '{{.Repository}}:{{.Tag}}\t{{.Size}}' 2>/dev/null",
            Gen::Service => "docker compose config --services 2>/dev/null",
            Gen::Unit => "systemctl list-unit-files --type=service --no-legend --no-pager 2>/dev/null | awk '{print $1\"\\t\"$2}'",
            Gen::Script => "sed -n '/\"scripts\"[[:space:]]*:/,/}/p' package.json 2>/dev/null | sed -n 's/^[[:space:]]*\"\\([^\"]*\\)\"[[:space:]]*:[[:space:]]*\"\\(.*\\)\".*/\\1\t\\2/p'",
            Gen::Target => "sed -n 's/^\\([A-Za-z0-9][A-Za-z0-9_.-]*\\)[[:space:]]*:\\([^=].*\\)\\{0,1\\}$/\\1/p' Makefile makefile 2>/dev/null | sort -u",
            Gen::Process => "ps -u \"$(id -u)\" -o pid=,comm= 2>/dev/null | awk '{p=$1; $1=\"\"; print p\"\\t\"substr($0,2)}' | head -n 400",
            Gen::Path | Gen::Dir | Gen::Host | Gen::Command | Gen::None => "",
        }
        .to_owned()
            + "\n",
    }
}

fn answer(target: &Target, ask: Ask) -> Option<Answer> {
    match ask {
        Ask::Hello => {
            let out = run(target, HELLO)?;
            let (cwd, rest) = out.split_once('\n')?;
            let (history, commands) = rest.split_once("--commands\n")?;
            let history = history.lines().skip(1).filter_map(history_line).collect();
            Some(Answer::Hello { cwd: cwd.into(), history, commands: commands.lines().map(str::to_owned).collect() })
        }
        Ask::Need(need) => {
            let out = run(target, &script_for(&need))?;
            let (cwd, rest) = out.split_once('\n')?;
            Some(Answer::Need { cwd: cwd.into(), values: rest.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect(), need })
        }
    }
}

/// A command from a bash, zsh or fish history line.
fn history_line(l: &str) -> Option<String> {
    let l = l.trim_end();
    let l = match l.strip_prefix(": ") {
        // zsh's extended format, `: 1700000000:0;ls`.
        Some(r) if r.starts_with(|c: char| c.is_ascii_digit()) => r.split_once(';')?.1,
        _ => l.strip_prefix("- cmd: ").unwrap_or(l),
    };
    let bash_time = l.strip_prefix('#').is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()));
    (!l.is_empty() && !l.starts_with("  when: ") && !bash_time && !l.ends_with('\\') && l.len() < 400).then(|| l.to_owned())
}

/// Runs a script after [`FIND_CWD`], giving up after six seconds.
fn run(target: &Target, script: &str) -> Option<String> {
    let mut cmd;
    let mut input = String::new();
    match target {
        Target::Local(pid) => {
            // A login shell, for the PATH the user's own shells have.
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
            cmd = Command::new(shell);
            cmd.args(["-l", "-c", "exec /bin/sh -s"]);
            input.push_str(&format!("SHELL_PID={pid}\n"));
        }
        Target::Remote { socket, args } => {
            if !socket.exists() {
                return None;
            }
            cmd = Command::new("/usr/bin/ssh");
            cmd.arg("-S").arg(socket);
            // `ProxyCommand=false`: if the shared connection has gone, fail. Never open another.
            for o in ["ControlMaster=no", "BatchMode=yes", "ProxyCommand=false", "ClearAllForwardings=yes", "RemoteCommand=none", "RequestTTY=no", "LogLevel=QUIET"] {
                cmd.args(["-o", o]);
            }
            cmd.args(args).arg("exec sh -s");
            input.push_str("SHELL_PID=\n");
        }
    }
    input.push_str(FIND_CWD);
    input.push_str(script);
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    child.stdin.take()?.write_all(input.as_bytes()).ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        stdout.by_ref().take(4 << 20).read_to_end(&mut out).ok();
        tx.send(out).ok();
    });
    let began = Instant::now();
    let out = rx.recv_timeout(Duration::from_secs(6)).ok();
    if out.is_none() || began.elapsed() > Duration::from_secs(6) {
        child.kill().ok();
    }
    child.wait().ok();
    out.map(|o| String::from_utf8_lossy(&o).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_formats() {
        assert_eq!(history_line(": 1700000000:0;git status").as_deref(), Some("git status"));
        assert_eq!(history_line("- cmd: ls").as_deref(), Some("ls"));
        assert_eq!(history_line("ls -la").as_deref(), Some("ls -la"));
        assert_eq!(history_line("#1700000000"), None);
        assert_eq!(history_line("  when: 170"), None);
    }

    #[test]
    fn asks_a_local_shell_where_it_is_and_what_is_there() {
        let dir = std::env::temp_dir().join(format!("sheldock probe {}", std::process::id()));
        std::fs::create_dir_all(dir.join("it's here")).unwrap();
        std::fs::write(dir.join("it's here/a b.txt"), "").unwrap();
        std::fs::write(dir.join("Makefile"), "build: x\n\techo\ntest:\n\techo\nX := 1\n").unwrap();
        std::fs::write(dir.join("package.json"), "{\n \"scripts\": {\n  \"dev\": \"vite\",\n  \"build\": \"tsc\"\n }\n}\n").unwrap();
        let mut shell = Command::new("/bin/sh").current_dir(&dir).stdin(Stdio::piped()).spawn().unwrap();
        let t = Target::Local(shell.id());
        let get = |need| match answer(&t, Ask::Need(need)) {
            Some(Answer::Need { cwd, values, .. }) => (cwd, values),
            x => panic!("{x:?}"),
        };
        let (cwd, values) = get(Need::Dir(String::new()));
        assert!(cwd.ends_with(dir.file_name().unwrap().to_str().unwrap()), "{cwd}");
        assert_eq!(values, ["Makefile", "it's here/", "package.json"]);
        assert_eq!(get(Need::Dir("it's here/".into())).1, ["a b.txt"]);
        assert_eq!(get(Need::Values(Gen::Target)).1, ["build", "test"]);
        assert_eq!(get(Need::Values(Gen::Script)).1, ["dev\tvite", "build\ttsc"]);
        shell.kill().unwrap();
        shell.wait().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
