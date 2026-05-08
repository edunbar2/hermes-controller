use anyhow::{Context, Result};
use std::path::Path;
use std::process::Command;

fn run_git(root:&Path,args:&[&str])->Result<String>{ let out=Command::new("git").args(args).current_dir(root).output().with_context(||format!("git {:?}",args))?; if !out.status.success(){ anyhow::bail!("git {:?} failed: {}", args, String::from_utf8_lossy(&out.stderr)); } Ok(String::from_utf8_lossy(&out.stdout).trim().to_string()) }
pub fn init_repo(root:&Path)->Result<()> { std::fs::create_dir_all(root)?; if !root.join(".git").exists(){ run_git(root,&["init"])?; } Ok(()) }
pub fn current_head(root:&Path)->Result<Option<String>>{ match run_git(root,&["rev-parse","HEAD"]){Ok(s)=>Ok(Some(s)),Err(_)=>Ok(None)} }
pub fn create_branch(root:&Path,branch:&str)->Result<()> { run_git(root,&["checkout","-B",branch])?; Ok(()) }
pub fn is_clean(root:&Path)->Result<bool>{ Ok(run_git(root,&["status","--porcelain"])?.is_empty()) }
pub fn merge_no_ff(root:&Path,branch:&str)->Result<()> { run_git(root,&["checkout","main"])?; run_git(root,&["merge","--no-ff",branch])?; Ok(()) }
