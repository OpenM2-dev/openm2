//! `just release X.Y.Z`: a release's pull request. It raises the workspace's
//! version on a branch from `origin/main`, commits and pushes it, and opens
//! the pull request with the notes the release will have. Once that is
//! merged, CI tags `main` when its checks pass and `release.yml` publishes.

use std::fs;

use anyhow::{Context, Result, bail};

use crate::changelog;
use crate::util::{output, repo_root, run};

/// Opens the pull request of version `version`; with `local`, stops with the
/// two files staged on the branch, nothing committed or sent.
pub fn release(version: &str, local: bool) -> Result<()> {
    let new = parse(version)
        .with_context(|| format!("`{version}` is not a version: give X.Y.Z, e.g. 0.24.0"))?;
    if !output("git", &["status", "--porcelain"])?.trim().is_empty() {
        bail!("the checkout has changes: commit or set them aside first");
    }
    run("git", &["fetch", "--quiet", "--tags", "origin", "main"])?;
    let manifest = output("git", &["show", "origin/main:Cargo.toml"])?;
    let now = workspace_version(&manifest).context("main's Cargo.toml has no version")?;
    if parse(now).is_none_or(|now| new <= now) {
        bail!("main is at {now}: a release's version is above it");
    }
    let tag = format!("v{version}");
    if !output("git", &["tag", "--list", &tag])?.trim().is_empty() {
        bail!("the tag {tag} is there already");
    }

    let branch = format!("chore/release-{version}");
    run(
        "git",
        &[
            "switch",
            "--quiet",
            "--no-track",
            "-c",
            &branch,
            "origin/main",
        ],
    )?;
    let path = repo_root().join("Cargo.toml");
    let text = fs::read_to_string(&path).context("could not read Cargo.toml")?;
    let raised = raise(&text, version).context("Cargo.toml has no workspace version")?;
    fs::write(&path, raised).context("could not write Cargo.toml")?;
    run("cargo", &["update", "--workspace", "--offline", "--quiet"])?;
    run("git", &["add", "Cargo.toml", "Cargo.lock"])?;

    let notes = changelog::of("HEAD", None, None)?;
    println!("{notes}");
    if local {
        println!("Staged on {branch}; nothing is committed or sent.");
        return Ok(());
    }

    let title = format!("chore(release): {version}");
    run("git", &["commit", "--quiet", "--message", &title])?;
    push(&branch)?;
    run(
        "gh",
        &[
            "pr",
            "create",
            "--base",
            "main",
            "--head",
            &branch,
            "--title",
            &title,
            "--body",
            &body(version, now, &notes),
        ],
    )
}

/// Pushes the branch: as the `GH_TOKEN` account when it is set, as `gh`
/// does, or else as git is set up.
fn push(branch: &str) -> Result<()> {
    let mut args = Vec::new();
    if std::env::var_os("GH_TOKEN").is_some() {
        args.extend([
            "-c",
            "credential.helper=",
            "-c",
            "credential.helper=!gh auth git-credential",
        ]);
    }
    args.extend(["push", "--quiet", "origin", branch]);
    run("git", &args)
}

/// The pull request's text.
fn body(version: &str, before: &str, notes: &str) -> String {
    format!(
        "openm2 {version}: the workspace's version raised from {before}, in `Cargo.toml` and \
         `Cargo.lock`. Nothing else changes.\n\n\
         **Merging this releases it:** when `main`'s checks pass, CI tags `v{version}` and \
         `release.yml` publishes the server's image, the Windows setup and zip, and the browser's \
         page. Its notes:\n\n{notes}"
    )
}

/// `X.Y.Z` as numbers, written the plain way (no leading zeros).
fn parse(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.split('.').map(|part| {
        let number: u64 = part.parse().ok()?;
        (number.to_string() == part).then_some(number)
    });
    let parsed = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(parsed)
}

/// The line of `[workspace.package]`'s version, as its place in `text`.
fn version_line(text: &str) -> Option<std::ops::Range<usize>> {
    let section = text.find("[workspace.package]")?;
    let start = section + text.get(section..)?.find("\nversion = \"")? + 1;
    let end = start + text.get(start..)?.find('\n')?;
    Some(start..end)
}

/// The workspace's version in a root `Cargo.toml`.
fn workspace_version(manifest: &str) -> Option<&str> {
    manifest.get(version_line(manifest)?)?.split('"').nth(1)
}

/// `manifest` with the workspace's version set to `version`.
fn raise(manifest: &str, version: &str) -> Option<String> {
    let line = version_line(manifest)?;
    let mut raised = manifest.to_owned();
    raised.replace_range(line, &format!("version = \"{version}\""));
    Some(raised)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = "[workspace]\nmembers = [\"a\"]\n\n[workspace.package]\nversion = \"0.9.0\"\nedition = \"2024\"\n\n[workspace.dependencies]\nserde = { version = \"1.0.0\" }\n";

    #[test]
    fn versions_are_three_plain_numbers() {
        assert_eq!(parse("0.24.0"), Some([0, 24, 0]));
        assert!(parse("0.10.0") > parse("0.9.9"));
        for odd in [
            "", "1", "1.2", "1.2.3.4", "v1.2.3", "1.2.x", "01.2.3", "1.2.+3", "1.2.3-rc",
        ] {
            assert_eq!(parse(odd), None, "{odd}");
        }
    }

    #[test]
    fn only_the_workspaces_version_is_raised() {
        assert_eq!(workspace_version(MANIFEST), Some("0.9.0"));
        let raised = raise(MANIFEST, "0.10.0").unwrap();
        assert_eq!(raised, MANIFEST.replace("0.9.0", "0.10.0"));
        assert_eq!(raise("[package]\nversion = \"1.0.0\"\n", "2.0.0"), None);
    }

    #[test]
    fn this_repos_version_is_found() {
        let manifest = fs::read_to_string(repo_root().join("Cargo.toml")).unwrap();
        let version = workspace_version(&manifest).unwrap();
        assert_eq!(version, env!("CARGO_PKG_VERSION"));
        assert!(parse(version).is_some());
    }
}
