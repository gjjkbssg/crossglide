use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{SystemTime, UNIX_EPOCH};

const WINDOWS_TARGET: &str = "x86_64-pc-windows-gnu";
const CI_WORKFLOW: &str = "ci";
const WINDOWS_ARTIFACT: &str = "crossglide-windows-x64";

const PROSE_ALLOWLIST: &[(&str, u64)] = &[("README.md", 6000)];

struct HeldBack {
    package: &'static str,
    version: &'static str,
    due_unix: u64,
    upgrade_to: &'static str,
}

const HELD_BACK: &[HeldBack] = &[HeldBack {
    package: "snow",
    version: "0.10.0",
    due_unix: 1_796_688_000,
    upgrade_to: ">=0.10.2, which fixes RUSTSEC-2026-0626 and is a week old by then",
}];

const AGENT_FILE_NAMES: &[&str] = &[
    "agents.md",
    "claude.md",
    "gemini.md",
    ".cursorrules",
    ".windsurfrules",
    "copilot-instructions.md",
    "skill.md",
];
const AGENT_DIRS: &[&str] = &[".cursor", ".claude", ".agents", ".windsurf", ".codex"];
const PROSE_EXTENSIONS: &[&str] = &["md", "mdc", "mdx"];
const AGENT_DIR_PROSE_EXTENSIONS: &[&str] = &["txt", ""];

fn is_prose(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let p = Path::new(&lower);
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or_default();
    let in_agent_dir = p
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .any(|c| AGENT_DIRS.contains(&c));
    AGENT_FILE_NAMES.contains(&name)
        || PROSE_EXTENSIONS.contains(&ext)
        || (in_agent_dir && AGENT_DIR_PROSE_EXTENSIONS.contains(&ext))
}

fn prose_violation(path: &str, size: u64, allowlist: &[(&str, u64)]) -> Option<String> {
    if !is_prose(path) {
        return None;
    }
    match allowlist.iter().find(|(allowed, _)| *allowed == path) {
        None => Some(format!(
            "{path}: {size} bytes of prose not in PROSE_ALLOWLIST (convert it to a lint/test/type, or pass the ablation eval and allowlist it)"
        )),
        Some((_, max)) if size > *max => Some(format!(
            "{path}: {size} bytes exceeds its allowlisted budget of {max} bytes"
        )),
        Some(_) => None,
    }
}

fn overdue_upgrades(lockfile: &str, now_unix: u64, held_back: &[HeldBack]) -> Vec<String> {
    let lockfile = lockfile.replace("\r\n", "\n");
    held_back
        .iter()
        .filter(|held| now_unix >= held.due_unix)
        .filter(|held| lockfile.contains(&format!("name = \"{}\"\nversion = \"{}\"", held.package, held.version)))
        .map(|held| {
            format!(
                "{} is still {}; upgrade it to {}",
                held.package, held.version, held.upgrade_to
            )
        })
        .collect()
}

fn repo_root() -> Result<PathBuf, String> {
    let out = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .map_err(|e| format!("failed to run git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git rev-parse failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
}

fn repo_files(root: &Path) -> Result<Vec<String>, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "--cached", "--others", "--exclude-standard", "-z"])
        .output()
        .map_err(|e| format!("failed to run git: {e}"))?;
    if !out.status.success() {
        return Err(format!("git ls-files failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect())
}

fn policy() -> Result<(), String> {
    let root = repo_root()?;
    let files = repo_files(&root)?;
    if !files.iter().any(|path| path == "Cargo.lock") {
        return Err(format!("{} does not look like the repository root", root.display()));
    }
    let violations: Vec<String> = files
        .iter()
        .filter_map(|path| {
            let size = std::fs::metadata(root.join(path)).map(|m| m.len()).unwrap_or(0);
            prose_violation(path, size, PROSE_ALLOWLIST)
        })
        .collect();
    if !violations.is_empty() {
        return Err(format!("prose budget exceeded:\n  {}", violations.join("\n  ")));
    }
    let lockfile =
        std::fs::read_to_string(root.join("Cargo.lock")).map_err(|e| format!("cannot read Cargo.lock: {e}"))?;
    let now_unix = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let overdue = overdue_upgrades(&lockfile, now_unix, HELD_BACK);
    if overdue.is_empty() {
        Ok(())
    } else {
        Err(format!("overdue dependency upgrades:\n  {}", overdue.join("\n  ")))
    }
}

fn run(step: &str, program: &str, args: &[&str]) -> Result<(), String> {
    eprintln!("==> {step}");
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|e| format!("{step}: failed to start {program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{step}: failed"))
    }
}

fn windows_target_installed() -> bool {
    Command::new("rustup")
        .args(["target", "list", "--installed"])
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .any(|l| l.trim() == WINDOWS_TARGET)
        })
        .unwrap_or(false)
}

fn setup() -> Result<(), String> {
    run("install windows target", "rustup", &["target", "add", WINDOWS_TARGET])
}

