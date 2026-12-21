//! Messages to a person. A failure to print one must not change the exit status:
//! a guard that decided "may be removed" with its stdout closed still decided it.

use std::ffi::OsStr;
use std::fmt::Display;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Stdio;

use serde::Serialize;

use crate::outcome::Stop;

/// Where a command's narration goes. `create` narrates on stderr, because its
/// callers read stdout as the path and nothing else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sink {
    Stdout,
    Stderr,
}

impl Sink {
    /// The same destination, for a child process's stdout.
    pub fn stdio(self) -> Stdio {
        match self {
            Self::Stdout => Stdio::inherit(),
            Self::Stderr => Stdio::from(io::stderr()),
        }
    }
}

pub fn say(sink: Sink, message: impl Display) {
    let result = match sink {
        Sink::Stdout => writeln!(io::stdout(), "worktree: {message}"),
        Sink::Stderr => writeln!(io::stderr(), "worktree: {message}"),
    };
    // Nowhere left to report it, and the exit status is the contract.
    drop(result);
}

/// A name on stdout, as bytes, for a caller reading the output. Quiet about a
/// closed stdout, because there is nothing for such a caller to read anyway.
pub fn print_line(name: &OsStr) {
    drop(write_line(name));
}

/// A path on stdout, as bytes: the one output `create`'s callers wait for, so
/// failing to deliver it is reported.
pub fn print_path(path: &Path) -> io::Result<()> {
    write_line(path.as_os_str())
}

fn write_line(line: &OsStr) -> io::Result<()> {
    let mut stdout = io::stdout();
    stdout.write_all(line.as_bytes())?;
    stdout.write_all(b"\n")
}

/// A line for a person reading a question's answer, with no `worktree:` prefix.
/// `path` as one shell word, quoted only when it needs to be, for a command a person or
/// an agent will run.
#[must_use]
pub fn shell_word(path: &Path) -> String {
    let text = path.to_string_lossy();
    let plain = !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/._-+:,@%=".contains(&byte));
    if plain {
        text.into_owned()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

pub fn print_text_line(line: &str) {
    drop(writeln!(io::stdout(), "{line}"));
}

/// One JSON document on stdout. A caller that gets no document has no answer, so failing
/// to deliver it is reported.
pub fn print_json(document: &impl Serialize) -> Result<(), Stop> {
    let mut stdout = io::stdout();
    serde_json::to_writer_pretty(&mut stdout, document)
        .map_err(|error| error.to_string())
        .and_then(|()| writeln!(stdout).map_err(|error| error.to_string()))
        .map_err(|error| Stop::refused(format!("cannot print the answer: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// What `sh` makes of `word`: the path it would hand a command.
    fn through_a_shell(word: &str) -> String {
        let output = Command::new("sh")
            .args(["-c", &format!("printf %s {word}")])
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap()
    }

    #[test]
    fn a_shell_word_reaches_a_command_as_the_path_it_names() {
        for path in [
            "/home/me/wt",
            "/home/me/my worktree",
            "/tmp/it's here",
            "/tmp/$HOME and `date`",
            "/tmp/a\"b",
        ] {
            let word = shell_word(Path::new(path));
            assert_eq!(through_a_shell(&word), path, "{word}");
        }
        assert_eq!(shell_word(Path::new("/home/me/wt")), "/home/me/wt");
    }
}
