//! Shared build cache and run checks for OS test layers.
use regex::Regex;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub at: f64,
    pub text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KnownFailure {
    pub reason: String,
    pub matches: String,
}

#[derive(Default)]
pub struct Run {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub command: String,
}

/// Every pattern matches a later line than the previous one.
pub fn ordered_match(lines: &[&str], patterns: &[Regex]) -> Result<(), String> {
    let mut next = 0;
    for pattern in patterns {
        match lines[next..].iter().position(|l| pattern.is_match(l)) {
            Some(i) => next += i + 1,
            None => return Err(format!("expected /{pattern}/ after line {next}")),
        }
    }
    Ok(())
}

pub fn console_lines(stdout: &str) -> Vec<&str> {
    stdout
        .split(['\n', '\r'])
        .filter(|l| !l.is_empty())
        .collect()
}

pub fn apply_known_failure(
    known: Option<&KnownFailure>,
    result: Result<(), String>,
    run: &Run,
) -> Result<(), String> {
    match (result, known) {
        (Ok(()), None) => Ok(()),
        (Ok(()), Some(k)) => Err(format!("remove known_failure: {}", k.reason)),
        (Err(error), _) => {
            let text = format!("{error}\n{}\n{}", run.stdout, run.stderr);
            if let Some(k) = known
                && Regex::new(&k.matches).unwrap().is_match(&text)
            {
                return Ok(());
            }
            Err(format!(
                "{error}\n$ {} (exit {:?})\n--- console ---\n{}\n--- stderr ---\n{}",
                run.command, run.code, run.stdout, run.stderr
            ))
        }
    }
}

/// Return the console lines for subsequent checks.
pub fn check_clean_exit(run: &Run) -> Result<Vec<&str>, String> {
    if run.code != Some(0) {
        return Err(format!("exit code {:?}", run.code));
    }
    let lines = console_lines(&run.stdout);
    if let Some(line) = lines
        .iter()
        .copied()
        .chain(run.stderr.split(['\r', '\n']))
        .find(|l| l.trim_start().starts_with("HALTED:"))
    {
        return Err(line.into());
    }

    Ok(lines)
}

pub fn check_console(
    lines: &[&str],
    expect: &[String],
    forbid: &[String],
    replacements: &[(&str, &str)],
) -> Result<(), String> {
    let compile = |p: &String| {
        let expanded = replacements.iter().fold(p.clone(), |p, &(token, value)| {
            p.replace(token, &regex::escape(value))
        });
        Regex::new(&expanded).unwrap()
    };
    ordered_match(lines, &expect.iter().map(compile).collect::<Vec<_>>())?;
    for pattern in forbid.iter().map(compile) {
        if let Some(line) = lines.iter().find(|l| pattern.is_match(l)) {
            return Err(format!("forbidden /{pattern}/ matched: {line}"));
        }
    }

    Ok(())
}

/// Each expected kind must prefix a warning, and every warning must match a kind.
pub fn check_warning_kinds(
    stderr: &str,
    prefix: &str,
    label: &str,
    expected: &[String],
) -> Result<(), String> {
    let warnings: Vec<&str> = stderr
        .lines()
        .filter_map(|l| l.strip_prefix(prefix))
        .collect();
    for kind in expected {
        if !warnings.iter().any(|w| w.starts_with(kind.as_str())) {
            return Err(format!("missing {label} warning {kind:?}"));
        }
    }
    if let Some(extra) = warnings
        .iter()
        .find(|w| !expected.iter().any(|k| w.starts_with(k.as_str())))
    {
        return Err(format!("unexpected {label} warning: {extra}"));
    }

    Ok(())
}

/// Workspace root from a crate's `CARGO_MANIFEST_DIR`.
pub fn workspace_root(manifest_dir: &str) -> PathBuf {
    let mut dir = PathBuf::from(manifest_dir);
    while !dir.join("third_party").is_dir() {
        assert!(dir.pop(), "no workspace root above {manifest_dir}");
    }
    dir
}

pub fn git_head(dir: &Path) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

