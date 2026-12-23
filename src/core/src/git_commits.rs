//! Read-only local Git commit collector with privacy redaction (ported from Work-Review).

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use eyes_on_me_shared::{GitCommitEntry, GitRepoSummary};
use time::{Date, OffsetDateTime, UtcOffset, format_description};

use crate::command::{DEFAULT_MAX_OUTPUT_BYTES, run_command_with_timeout};
use crate::privacy::redact_sensitive_text;

const MAX_COMMITS_PER_REPO: usize = 50;
const MAX_REPOS: usize = 32;
const GIT_TIMEOUT: Duration = Duration::from_secs(5);

fn build_git_command(repo_dir: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(repo_dir);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

fn is_valid_iso_date(date: &str) -> bool {
    let Ok(format) = format_description::parse("[year]-[month]-[day]") else {
        return false;
    };
    date.len() == 10 && Date::parse(date, &format).is_ok()
}

fn detect_repo_branch(repo_dir: &Path) -> Option<String> {
    let output = run_command_with_timeout(
        build_git_command(repo_dir).args(["rev-parse", "--abbrev-ref", "HEAD"]),
        GIT_TIMEOUT,
        4096,
    )?;
    if !output.status.success() {
        return None;
    }
    let branch = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!branch.is_empty() && branch != "HEAD").then_some(branch)
}

fn detect_default_author(repo_dir: &Path) -> Option<String> {
    for key in ["user.email", "user.name"] {
        let Some(output) = run_command_with_timeout(
            build_git_command(repo_dir).args(["config", "--get", key]),
            GIT_TIMEOUT,
            4096,
        ) else {
            continue;
        };
        if output.status.success() {
            let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !value.is_empty() && !value.starts_with('-') {
                return Some(value);
            }
        }
    }
    None
}

fn format_local_hhmm(timestamp: i64) -> String {
    let offset = UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC);
    OffsetDateTime::from_unix_timestamp(timestamp)
        .map(|dt| {
            let local = dt.to_offset(offset);
            format!("{:02}:{:02}", local.hour(), local.minute())
        })
        .unwrap_or_else(|_| "--:--".to_string())
}

pub fn parse_git_log_lines(stdout: &str) -> Vec<GitCommitEntry> {
    let mut commits = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(3, '\x1f');
        let Some(hash) = parts.next().map(str::trim).filter(|v| !v.is_empty()) else {
            continue;
        };
        let Some(timestamp) = parts.next().and_then(|v| v.trim().parse::<i64>().ok()) else {
            continue;
        };
        let subject = parts
            .next()
            .map(|s| s.replace(['\r', '\n'], " ").trim().to_string())
            .unwrap_or_default();
        if subject.is_empty() {
            continue;
        }
        commits.push(GitCommitEntry {
            hash: hash.to_string(),
            timestamp,
            time_label: format_local_hhmm(timestamp),
            subject,
        });
    }
    commits
}

pub fn collect_git_commits_for_date(
    repo_paths: &[String],
    date: &str,
    author_filter: Option<&str>,
    redact_terms: &[String],
) -> Vec<GitRepoSummary> {
    let date = date.trim();
    if !is_valid_iso_date(date) || repo_paths.is_empty() {
        return Vec::new();
    }
    let explicit_author = author_filter
        .map(str::trim)
        .filter(|value| !value.is_empty() && !value.starts_with('-'))
        .map(str::to_string);

    let since = format!("{date} 00:00:00");
    let until = format!("{date} 23:59:59");
    let mut results = Vec::new();

    for raw_path in repo_paths.iter().take(MAX_REPOS) {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            continue;
        }
        let repo_dir = Path::new(trimmed);
        if !repo_dir.is_dir() || !repo_dir.join(".git").exists() {
            continue;
        }
        let effective_author = explicit_author
            .clone()
            .or_else(|| detect_default_author(repo_dir));
        let mut cmd = build_git_command(repo_dir);
        cmd.args([
            "log",
            "--no-merges",
            "--date=unix",
            "--pretty=format:%h%x1f%ct%x1f%s",
        ])
        .arg(format!("--since={since}"))
        .arg(format!("--until={until}"))
        .arg(format!("--max-count={MAX_COMMITS_PER_REPO}"));
        if let Some(ref author) = effective_author {
            cmd.arg(format!("--author={author}"));
        }
        let Some(output) = run_command_with_timeout(&mut cmd, GIT_TIMEOUT, DEFAULT_MAX_OUTPUT_BYTES)
        else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let mut commits = parse_git_log_lines(&String::from_utf8_lossy(&output.stdout));
        if commits.is_empty() {
            continue;
        }
        for commit in &mut commits {
            commit.subject = redact_sensitive_text(&commit.subject, redact_terms);
        }
        let repo_name = repo_dir
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| trimmed.to_string());
        let branch = detect_repo_branch(repo_dir);
        results.push(GitRepoSummary {
            repo_name,
            repo_path: trimmed.to_string(),
            branch,
            commits,
        });
    }
    results
}

pub fn format_git_commits_markdown(summaries: &[GitRepoSummary]) -> String {
    let total: usize = summaries.iter().map(|r| r.commits.len()).sum();
    if total == 0 {
        return String::new();
    }
    let mut out = format!(
        "## 代码提交产出\n\n> 共关联 **{}** 个仓库，**{total}** 条提交记录。\n",
        summaries.len()
    );
    for repo in summaries {
        let branch = repo
            .branch
            .as_deref()
            .map(|b| format!(" (`{b}`)"))
            .unwrap_or_default();
        out.push_str(&format!("\n### {}{branch}\n\n", repo.repo_name));
        for commit in &repo.commits {
            out.push_str(&format!(
                "- `{}` {} — {}\n",
                commit.hash, commit.time_label, commit.subject
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_git_log_lines_and_ignores_invalid() {
        let sample = "\nabc1234\x1f1700000000\x1ffix: handle edge case\nbad\n";
        let commits = parse_git_log_lines(sample);
        assert_eq!(commits.len(), 1);
        assert_eq!(commits[0].hash, "abc1234");
        assert_eq!(commits[0].subject, "fix: handle edge case");
    }

    #[test]
    fn rejects_invalid_date_and_option_injection() {
        assert!(collect_git_commits_for_date(&[".".into()], "2026-99-99", None, &[]).is_empty());
        assert!(collect_git_commits_for_date(&[".".into()], "--exec=evil", None, &[]).is_empty());
    }
}
