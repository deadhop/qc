//! The prose gate: score every Markdown file, pool the scores, compare with
//! the repository's minimum.

use std::path::Path;

use serde::{Deserialize, Serialize};
use slop_guard::{AnalysisResult, Hyperparameters, Violation};

use crate::markdown;

/// `[prose]` in `qc.toml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Globs of files to score, relative to the repository root.
    #[serde(default = "default_include")]
    pub include: Vec<String>,
    /// Globs to leave out, applied after `include`.
    #[serde(default)]
    pub exclude: Vec<String>,
    /// The lowest pooled score the repository may have (0–100).
    pub min_score: i32,
    /// The lowest score any one file may have, if it has at least
    /// `file_min_words` words of prose.
    pub file_min_score: Option<i32>,
    #[serde(default = "default_file_min_words")]
    pub file_min_words: usize,
    /// Findings the repository keeps on purpose.
    #[serde(default)]
    pub allow: Vec<Allow>,
}

/// One accepted finding in `path`, with the reason it stays. Exactly one of:
/// `text`, removed from the file before scoring; or `finding`, one of the
/// page-level patterns in [`PAGE_FINDINGS`], which stops counting in that file.
/// Findings about words and sentences are allowed only by their text.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Allow {
    pub path: String,
    pub text: Option<String>,
    pub finding: Option<String>,
    pub reason: String,
}

impl Allow {
    fn label(&self) -> String {
        match (&self.text, &self.finding) {
            (Some(t), _) => format!("text {t:?}"),
            (_, Some(f)) => format!("finding {f:?}"),
            _ => "an entry".into(),
        }
    }
}

/// The findings `[[prose.allow]]` may name: patterns about a whole page's
/// shape, reported by slop-guard under these names. Each adds its own penalty
/// to the weighted sum (none is weighed by concentration), so taking one out is
/// exact.
pub const PAGE_FINDINGS: &[&str] = &[
    "blockquote_density",
    "bold_bullet_list",
    "bold_header_explanation",
    "bullet_density",
    "colon_density",
    "em_dash_density",
    "excessive_bullets",
    "horizontal_rules",
    "monotonous_rhythm",
];

fn default_include() -> Vec<String> {
    vec!["**/*.md".into()]
}

fn default_file_min_words() -> usize {
    150
}

#[derive(Debug, Serialize)]
pub struct FileScore {
    pub path: String,
    pub score: i32,
    pub words: usize,
    pub weighted_sum: f64,
    pub violations: Vec<Violation>,
}

impl FileScore {
    pub fn of(path: &str, result: AnalysisResult) -> Self {
        FileScore {
            path: path.to_string(),
            score: result.score,
            words: result.word_count,
            weighted_sum: result.weighted_sum,
            violations: result.violations,
        }
    }
}

/// Scores one file's text, after [`markdown::prose`] and the allowed findings.
pub fn score_text(path: &str, source: &str, allow: &[&Allow]) -> (FileScore, Vec<String>) {
    let hp = Hyperparameters::default();
    let mut text = markdown::prose(source);
    let mut stale = Vec::new();
    for t in allow.iter().filter_map(|a| a.text.as_ref()) {
        if text.contains(t.as_str()) {
            text = text.replace(t.as_str(), "");
        } else {
            stale.push(format!(
                "{path}: allowed text not found (remove it from qc.toml): {t:?}"
            ));
        }
    }
    let mut score = FileScore::of(path, slop_guard::analyze_with_config(&text, &hp));
    for f in allow.iter().filter_map(|a| a.finding.as_ref()) {
        let hit = |v: &Violation| PAGE_FINDINGS.contains(&f.as_str()) && &v.match_text == f;
        let before = score.violations.len();
        let removed: f64 = score
            .violations
            .iter()
            .filter(|v| hit(v))
            .map(|v| v.penalty.unsigned_abs() as f64)
            .sum();
        score.violations.retain(|v| !hit(v));
        if score.violations.len() == before {
            stale.push(format!(
                "{path}: allowed finding not found (remove it from qc.toml): {f:?}"
            ));
            continue;
        }
        score.weighted_sum = (score.weighted_sum - removed).max(0.0);
        score.score = pooled(std::slice::from_ref(&score));
    }
    (score, stale)
}

/// The score of all files read as one text: slop-guard's own formula, applied
/// to the summed weighted findings over the summed words. Long files count
/// for more than short ones, and a short file with one finding cannot sink a
/// repository.
pub fn pooled(files: &[FileScore]) -> i32 {
    let hp = Hyperparameters::default();
    let words: usize = files.iter().map(|f| f.words).sum();
    if words == 0 {
        return hp.score_max;
    }
    let weighted: f64 = files.iter().map(|f| f.weighted_sum).sum();
    let density = weighted / (words as f64 / hp.density_words_basis);
    let raw = hp.score_max as f64 * (-hp.decay_lambda * density).exp();
    (raw.round() as i32).clamp(hp.score_min, hp.score_max)
}

/// The slop-guard band name for a score.
pub fn band(score: i32) -> &'static str {
    let hp = Hyperparameters::default();
    if score >= hp.band_clean_min {
        "clean"
    } else if score >= hp.band_light_min {
        "light"
    } else if score >= hp.band_moderate_min {
        "moderate"
    } else if score >= hp.band_heavy_min {
        "heavy"
    } else {
        "saturated"
    }
}

