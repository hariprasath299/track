//! The workspace folder, and the rule that file tools stay inside it.
//!
//! This module exists to make confinement one function that every file tool
//! must call. [`Workspace::resolve`] turns a path from the model into a real
//! path on disk, following symlinks, and refuses anything that ends up outside
//! the workspace root. A profile cannot switch this off.
//!
//! The shell tool is not confined: a shell command can reach anything the
//! user can.

use std::path::{Component, Path, PathBuf};

use thiserror::Error;

/// Why a path could not be used.
#[derive(Debug, Error)]
pub enum WorkspaceError {
    /// The workspace folder itself is missing or unreadable.
    #[error("the workspace folder {} cannot be used: {source}", path.display())]
    Root {
        /// The folder.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// The path leads outside the workspace.
    #[error(
        "`{path}` is outside the workspace. File tools can only reach files inside {}.",
        root.display()
    )]
    Outside {
        /// The path as the model wrote it.
        path: String,
        /// The workspace root.
        root: PathBuf,
    },
}

/// The folder an agent works in.
#[derive(Debug, Clone)]
pub struct Workspace {
    /// The root as an absolute path, in the form the user gave it.
    root: PathBuf,
    /// The root with every symlink resolved. Confinement compares against this.
    real_root: PathBuf,
}

impl Workspace {
    /// Uses `root` as the workspace. The folder must exist.
    pub fn new(root: impl AsRef<Path>) -> Result<Self, WorkspaceError> {
        let root = root.as_ref();
        let failed = |source| WorkspaceError::Root {
            path: root.to_path_buf(),
            source,
        };
        Ok(Self {
            root: std::path::absolute(root).map_err(failed)?,
            real_root: root.canonicalize().map_err(failed)?,
        })
    }

    /// The root folder: the working directory for commands, and what the
    /// model is told.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Turns a path from the model into the real path on disk.
    ///
    /// Relative paths are relative to the root. `.` and `..` are removed
    /// first, then symlinks are followed. The file itself need not exist (it
    /// may be about to be written), so the longest part of the path that does
    /// exist is resolved and the rest is appended. Fails if the result is not
    /// inside the workspace. Tools must use the returned path for all I/O, so
    /// that the path that was checked is the path that is opened.
    // ponytail: a symlink swapped in between this check and the tool's I/O is
    // not caught. Closing that needs openat-style APIs; not worth it while the
    // shell tool is unconfined anyway.
    pub fn resolve(&self, path: &str) -> Result<PathBuf, WorkspaceError> {
        let outside = || WorkspaceError::Outside {
            path: path.to_string(),
            root: self.root.clone(),
        };

        // Join onto `root`, not `real_root`: on Windows the resolved root has
        // a `\\?\` prefix, and such paths do not treat `/` as a separator.
        let wanted = remove_dots(&self.root.join(path));

        let mut existing = wanted.as_path();
        let mut missing = Vec::new();
        let mut resolved = loop {
            match existing.canonicalize() {
                Ok(real) => break real,
                Err(_) => match (existing.parent(), existing.file_name()) {
                    (Some(parent), Some(name)) => {
                        missing.push(name);
                        existing = parent;
                    }
                    _ => return Err(outside()),
                },
            }
        };
        resolved.extend(missing.iter().rev());

        if resolved.starts_with(&self.real_root) {
            Ok(resolved)
        } else {
            Err(outside())
        }
    }

    /// A resolved path as shown to the model and matched by permission rules:
    /// relative to the root, with `/` between parts on every platform.
    pub fn display(&self, resolved: &Path) -> String {
        let relative = resolved.strip_prefix(&self.real_root).unwrap_or(resolved);
        let parts: Vec<_> = relative
            .components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect();
        if parts.is_empty() {
            ".".to_string()
        } else {
            parts.join("/")
        }
    }
}

/// Removes `.` and `..` from a path without touching the disk.
fn remove_dots(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            // At the top of the filesystem there is nothing to pop, and `..`
            // stays there, as it does in a shell.
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_inside_and_refuses_outside() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src").join("a.txt"), "a").unwrap();
        let workspace = Workspace::new(dir.path()).unwrap();

        // Existing file, both separators, and dots that stay inside.
        for path in ["src/a.txt", "./src/../src/a.txt"] {
            let resolved = workspace.resolve(path).unwrap();
            assert_eq!(workspace.display(&resolved), "src/a.txt");
        }
        // A file and folders that do not exist yet.
        let resolved = workspace.resolve("new/deep/b.txt").unwrap();
        assert_eq!(workspace.display(&resolved), "new/deep/b.txt");
        // The root itself.
        let resolved = workspace.resolve(".").unwrap();
        assert_eq!(workspace.display(&resolved), ".");
        // An absolute path inside the workspace.
        let absolute = dir.path().join("src").join("a.txt");
        let resolved = workspace.resolve(&absolute.to_string_lossy()).unwrap();
        assert_eq!(workspace.display(&resolved), "src/a.txt");

        // Leaving through `..`, with and without existing parts.
        for path in ["../x.txt", "src/../../x.txt", "new/../../x.txt"] {
            assert!(
                matches!(workspace.resolve(path), Err(WorkspaceError::Outside { .. })),
                "{path} should be refused"
            );
        }
        // An absolute path elsewhere.
        let elsewhere = tempfile::tempdir().unwrap();
        let path = elsewhere.path().join("x.txt");
        assert!(workspace.resolve(&path.to_string_lossy()).is_err());
    }
}
