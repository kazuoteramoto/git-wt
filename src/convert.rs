use anyhow::{bail, Context, Result};
use git2::Repository;
use std::path::{Path, PathBuf};

use crate::repo;

/// Convert the current directory (must be a plain git repo) to the
/// branch-as-a-folder layout. The working tree moves into a subdirectory
/// named after the current branch.
pub fn run() -> Result<()> {
    let cwd = std::env::current_dir().context("failed to get current directory")?;

    // Guard: .git must be a directory (not a gitlink file from a worktree)
    let dot_git = cwd.join(".git");
    if !dot_git.is_dir() {
        if dot_git.is_file() {
            bail!("this is a linked worktree — convert only works on a plain git repository");
        }
        bail!("not a git repository (no .git directory)");
    }

    // Open the repo
    let repo = Repository::open(&cwd).context("failed to open git repository")?;

    // Guard: not bare
    if repo.is_bare() {
        bail!("bare repositories cannot be converted");
    }

    // Guard: no submodules (moving workdir would break relative submodule gitdirs)
    if !repo.submodules().map(|s| s.is_empty()).unwrap_or(true) {
        bail!("repositories with submodules cannot be converted automatically");
    }

    // Guard: core.worktree not already set (already converted)
    // Canonicalize both paths — on macOS /tmp is a symlink to /private/tmp
    let workdir_matches = repo
        .workdir()
        .map(|w| std::fs::canonicalize(w).ok() == std::fs::canonicalize(&cwd).ok())
        .unwrap_or(false);
    let has_worktree_config = repo
        .config()
        .ok()
        .and_then(|c| c.get_string("core.worktree").ok())
        .is_some();
    if !workdir_matches && has_worktree_config {
        bail!("this repository is already converted or has core.worktree set");
    }

    // Guard: clean working tree
    if repo::is_working_tree_dirty(&repo) {
        bail!("working tree is dirty — commit or stash changes first");
    }

    // Guard: HEAD exists (at least one commit) and is on a branch (not detached)
    let head = repo
        .head()
        .context("no commits yet — create an initial commit first")?;
    if repo.head_detached().unwrap_or(false) || !head.is_branch() {
        bail!("HEAD is detached — checkout a branch before converting");
    }
    let branch = head
        .shorthand()
        .context("HEAD does not point to a branch")?
        .to_string();

    let branch_dir = cwd.join(&branch);
    if branch_dir.exists() {
        bail!("directory '{}' already exists", branch);
    }

    // Get all working tree entries (files and dirs to move)
    let mut entries: Vec<PathBuf> = Vec::new();
    for entry in std::fs::read_dir(&cwd).context("failed to read directory")? {
        let entry = entry.context("failed to read directory entry")?;
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name != ".git" {
            entries.push(path);
        }
    }

    eprintln!("Converting to branch-as-a-folder layout...");
    eprintln!("  branch: {}", branch);
    eprintln!("  moving {} entries into {}/", entries.len(), branch);

    // Move entries into a temporary staging directory first so nested branch
    // names (e.g. feat/login when a tracked feat/ directory exists) never collide.
    let staging_dir = unique_staging_dir(&cwd);
    std::fs::create_dir(&staging_dir).with_context(|| {
        format!(
            "failed to create staging directory '{}'",
            staging_dir.display()
        )
    })?;

    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(entries.len());
    for entry in &entries {
        let name = entry.file_name().context("entry has no file name")?;
        let dest = staging_dir.join(name);
        if let Err(e) = std::fs::rename(entry, &dest) {
            rollback_moves(&moved);
            let _ = std::fs::remove_dir(&staging_dir);
            return Err(e).with_context(|| format!("failed to move '{}'", entry.display()));
        }
        moved.push((entry.clone(), dest));
    }

    if let Some(parent) = branch_dir.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            rollback_moves(&moved);
            let _ = std::fs::remove_dir(&staging_dir);
            cleanup_empty_parents(parent, &cwd);
            return Err(e)
                .with_context(|| format!("failed to create directory '{}'", parent.display()));
        }
    }

    if let Err(e) = std::fs::rename(&staging_dir, &branch_dir) {
        rollback_moves(&moved);
        let _ = std::fs::remove_dir(&staging_dir);
        if let Some(parent) = branch_dir.parent() {
            cleanup_empty_parents(parent, &cwd);
        }
        return Err(e)
            .with_context(|| format!("failed to create directory '{}'", branch_dir.display()));
    }

    // Set workdir and create gitlink
    if let Err(e) = repo.set_workdir(&branch_dir, true) {
        let from_branch_dir: Vec<(PathBuf, PathBuf)> = moved
            .iter()
            .filter_map(|(orig, _)| {
                orig.file_name()
                    .map(|name| (orig.clone(), branch_dir.join(name)))
            })
            .collect();
        rollback_moves(&from_branch_dir);
        cleanup_empty_parents(&branch_dir, &cwd);
        return Err(e).context("failed to set workdir");
    }

    eprintln!("Converted: {}/", cwd.display());
    Ok(())
}

fn unique_staging_dir(cwd: &Path) -> PathBuf {
    let pid = std::process::id();
    for attempt in 0u32.. {
        let name = if attempt == 0 {
            format!(".git-wt-convert-tmp-{pid}")
        } else {
            format!(".git-wt-convert-tmp-{pid}-{attempt}")
        };
        let candidate = cwd.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    unreachable!()
}

fn rollback_moves(moved: &[(PathBuf, PathBuf)]) {
    for (orig, current) in moved.iter().rev() {
        let _ = std::fs::rename(current, orig);
    }
}

fn cleanup_empty_parents(mut dir: &Path, stop_at: &Path) {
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