pub fn tool_output(cmd: &mut Command) -> Option<String> {
    let out = cmd.output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Fingerprint tracked checkout contents for a build cache key.
pub fn git_identity(dir: &Path) -> Result<String, String> {
    let head = git_head(dir).ok_or_else(|| format!("{}: not a git checkout", dir.display()))?;
    // A single diff covers staged and unstaged tracked edits, including binary inputs.
    let diff = Command::new("git")
        .current_dir(dir)
        .args(["diff", "--binary", "--no-ext-diff", "HEAD", "--"])
        .output()
        .map_err(|e| e.to_string())?;
    if !diff.status.success() {
        return Err(String::from_utf8_lossy(&diff.stderr).into_owned());
    }

    Ok(format!(
        "{:?}{}={head}\n",
        Sha256::digest(diff.stdout),
        dir.display()
    ))
}

pub struct BuildCache<'a> {
    pub root: &'a Path,
    pub prefix: &'a str,
}

impl BuildCache<'_> {
    /// Build in staging, leaving the named outputs at its root.
    /// The builder must create a `build` scratch directory, removed before installation.
    pub fn get_or_build(
        &self,
        slug: &str,
        key: &str,
        files: &[&str],
        build: impl FnOnce(&Path),
    ) -> PathBuf {
        let out = self.root.join(format!("{slug}-{key}"));

        let stamp = out.join("stamp");
        if std::fs::read_to_string(&stamp).is_ok_and(|s| s == key)
            && files.iter().all(|file| out.join(file).is_file())
        {
            return out;
        }
        std::fs::create_dir_all(self.root).unwrap();
        // Concurrent trials may build the same key; each builds in its own
        // directory and the first rename wins.
        let staging = tempfile::Builder::new()
            .prefix(&format!("{slug}-"))
            .tempdir_in(self.root)
            .unwrap();

        build(staging.path());
        std::fs::write(staging.path().join("stamp"), key).unwrap();
        std::fs::remove_dir_all(staging.path().join("build")).unwrap();
        let staged = staging.keep();
        if std::fs::rename(&staged, &out).is_err() {
            // Another trial installed the same key first.
            let _ = std::fs::remove_dir_all(&staged);
        }

        for file in files {
            let path = out.join(file);
            assert!(
                path.is_file(),
                "{} did not produce {}",
                self.prefix,
                path.display()
            );
        }
        out
    }
}

pub fn run_logged(prefix: &str, cmd: &mut Command, log: &Path) {
    let out = cmd
        .output()
        .unwrap_or_else(|e| panic!("{prefix}: failed to run {cmd:?}: {e}"));
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    let _ = std::fs::write(log, &text);
    if !out.status.success() {
        let tail: Vec<&str> = text.lines().rev().take(40).collect();
        panic!(
            "{prefix} failed ({}): {cmd:?}\n{}",
            out.status,
            tail.into_iter().rev().collect::<Vec<_>>().join("\n")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_report_and_signature() {
        let run = Run {
            code: Some(1),
            stdout: "boot".into(),
            stderr: "fault".into(),
            command: "run app".into(),
        };
        let result = check_clean_exit(&run).map(|_| ());
        assert_eq!(
            apply_known_failure(None, result.clone(), &run).unwrap_err(),
            "exit code Some(1)\n$ run app (exit Some(1))\n--- console ---\nboot\n--- stderr ---\nfault"
        );
        let known = KnownFailure {
            reason: "bug".into(),
            matches: r"^exit code Some\(1\)\nboot\nfault$".into(),
        };
        assert_eq!(apply_known_failure(Some(&known), result, &run), Ok(()));
        assert_eq!(
            apply_known_failure(Some(&known), Ok(()), &run).unwrap_err(),
            "remove known_failure: bug"
        );
    }

    #[test]
    fn cache_installs_and_reuses_outputs() {
        let root = tempfile::tempdir().unwrap();
        let cache = BuildCache {
            root: root.path(),
            prefix: "test build",
        };
        let files = &["app.elf", "map"];
        let out = cache.get_or_build("app", "key", files, |dir| {
            std::fs::create_dir(dir.join("build")).unwrap();
            for file in files {
                std::fs::write(dir.join(file), file).unwrap();
            }
        });
        assert_eq!(out, root.path().join("app-key"));
        assert_eq!(std::fs::read_to_string(out.join("stamp")).unwrap(), "key");
        assert!(!out.join("build").exists());
        assert_eq!(
            cache.get_or_build("app", "key", files, |_| panic!("cache miss")),
            out
        );
    }
}
