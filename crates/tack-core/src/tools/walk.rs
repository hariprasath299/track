//! Lists the files under a folder the way git would see them.
//!
//! `glob` and `grep` share this so they agree on what counts as a project
//! file: anything not excluded by `.gitignore`, and nothing inside `.git`.

use std::path::{Path, PathBuf};

use ignore::WalkBuilder;

/// Every file under `root`, sorted. `root` may also be a single file.
///
/// Symlinks are not followed, so the walk cannot leave the workspace. Entries
/// that cannot be read are skipped.
pub fn files(root: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = WalkBuilder::new(root)
        // Dotfiles such as `.github/` are part of a project.
        .hidden(false)
        // Honour `.gitignore` even when the folder is not a git repository.
        .require_git(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .map(ignore::DirEntry::into_path)
        .collect();
    files.sort();
    files
}
