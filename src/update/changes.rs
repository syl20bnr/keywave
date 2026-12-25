use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ChangeKind {
    Feature,
    Fix,
    Improvement,
    Maintenance,
    Other,
}

impl ChangeKind {
    pub const ALL: [Self; 5] = [
        Self::Feature,
        Self::Fix,
        Self::Improvement,
        Self::Maintenance,
        Self::Other,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Feature => "New",
            Self::Fix => "Fixes",
            Self::Improvement => "Improvements",
            Self::Maintenance => "Maintenance",
            Self::Other => "Other changes",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Some(match text.trim().to_ascii_lowercase().as_str() {
            "feat" | "added" | "new" | "feature" | "features" => Self::Feature,
            "fix" | "fixes" | "fixed" | "bug fixes" | "security" => Self::Fix,
            "perf" | "refactor" | "ux" | "ui" | "changed" | "improved" | "improvements" => {
                Self::Improvement
            }
            "maintenance" | "chore" | "docs" | "test" | "build" | "ci" | "deps" => {
                Self::Maintenance
            }
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub kind: ChangeKind,
    pub summary: String,
}

pub(super) fn commits(json: &[u8]) -> serde_json::Result<Vec<Change>> {
    #[derive(Deserialize)]
    struct Comparison {
        commits: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Entry {
        commit: Commit,
    }
    #[derive(Deserialize)]
    struct Commit {
        message: String,
    }
    let comparison: Comparison = serde_json::from_slice(json)?;
    let subjects = comparison
        .commits
        .iter()
        .filter_map(|entry| entry.commit.message.lines().next())
        .filter(|subject| !subject.starts_with("Merge "))
        .collect::<Vec<_>>();
    Ok(summarize(&subjects.join("\n")))
}

/// Accept both curated changelog sections and GitHub's generated PR bullets.
/// Render as plain text only. Never follow links from the release body.
pub(super) fn summarize(body: &str) -> Vec<Change> {
    let mut section = ChangeKind::Other;
    let mut changes = Vec::new();
    for line in body.lines().map(str::trim) {
        if line.starts_with('#') {
            let title = line.trim_start_matches('#').trim();
            if title.eq_ignore_ascii_case("New Contributors") {
                break;
            }
            section = ChangeKind::parse(title).unwrap_or(ChangeKind::Other);
            continue;
        }
        let mut subject = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .unwrap_or(line)
            .trim();
        if subject.is_empty() || subject.starts_with("**Full Changelog") {
            continue;
        }
        if let Some((title, credit)) = subject.rsplit_once(" by @")
            && credit.contains(" in https://github.com/")
        {
            subject = title;
        }
        let mut kind = section;
        let mut breaking = false;
        if let Some((prefix, title)) = subject.split_once(':')
            && let Some(category) = ChangeKind::parse(prefix.split(['(', '!']).next().unwrap())
        {
            kind = category;
            breaking = prefix.ends_with('!');
            subject = title.trim();
        }
        let mut chars = subject.chars();
        if let Some(first) = chars.next() {
            let label = if breaking { "Breaking change · " } else { "" };
            let summary = format!("{label}{}{}", first.to_uppercase(), chars.as_str());
            changes.push(Change { kind, summary });
        }
    }
    changes.sort_by_key(|change| change.kind);
    changes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falls_back_to_commit_subjects_without_messages_or_merge_noise() {
        let changes = commits(
            br#"{"commits":[
            {"commit":{"message":"Merge pull request #12"}},
            {"commit":{"message":"fix: stuck modifier\n\nInternal details"}}
        ]}"#,
        )
        .unwrap();
        assert_eq!(
            changes,
            [Change {
                kind: ChangeKind::Fix,
                summary: "Stuck modifier".into()
            }]
        );
    }

    #[test]
    fn combines_sections_and_conventional_subjects() {
        let changes = summarize(
            "## Fixed\n- Dragging\n### Added\n* état du réseau\n\
             ## What's Changed\n* feat(ui)!: new layout by @a in https://github.com/x/y/pull/2\n\
             * docs: shortcuts\n**Full Changelog**: https://github.com/x/y/compare",
        );
        assert_eq!(
            changes
                .iter()
                .map(|c| (c.kind, c.summary.as_str()))
                .collect::<Vec<_>>(),
            [
                (ChangeKind::Feature, "État du réseau"),
                (ChangeKind::Feature, "Breaking change · New layout"),
                (ChangeKind::Fix, "Dragging"),
                (ChangeKind::Maintenance, "Shortcuts"),
            ]
        );
    }
}
