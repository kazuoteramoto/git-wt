use anyhow::{Context, Result};
use git2::Repository;
use std::io::IsTerminal;
use std::path::PathBuf;

use clap::ColorChoice;
use owo_colors::OwoColorize;

use crate::repo;

pub fn run(verbose: bool, color_flag: ColorChoice) -> Result<()> {
    let repo = repo::open_repo_from_cwd()?;
    let base = repo::base_dir(&repo);
    let use_color = color_enabled(&repo, color_flag);

    // Detect which worktree we're standing inside by canonical workdir path
    let current_workdir = detect_current_workdir();

    // Collect metadata for all checkouts
    struct Entry {
        name: String,
        path: String,
        workdir: Option<PathBuf>,
        short_sha: String,
        message: String,
        dirty: Option<bool>,
    }
    let mut entries: Vec<Entry> = Vec::new();

    // Primary checkout (reuse already-opened repo)
    if !repo.is_bare() {
        if let Some(workdir) = repo.workdir() {
            let name = checkout_name(&repo, "(unknown)");
            let path = rel_path(base, workdir, &name);
            let canon_workdir = std::fs::canonicalize(workdir).ok();
            let (oid, message) = head_info(&repo);
            let short_sha = short_sha_str(&repo, oid);
            let dirty = if verbose {
                Some(repo::is_working_tree_dirty(&repo))
            } else {
                None
            };
            entries.push(Entry {
                name,
                path,
                workdir: canon_workdir,
                short_sha,
                message,
                dirty,
            });
        }
    }

    // Linked worktrees
    let worktree_names = repo.worktrees().context("failed to list worktrees")?;
    for wt_name in worktree_names.iter() {
        let wt_name_opt = wt_name.context("invalid worktree name")?;
        let wt_name = wt_name_opt.context("worktree has no name")?;
        if let Ok(wt) = repo.find_worktree(wt_name) {
            let path = rel_path(base, wt.path(), wt_name);
            if let Ok(wt_repo) = Repository::open_from_worktree(&wt) {
                // Use branch name from HEAD (may differ from worktree name, e.g. feat/test → feat-test)
                let name = checkout_name(&wt_repo, wt_name);
                let canon_workdir = std::fs::canonicalize(wt.path()).ok();
                let (oid, message) = head_info(&wt_repo);
                let short_sha = short_sha_str(&wt_repo, oid);
                let dirty = if verbose {
                    Some(repo::is_working_tree_dirty(&wt_repo))
                } else {
                    None
                };
                entries.push(Entry {
                    name,
                    path,
                    workdir: canon_workdir,
                    short_sha,
                    message,
                    dirty,
                });
            } else {
                let name = wt
                    .path()
                    .strip_prefix(base)
                    .ok()
                    .and_then(|p| p.to_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| wt_name.to_string());
                entries.push(Entry {
                    name,
                    path,
                    workdir: None,
                    short_sha: "-".to_string(),
                    message: "(prunable)".to_string(),
                    dirty: None,
                });
            }
        }
    }

    // Sort: current worktree first, then alphabetical (matching git branch)
    entries.sort_by(|a, b| {
        let a_cur = current_workdir.is_some() && current_workdir == a.workdir;
        let b_cur = current_workdir.is_some() && current_workdir == b.workdir;
        b_cur
            .cmp(&a_cur)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    // Compute column widths for alignment (using char counts; padding applied before ANSI colors)
    let max_name_width = entries
        .iter()
        .map(|e| e.name.chars().count())
        .max()
        .unwrap_or(0);
    let max_sha_width = entries
        .iter()
        .map(|e| e.short_sha.chars().count())
        .max()
        .unwrap_or(0);
    let max_msg_width = entries
        .iter()
        .map(|e| e.message.chars().count())
        .max()
        .unwrap_or(0);
    let max_path_width = entries
        .iter()
        .map(|e| e.path.chars().count())
        .max()
        .unwrap_or(0);

    for entry in &entries {
        let is_current = current_workdir.is_some() && current_workdir == entry.workdir;
        let marker = color(if is_current { "*" } else { " " }, Color::Green, use_color);
        let branch = color(
            &pad_right(&entry.name, max_name_width),
            if is_current {
                Color::Green
            } else {
                Color::None
            },
            use_color,
        );
        let short_sha = color(
            &pad_right(&entry.short_sha, max_sha_width),
            Color::Yellow,
            use_color,
        );

        if verbose {
            let msg_padded = pad_right(&entry.message, max_msg_width);
            let path_padded = pad_right(&entry.path, max_path_width);
            let (status_color, status_label) = match entry.dirty {
                Some(true) => (Color::Red, "dirty"),
                Some(false) => (Color::Green, "clean"),
                None => (Color::Red, "missing"),
            };
            let status_colored = color(status_label, status_color, use_color);
            println!(
                "{} {} {} {} {} {}",
                marker, branch, short_sha, msg_padded, path_padded, status_colored
            );
        } else {
            println!("{} {} {} {}", marker, branch, short_sha, entry.message);
        }
    }

    Ok(())
}

fn pad_right(s: &str, width: usize) -> String {
    let len = s.chars().count();
    if len >= width {
        s.to_string()
    } else {
        format!("{}{}", s, " ".repeat(width - len))
    }
}

// ─── helpers ────────────────────────────────────────────────────────

enum Color {
    None,
    Green,
    Red,
    Yellow,
}

fn color(text: &str, c: Color, enabled: bool) -> String {
    if !enabled {
        return text.to_string();
    }
    match c {
        Color::None => text.to_string(),
        Color::Green => text.green().to_string(),
        Color::Red => text.red().to_string(),
        Color::Yellow => text.yellow().to_string(),
    }
}

fn color_enabled(repo: &Repository, flag: ColorChoice) -> bool {
    match flag {
        ColorChoice::Always => true,
        ColorChoice::Never => false,
        ColorChoice::Auto => {
            let cfg = repo.config().ok();
            let raw = cfg.as_ref().and_then(|c| {
                c.get_string("color.wt")
                    .ok()
                    .or_else(|| c.get_string("color.ui").ok())
            });
            match raw
                .as_deref()
                .map(str::trim)
                .map(str::to_ascii_lowercase)
                .as_deref()
            {
                Some("always") => true,
                Some("never" | "false" | "no" | "off" | "0") => false,
                Some("auto" | "true" | "yes" | "on" | "1") | None => {
                    std::io::stdout().is_terminal()
                }
                Some(_) => std::io::stdout().is_terminal(),
            }
        }
    }
}

/// Branch name from a checkout's HEAD, falling back when unborn or detached.
fn checkout_name(repo: &Repository, fallback: &str) -> String {
    repo.head()
        .ok()
        .and_then(|h| h.shorthand().ok().map(|s| s.to_string()))
        .unwrap_or_else(|| fallback.to_string())
}

/// Checkout path relative to the layout base, for the path column.
fn rel_path(base: &std::path::Path, full: &std::path::Path, fallback: &str) -> String {
    full.strip_prefix(base)
        .ok()
        .map(|p| format!("{}/", p.display()))
        .unwrap_or_else(|| format!("{}/", fallback))
}

/// Detect the canonical working tree directory the user is currently standing inside.
fn detect_current_workdir() -> Option<PathBuf> {
    let repo = Repository::discover(".").ok()?;
    let workdir = repo.workdir()?;
    std::fs::canonicalize(workdir).ok()
}

/// Get (head_oid, message) from a repo's HEAD.
fn head_info(repo: &Repository) -> (Option<git2::Oid>, String) {
    let head = match repo.head() {
        Ok(h) => h,
        Err(_) => return (None, "(no commits)".to_string()),
    };
    let oid = head.target();
    let message = head
        .peel_to_commit()
        .ok()
        .and_then(|c| c.summary().ok().flatten().map(|s| s.to_string()))
        .unwrap_or_else(|| "(no commits)".to_string());
    (oid, message)
}

/// Get an abbreviated SHA using git2's auto-sizing short_id.
fn short_sha_str(repo: &Repository, oid: Option<git2::Oid>) -> String {
    let Some(oid) = oid else {
        return "-".to_string();
    };
    repo.find_object(oid, None)
        .ok()
        .and_then(|obj| {
            obj.short_id()
                .ok()
                .and_then(|b| b.as_str().ok().map(|s| s.to_string()))
        })
        .unwrap_or_else(|| {
            let full = oid.to_string();
            full.get(..7).unwrap_or(&full).to_string()
        })
}
