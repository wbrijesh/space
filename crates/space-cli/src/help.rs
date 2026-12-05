//! `space help` (and `-h`, `--help`): usage, commands, options and examples, colored as code is:
//! what you type literally in bold green, flags in cyan, what you fill in in muted italics, the
//! syntax around them dimmed, example values in yellow.

use crate::style;

/// A piece of a line, by what it is.
#[derive(Clone, Copy)]
enum Part<'a> {
    /// Typed as is: `space`, `status`.
    Literal(&'a str),
    /// `-r`, `--yes`.
    Flag(&'a str),
    /// What you fill in: `FOLDER`.
    Placeholder(&'a str),
    /// `[ ]`, `< >`, `...`, `|`.
    Syntax(&'a str),
    /// An example's value: `~/code/site`.
    Value(&'a str),
    Plain(&'a str),
}

use Part::{Flag, Literal as Lit, Placeholder as Ph, Plain, Syntax as Sy, Value as Val};

fn paint(part: Part) -> String {
    match part {
        Lit(t) => style::bold(&style::green(t)),
        Flag(t) => style::cyan(t),
        Ph(t) => style::muted_italic(t),
        Sy(t) => style::dim(t),
        Val(t) => style::yellow(t),
        Plain(t) => t.to_string(),
    }
}

fn text(parts: &[Part]) -> String {
    parts.iter().map(|p| paint(*p)).collect()
}

fn width(parts: &[Part]) -> usize {
    parts
        .iter()
        .map(|p| match p {
            Lit(t) | Flag(t) | Ph(t) | Sy(t) | Val(t) | Plain(t) => t.chars().count(),
        })
        .sum()
}

/// Rows of `(left, right)`, the right sides lined up.
fn table(out: &mut String, rows: &[(Vec<Part>, &str)]) {
    let pad = rows.iter().map(|(l, _)| width(l)).max().unwrap_or(0) + 2;
    for (left, right) in rows {
        out.push_str(&format!("  {}{}{right}\n", text(left), " ".repeat(pad - width(left))));
    }
}

pub fn render() -> String {
    let mut out = String::new();
    let heading = |out: &mut String, name: &str| out.push_str(&format!("{}\n", style::bold(name)));

    let usage: [&[Part]; 3] = [
        &[Lit("space"), Plain(" "), Sy("["), Ph("FOLDER"), Sy("]"), Plain(" "), Sy("["), Ph("PROMPT"), Sy("]...")],
        &[Lit("space"), Plain(" "), Sy("["), Ph("FOLDER"), Sy("]"), Plain(" "), Flag("-r")],
        &[Lit("space"), Plain(" "), Sy("<"), Ph("COMMAND"), Sy(">")],
    ];
    for (i, line) in usage.iter().enumerate() {
        let lead = if i == 0 { style::bold("Usage:") } else { "      ".to_string() };
        out.push_str(&format!("{lead} {}\n", text(line)));
    }

    out.push('\n');
    heading(&mut out, "Commands:");
    table(
        &mut out,
        &[
            (vec![Lit("status")], "Show what's running"),
            (vec![Lit("quit")], "Quit Space and everything it runs"),
            (vec![Lit("help")], "Show this help"),
        ],
    );

    out.push('\n');
    heading(&mut out, "Options:");
    table(
        &mut out,
        &[
            (vec![Flag("-r"), Plain(", "), Flag("--resume")], "Pick a thread to reopen"),
            (vec![Flag("-y"), Plain(", "), Flag("--yes")], "Don't ask before using a new folder or quitting"),
            (vec![Flag("-h"), Plain(", "), Flag("--help")], "Show this help"),
            (vec![Flag("-V"), Plain(", "), Flag("--version")], "Show the version"),
        ],
    );

    out.push('\n');
    heading(&mut out, "Examples:");
    table(
        &mut out,
        &[
            (vec![Lit("space")], "New thread here"),
            (vec![Lit("space"), Plain(" "), Val("~/code/site")], "New thread in ~/code/site"),
            (vec![Lit("space"), Plain(" "), Val("\"fix the flaky test\"")], "New thread here, the prompt sent"),
            (vec![Lit("space"), Plain(" "), Val("~/code/site add a dark mode")], "New thread there, the prompt sent"),
            (vec![Lit("git diff"), Plain(" | "), Lit("space"), Plain(" "), Val("\"review this\"")], "The diff goes with the prompt as a paste"),
            (vec![Lit("space"), Plain(" "), Flag("-r")], "Pick up one of this folder's threads"),
            (vec![Lit("space status")], "What's running"),
        ],
    );
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn help_reads_as_agreed() {
        // Not a terminal in tests: no color.
        assert_eq!(
            super::render(),
            "\
Usage: space [FOLDER] [PROMPT]...
       space [FOLDER] -r
       space <COMMAND>

Commands:
  status  Show what's running
  quit    Quit Space and everything it runs
  help    Show this help

Options:
  -r, --resume   Pick a thread to reopen
  -y, --yes      Don't ask before using a new folder or quitting
  -h, --help     Show this help
  -V, --version  Show the version

Examples:
  space                              New thread here
  space ~/code/site                  New thread in ~/code/site
  space \"fix the flaky test\"         New thread here, the prompt sent
  space ~/code/site add a dark mode  New thread there, the prompt sent
  git diff | space \"review this\"     The diff goes with the prompt as a paste
  space -r                           Pick up one of this folder's threads
  space status                       What's running
"
        );
    }
}
