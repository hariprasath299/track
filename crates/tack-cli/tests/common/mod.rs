//! Shared by the tests that run the built `tack` binary.

use std::process::{Command, Output};

/// A fresh project folder and a fresh user config folder, so a test never
/// reads the real configuration of whoever runs it.
pub struct Sandbox {
    /// The project folder: tack's working directory.
    pub project: tempfile::TempDir,
    /// The user config folder, passed through `TACK_CONFIG_DIR`.
    pub config: tempfile::TempDir,
    /// The data folder (sessions, metrics), passed through `TACK_DATA_DIR`.
    pub data: tempfile::TempDir,
}

impl Sandbox {
    pub fn new() -> Self {
        Self {
            project: tempfile::tempdir().expect("a temporary folder should be creatable"),
            config: tempfile::tempdir().expect("a temporary folder should be creatable"),
            data: tempfile::tempdir().expect("a temporary folder should be creatable"),
        }
    }

    /// Writes a file in the project folder. `path` uses `/`.
    pub fn write(&self, path: &str, content: &str) {
        let path = self.project.path().join(path);
        std::fs::create_dir_all(path.parent().expect("the path has a parent"))
            .expect("the folder should be creatable");
        std::fs::write(path, content).expect("the file should be writable");
    }

    /// Runs `tack` with `arguments` in the project folder.
    pub fn tack(&self, arguments: &[&str]) -> Output {
        self.tack_with_env(arguments, &[])
    }

    /// Runs `tack` with `arguments` and extra environment variables.
    pub fn tack_with_env(&self, arguments: &[&str], variables: &[(&str, &str)]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_tack"))
            .envs(variables.iter().copied())
            .current_dir(self.project.path())
            .env("TACK_CONFIG_DIR", self.config.path())
            .env("TACK_DATA_DIR", self.data.path())
            .args(arguments)
            .output()
            .expect("the tack binary should start")
    }
}

pub fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
}

pub fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n")
}
