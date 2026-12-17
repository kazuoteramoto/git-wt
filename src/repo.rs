use anyhow::{Context, Result};
use git2::{BranchType, Repository};
use std::path::Path;

/// Open the common repository from cwd, following worktree links.
pub fn open_repo_from_cwd() -> Result<Repository> {
    let repo =
        Repository::discover(".").context("not in a git repository — run this from a worktree")?;

    if repo.is_worktree() {
        let worktree_gitdir = repo.path().to_path_buf();
        let commondir_path = worktree_gitdir.join("commondir");
        if commondir_path.exists() {
            let commondir = std::fs::read_to_string(&commondir_path)
                .context("failed to read commondir file")?;
            let commondir = commondir.trim();
            let resolved = worktree_gitdir.join(commondir);
            let resolved = std::fs::canonicalize(&resolved).unwrap_or(resolved);
            return Repository::open(&resolved).with_context(|| {
                format!("failed to open common git dir at '{}'", resolved.display())
            });
        }
    }

    Ok(repo)
}

/// Get the base directory (parent of the common .git dir).
pub fn base_dir(repo: &Repository) -> &Path {
    repo.path().parent().expect("git dir has no parent")
}

/// Determine the default branch and its remote-tracking ref from the
/// locally-cached remote HEAD symref.
/// No network access — the symref is set during clone/fetch.
///
/// Tries `origin` first (standard git convention), then falls back to any
/// `refs/remotes/*/HEAD` reference to support custom remote names
/// (e.g. `git wt clone -o upstream <url>`).
pub fn cached_default_branch_ref(repo: &Repository) -> Result<(String, String)> {
    // Try origin first — deterministic, matches git convention
    if let Ok(head_ref) = repo.find_reference("refs/remotes/origin/HEAD") {
        if let Ok(Some(target)) = head_ref.symbolic_target() {
            let branch = target
                .strip_prefix("refs/remotes/origin/")
                .unwrap_or(target)
                .to_string();
            return Ok((branch, target.to_string()));
        }
    }

    // Fallback: enumerate any remote HEAD (for custom --origin names)
    let mut refs = repo
        .references_glob("refs/remotes/*/HEAD")
        .context("failed to enumerate remote references")?;

    for head_ref_result in &mut refs {
        let head_ref = head_ref_result.context("failed to iterate remote references")?;
        if let Ok(Some(target)) = head_ref.symbolic_target() {
            // Derive the prefix from the HEAD ref name:
            //   "refs/remotes/upstream/HEAD" → "refs/remotes/upstream/"
            // Then strip it from the target to get the branch name, which
            // correctly handles nested names like "feature/foo".
            let head_name = head_ref.name().unwrap_or("");
            let remote_prefix = head_name.strip_suffix("HEAD").unwrap_or(head_name);
            let branch = target
                .strip_prefix(remote_prefix)
                .unwrap_or(target)
                .to_string();
            return Ok((branch, target.to_string()));
        }
    }

    anyhow::bail!("cannot determine default branch — no remote HEAD found")
}

/// Fallback: try common default branch names locally.
pub fn default_branch_local(repo: &Repository) -> Result<String> {
    for name in &["main", "master"] {
        if repo.find_branch(name, BranchType::Local).is_ok() {
            return Ok(name.to_string());
        }
    }
    anyhow::bail!("cannot determine default branch — no 'main', 'master', or remote HEAD found")
}

/// Check whether the working tree has uncommitted changes.
pub fn is_working_tree_dirty(repo: &Repository) -> bool {
    repo.statuses(Some(
        git2::StatusOptions::new()
            .include_untracked(true)
            .include_ignored(false),
    ))
    .map(|s| !s.is_empty())
    .unwrap_or(true) // treat errors as dirty (safe for guards)
}
/// Derive a flat worktree name from a branch name.
/// Branch names with / (e.g. feat/test) would create nested directories
/// under .git/worktrees/ that git can't enumerate, so replace / with -.
pub fn worktree_name(branch: &str) -> String {
    branch.replace('/', "-")
}

/// Derive a non-colliding worktree metadata name under `.git/worktrees/`.
pub fn unique_worktree_name(repo: &Repository, branch: &str) -> String {
    let base = worktree_name(branch);
    if repo.find_worktree(&base).is_err() {
        return base;
    }
    for n in 2u32.. {
        let candidate = format!("{base}-{n}");
        if repo.find_worktree(&candidate).is_err() {
            return candidate;
        }
    }
    unreachable!()
}

/// Remove empty directories walking up from `dir` until `stop_at` (exclusive).
pub fn cleanup_empty_parents(mut dir: &Path, stop_at: &Path) {
    while dir != stop_at && dir.starts_with(stop_at) {
        if std::fs::remove_dir(dir).is_err() {
            break;
        }
        match dir.parent() {
            Some(p) => dir = p,
            None => break,
        }
    }
}

/// Find the linked worktree whose checked-out branch (or expected path, if
/// missing/prunable) matches `branch`.
pub fn find_worktree_for_branch(repo: &Repository, branch: &str) -> Result<Option<git2::Worktree>> {
    let base = base_dir(repo);
    let expected_path = base.join(branch);
    let worktree_names = repo.worktrees().context("failed to list worktrees")?;

    for wt_name in worktree_names.iter() {
        let wt_name = wt_name
            .context("invalid worktree name")?
            .context("worktree has no name")?;
        let wt = match repo.find_worktree(wt_name) {
            Ok(wt) => wt,
            Err(_) => continue,
        };

        if let Ok(wt_repo) = Repository::open_from_worktree(&wt) {
            if let Ok(head) = wt_repo.head() {
                if head.is_branch() && head.shorthand().ok() == Some(branch) {
                    return Ok(Some(wt));
                }
            }
        } else {
            let wt_path = wt.path().components().collect::<std::path::PathBuf>();
            let exp_path = expected_path.components().collect::<std::path::PathBuf>();
            if wt_path == exp_path {
                return Ok(Some(wt));
            }
        }
    }

    Ok(None)
}
