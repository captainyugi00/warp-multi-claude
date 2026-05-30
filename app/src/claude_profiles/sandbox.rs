//! Filesystem helpers for materializing, repairing, and deleting a Claude
//! profile's sandbox directory.
//!
//! A sandbox is a regular directory that contains a `.claude/` subdirectory
//! (the value `CLAUDE_CONFIG_DIR` is set to). Some entries inside `.claude/`
//! (sessions, projects, history, ...) are filesystem links back to the real
//! `~/.claude/` so they're shared across profiles. Everything else (most
//! importantly `.credentials.json`) lives privately inside the sandbox.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::profile::ClaudeProfile;

/// Returns the real `~/.claude/` directory.
///
/// Falls back to relative `./.claude/` only if no home directory at all can
/// be resolved, which is essentially impossible on a normal user account.
pub fn real_claude_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".claude")
}

/// Slug-ify a profile name so it can safely be used as a directory name.
///
/// Lowercases ASCII letters, replaces any character not in `[a-z0-9-]` with
/// `-`, collapses runs of `-`, and trims leading/trailing dashes.
pub fn slugify(name: &str) -> String {
    let lowered: String = name
        .chars()
        .map(|c| {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();

    // Collapse runs of '-' to a single '-'.
    let mut collapsed = String::with_capacity(lowered.len());
    let mut prev_dash = false;
    for c in lowered.chars() {
        if c == '-' {
            if !prev_dash {
                collapsed.push('-');
            }
            prev_dash = true;
        } else {
            collapsed.push(c);
            prev_dash = false;
        }
    }

    collapsed.trim_matches('-').to_string()
}

/// Default sandbox directory for a profile.
///
/// Windows: `%APPDATA%\warp\claude-profiles\<slug>`.
/// Unix: `$XDG_CONFIG_HOME/warp/claude-profiles/<slug>`, falling back to
/// `~/.config/warp/claude-profiles/<slug>`.
pub fn default_sandbox_dir(name: &str) -> PathBuf {
    let slug = {
        let s = slugify(name);
        if s.is_empty() {
            "profile".to_string()
        } else {
            s
        }
    };
    let base = dirs::config_dir().unwrap_or_else(|| {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".config")
    });
    base.join("warp").join("claude-profiles").join(slug)
}

/// Materialize a profile's sandbox on disk.
///
/// Creates the sandbox `.claude/` directory and links each entry in
/// `profile.shared_paths` back to the corresponding entry under the real
/// `~/.claude/` directory.
///
/// This function is idempotent — if a link already exists it is left alone
/// (see [`repair_sandbox`]).
///
/// Linking strategy:
/// - Directories use a symlink on Unix and a `symlink_dir` on Windows. On
///   Windows, if symlink creation is denied (no
///   `SeCreateSymbolicLinkPrivilege`), we fall back to `mklink /J` to create
///   a directory junction (which doesn't require the privilege).
/// - Files use a hard link, falling back to a symlink if the hard link
///   fails (e.g. cross-volume).
pub fn materialize_sandbox(profile: &ClaudeProfile, real_claude_dir: &Path) -> Result<()> {
    let claude_dir = profile.claude_config_dir();
    std::fs::create_dir_all(&claude_dir).with_context(|| {
        format!(
            "Could not create Claude sandbox dir at {}",
            claude_dir.display()
        )
    })?;

    for entry in &profile.shared_paths {
        let source = real_claude_dir.join(entry);
        let link = claude_dir.join(entry);

        // If the link path already exists (even as a dangling junction),
        // assume it's correct and leave it alone. This is what makes the
        // function safe to re-run.
        if path_exists_including_links(&link) {
            continue;
        }

        // Make sure the source exists. If the entry name looks like a file
        // (contains a `.`), create an empty file; otherwise create a directory.
        ensure_source_exists(entry, &source)?;

        // Decide whether to treat this as a file link or directory link.
        let is_file = source.is_file();
        link_one(&source, &link, is_file).with_context(|| {
            format!(
                "Could not link shared Claude path '{}' from {} into {}",
                entry,
                source.display(),
                link.display()
            )
        })?;
    }

    Ok(())
}

/// Repair a profile's sandbox by re-running [`materialize_sandbox`].
///
/// Because `materialize_sandbox` skips entries whose link path already
/// exists, this is safe to call on every app start to re-create any links
/// that were deleted (e.g. by anti-malware software or by the user).
pub fn repair_sandbox(profile: &ClaudeProfile, real_claude_dir: &Path) -> Result<()> {
    materialize_sandbox(profile, real_claude_dir)
}

/// Delete a profile's sandbox directory from disk.
///
/// Carefully removes any links inside `.claude/` first so we don't
/// recursively follow a symlink/junction and wipe the real `~/.claude/`
/// content. After the shared-path links have been removed, the whole
/// sandbox tree is recursively deleted.
pub fn delete_sandbox(profile: &ClaudeProfile) -> Result<()> {
    let claude_dir = profile.claude_config_dir();

    if claude_dir.exists() {
        for entry in &profile.shared_paths {
            let link = claude_dir.join(entry);
            // Use symlink_metadata so we examine the LINK itself, not its
            // target. If it doesn't exist at all, skip.
            let Ok(meta) = std::fs::symlink_metadata(&link) else {
                continue;
            };
            let file_type = meta.file_type();

            // Symlinks (both file and dir): remove_file works on Unix for
            // any symlink, and on Windows for file symlinks. We'll fall
            // back to remove_dir for directory symlinks/junctions on
            // Windows.
            if file_type.is_symlink() {
                if std::fs::remove_file(&link).is_err() {
                    let _ = std::fs::remove_dir(&link);
                }
                continue;
            }

            // Directory junctions on Windows aren't marked as symlinks by
            // `file_type()`. `remove_dir` removes the junction without
            // touching the target.
            if file_type.is_dir() {
                let _ = std::fs::remove_dir(&link);
                continue;
            }

            // Hard-linked file: removing the link just decrements the link
            // count; the target's other names remain.
            if file_type.is_file() {
                let _ = std::fs::remove_file(&link);
            }
        }
    }

    if profile.sandbox_dir.exists() {
        std::fs::remove_dir_all(&profile.sandbox_dir).with_context(|| {
            format!(
                "Could not delete Claude sandbox dir at {}",
                profile.sandbox_dir.display()
            )
        })?;
    }

    Ok(())
}

/// True if `path` exists OR is a symlink that points nowhere. Plain
/// `Path::exists` follows symlinks and returns false for broken ones, which
/// would cause us to re-create a link on top of an existing-but-broken one.
fn path_exists_including_links(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// If `source` doesn't exist, create it as an empty file (if `entry` looks
/// like a filename — contains a `.`) or as an empty directory.
fn ensure_source_exists(entry: &str, source: &Path) -> Result<()> {
    if source.exists() {
        return Ok(());
    }
    if let Some(parent) = source.parent() {
        std::fs::create_dir_all(parent).with_context(|| {
            format!(
                "Could not create parent dir for shared Claude path at {}",
                parent.display()
            )
        })?;
    }
    if entry.contains('.') {
        std::fs::File::create(source).with_context(|| {
            format!(
                "Could not create empty shared Claude file at {}",
                source.display()
            )
        })?;
    } else {
        std::fs::create_dir_all(source).with_context(|| {
            format!("Could not create shared Claude dir at {}", source.display())
        })?;
    }
    Ok(())
}

#[cfg(unix)]
fn link_one(source: &Path, link: &Path, is_file: bool) -> Result<()> {
    if is_file {
        if std::fs::hard_link(source, link).is_ok() {
            return Ok(());
        }
        // Fall back to a symlink if hard link fails (e.g. cross-volume).
        std::os::unix::fs::symlink(source, link)
            .with_context(|| "symlink fallback after hard_link failure")?;
        return Ok(());
    }
    std::os::unix::fs::symlink(source, link)
        .with_context(|| "symlink for directory shared path")?;
    Ok(())
}

#[cfg(windows)]
fn link_one(source: &Path, link: &Path, is_file: bool) -> Result<()> {
    use std::io::ErrorKind;

    if is_file {
        if std::fs::hard_link(source, link).is_ok() {
            return Ok(());
        }
        // Fall back to a file symlink (requires SeCreateSymbolicLinkPrivilege
        // or Developer Mode).
        std::os::windows::fs::symlink_file(source, link)
            .with_context(|| "symlink_file fallback after hard_link failure")?;
        return Ok(());
    }

    // Directory: try symlink_dir first.
    match std::os::windows::fs::symlink_dir(source, link) {
        Ok(()) => Ok(()),
        Err(e) if matches!(e.kind(), ErrorKind::PermissionDenied) => {
            // Junctions don't require SeCreateSymbolicLinkPrivilege.
            create_directory_junction(source, link)
        }
        Err(e) => {
            // Some Windows versions report a generic Other / WIN32 error 1314
            // (ERROR_PRIVILEGE_NOT_HELD) instead of PermissionDenied. Always
            // fall back to a junction on directory symlink failure.
            log::debug!(
                "symlink_dir failed ({:?}); falling back to directory junction",
                e
            );
            create_directory_junction(source, link)
        }
    }
}

/// Create a Windows directory junction via `cmd.exe /c mklink /J <link> <target>`.
///
/// Junctions don't require any special privilege and behave like a directory
/// symlink for our purposes (the target appears at the link path).
#[cfg(windows)]
fn create_directory_junction(target: &Path, link: &Path) -> Result<()> {
    use std::process::Command;

    let status = Command::new("cmd")
        .arg("/c")
        .arg("mklink")
        .arg("/J")
        .arg(link.as_os_str())
        .arg(target.as_os_str())
        .status()
        .with_context(|| {
            format!(
                "Could not spawn cmd /c mklink /J {} {}",
                link.display(),
                target.display()
            )
        })?;
    if !status.success() {
        anyhow::bail!(
            "mklink /J {} {} failed with status {:?}",
            link.display(),
            target.display(),
            status.code()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugify_basic() {
        assert_eq!(slugify("Hello World"), "hello-world");
        assert_eq!(slugify("Work / Personal"), "work-personal");
        assert_eq!(
            slugify("--leading--and--trailing--"),
            "leading-and-trailing"
        );
        assert_eq!(slugify(""), "");
        assert_eq!(slugify("CAPS_lower"), "caps-lower");
        assert_eq!(slugify("a   b   c"), "a-b-c");
    }
}
