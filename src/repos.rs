use crate::config::GitCredentials;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tokio::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepoProvider {
    Github,
    Bitbucket,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoSpec {
    pub provider: RepoProvider,
    /// Repository slug (`owner/name`) or full git URL.
    pub repo: String,
    #[serde(default)]
    pub branch: Option<String>,
    /// Optional target directory name inside the session workspace.
    #[serde(default)]
    pub dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClonedRepo {
    pub provider: RepoProvider,
    pub repo: String,
    pub branch: Option<String>,
    pub path: PathBuf,
    pub remote_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoStatus {
    pub repo: String,
    pub provider: RepoProvider,
    pub path: PathBuf,
    pub branch: String,
    pub status: String,
}

/// Prepare a session workspace directory and clone all requested GitHub/Bitbucket repositories into it.
pub async fn prepare_workspace(
    workspaces_dir: &Path,
    session_id: &str,
    repos: &[RepoSpec],
    creds: &GitCredentials,
) -> Result<(PathBuf, Vec<ClonedRepo>), String> {
    let workspace_root = workspaces_dir.join(session_id);
    tokio::fs::create_dir_all(&workspace_root)
        .await
        .map_err(|e| format!("failed to create workspace '{}': {e}", workspace_root.display()))?;

    let mut cloned = Vec::with_capacity(repos.len());
    for spec in repos {
        let dir_name = resolve_dir_name(spec)?;
        let target_dir = workspace_root.join(&dir_name);
        if target_dir.exists() {
            return Err(format!(
                "duplicate target directory '{}' in workspace",
                dir_name
            ));
        }

        let (clone_url, display_url) = build_urls(spec, creds)?;
        run_git_clone(&clone_url, spec.branch.as_deref(), &target_dir, &display_url).await?;

        // Strip embedded credentials from `.git/config` so tokens aren't persisted on disk.
        if clone_url != display_url {
            let _ = run_git(&target_dir, &["remote", "set-url", "origin", &display_url]).await;
        }

        cloned.push(ClonedRepo {
            provider: spec.provider,
            repo: spec.repo.clone(),
            branch: spec.branch.clone(),
            path: target_dir,
            remote_url: display_url,
        });
    }

    Ok((workspace_root, cloned))
}

/// Inspect current branch and short `git status` for each repository in a session.
pub async fn collect_repo_statuses(repos: &[ClonedRepo]) -> Vec<RepoStatus> {
    let mut out = Vec::with_capacity(repos.len());
    for repo in repos {
        let branch = run_git(&repo.path, &["rev-parse", "--abbrev-ref", "HEAD"])
            .await
            .unwrap_or_else(|e| format!("error: {e}"));
        let status = run_git(&repo.path, &["status", "--short"])
            .await
            .unwrap_or_else(|e| format!("error: {e}"));

        out.push(RepoStatus {
            repo: repo.repo.clone(),
            provider: repo.provider,
            path: repo.path.clone(),
            branch: branch.trim().to_string(),
            status: status.trim_end().to_string(),
        });
    }
    out
}

fn resolve_dir_name(spec: &RepoSpec) -> Result<String, String> {
    let raw = match &spec.dir {
        Some(d) => d.trim(),
        None => spec
            .repo
            .trim_end_matches('/')
            .trim_end_matches(".git")
            .rsplit('/')
            .next()
            .unwrap_or(""),
    };

    if raw.is_empty()
        || raw == "."
        || raw == ".."
        || raw.contains('/')
        || raw.contains('\\')
        || raw.contains("..")
    {
        return Err(format!("invalid target directory name '{raw}'"));
    }

    Ok(raw.to_string())
}

fn build_urls(spec: &RepoSpec, creds: &GitCredentials) -> Result<(String, String), String> {
    let repo = spec.repo.trim();
    if repo.starts_with("http://")
        || repo.starts_with("https://")
        || repo.starts_with("git@")
        || repo.starts_with("file://")
    {
        return Ok((repo.to_string(), repo.to_string()));
    }

    let slug = repo.trim_start_matches('/').trim_end_matches(".git");
    if !slug.contains('/') || slug.contains("..") {
        return Err(format!(
            "invalid repository slug '{repo}'; expected 'owner/name' or a git URL"
        ));
    }

    match spec.provider {
        RepoProvider::Github => {
            let display = format!("https://github.com/{slug}.git");
            let clone = match &creds.github_token {
                Some(token) => format!("https://x-access-token:{token}@github.com/{slug}.git"),
                None => display.clone(),
            };
            Ok((clone, display))
        }
        RepoProvider::Bitbucket => {
            let display = format!("https://bitbucket.org/{slug}.git");
            let clone = if let Some(token) = &creds.bitbucket_token {
                format!("https://x-token-auth:{token}@bitbucket.org/{slug}.git")
            } else if let (Some(user), Some(pass)) =
                (&creds.bitbucket_user, &creds.bitbucket_app_password)
            {
                format!("https://{user}:{pass}@bitbucket.org/{slug}.git")
            } else {
                display.clone()
            };
            Ok((clone, display))
        }
    }
}

async fn run_git_clone(
    clone_url: &str,
    branch: Option<&str>,
    target_dir: &Path,
    display_url: &str,
) -> Result<(), String> {
    let mut cmd = Command::new("git");
    cmd.arg("clone");
    if let Some(b) = branch {
        cmd.arg("--branch").arg(b);
    }
    cmd.arg(clone_url).arg(target_dir);
    cmd.env("GIT_TERMINAL_PROMPT", "0");

    let output = cmd
        .output()
        .await
        .map_err(|e| format!("failed to execute git clone for {display_url}: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "git clone failed for {display_url}: {}",
            stderr.trim()
        ));
    }
    Ok(())
}

async fn run_git(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .await
        .map_err(|e| format!("failed to execute git: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(stderr.trim().to_string());
    }

    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dir_name_rejects_traversal() {
        let bad = RepoSpec {
            provider: RepoProvider::Github,
            repo: "owner/repo".into(),
            branch: None,
            dir: Some("../escape".into()),
        };
        assert!(resolve_dir_name(&bad).is_err());

        let good = RepoSpec {
            provider: RepoProvider::Bitbucket,
            repo: "team/backend.git".into(),
            branch: None,
            dir: None,
        };
        assert_eq!(resolve_dir_name(&good).unwrap(), "backend");
    }

    #[test]
    fn builds_github_and_bitbucket_urls_with_tokens() {
        let creds = GitCredentials {
            github_token: Some("ghp_123".into()),
            bitbucket_token: Some("bb_456".into()),
            ..Default::default()
        };

        let gh = RepoSpec {
            provider: RepoProvider::Github,
            repo: "acme/web".into(),
            branch: None,
            dir: None,
        };
        let (clone_url, display_url) = build_urls(&gh, &creds).unwrap();
        assert_eq!(clone_url, "https://x-access-token:ghp_123@github.com/acme/web.git");
        assert_eq!(display_url, "https://github.com/acme/web.git");

        let bb = RepoSpec {
            provider: RepoProvider::Bitbucket,
            repo: "acme/api".into(),
            branch: None,
            dir: None,
        };
        let (clone_url, display_url) = build_urls(&bb, &creds).unwrap();
        assert_eq!(clone_url, "https://x-token-auth:bb_456@bitbucket.org/acme/api.git");
        assert_eq!(display_url, "https://bitbucket.org/acme/api.git");
    }
}

