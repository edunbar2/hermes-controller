//! Git worktree primitives for the controller worktree pipeline (M1).
//!
//! Each coder task gets its own git worktree under `<state_dir>/.worktrees/<task_id>/`
//! branched off a feature branch (or, until M2, off the project's default branch).
//! These helpers are deliberately stateless w.r.t. the controller DB — callers
//! (db.rs / dispatcher.rs) record the resulting branch + worktree path in
//! `git_refs`. Concurrency is the caller's responsibility; see `WorktreeLocks`.

use anyhow::{anyhow, bail, Context, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex as StdMutex;

/// Shell out to git from a given directory and return stdout (trimmed).
pub fn run_git(cwd: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .with_context(|| format!("git {:?} (cwd={})", args, cwd.display()))?;
    if !out.status.success() {
        bail!(
            "git {:?} (cwd={}) failed: {}",
            args,
            cwd.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Best-effort version that swallows errors and returns None.
pub fn run_git_opt(cwd: &Path, args: &[&str]) -> Option<String> {
    run_git(cwd, args).ok()
}

/// Returns true if `path` is inside (or is) a git working tree.
pub fn is_git_repo(path: &Path) -> bool {
    if !path.exists() {
        return false;
    }
    Command::new("git")
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(path)
        .output()
        .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "true")
        .unwrap_or(false)
}

/// Initialize an empty git repo at `root` if one does not already exist.
pub fn init_repo(root: &Path) -> Result<()> {
    std::fs::create_dir_all(root)
        .with_context(|| format!("create_dir_all {}", root.display()))?;
    if !is_git_repo(root) {
        run_git(root, &["init"])?;
    }
    Ok(())
}

/// Resolve a ref to a commit SHA. Returns None if the ref does not exist.
pub fn rev_parse(root: &Path, refname: &str) -> Option<String> {
    run_git_opt(root, &["rev-parse", "--verify", refname])
}

/// True if a local branch with this name exists.
pub fn local_branch_exists(root: &Path, branch: &str) -> bool {
    rev_parse(root, &format!("refs/heads/{branch}")).is_some()
}

/// Return the list of worktree paths git knows about for this repo.
pub fn list_worktrees(root: &Path) -> Result<Vec<WorktreeEntry>> {
    let raw = run_git(root, &["worktree", "list", "--porcelain"])?;
    let mut out = Vec::new();
    let mut cur = WorktreeEntry::default();
    for line in raw.lines() {
        if line.is_empty() {
            if !cur.path.as_os_str().is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if let Some(p) = line.strip_prefix("worktree ") {
            cur.path = PathBuf::from(p);
        } else if let Some(b) = line.strip_prefix("branch ") {
            cur.branch = Some(b.trim_start_matches("refs/heads/").to_string());
        } else if let Some(h) = line.strip_prefix("HEAD ") {
            cur.head = Some(h.to_string());
        } else if line == "detached" {
            cur.detached = true;
        }
    }
    if !cur.path.as_os_str().is_empty() {
        out.push(cur);
    }
    Ok(out)
}

#[derive(Debug, Default, Clone)]
pub struct WorktreeEntry {
    pub path: PathBuf,
    pub branch: Option<String>,
    pub head: Option<String>,
    pub detached: bool,
}

/// Description of a worktree the controller created/owns.
#[derive(Debug, Clone)]
pub struct CreatedWorktree {
    pub path: PathBuf,
    pub branch: String,
    pub base_ref: String,
    pub base_commit: String,
}

/// Add a new worktree at `worktree_path` checked out on a fresh branch
/// `branch_name` based on `base_ref` (which must resolve in the source repo).
///
/// Idempotent: if `worktree_path` already exists and is a registered worktree
/// on the expected branch, this returns success with the existing metadata.
pub fn add_worktree(
    repo_root: &Path,
    worktree_path: &Path,
    branch_name: &str,
    base_ref: &str,
) -> Result<CreatedWorktree> {
    if !is_git_repo(repo_root) {
        bail!("{} is not a git repository", repo_root.display());
    }
    let base_commit = rev_parse(repo_root, base_ref)
        .ok_or_else(|| anyhow!("base ref does not exist: {base_ref}"))?;

    if worktree_path.exists() {
        // Already checked out? Confirm via git.
        let entries = list_worktrees(repo_root)?;
        if let Some(existing) = entries.iter().find(|e| e.path == worktree_path) {
            if existing.branch.as_deref() == Some(branch_name) {
                return Ok(CreatedWorktree {
                    path: worktree_path.to_path_buf(),
                    branch: branch_name.to_string(),
                    base_ref: base_ref.to_string(),
                    base_commit,
                });
            }
            bail!(
                "worktree path {} already exists on branch {:?}, expected {}",
                worktree_path.display(),
                existing.branch,
                branch_name
            );
        }
        bail!(
            "worktree path {} exists on disk but is not a registered git worktree",
            worktree_path.display()
        );
    }

    if let Some(parent) = worktree_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create parent dir {}", parent.display()))?;
    }

    let wt_str = worktree_path
        .to_str()
        .ok_or_else(|| anyhow!("worktree path is not valid UTF-8"))?;

    if local_branch_exists(repo_root, branch_name) {
        // Reuse existing branch (don't pass -b)
        run_git(
            repo_root,
            &["worktree", "add", wt_str, branch_name],
        )?;
    } else {
        run_git(
            repo_root,
            &["worktree", "add", "-b", branch_name, wt_str, base_ref],
        )?;
    }

    Ok(CreatedWorktree {
        path: worktree_path.to_path_buf(),
        branch: branch_name.to_string(),
        base_ref: base_ref.to_string(),
        base_commit,
    })
}

/// Remove a worktree. If `force` is true, uses `git worktree remove --force`
/// (drops uncommitted changes). Falls back to filesystem rm + `git worktree
/// prune` if git refuses (e.g. directory already gone).
pub fn remove_worktree(repo_root: &Path, worktree_path: &Path, force: bool) -> Result<()> {
    if !is_git_repo(repo_root) {
        bail!("{} is not a git repository", repo_root.display());
    }
    let wt_str = worktree_path
        .to_str()
        .ok_or_else(|| anyhow!("worktree path is not valid UTF-8"))?;
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(wt_str);
    let res = run_git(repo_root, &args);
    if res.is_err() {
        if worktree_path.exists() {
            std::fs::remove_dir_all(worktree_path).ok();
        }
        run_git(repo_root, &["worktree", "prune"])?;
    }
    Ok(())
}

/// Diff between `base_ref` and HEAD of the worktree. Returns full unified
/// diff text. Use sparingly for large diffs.
pub fn worktree_diff(worktree_path: &Path, base_ref: &str) -> Result<String> {
    run_git(worktree_path, &["diff", &format!("{base_ref}...HEAD")])
}

/// Diff stat (`--stat`) between base_ref and worktree HEAD. Cheap to display.
pub fn worktree_diff_stat(worktree_path: &Path, base_ref: &str) -> Result<String> {
    run_git(
        worktree_path,
        &["diff", "--stat", &format!("{base_ref}...HEAD")],
    )
}

/// True if the worktree has no uncommitted changes.
pub fn worktree_is_clean(worktree_path: &Path) -> Result<bool> {
    Ok(run_git(worktree_path, &["status", "--porcelain"])?.is_empty())
}

/// Per-repository mutex set: `git worktree add` against the same source
/// repository must be serialized to avoid index races.
#[derive(Default)]
pub struct WorktreeLocks {
    locks: StdMutex<HashMap<PathBuf, std::sync::Arc<StdMutex<()>>>>,
}

impl WorktreeLocks {
    pub fn new() -> Self {
        Self::default()
    }

    /// Acquire the lock for a given repo root. Returns an owned guard that
    /// lives as long as the caller needs it.
    pub fn lock_for(&self, repo_root: &Path) -> std::sync::Arc<StdMutex<()>> {
        let mut guard = self
            .locks
            .lock()
            .expect("worktree locks poisoned");
        guard
            .entry(repo_root.to_path_buf())
            .or_insert_with(|| std::sync::Arc::new(StdMutex::new(())))
            .clone()
    }
}

/// Compute the worktree path under `<state_dir>/.worktrees/<task_id>`.
/// `state_dir` should be the directory containing the controller DB (the
/// callers in main.rs/dispatcher.rs derive this from config).
pub fn worktree_path_for_task(state_dir: &Path, task_id: &str) -> PathBuf {
    state_dir.join(".worktrees").join(task_id)
}

// ---- Backward-compatible shims used by main.rs CLI ----

/// Resolve current HEAD of `root`, returning None if not a repo or unborn.
pub fn current_head(root: &Path) -> Result<Option<String>> {
    Ok(rev_parse(root, "HEAD"))
}

/// Create or reset branch `branch` to current HEAD in `root` (checkout -B).
pub fn create_branch(root: &Path, branch: &str) -> Result<()> {
    run_git(root, &["checkout", "-B", branch])?;
    Ok(())
}

/// True if `root` working tree has no uncommitted changes.
pub fn is_clean(root: &Path) -> Result<bool> {
    Ok(run_git(root, &["status", "--porcelain"])?.is_empty())
}

/// Merge `branch` into main with --no-ff. Used by legacy CLI subcommands.
pub fn merge_no_ff(root: &Path, branch: &str) -> Result<()> {
    run_git(root, &["checkout", "main"])?;
    run_git(root, &["merge", "--no-ff", branch])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn seed_repo() -> (TempDir, PathBuf) {
        let td = TempDir::new().unwrap();
        let root = td.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        run_git(&root, &["init", "-q", "-b", "main"]).unwrap();
        run_git(&root, &["config", "user.email", "test@test.local"]).unwrap();
        run_git(&root, &["config", "user.name", "tester"]).unwrap();
        fs::write(root.join("README.md"), "hello\n").unwrap();
        run_git(&root, &["add", "."]).unwrap();
        run_git(&root, &["commit", "-q", "-m", "init"]).unwrap();
        (td, root)
    }

    fn wt_dir(td: &TempDir, name: &str) -> PathBuf {
        td.path().join("worktrees").join(name)
    }

    #[test]
    fn creates_and_lists_worktree() {
        let (td, root) = seed_repo();
        let wt = wt_dir(&td, "task-abc");
        let created = add_worktree(&root, &wt, "task/abc", "main").unwrap();
        assert_eq!(created.branch, "task/abc");
        assert!(wt.exists());
        let entries = list_worktrees(&root).unwrap();
        assert!(entries.iter().any(|e| e.branch.as_deref() == Some("task/abc")));
    }

    #[test]
    fn two_concurrent_worktrees_are_isolated() {
        let (td, root) = seed_repo();
        let wt1 = wt_dir(&td, "wt1");
        let wt2 = wt_dir(&td, "wt2");
        add_worktree(&root, &wt1, "task/one", "main").unwrap();
        add_worktree(&root, &wt2, "task/two", "main").unwrap();
        fs::write(wt1.join("a.txt"), "from one\n").unwrap();
        fs::write(wt2.join("b.txt"), "from two\n").unwrap();
        run_git(&wt1, &["add", "."]).unwrap();
        run_git(&wt1, &["commit", "-q", "-m", "from one"]).unwrap();
        run_git(&wt2, &["add", "."]).unwrap();
        run_git(&wt2, &["commit", "-q", "-m", "from two"]).unwrap();
        assert!(wt1.join("a.txt").exists());
        assert!(!wt1.join("b.txt").exists());
        assert!(wt2.join("b.txt").exists());
        assert!(!wt2.join("a.txt").exists());
    }

    #[test]
    fn diff_against_base_ref() {
        let (td, root) = seed_repo();
        let wt = wt_dir(&td, "wt-diff");
        add_worktree(&root, &wt, "task/diff", "main").unwrap();
        fs::write(wt.join("c.txt"), "added\n").unwrap();
        run_git(&wt, &["add", "."]).unwrap();
        run_git(&wt, &["commit", "-q", "-m", "add c"]).unwrap();
        let diff = worktree_diff(&wt, "main").unwrap();
        assert!(diff.contains("c.txt"), "diff should mention c.txt: {diff}");
        let stat = worktree_diff_stat(&wt, "main").unwrap();
        assert!(stat.contains("c.txt"));
        assert!(worktree_is_clean(&wt).unwrap());
    }

    #[test]
    fn remove_worktree_cleans_up() {
        let (td, root) = seed_repo();
        let wt = wt_dir(&td, "wt-rm");
        add_worktree(&root, &wt, "task/rm", "main").unwrap();
        assert!(wt.exists());
        remove_worktree(&root, &wt, true).unwrap();
        assert!(!wt.exists());
        let entries = list_worktrees(&root).unwrap();
        assert!(!entries.iter().any(|e| e.branch.as_deref() == Some("task/rm")));
    }

    #[test]
    fn add_worktree_is_idempotent_for_same_branch() {
        let (td, root) = seed_repo();
        let wt = wt_dir(&td, "wt-idem");
        add_worktree(&root, &wt, "task/idem", "main").unwrap();
        let again = add_worktree(&root, &wt, "task/idem", "main").unwrap();
        assert_eq!(again.branch, "task/idem");
    }

    #[test]
    fn worktree_path_helper_uses_state_dir() {
        let p = worktree_path_for_task(Path::new("/srv/state"), "task_abc");
        assert_eq!(p, PathBuf::from("/srv/state/.worktrees/task_abc"));
    }
}
