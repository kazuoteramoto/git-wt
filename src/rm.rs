use anyhow::{bail, Context, Result};
use git2::BranchType;

use crate::repo;

pub fn run(branch: &str, force: bool) -> Result<()> {
    let repo = repo::open_repo_from_cwd()?;

    // 1. Protect primary checkout from removal
    if !repo.is_bare() {
        if let Ok(head) = repo.head() {
            if let Ok(head_branch) = head.shorthand() {
                if head_branch == branch {
                    bail!(
                        "cannot remove '{}' — it is the primary checkout (HEAD).\n\
                         To remove it, clone again or change the primary checkout branch.",
                        branch
                    );
                }
            }
        }
    }

    // 2. Find the linked worktree matching this branch (avoids feat/test vs feat-test collisions)
    let wt = repo::find_worktree_for_branch(&repo, branch)?
        .with_context(|| format!("no worktree for branch '{}'", branch))?;

    // Guard: refuse to remove a worktree while standing inside it
    if let Ok(cwd) = std::env::current_dir() {
        let cwd_canon = std::fs::canonicalize(&cwd).unwrap_or(cwd);
        let wt_canon = std::fs::canonicalize(wt.path()).unwrap_or_else(|_| wt.path().to_path_buf());
        if cwd_canon.starts_with(&wt_canon) {
            bail!(
                "cannot remove '{}' while standing inside its worktree — cd out first",
                branch
            );
        }
    }

    // 3. Refuse unclean worktrees unless forced, like `git worktree remove`
    if !force {
        let wt_repo = git2::Repository::open_from_worktree(&wt)?;
        if repo::is_working_tree_dirty(&wt_repo) {
            bail!(
                "worktree for branch '{}' contains modified or untracked files — \
                 commit or stash them first, or use -f to force removal",
                branch
            );
        }

        // 4. Determine default branch for merge check (try local branch first, then remote ref)
        let (default_branch, default_oid) = resolve_default_branch_oid(&repo)?;

        // 5. Check merge status
        let branch_ref = repo
            .find_branch(branch, BranchType::Local)
            .with_context(|| format!("branch '{}' not found", branch))?;
        let branch_commit = branch_ref
            .get()
            .peel_to_commit()
            .context("failed to resolve branch to commit")?;
        let branch_oid = branch_commit.id();

        let is_merged = branch_oid == default_oid
            || repo
                .graph_descendant_of(default_oid, branch_oid)
                .unwrap_or(false);

        if !is_merged {
            let (ahead, _behind) = repo
                .graph_ahead_behind(branch_oid, default_oid)
                .unwrap_or((0, 0));

            bail!(
                "branch '{}' is not fully merged into '{}' ({} unmerged commit(s))\n\
                 If you are sure, use: git wt rm -f {}",
                branch,
                default_branch,
                ahead,
                branch
            );
        }
    }

    // 6. Prune worktree (removes metadata + working tree directory)
    let wt_path = wt.path().to_path_buf();
    let base_dir = repo::base_dir(&repo).to_path_buf();
    let mut prune_opts = git2::WorktreePruneOptions::new();
    prune_opts.valid(true);
    prune_opts.working_tree(true);
    wt.prune(Some(&mut prune_opts))
        .with_context(|| format!("failed to remove worktree '{}'", branch))?;

    if let Some(parent) = wt_path.parent() {
        repo::cleanup_empty_parents(parent, &base_dir);
    }

    // 7. Delete the local branch
    let mut branch_obj = repo
        .find_branch(branch, BranchType::Local)
        .with_context(|| format!("branch '{}' not found for deletion", branch))?;
    branch_obj
        .delete()
        .with_context(|| format!("failed to delete branch '{}'", branch))?;

    eprintln!("Removed worktree and branch '{}'", branch);
    Ok(())
}

fn resolve_default_branch_oid(repo: &git2::Repository) -> Result<(String, git2::Oid)> {
    if let Ok((default_branch, remote_ref)) = repo::cached_default_branch_ref(repo) {
        if let Ok(local_ref) = repo.find_branch(&default_branch, BranchType::Local) {
            let oid = local_ref
                .get()
                .peel_to_commit()
                .context("failed to resolve default branch to commit")?
                .id();
            return Ok((default_branch, oid));
        }
        if let Ok(r_ref) = repo.find_reference(&remote_ref) {
            let oid = r_ref
                .peel_to_commit()
                .context("failed to resolve remote default branch to commit")?
                .id();
            return Ok((default_branch, oid));
        }
    }

    let default_branch = repo::default_branch_local(repo)
        .context("cannot determine default branch for merge check")?;
    let default_ref = repo
        .find_branch(&default_branch, BranchType::Local)
        .with_context(|| format!("default branch '{}' not found locally", default_branch))?;
    let oid = default_ref
        .get()
        .peel_to_commit()
        .context("failed to resolve default branch to commit")?
        .id();
    Ok((default_branch, oid))
}
