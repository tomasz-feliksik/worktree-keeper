//! The text view of `status`, for people: a header, one row per checkout in aligned
//! columns, and each reason on its own line beneath its row. The JSON is the contract;
//! this shows the same facts, and nothing the JSON lacks.

use super::{Role, Row};
use crate::commands::check::Verdict;
use crate::commands::facts::{Changes, Counts};

const HEADER: [&str; 7] = [
    "VERDICT", "BRANCH", "CHANGES", "MAIN", "UPSTREAM", "AGE", "PATH",
];
/// A fact that does not apply here.
const NOT_APPLICABLE: &str = "—";
/// A fact that could not be read: the row's verdict is `unknown`, and a reason says why.
const UNREAD: &str = "?";

/// The lines of the view, `now` being seconds since the epoch.
pub fn render(rows: &[Row], now: i64) -> Vec<String> {
    let cells: Vec<[String; 7]> = rows.iter().map(|row| cells(row, now)).collect();
    let mut widths = HEADER.map(|title| title.chars().count());
    for row in &cells {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let mut lines = vec![line(&HEADER.map(str::to_owned), &widths)];
    for (row, cells) in rows.iter().zip(&cells) {
        lines.push(line(cells, &widths));
        for reason in &row.reasons {
            // The main row's `main` says it already.
            if row.role == Role::Main && reason.kind == "main_worktree" {
                continue;
            }
            // A message can carry git's own lines, such as the files that are dirty: they
            // stay indented under it, so that none can be read as a row.
            let mut message = reason.message.lines();
            let first = message.next().unwrap_or_default();
            lines.push(format!("    ✗ {}: {first}", reason.kind));
            lines.extend(message.map(|more| format!("      {more}")));
            if let Some(fix) = &reason.fix {
                lines.push(format!("      fix: {fix}"));
            }
        }
    }
    lines
}

/// Cells padded to their column's width, two spaces apart; the path, last, is not padded.
fn line(cells: &[String; 7], widths: &[usize; 7]) -> String {
    let mut out = String::new();
    for (column, (cell, width)) in cells.iter().zip(widths).enumerate() {
        out.push_str(cell);
        if column + 1 < cells.len() {
            out.push_str(&" ".repeat(width - cell.chars().count() + 2));
        }
    }
    out
}

fn cells(row: &Row, now: i64) -> [String; 7] {
    // An orphan has no repository to ask: nothing about it applies.
    let missing = if row.role == Role::Orphan {
        NOT_APPLICABLE
    } else {
        UNREAD
    };
    let shown = |value: Option<String>| value.unwrap_or_else(|| missing.to_owned());
    let verdict = match (row.role, row.verdict) {
        (Role::Main, _) => "main",
        (_, Verdict::Removable) => "removable",
        (_, Verdict::Refused) => "refused",
        (_, Verdict::Unknown) => "unknown",
    };
    let branch = match &row.branch {
        Some(name) => name.clone(),
        None if row.detached => "(detached)".to_owned(),
        None => missing.to_owned(),
    };
    // `ahead_behind` is read with `landed`, `upstream_gone` and `last_commit`, so where it
    // is missing they could not be read, and where it is present a `None` does not apply.
    let standing = row.ahead_behind.as_ref();
    let main = standing.map(|counts| match (row.landed, &counts.default) {
        (Some(true), _) => "landed".to_owned(),
        (_, Some(default)) => arrows(default),
        (_, None) => NOT_APPLICABLE.to_owned(),
    });
    let upstream = standing.map(|counts| match (row.upstream_gone, &counts.upstream) {
        (Some(true), _) => "gone".to_owned(),
        (_, Some(upstream)) => arrows(upstream),
        (_, None) => NOT_APPLICABLE.to_owned(),
    });
    let age = standing.map(|_| {
        row.committed_at
            .map_or_else(|| NOT_APPLICABLE.to_owned(), |then| age(now - then))
    });
    [
        verdict.to_owned(),
        branch,
        shown(row.changes.as_ref().map(changes)),
        shown(main),
        shown(upstream),
        shown(age),
        row.path.clone(),
    ]
}

/// `2S 1M 3? 1!`: staged, modified, untracked and conflicted counts, the zeros left out.
fn changes(changes: &Changes) -> String {
    let parts: Vec<String> = [
        (changes.staged, 'S'),
        (changes.unstaged, 'M'),
        (changes.untracked, '?'),
        (changes.conflicted, '!'),
    ]
    .iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, mark)| format!("{count}{mark}"))
    .collect();
    if parts.is_empty() {
        "clean".to_owned()
    } else {
        parts.join(" ")
    }
}

fn arrows(counts: &Counts) -> String {
    format!("↑{} ↓{}", counts.ahead, counts.behind)
}