fn ci() -> Result<(), String> {
    if !windows_target_installed() {
        return Err(format!("{WINDOWS_TARGET} is not installed; run `cargo xtask setup`"));
    }
    run("format", "cargo", &["fmt", "--all", "--", "--check"])?;
    run(
        "clippy (host)",
        "cargo",
        &["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"],
    )?;
    run(
        "clippy (windows)",
        "cargo",
        &[
            "clippy",
            "-p",
            "crossglide",
            "--all-targets",
            "--target",
            WINDOWS_TARGET,
            "--",
            "-D",
            "warnings",
        ],
    )?;
    run("test", "cargo", &["test", "--workspace", "--quiet"])?;
    eprintln!("==> repository policy");
    policy()
}

fn capture(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("failed to run {program}: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "{program} {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn dist() -> Result<(), String> {
    if !capture("git", &["status", "--porcelain"])?.is_empty() {
        return Err(
            "commit and push first: the Windows binary is the one CI built and tested for a pushed commit".to_owned(),
        );
    }
    let commit = capture("git", &["rev-parse", "HEAD"])?;
    let run_id = capture(
        "gh",
        &[
            "run",
            "list",
            "--workflow",
            CI_WORKFLOW,
            "--commit",
            &commit,
            "--status",
            "success",
            "--limit",
            "1",
            "--json",
            "databaseId",
            "--jq",
            ".[0].databaseId // empty",
        ],
    )?;
    if run_id.is_empty() {
        return Err(format!(
            "no successful CI run for {commit} yet; push it and wait for `gh run watch`"
        ));
    }
    run("build (macOS)", "cargo", &["build", "--release", "-p", "crossglide"])?;
    std::fs::create_dir_all("dist").map_err(|e| format!("cannot create dist/: {e}"))?;
    std::fs::copy("target/release/crossglide", "dist/crossglide.staged")
        .and_then(|_| std::fs::rename("dist/crossglide.staged", "dist/crossglide"))
        .map_err(|e| format!("cannot replace dist/crossglide: {e}"))?;
    for stale in ["dist/crossglide.exe", "dist/crossglidew.exe"] {
        let _ = std::fs::remove_file(stale);
    }
    run(
        "download (windows, built and tested by CI)",
        "gh",
        &["run", "download", &run_id, "--name", WINDOWS_ARTIFACT, "--dir", "dist"],
    )?;
    eprintln!("dist/crossglide, dist/crossglide.exe and dist/crossglidew.exe are built from {commit}");
    Ok(())
}

fn main() -> ExitCode {
    let task = std::env::args().nth(1).unwrap_or_default();
    let result = match task.as_str() {
        "ci" => ci(),
        "policy" => policy(),
        "setup" => setup(),
        "dist" => dist(),
        other => Err(format!("unknown task `{other}`; available: ci, policy, setup, dist")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_and_doc_text_counts_as_prose() {
        for path in [
            "AGENTS.md",
            "docs/architecture.md",
            ".cursorrules",
            ".cursor/rules/style.mdc",
            ".agents/skills/build/SKILL.md",
            ".claude/commands/review",
            "crates/crossglide/README.md",
        ] {
            assert!(is_prose(path), "{path} should count as prose");
        }
    }

    #[test]
    fn code_and_config_do_not_count_as_prose() {
        for path in [
            "Cargo.toml",
            "xtask/src/main.rs",
            ".agents/config.json",
            ".cargo/config.toml",
            "clippy.toml",
        ] {
            assert!(!is_prose(path), "{path} should not count as prose");
        }
    }

    #[test]
    fn prose_must_be_allowlisted_and_within_budget() {
        assert!(prose_violation("AGENTS.md", 10, &[]).is_some());
        assert!(prose_violation("AGENTS.md", 10, &[("AGENTS.md", 400)]).is_none());
        assert!(prose_violation("AGENTS.md", 401, &[("AGENTS.md", 400)]).is_some());
        assert!(prose_violation("src/lib.rs", 9999, &[]).is_none());
    }

    #[test]
    fn a_held_back_dependency_fails_the_build_once_its_upgrade_is_due() {
        let held = [HeldBack {
            package: "snow",
            version: "0.10.0",
            due_unix: 1000,
            upgrade_to: "0.10.2",
        }];
        let pinned = "[[package]]\nname = \"snow\"\nversion = \"0.10.0\"\nsource = \"registry\"\n";
        let upgraded = "[[package]]\nname = \"snow\"\nversion = \"0.10.3\"\nsource = \"registry\"\n";
        assert!(overdue_upgrades(pinned, 999, &held).is_empty());
        assert_eq!(overdue_upgrades(pinned, 1000, &held).len(), 1);
        assert!(overdue_upgrades(upgraded, 5000, &held).is_empty());
        assert_eq!(overdue_upgrades(&pinned.replace('\n', "\r\n"), 1000, &held).len(), 1);
    }

    #[test]
    fn held_back_dependencies_match_the_lockfile() {
        let root = repo_root().expect("repository root");
        let lockfile = std::fs::read_to_string(root.join("Cargo.lock")).expect("Cargo.lock");
        for held in HELD_BACK {
            assert_eq!(
                overdue_upgrades(&lockfile, u64::MAX, std::slice::from_ref(held)).len(),
                1,
                "{} {} is no longer in Cargo.lock; remove its HELD_BACK entry",
                held.package,
                held.version
            );
        }
    }

    #[test]
    fn repository_is_within_prose_budget() {
        policy().expect("repository prose budget");
    }
}