/// Reads `qc.toml` and returns its `[prose]` table.
pub fn load_config(root: &Path) -> Result<Config, String> {
    #[derive(Deserialize)]
    struct File {
        prose: Option<Config>,
    }
    let path = root.join("qc.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| {
        format!(
            "{}: {e} (see https://github.com/deadhop/qc)",
            path.display()
        )
    })?;
    let file: File = toml::from_str(&text).map_err(|e| format!("qc.toml: {e}"))?;
    let config = file.prose.ok_or("qc.toml: no [prose] table")?;
    for a in &config.allow {
        if a.text.is_some() == a.finding.is_some() {
            return Err(format!(
                "qc.toml: each [[prose.allow]] in {} needs exactly one of text or finding",
                a.path
            ));
        }
        if a.reason.trim().is_empty() {
            return Err(format!("qc.toml: allowed {} needs a reason", a.label()));
        }
        if let Some(f) = &a.finding {
            if !PAGE_FINDINGS.contains(&f.as_str()) {
                return Err(format!(
                    "qc.toml: finding {f:?} is not one of {}; allow a word or sentence by its text",
                    PAGE_FINDINGS.join(", ")
                ));
            }
        }
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(words: usize, weighted_sum: f64) -> FileScore {
        FileScore {
            path: String::new(),
            score: 0,
            words,
            weighted_sum,
            violations: vec![],
        }
    }

    #[test]
    fn pooled_matches_slop_guard_for_one_file() {
        let text = "This is a crucial, groundbreaking paradigm shift. Moreover, it is \
                    worth noting that we delve into a rich tapestry of robust ideas.";
        let r = slop_guard::analyze(text);
        let one = FileScore::of("a", r.clone());
        assert_eq!(pooled(&[one]), r.score);
    }

    #[test]
    fn pooled_weighs_by_words() {
        // 1000 clean words and 100 words with 20 weighted points: density 18.2.
        assert_eq!(pooled(&[file(1000, 0.0), file(100, 20.0)]), 48);
        assert_eq!(pooled(&[]), 100);
    }

    #[test]
    fn allowed_text_is_removed_and_stale_entries_reported() {
        let allow = Allow {
            path: "a.md".into(),
            text: Some("seen, not paid".into()),
            finding: None,
            reason: "the distinction is the point".into(),
        };
        let gone = Allow {
            path: "a.md".into(),
            text: Some("no longer here".into()),
            finding: None,
            reason: "r".into(),
        };
        let (score, stale) = score_text(
            "a.md",
            "Detected means seen, not paid, and nothing else in this sentence.\n",
            &[&allow, &gone],
        );
        assert!(score.violations.iter().all(|v| v.rule != "contrast_pair"));
        assert_eq!(stale.len(), 1);
    }

    #[test]
    fn allowed_finding_is_taken_out_of_the_score() {
        let list: String = (0..12)
            .map(|i| format!("- [ ] item number {i} is checked before launch\n"))
            .collect();
        let md = format!("A checklist for the first payment, read top to bottom.\n\n{list}");
        let (plain, _) = score_text("a.md", &md, &[]);
        assert!(plain
            .violations
            .iter()
            .any(|v| v.match_text == "bullet_density"));
        let allow = Allow {
            path: "a.md".into(),
            text: None,
            finding: Some("bullet_density".into()),
            reason: "a checklist".into(),
        };
        let (allowed, stale) = score_text("a.md", &md, &[&allow]);
        assert!(stale.is_empty());
        assert!(allowed
            .violations
            .iter()
            .all(|v| v.match_text != "bullet_density"));
        assert!(allowed.score > plain.score);
        // The same text without the finding scores what slop-guard gives it.
        let rest: f64 = allowed
            .violations
            .iter()
            .map(|v| v.penalty.unsigned_abs() as f64)
            .sum();
        assert!((allowed.weighted_sum - rest).abs() < 0.01);
    }

    #[test]
    fn page_findings_carry_no_concentration_weight() {
        let hp = Hyperparameters::default();
        for f in PAGE_FINDINGS {
            assert!(!hp.claude_categories.iter().any(|c| c.starts_with(f)));
        }
    }

    #[test]
    fn only_page_findings_can_be_allowed_by_name() {
        let dir = std::env::temp_dir().join(format!("qc-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |finding: &str| {
            std::fs::write(
                dir.join("qc.toml"),
                format!("[prose]\nmin_score = 0\n[[prose.allow]]\npath = \"a.md\"\nfinding = \"{finding}\"\nreason = \"r\"\n"),
            )
            .unwrap();
        };
        write("structural");
        assert!(load_config(&dir).is_err());
        write("contrast_pair");
        assert!(load_config(&dir).is_err());
        write("bullet_density");
        assert!(load_config(&dir).is_ok());
    }

    #[test]
    fn bands_follow_slop_guard() {
        assert_eq!(band(80), "clean");
        assert_eq!(band(79), "light");
        assert_eq!(band(19), "saturated");
    }
}