/// How long ago, in the largest unit that is at least one: minutes, hours, days, then
/// weeks from two weeks, and years from one. A commit dated ahead of the clock is `0m`.
fn age(seconds: i64) -> String {
    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    const WEEK: i64 = 7 * DAY;
    const YEAR: i64 = 365 * DAY;
    let seconds = seconds.max(0);
    match seconds {
        s if s < HOUR => format!("{}m", s / MINUTE),
        s if s < DAY => format!("{}h", s / HOUR),
        s if s < 2 * WEEK => format!("{}d", s / DAY),
        s if s < YEAR => format!("{}w", s / WEEK),
        s => format!("{}y", s / YEAR),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::check::Reason;
    use crate::commands::facts::AheadBehind;

    const NOW: i64 = 1_800_000_000;

    fn row(role: Role, path: &str) -> Row {
        Row {
            role,
            path: path.to_owned(),
            repo: Some("/r".to_owned()),
            branch: Some("feat".to_owned()),
            dirty: Some(false),
            changes: Some(Changes::default()),
            unpushed: Some(false),
            merged: Some(true),
            landed: Some(false),
            ahead_behind: Some(AheadBehind {
                default: Some(Counts {
                    ahead: 2,
                    behind: 5,
                }),
                upstream: None,
            }),
            upstream_gone: Some(false),
            last_commit: Some("…".to_owned()),
            committed_at: Some(NOW - 3 * 3600),
            detached: false,
            locked: None,
            in_use: Some(Vec::new()),
            verdict: Verdict::Removable,
            reasons: Vec::new(),
        }
    }

    #[test]
    fn ages_are_shown_in_the_largest_whole_unit() {
        let cases = [
            (-5, "0m"),
            (0, "0m"),
            (59 * 60, "59m"),
            (3600, "1h"),
            (86_399, "23h"),
            (86_400, "1d"),
            (13 * 86_400, "13d"),
            (14 * 86_400, "2w"),
            (364 * 86_400, "52w"),
            (365 * 86_400, "1y"),
        ];
        for (seconds, shown) in cases {
            assert_eq!(age(seconds), shown, "{seconds}");
        }
    }

    #[test]
    fn changes_name_each_kind_and_leave_out_the_zeros() {
        assert_eq!(changes(&Changes::default()), "clean");
        let mixed = Changes {
            staged: 2,
            unstaged: 0,
            untracked: 3,
            conflicted: 1,
        };
        assert_eq!(changes(&mixed), "2S 3? 1!");
    }

    #[test]
    fn columns_line_up_and_the_path_comes_last_unpadded() {
        let mut long = row(Role::Linked, "/wt/long");
        long.branch = Some("a-much-longer-branch".to_owned());
        let lines = render(&[row(Role::Linked, "/wt/a"), long], NOW);
        // Columns are counted in characters, as a terminal shows them: an arrow is one
        // column and three bytes.
        let column_of =
            |line: &str, needle: &str| line[..line.find(needle).unwrap()].chars().count();
        assert!(lines[0].starts_with("VERDICT"), "{lines:?}");
        assert_eq!(
            column_of(&lines[1], "/"),
            column_of(&lines[2], "/"),
            "{lines:?}"
        );
        assert_eq!(
            column_of(&lines[0], "PATH"),
            column_of(&lines[1], "/"),
            "{lines:?}"
        );
        assert!(lines[1].ends_with("/wt/a") && lines[2].ends_with("/wt/long"));
        assert!(
            // Two spaces after the widest cell of a column, however many bytes it takes.
            lines[1].contains("↑2 ↓5  —  ") && lines[1].contains("3h"),
            "{lines:?}"
        );
    }

    #[test]
    fn every_reason_and_its_fix_has_its_own_line_and_the_main_row_needs_none() {
        let reason = |kind: &str, fix: Option<&str>| Reason {
            kind: kind.to_owned(),
            message: format!("{kind} message"),
            fix: fix.map(str::to_owned),
        };
        let mut main = row(Role::Main, "/main");
        main.verdict = Verdict::Refused;
        // `main` says main_worktree already; anything else on the main row is still shown.
        main.reasons = vec![
            reason("main_worktree", None),
            reason("could_not_check", None),
        ];
        let mut locked = row(Role::Linked, "/wt");
        locked.verdict = Verdict::Refused;
        locked.reasons = vec![
            reason("locked", Some("worktree unlock /wt")),
            Reason {
                message: "dirty message\n?? scratch".to_owned(),
                ..reason("dirty", None)
            },
        ];
        let lines = render(&[main, locked], NOW);
        assert!(lines[1].starts_with("main "), "{lines:?}");
        assert!(
            lines[2..]
                .iter()
                .all(|line| line.starts_with("    ") || line.ends_with("/wt")),
            "{lines:?}"
        );
        assert_eq!(
            lines[2], "    ✗ could_not_check: could_not_check message",
            "{lines:?}"
        );
        assert!(lines[3].ends_with("/wt"), "{lines:?}");
        assert_eq!(
            lines[4..],
            [
                "    ✗ locked: locked message",
                "      fix: worktree unlock /wt",
                "    ✗ dirty: dirty message",
                "      ?? scratch",
            ],
            "{lines:?}"
        );
    }

    #[test]
    fn what_could_not_be_read_is_a_question_mark_and_what_does_not_apply_a_dash() {
        let mut unread = row(Role::Linked, "/wt");
        unread.changes = None;
        unread.ahead_behind = None;
        unread.verdict = Verdict::Unknown;
        let mut orphan = row(Role::Orphan, "/lost");
        orphan.branch = None;
        orphan.changes = None;
        orphan.ahead_behind = None;
        let lines = render(&[unread, orphan], NOW);
        let words = |line: &str| {
            line.split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            words(&lines[1]),
            ["unknown", "feat", "?", "?", "?", "?", "/wt"]
        );
        assert_eq!(
            words(&lines[2]),
            ["removable", "—", "—", "—", "—", "—", "/lost"]
        );
    }
}
