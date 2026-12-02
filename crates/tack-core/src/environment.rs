//! The environment block: facts about the machine, added to every system
//! prompt.
//!
//! This module exists because a model that does not know the operating system
//! or the shell writes commands for the wrong one.

use crate::time;
use crate::workspace::Workspace;

/// The environment block for `workspace`, where `shell` is the program the
/// shell tool runs.
pub fn environment_block(workspace: &Workspace, shell: &str) -> String {
    let root = workspace.root();
    let in_git = root.ancestors().any(|dir| dir.join(".git").exists());
    format!(
        "# Environment\n\
         - Operating system: {}\n\
         - Shell used by the shell tool: {shell}\n\
         - Workspace folder: {}\n\
         - Today's date: {} (UTC)\n\
         - Workspace is in a git repository: {}",
        std::env::consts::OS,
        root.display(),
        time::date(time::now()),
        if in_git { "yes" } else { "no" },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_names_the_shell_and_the_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::new(dir.path()).unwrap();
        let block = environment_block(&workspace, "bash");
        assert!(block.contains("- Shell used by the shell tool: bash"));
        assert!(block.contains(&workspace.root().display().to_string()));
        assert!(block.contains("git repository: no"));
    }
}
