//! Undo checkpoints: what files looked like before the agent changed them.
//!
//! This module exists so a user can take back what the agent did to their
//! files. Before `write` or `edit` touches a file, its content (or the fact
//! that it did not exist) is saved here. Saves are grouped by user input:
//! one undo puts back every file changed since the last input, and another
//! undo goes one input further back.
//!
//! Only file tools are tracked. What a shell command or a custom tool
//! changed cannot be undone, so a group remembers whether one ran, and the
//! front end tells the user.
//!
//! Checkpoints live in memory and end with the process.

use std::path::{Path, PathBuf};

/// What undoing one group did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UndoReport {
    /// Files put back to their earlier content.
    pub restored: Vec<PathBuf>,
    /// Files removed because they did not exist before.
    pub removed: Vec<PathBuf>,
    /// Files that could not be put back, each with the reason.
    pub failed: Vec<String>,
    /// True if a shell command or custom tool also ran in that group. Its
    /// effects were not undone.
    pub ran_untracked_commands: bool,
}

/// The changes made in response to one user input.
#[derive(Debug, Default)]
struct Group {
    /// Each changed file with its content before the first change, or `None`
    /// if it did not exist.
    files: Vec<(PathBuf, Option<Vec<u8>>)>,
    ran_untracked_commands: bool,
}

/// The checkpoints of a session.
#[derive(Debug, Default)]
pub struct UndoStack {
    groups: Vec<Group>,
}

impl UndoStack {
    /// Starts a new group. Call when the user sends an input.
    pub fn begin(&mut self) {
        self.groups.push(Group::default());
    }

    /// Saves `path` as it is now, unless this group already has it. Call
    /// before a tool changes the file.
    pub fn save(&mut self, path: &Path) {
        let Some(group) = self.groups.last_mut() else {
            return;
        };
        if group.files.iter().any(|(saved, _)| saved == path) {
            return;
        }
        // A file that cannot be read (most often because it does not exist
        // yet) is recorded as absent, so undo removes what gets created.
        group
            .files
            .push((path.to_path_buf(), std::fs::read(path).ok()));
    }

    /// Notes that something ran whose effects are not tracked.
    pub fn note_untracked_command(&mut self) {
        if let Some(group) = self.groups.last_mut() {
            group.ran_untracked_commands = true;
        }
    }

    /// Puts back the files of the most recent group that changed any, and
    /// forgets that group and any newer ones. Returns `None` if there is
    /// nothing to undo.
    pub fn undo(&mut self) -> Option<UndoReport> {
        let group = loop {
            let group = self.groups.pop()?;
            if !group.files.is_empty() {
                break group;
            }
        };

        let mut report = UndoReport {
            ran_untracked_commands: group.ran_untracked_commands,
            ..UndoReport::default()
        };
        for (path, before) in group.files {
            let result = match &before {
                Some(content) => std::fs::write(&path, content),
                None => std::fs::remove_file(&path),
            };
            match (result, before) {
                (Ok(()), Some(_)) => report.restored.push(path),
                (Ok(()), None) => report.removed.push(path),
                // Already gone is as good as removed.
                (Err(error), None) if error.kind() == std::io::ErrorKind::NotFound => {
                    report.removed.push(path);
                }
                (Err(error), _) => report.failed.push(format!("{}: {error}", path.display())),
            }
        }
        Some(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_steps_back_one_input_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("existing.txt");
        let created = dir.path().join("created.txt");
        std::fs::write(&existing, "original").unwrap();
        let mut stack = UndoStack::default();
        assert_eq!(stack.undo(), None);

        // First input: edits one file twice.
        stack.begin();
        stack.save(&existing);
        std::fs::write(&existing, "first edit").unwrap();
        stack.save(&existing);
        std::fs::write(&existing, "second edit").unwrap();

        // Second input: creates a file, edits the other again, runs a command.
        stack.begin();
        stack.save(&created);
        std::fs::write(&created, "new").unwrap();
        stack.save(&existing);
        std::fs::write(&existing, "third edit").unwrap();
        stack.note_untracked_command();

        // Third input: changes nothing, so undo skips it.
        stack.begin();

        let report = stack.undo().unwrap();
        assert_eq!(report.removed, std::slice::from_ref(&created));
        assert_eq!(report.restored, std::slice::from_ref(&existing));
        assert!(report.ran_untracked_commands);
        assert!(!created.exists());
        assert_eq!(std::fs::read_to_string(&existing).unwrap(), "second edit");

        let report = stack.undo().unwrap();
        assert!(!report.ran_untracked_commands);
        assert_eq!(std::fs::read_to_string(&existing).unwrap(), "original");

        assert_eq!(stack.undo(), None);
    }
}
