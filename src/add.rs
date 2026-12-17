use anyhow::{bail, Context, Result};
use git2::{BranchType, Repository, WorktreeAddOptions};

use crate::repo;

pub fn run(branch: &str, print_path: bool) -> Result<()> {
    let repo = repo::open_repo_from_cwd()?;
    let base_dir = repo::base_dir(&repo).to_path_buf();

    if !repo.is_bare() {
        if let Some(workdir) = repo.workdir() {
            if std::fs::canonicalize(workdir).ok() == std::fs::canonicalize(&base_dir).ok() {
                bail!(
                    "this repository is not in branch-as-a-folder layout — run 'git wt convert' first"
                );
            }
        }
    }

    let branch_exists = repo.find_branch(branch, BranchType::Local).is_ok();
    let mut created_branch = false;

    if !branch_exists {
        if let Some((remote_ref, upstream_short)) = find_remote_tracking_ref(&repo, branch) {
            let reference = repo
                .find_reference(&remote_ref)
                .with_context(|| format!("failed to find remote ref '{}'", remote_ref))?;
            let commit = reference.peel_to_commit().with_context(|| {
                format!("remote ref '{}' does not point to a commit", remote_ref)
            })?;
            let mut created = repo
                .branch(branch, &commit, false)
                .with_context(|| format!("failed to create branch '{}'", branch))?;
            created_branch = true;
            if let Err(e) = created.set_upstream(Some(&upstream_short)) {
                let _ = created.delete();
                return Err(e).with_context(|| {
                    format!(
                        "failed to set upstream '{}' for '{}'",
                        upstream_short, branch
                    )
                });
            }
        } else {
            let current_repo = Repository::discover(".").ok();
            let head_repo = current_repo.as_ref().unwrap_or(&repo);
            let head = head_repo
                .head()
                .context("no commits yet — create an initial commit first")?;
            let head_oid = head
                .peel_to_commit()
                .context("HEAD does not point to a commit")?
                .id();
            let head_commit = repo
                .find_commit(head_oid)
                .context("failed to resolve HEAD commit")?;

            repo.branch(branch, &head_commit, false)
                .with_context(|| format!("failed to create branch '{}'", branch))?;
            created_branch = true;
        }
    }

    let worktree_path = base_dir.join(branch);

    // git2 creates the checkout dir itself, but needs parent dirs for
    // nested paths like feat/test → base_dir/feat/test/
    if let Some(parent) = worktree_path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            rollback_new_branch(&repo, branch, created_branch);
            return Err(e)
                .with_context(|| format!("failed to create directory '{}'", parent.display()));
        }
    }

    let wt_name = repo::unique_worktree_name(&repo, branch);

    let branch_ref = match repo.find_reference(&format!("refs/heads/{}", branch)) {
        Ok(r) => r,
        Err(e) => {
            rollback_new_branch(&repo, branch, created_branch);
            if let Some(parent) = worktree_path.parent() {
                repo::cleanup_empty_parents(parent, &base_dir);
            }
            return Err(e).with_context(|| format!("failed to find branch ref for '{}'", branch));
        }
    };
    let mut wt_opts = WorktreeAddOptions::new();
    wt_opts.reference(Some(&branch_ref));

    if let Err(e) = repo.worktree(&wt_name, &worktree_path, Some(&wt_opts)) {
        rollback_new_branch(&repo, branch, created_branch);
        if let Some(parent) = worktree_path.parent() {
            repo::cleanup_empty_parents(parent, &base_dir);
        }
        return Err(e).with_context(|| {
            format!(
                "failed to create worktree at '{}' — does it already exist?",
                worktree_path.display()
            )
        });
    }

    if print_path {
        let canonical = worktree_path.canonicalize().unwrap_or(worktree_path);
        println!("{}", canonical.display());
    }

    Ok(())
}

fn find_remote_tracking_ref(repo: &Repository, branch: &str) -> Option<(String, String)> {
    let origin_ref = format!("refs/remotes/origin/{branch}");
    if repo.find_reference(&origin_ref).is_ok() {
        return Some((origin_ref, format!("origin/{branch}")));
    }

    let pattern = format!("refs/remotes/*/{branch}");
    let mut refs = repo.references_glob(&pattern).ok()?;
    let mut matches: Vec<(String, String)> = Vec::new();
    for r in &mut refs {
        let Ok(r) = r else { continue };
        let Ok(name) = r.name() else { continue };
        if name.ends_with("/HEAD") {
            continue;
        }
        if let Some(short) = name.strip_prefix("refs/remotes/") {
            matches.push((name.to_string(), short.to_string()));
        }
    }
    if matches.len() == 1 {
        matches.pop()
    } else {
        None
    }
}

fn rollback_new_branch(repo: &Repository, branch: &str, created_branch: bool) {
    if created_branch {
        if let Ok(mut b) = repo.find_branch(branch, BranchType::Local) {
            let _ = b.delete();
        }
    }
}
