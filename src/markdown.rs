//! Reduces a Markdown file to the prose a reader reads.
//!
//! slop-guard reads plain text. Fed raw Markdown it scores code, URLs and
//! link syntax as if they were sentences: `[Your wallet](./xpub.md)` looks like
//! a `[your …]` placeholder, a colon in `host:port` counts as an elaboration
//! colon. This pass removes what is not prose and keeps the line structure
//! (headings, bullets, bold, quotes), because several slop-guard rules are
//! about structure.

use std::sync::LazyLock;

use regex::Regex;

static IMAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!\[[^\]]*\]\([^)]*\)").unwrap());
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]*)\]\([^)]*\)").unwrap());
static REF_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]+)\]\[[^\]]*\]").unwrap());
static REF_DEF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s{0,3}\[[^\]]+\]:\s+\S").unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"</?[A-Za-z][^>\n]*>").unwrap());
static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://\S+").unwrap());
static COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").unwrap());

/// What stands in for an inline code span, numbered in order (`code1`,
/// `code2`, …): one word, so the sentence keeps its length without the code's
/// punctuation, and different on each span, so a list of settings does not read
/// as one phrase repeated.
pub const CODE_WORD: &str = "code";

/// Returns the prose of `source`: no front matter, fenced code, HTML comments,
/// tables, link reference definitions, images, URLs or HTML tags; links reduced
/// to their text and inline code to a numbered [`CODE_WORD`].
pub fn prose(source: &str) -> String {
    let source = source.replace("\r\n", "\n");
    let source = COMMENT.replace_all(&source, "");
    let mut out = String::with_capacity(source.len());
    let mut lines = source.lines().peekable();

    // Front matter: a first line of `---` up to the next `---`.
    if lines.peek() == Some(&"---") {
        lines.next();
        for line in lines.by_ref() {
            if line == "---" {
                break;
            }
        }
    }

    let mut fence: Option<(char, usize)> = None;
    let mut spans = 0;
    for line in lines {
        let trimmed = line.trim_start();
        if let Some((ch, len)) = fence {
            let run = trimmed.chars().take_while(|c| *c == ch).count();
            if run >= len && trimmed[run * ch.len_utf8()..].trim().is_empty() {
                fence = None;
            }
            continue;
        }
        if let Some(ch) = trimmed.chars().next().filter(|c| *c == '`' || *c == '~') {
            let run = trimmed.chars().take_while(|c| *c == ch).count();
            if run >= 3 {
                fence = Some((ch, run));
                continue;
            }
        }
        if trimmed.starts_with('|') || REF_DEF.is_match(line) {
            continue;
        }
        let line = IMAGE.replace_all(line, "");
        let line = LINK.replace_all(&line, "$1");
        let line = REF_LINK.replace_all(&line, "$1");
        let line = code_spans(&line, &mut spans);
        let line = TAG.replace_all(&line, "");
        let line = URL.replace_all(&line, "");
        out.push_str(line.trim_end());
        out.push('\n');
    }
    unwrap(&out)
}

static BLOCK_START: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(#{1,6}\s|[-*+]\s|\d+[.)]\s|>|(-{3,}|\*{3,}|_{3,})\s*$)").unwrap()
});

/// Joins the hard-wrapped lines of each paragraph, list item and quote into
/// one line, so the line-based rules (bullet and quote density) count blocks
/// and not the source's wrap width.
fn unwrap(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut open = false; // the last line in `out` can take a continuation
    for line in text.lines() {
        if line.trim().is_empty() {
            out.push(String::new());
            open = false;
            continue;
        }
        let quote = line.trim_start().starts_with('>');
        let quoted = line.trim_start().trim_start_matches('>').trim();
        if open {
            let last = out.last_mut().unwrap();
            let last_quote = last.trim_start().starts_with('>');
            if quote && last_quote && !quoted.is_empty() && !BLOCK_START.is_match(quoted) {
                last.push(' ');
                last.push_str(quoted);
                continue;
            }
            if !quote && !last_quote && !BLOCK_START.is_match(line) {
                last.push(' ');
                last.push_str(line.trim());
                continue;
            }
        }
        out.push(line.to_string());
        open = !(quote && quoted.is_empty()) && !line.trim_start().starts_with('#');
    }
    let mut joined = out.join("\n");
    joined.push('\n');
    joined
}

/// Replaces each inline code span (a run of backticks up to the next run of
/// the same length) with a numbered [`CODE_WORD`]. A run with no closing run stays as is.
fn code_spans(line: &str, seen: &mut usize) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest.find('`') {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let n = after.chars().take_while(|c| *c == '`').count();
        let body = &after[n..];
        let mut close = None;
        let mut i = 0;
        while let Some(j) = body[i..].find('`') {
            let at = i + j;
            let run = body[at..].chars().take_while(|c| *c == '`').count();
            if run == n {
                close = Some(at);
                break;
            }
            i = at + run;
        }
        match close {
            Some(at) => {
                *seen += 1;
                out.push_str(CODE_WORD);
                out.push_str(&seen.to_string());
                rest = &body[at + n..];
            }
            None => {
                out.push_str(&after[..n]);
                rest = body;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::prose;

    #[test]
    fn drops_front_matter_code_and_tables() {
        let md =
            "---\ntitle: x\n---\n# Title\n\n```sh\nrun: it\n```\n\n| a | b |\n|---|---|\n\nText.\n";
        assert_eq!(prose(md), "# Title\n\n\n\nText.\n");
    }

    #[test]
    fn keeps_link_text_and_structure() {
        let md = "- **Bold.** See [your wallet](./x.md) and ![logo](l.png) at <https://a.b>.\n";
        assert_eq!(prose(md), "- **Bold.** See your wallet and  at .\n");
    }

    #[test]
    fn inline_code_becomes_one_word() {
        assert_eq!(
            prose("Set `HOST:PORT` to ``a`b``.\n"),
            "Set code1 to code2.\n"
        );
    }

    #[test]
    fn unwraps_paragraphs_items_and_quotes() {
        let md = "One\ntwo.\n\n- item\n  wrapped\n- next\n\n> quote\n> wrapped\n>\n> second\n# H\nafter\n";
        assert_eq!(
            prose(md),
            "One two.\n\n- item wrapped\n- next\n\n> quote wrapped\n>\n> second\n# H\nafter\n"
        );
    }

    #[test]
    fn longer_fences_need_a_matching_close() {
        let md = "````md\n```\ninner\n```\n````\nafter\n";
        assert_eq!(prose(md), "after\n");
    }

    #[test]
    fn strips_comments_tags_and_reference_definitions() {
        let md = "<!-- note:\nhidden -->\n<p align=\"center\">Shown</p>\n[x]: https://e.com\nUse [it][x].\n";
        assert_eq!(prose(md), "\nShown Use it.\n");
    }
}
