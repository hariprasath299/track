//! Workspace trust: how much say a project has over what tack does.
//!
//! A project profile can define hooks and custom tools, which run commands,
//! and permission rules, which decide what the agent may do without asking.
//! A repository someone has just cloned must not be able to run commands, or
//! to let the agent run them unasked, merely because tack was started in it.
//!
//! So the first time a project defines any of these, the user is shown them
//! and asked. Until the user agrees:
//!
//! - the project's hooks and custom tools are left out;
//! - the project's permission rules can only make a decision stricter. If
//!   the project says "allow" where the user's own rules say "ask", it stays
//!   "ask". If the project says "deny", it is "deny".
//!
//! The answer is remembered here, in `trusted.toml` in the user's config
//! folder, keyed by the workspace path and a hash of what the project
//! defined. If that changes, the hash changes, and the user is asked again.

use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

/// The file in the user config folder that records trusted projects.
const STORE_FILE: &str = "trusted.toml";

#[derive(Debug, Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    trusted: Vec<Entry>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    workspace: String,
    hash: String,
}

/// A SHA-256 hash of `text`, as hexadecimal.
///
/// It must be a cryptographic hash: with a weaker one, a hostile change to a
/// project's hooks could be crafted to keep the hash the user already trusted.
pub fn hash(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// True if the user has trusted `workspace` with exactly these commands.
/// A missing or unreadable store means nothing is trusted.
pub fn is_trusted(user_dir: &Path, workspace: &Path, hash: &str) -> bool {
    read(user_dir).trusted.contains(&entry(workspace, hash))
}

/// Records that the user trusts `workspace` with these commands.
pub fn remember(user_dir: &Path, workspace: &Path, hash: &str) -> std::io::Result<()> {
    let mut store = read(user_dir);
    let entry = entry(workspace, hash);
    if !store.trusted.contains(&entry) {
        store.trusted.push(entry);
    }
    let text = toml::to_string(&store).map_err(std::io::Error::other)?;
    std::fs::create_dir_all(user_dir)?;
    std::fs::write(user_dir.join(STORE_FILE), text)
}

fn read(user_dir: &Path) -> Store {
    std::fs::read_to_string(user_dir.join(STORE_FILE))
        .ok()
        .and_then(|text| toml::from_str(&text).ok())
        .unwrap_or_default()
}

fn entry(workspace: &Path, hash: &str) -> Entry {
    Entry {
        workspace: workspace.display().to_string(),
        hash: hash.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_a_workspace_and_hash_pair() {
        let user_dir = tempfile::tempdir().unwrap();
        let store = user_dir.path().join("tack");
        let workspace = Path::new("some").join("project");
        let trusted = hash("hook: python check.py");
        assert_eq!(trusted.len(), 64);

        assert!(!is_trusted(&store, &workspace, &trusted));
        remember(&store, &workspace, &trusted).unwrap();
        assert!(is_trusted(&store, &workspace, &trusted));

        // Changed commands, or another workspace, are not trusted.
        assert!(!is_trusted(&store, &workspace, &hash("hook: rm -rf /")));
        assert!(!is_trusted(&store, Path::new("other"), &trusted));
    }
}
