use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

fn wt_bin() -> &'static str {
    env!("CARGO_BIN_EXE_git-wt")
}

fn run_git(dir: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "Test User")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test User")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("failed to execute git")
}

fn git_ok(dir: &Path, args: &[&str]) -> String {
    let out = run_git(dir, args);
    assert!(
        out.status.success(),
        "git {:?} failed in {}:\nstdout: {}\nstderr: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn run_wt(dir: &Path, args: &[&str]) -> Output {
    Command::new(wt_bin())
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("failed to execute git-wt")
}

fn wt_ok(dir: &Path, args: &[&str]) -> String {
    let out = run_wt(dir, args);
    assert!(
        out.status.success(),
        "git-wt {:?} failed in {}:\nstdout: {}\nstderr: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Create a bare remote repository with an initial commit on `main` (and optional extra branches).
fn create_bare_remote(root: &Path, name: &str, default_branch: &str) -> PathBuf {
    let bare = root.join(format!("{name}.git"));
    std::fs::create_dir_all(&bare).unwrap();
    git_ok(&bare, &["init", "--bare", "-b", default_branch]);

    let seed = root.join(format!("{name}-seed"));
    std::fs::create_dir_all(&seed).unwrap();
    git_ok(&seed, &["init", "-b", default_branch]);
    std::fs::write(seed.join("README.md"), "# hello\n").unwrap();
    git_ok(&seed, &["add", "README.md"]);
    git_ok(&seed, &["commit", "-m", "initial commit"]);
    git_ok(&seed, &["remote", "add", "origin", bare.to_str().unwrap()]);
    git_ok(&seed, &["push", "-u", "origin", default_branch]);

    bare
}

fn file_url(path: &Path) -> String {
    format!("file://{}", path.display())
}

#[test]
fn clone_local_repo_layout_and_upstream() {
    let tmp = TempDir::new().unwrap();
    let bare = create_bare_remote(tmp.path(), "sample", "main");

    wt_ok(tmp.path(), &["clone", &file_url(&bare)]);

    let cloned = tmp.path().join("sample");
    assert!(cloned.join(".git").is_dir());
    assert!(cloned.join("main").join("README.md").is_file());

    // Root is a functional git context
    let status = git_ok(&cloned, &["status", "--short"]);
    assert!(status.is_empty());

    // Upstream tracking and remote HEAD symref are set
    let upstream = git_ok(
        &cloned.join("main"),
        &["rev-parse", "--abbrev-ref", "@{upstream}"],
    );
    assert_eq!(upstream, "origin/main");

    let remote_head = git_ok(&cloned, &["symbolic-ref", "refs/remotes/origin/HEAD"]);
    assert_eq!(remote_head, "refs/remotes/origin/main");
}

#[test]
fn clone_custom_branch_and_origin() {
    let tmp = TempDir::new().unwrap();
    let bare = create_bare_remote(tmp.path(), "proj", "main");

    // Push a develop branch
    let seed = tmp.path().join("proj-seed");
    git_ok(&seed, &["checkout", "-b", "develop"]);
    std::fs::write(seed.join("dev.txt"), "dev\n").unwrap();
    git_ok(&seed, &["add", "dev.txt"]);
    git_ok(&seed, &["commit", "-m", "add dev"]);
    git_ok(&seed, &["push", "-u", "origin", "develop"]);

    wt_ok(
        tmp.path(),
        &[
            "clone",
            &file_url(&bare),
            "my-proj",
            "-b",
            "develop",
            "-o",
            "upstream",
        ],
    );

    let cloned = tmp.path().join("my-proj");
    assert!(cloned.join("develop").join("dev.txt").is_file());
    let upstream = git_ok(
        &cloned.join("develop"),
        &["rev-parse", "--abbrev-ref", "@{upstream}"],
    );
    assert_eq!(upstream, "upstream/develop");
    let remote_head = git_ok(&cloned, &["symbolic-ref", "refs/remotes/upstream/HEAD"]);
    assert_eq!(remote_head, "refs/remotes/upstream/main");
}

#[test]
fn clone_empty_repo_default_and_custom_branch() {
    let tmp = TempDir::new().unwrap();
    let bare = tmp.path().join("empty.git");
    std::fs::create_dir_all(&bare).unwrap();
    git_ok(&bare, &["init", "--bare", "-b", "main"]);

    wt_ok(tmp.path(), &["clone", &file_url(&bare), "empty-default"]);
    assert!(tmp.path().join("empty-default").join("main").is_dir());
    let head = git_ok(
        &tmp.path().join("empty-default").join("main"),
        &["symbolic-ref", "HEAD"],
    );
    assert_eq!(head, "refs/heads/main");

    wt_ok(
        tmp.path(),
        &["clone", &file_url(&bare), "empty-develop", "-b", "develop"],
    );
    assert!(tmp.path().join("empty-develop").join("develop").is_dir());
    let head_dev = git_ok(
        &tmp.path().join("empty-develop").join("develop"),
        &["symbolic-ref", "HEAD"],
    );
    assert_eq!(head_dev, "refs/heads/develop");
}

#[test]
fn clone_rejects_non_positive_depth() {
    let tmp = TempDir::new().unwrap();
    let bare = create_bare_remote(tmp.path(), "depth", "main");
    let url = file_url(&bare);

    for bad in ["0", "-1"] {
        let out = run_wt(tmp.path(), &["clone", &url, "--depth", bad]);
        assert!(!out.status.success(), "--depth {bad} should fail");
    }
}

#[test]
fn clone_cleans_up_on_failure() {
    let tmp = TempDir::new().unwrap();
    let bare = create_bare_remote(tmp.path(), "cleanup", "main");
    let url = file_url(&bare);

    let out = run_wt(tmp.path(), &["clone", &url, "target", "-b", "nonexistent"]);
    assert!(!out.status.success());
    assert!(
        !tmp.path().join("target").exists(),
        "failed clone should clean up partial target dir"
    );

    // Retrying with a valid branch succeeds
    wt_ok(tmp.path(), &["clone", &url, "target"]);
    assert!(tmp.path().join("target").join("main").is_dir());
}

#[test]
fn convert_plain_repo() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("plain");
    std::fs::create_dir_all(repo.join("src")).unwrap();
    git_ok(&repo, &["init", "-b", "main"]);
    std::fs::write(repo.join("src").join("lib.rs"), "pub fn f() {}\n").unwrap();
    git_ok(&repo, &["add", "."]);
    git_ok(&repo, &["commit", "-m", "init"]);

    wt_ok(&repo, &["convert"]);

    assert!(repo.join(".git").is_dir());
    assert!(repo.join("main").join("src").join("lib.rs").is_file());
    assert!(!repo.join("src").exists());
    assert!(git_ok(&repo, &["status", "--short"]).is_empty());
    assert!(git_ok(&repo.join("main"), &["status", "--short"]).is_empty());
}

#[test]
fn convert_rejects_detached_head() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("detached");
    std::fs::create_dir_all(&repo).unwrap();
    git_ok(&repo, &["init", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git_ok(&repo, &["add", "."]);
    git_ok(&repo, &["commit", "-m", "init"]);
    git_ok(&repo, &["checkout", "--detach"]);

    let out = run_wt(&repo, &["convert"]);
    assert!(!out.status.success());
    assert!(!repo.join("HEAD").exists());
    assert!(repo.join("a.txt").is_file());
}

#[test]
fn convert_rejects_dirty_already_converted_and_linked_worktree() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("guards");
    std::fs::create_dir_all(&repo).unwrap();
    git_ok(&repo, &["init", "-b", "main"]);
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git_ok(&repo, &["add", "."]);
    git_ok(&repo, &["commit", "-m", "init"]);

    // Dirty check
    std::fs::write(repo.join("untracked.txt"), "x\n").unwrap();
    assert!(!run_wt(&repo, &["convert"]).status.success());
    std::fs::remove_file(repo.join("untracked.txt")).unwrap();

    // Valid convert
    wt_ok(&repo, &["convert"]);

    // Already converted from root -> error
    assert!(!run_wt(&repo, &["convert"]).status.success());

    // Linked worktree -> error
    wt_ok(&repo.join("main"), &["add", "feat"]);
    assert!(!run_wt(&repo.join("feat"), &["convert"]).status.success());
}

#[test]
fn convert_nested_branch_with_colliding_dir() {
    let tmp = TempDir::new().unwrap();
    let repo = tmp.path().join("nested");
    std::fs::create_dir_all(repo.join("feat")).unwrap();
    git_ok(&repo, &["init", "-b", "feat/login"]);
    std::fs::write(repo.join("feat").join("file.txt"), "hello\n").unwrap();
    git_ok(&repo, &["add", "."]);
    git_ok(&repo, &["commit", "-m", "init"]);

    wt_ok(&repo, &["convert"]);

    assert!(repo
        .join("feat")
        .join("login")
        .join("feat")
        .join("file.txt")
        .is_file());
    assert!(git_ok(&repo, &["status", "--short"]).is_empty());
}

#[test]
fn add_from_primary_and_linked_worktree() {
    let tmp = TempDir::new().unwrap();
    let bare = create_bare_remote(tmp.path(), "app", "main");
    wt_ok(tmp.path(), &["clone", &file_url(&bare)]);
    let root = tmp.path().join("app");
    let main_dir = root.join("main");

    let printed = wt_ok(&main_dir, &["add", "feat-a", "-p"]);
    assert_eq!(
        std::fs::canonicalize(&printed).unwrap(),
        std::fs::canonicalize(root.join("feat-a")).unwrap()
    );

    // Make a commit in feat-a, then add feat-b from inside feat-a — feat-b should fork from feat-a
    let feat_a = root.join("feat-a");
    std::fs::write(feat_a.join("a.txt"), "from a\n").unwrap();
    git_ok(&feat_a, &["add", "a.txt"]);
    git_ok(&feat_a, &["commit", "-m", "commit in a"]);
    let sha_a = git_ok(&feat_a, &["rev-parse", "HEAD"]);

    wt_ok(&feat_a, &["add", "feat-b"]);
    let sha_b = git_ok(&root.join("feat-b"), &["rev-parse", "HEAD"]);
    assert_eq!(sha_a, sha_b);

    // Vanilla `git worktree add` creates relative `../..` commondir — git-wt must handle it
    git_ok(
        &main_dir,
        &["worktree", "add", "../vanilla", "-b", "vanilla"],
    );
    let listed = wt_ok(&root.join("vanilla"), &["list", "--color=never"]);
    assert!(listed.contains("vanilla"));
    wt_ok(&root.join("vanilla"), &["add", "from-vanilla"]);
    assert!(root.join("from-vanilla").is_dir());
}

#[test]
fn add_tracks_remote_branch_dwim() {
    let tmp = TempDir::new().unwrap();
    let bare = create_bare_remote(tmp.path(), "dwim", "main");
    let seed = tmp.path().join("dwim-seed");
    git_ok(&seed, &["checkout", "-b", "teammate-pr"]);
    std::fs::write(seed.join("pr.txt"), "pr work\n").unwrap();
    git_ok(&seed, &["add", "pr.txt"]);
    git_ok(&seed, &["commit", "-m", "pr commit"]);
    git_ok(&seed, &["push", "origin", "teammate-pr"]);
    let pr_sha = git_ok(&seed, &["rev-parse", "HEAD"]);

    wt_ok(tmp.path(), &["clone", &file_url(&bare)]);
    let main_dir = tmp.path().join("dwim").join("main");

    wt_ok(&main_dir, &["add", "teammate-pr"]);
    let wt_dir = tmp.path().join("dwim").join("teammate-pr");
    assert!(wt_dir.join("pr.txt").is_file());
    assert_eq!(git_ok(&wt_dir, &["rev-parse", "HEAD"]), pr_sha);
    assert_eq!(
        git_ok(&wt_dir, &["rev-parse", "--abbrev-ref", "@{upstream}"]),
        "origin/teammate-pr"
    );
}

#[test]
fn add_colliding_worktree_names() {
    let tmp = TempDir::new().unwrap();
    let bare = create_bare_remote(tmp.path(), "collide", "main");
    wt_ok(tmp.path(), &["clone", &file_url(&bare)]);
    let root = tmp.path().join("collide");
    let main_dir = root.join("main");

    wt_ok(&main_dir, &["add", "feat-test"]);
    wt_ok(&main_dir, &["add", "feat/test"]);

    assert!(root.join("feat-test").is_dir());
    assert!(root.join("feat").join("test").is_dir());
}

#[test]
fn add_rejects_plain_unconverted_repo_and_rolls_back_on_failure() {
    let tmp = TempDir::new().unwrap();
    let plain = tmp.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    git_ok(&plain, &["init", "-b", "main"]);
    std::fs::write(plain.join("a.txt"), "a\n").unwrap();
    git_ok(&plain, &["add", "."]);
    git_ok(&plain, &["commit", "-m", "init"]);

    let out = run_wt(&plain, &["add", "feat"]);
    assert!(!out.status.success());
    let branches = git_ok(&plain, &["branch"]);
    assert!(!branches.contains("feat"));

    // Converted repo: pre-existing directory blocks worktree creation -> branch must roll back
    wt_ok(&plain, &["convert"]);
    std::fs::create_dir_all(plain.join("sub").join("blocked")).unwrap();
    std::fs::write(plain.join("sub").join("blocked").join("keep.txt"), "1").unwrap();
    let out2 = run_wt(&plain.join("main"), &["add", "sub/blocked"]);
    assert!(!out2.status.success());
    let branches_after = git_ok(&plain, &["branch"]);
    assert!(
        !branches_after.contains("sub/blocked"),
        "new branch should be rolled back when worktree creation fails"
    );
}

#[test]
fn rm_guards_and_nested_cleanup() {
    let tmp = TempDir::new().unwrap();
    let bare = create_bare_remote(tmp.path(), "rmtest", "main");
    wt_ok(tmp.path(), &["clone", &file_url(&bare)]);
    let root = tmp.path().join("rmtest");
    let main_dir = root.join("main");

    // Primary checkout cannot be removed
    assert!(!run_wt(&main_dir, &["rm", "main"]).status.success());

    // Create nested branch worktree with an unmerged commit
    wt_ok(&main_dir, &["add", "feat/login"]);
    let feat_dir = root.join("feat").join("login");
    std::fs::write(feat_dir.join("wip.txt"), "wip\n").unwrap();

    // Refuse dirty unless -f
    assert!(!run_wt(&main_dir, &["rm", "feat/login"]).status.success());

    git_ok(&feat_dir, &["add", "wip.txt"]);
    git_ok(&feat_dir, &["commit", "-m", "unmerged"]);

    // Refuse when standing inside the target worktree (even with -f)
    assert!(!run_wt(&feat_dir, &["rm", "-f", "feat/login"])
        .status
        .success());

    // Refuse unmerged without -f, and verify error message is not printed twice
    let unmerged_out = run_wt(&main_dir, &["rm", "feat/login"]);
    assert!(!unmerged_out.status.success());
    let stderr = String::from_utf8_lossy(&unmerged_out.stderr);
    assert_eq!(stderr.matches("not fully merged").count(), 1);

    // Force remove succeeds and cleans up empty parent directory `feat/`
    wt_ok(&main_dir, &["rm", "-f", "feat/login"]);
    assert!(!feat_dir.exists());
    assert!(!root.join("feat").exists());
    assert!(!git_ok(&root, &["branch"]).contains("feat/login"));
}

#[test]
fn rm_force_works_without_local_default_branch() {
    let tmp = TempDir::new().unwrap();
    let bare = create_bare_remote(tmp.path(), "nodef", "main");
    let seed = tmp.path().join("nodef-seed");
    git_ok(&seed, &["checkout", "-b", "develop"]);
    git_ok(&seed, &["push", "-u", "origin", "develop"]);

    wt_ok(tmp.path(), &["clone", &file_url(&bare), "-b", "develop"]);
    let root = tmp.path().join("nodef");
    let dev_dir = root.join("develop");

    // Local `main` does not exist; `refs/remotes/origin/HEAD` points to `origin/main`.
    wt_ok(&dev_dir, &["add", "merged-feat"]);
    wt_ok(&dev_dir, &["rm", "merged-feat"]);

    wt_ok(&dev_dir, &["add", "unmerged-feat"]);
    std::fs::write(root.join("unmerged-feat").join("x.txt"), "x").unwrap();
    git_ok(&root.join("unmerged-feat"), &["add", "x.txt"]);
    git_ok(&root.join("unmerged-feat"), &["commit", "-m", "x"]);
    wt_ok(&dev_dir, &["rm", "-f", "unmerged-feat"]);
    assert!(!root.join("unmerged-feat").exists());
}

#[test]
fn rm_does_not_collide_between_slash_and_dash_branches() {
    let tmp = TempDir::new().unwrap();
    let bare = create_bare_remote(tmp.path(), "nocollide", "main");
    wt_ok(tmp.path(), &["clone", &file_url(&bare)]);
    let root = tmp.path().join("nocollide");
    let main_dir = root.join("main");

    // Worktree exists for `feat/test`, and a local-only branch `feat-test` exists without a worktree
    wt_ok(&main_dir, &["add", "feat/test"]);
    git_ok(&main_dir, &["branch", "feat-test"]);

    let out = run_wt(&main_dir, &["rm", "feat-test"]);
    assert!(!out.status.success());
    assert!(root.join("feat").join("test").is_dir());
    assert!(git_ok(&root, &["branch"]).contains("feat-test"));
}

#[test]
fn list_alignment_color_config_detached_and_prunable() {
    let tmp = TempDir::new().unwrap();
    let bare = create_bare_remote(tmp.path(), "listtest", "main");
    wt_ok(tmp.path(), &["clone", &file_url(&bare)]);
    let root = tmp.path().join("listtest");
    let main_dir = root.join("main");

    wt_ok(&main_dir, &["add", "alpha"]);
    wt_ok(&main_dir, &["add", "beta-longer"]);
    wt_ok(&main_dir, &["add", "gone"]);

    // Detach HEAD in both alpha and beta-longer
    git_ok(&root.join("alpha"), &["checkout", "--detach"]);
    git_ok(&root.join("beta-longer"), &["checkout", "--detach"]);

    // Delete `gone/` directory manually to make it prunable
    std::fs::remove_dir_all(root.join("gone")).unwrap();

    // Run `list -v` inside `alpha`: only `alpha` should get `*`, and `gone` should show `(prunable)` + `missing`
    let list_out = wt_ok(&root.join("alpha"), &["list", "-v"]);
    let lines: Vec<&str> = list_out.lines().collect();
    assert_eq!(lines.len(), 4);
    assert_eq!(lines.iter().filter(|l| l.starts_with('*')).count(), 1);
    assert!(lines[0].contains("alpha/"));
    assert!(lines
        .iter()
        .any(|l| l.contains("(prunable)") && l.contains("missing")));

    // Check column alignment in -v output (status column starts at same char offset across normal rows)
    let status_cols: Vec<usize> = lines
        .iter()
        .map(|l| {
            l.rfind("clean")
                .or_else(|| l.rfind("dirty"))
                .or_else(|| l.rfind("missing"))
                .unwrap()
        })
        .collect();
    assert!(
        status_cols.windows(2).all(|w| w[0] == w[1]),
        "status column not aligned across lines:\n{list_out}"
    );

    // --color=always emits ANSI escapes
    let colored = wt_ok(&main_dir, &["list", "--color=always"]);
    assert!(colored.contains("\x1b["));

    // color.ui = never disables ANSI escapes (even if forced in config vs auto)
    git_ok(&root, &["config", "color.ui", "never"]);
    let uncolored = wt_ok(&main_dir, &["list"]);
    assert!(!uncolored.contains("\x1b["));
}
