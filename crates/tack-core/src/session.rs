//! Sessions: the conversation, saved as it happens, so it can be resumed.
//!
//! Each session is one file of JSON lines (a *transcript*) in the user's data
//! folder, in a subfolder per workspace. An entry is appended and flushed the
//! moment something happens, so a session that is killed loses at most the
//! entry being written.
//!
//! The transcript records what is needed to rebuild the conversation: every
//! message, every compaction, and every change to the task list. Loading
//! replays those entries in order.
//!
//! A process killed while writing leaves a last line that is cut short.
//! Loading ignores such a line and says so. A damaged line anywhere else is
//! an error, because skipping it could separate a tool request from its
//! result.

use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::message::{ContentBlock, Message, Role};
use crate::profile::trust;
use crate::secrets::Secrets;
use crate::time;
use crate::tools::todo::TodoItem;

/// One line of a transcript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Entry {
    /// The first line: what this session is.
    SessionStarted {
        /// The session's identifier, which is also the file's name.
        id: String,
        /// The workspace folder.
        workspace: String,
        /// The profile the session started with.
        profile: String,
        /// When it started, as `YYYY-MM-DD HH:MM:SS` in UTC.
        started_at: String,
    },
    /// A message was added to the conversation.
    Message {
        /// The message.
        message: Message,
    },
    /// The oldest messages were replaced by a summary.
    Compaction {
        /// How many messages, counted from the start, were replaced.
        replaced: usize,
        /// The summary that took their place.
        summary: String,
    },
    /// The task list was replaced.
    Todos {
        /// The new list.
        todos: Vec<TodoItem>,
    },
}

/// Why a session could not be opened.
#[derive(Debug, Error)]
pub enum SessionError {
    /// A file or folder operation failed.
    #[error("cannot {action} {}: {source}", path.display())]
    Io {
        /// What was being done.
        action: &'static str,
        /// The file or folder.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// No session with this identifier exists for the workspace.
    #[error(
        "there is no session `{id}` for this folder. `tack sessions list` shows the ones there are"
    )]
    NotFound {
        /// The identifier asked for.
        id: String,
    },
    /// The workspace has no sessions at all.
    #[error("there is no earlier session for this folder to resume")]
    NoSessions,
    /// A line other than the last is not a valid entry.
    #[error("the session file {} is damaged at line {line}: {reason}", path.display())]
    Damaged {
        /// The file.
        path: PathBuf,
        /// The line, counting from 1.
        line: usize,
        /// What is wrong with it.
        reason: String,
    },
}

/// A conversation rebuilt from a transcript.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Restored {
    /// The conversation.
    pub messages: Vec<Message>,
    /// The task list.
    pub todos: Vec<TodoItem>,
    /// Things the user should be told, such as an ignored last line.
    pub warnings: Vec<String>,
}

/// A short description of a session, for listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    /// The session's identifier.
    pub id: String,
    /// When it started, or empty if the file has no first line.
    pub started_at: String,
    /// The user's first input, or empty if there is none.
    pub first_prompt: String,
}

/// The folder where transcripts live.
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// A store keeping its files under `data_dir/sessions`.
    pub fn new(data_dir: &Path) -> Self {
        Self {
            root: data_dir.join("sessions"),
        }
    }

    /// The folder for one workspace's sessions. Its name is a hash of the
    /// workspace path, because a path cannot be a folder name.
    fn folder(&self, workspace: &Path) -> PathBuf {
        let key = trust::hash(&workspace.display().to_string());
        self.root.join(&key[..16])
    }

    /// The transcript file of one session.
    pub fn file(&self, workspace: &Path, id: &str) -> PathBuf {
        self.folder(workspace).join(format!("{id}.jsonl"))
    }

    /// Starts a new session and returns the writer for its transcript.
    pub fn create(&self, workspace: &Path, profile: &str) -> Result<Writer, SessionError> {
        let folder = self.folder(workspace);
        std::fs::create_dir_all(&folder).map_err(|source| SessionError::Io {
            action: "create the folder",
            path: folder,
            source,
        })?;

        // The time makes identifiers sort by age. The process id keeps two
        // sessions started in the same second apart.
        let now = time::now();
        let id = format!("{}-{:x}", time::compact(now), std::process::id());
        let path = self.file(workspace, &id);
        let file = OpenOptions::new()
            .create_new(true)
            .append(true)
            .open(&path)
            .map_err(|source| SessionError::Io {
                action: "create the session file",
                path: path.clone(),
                source,
            })?;
        let mut writer = Writer { id, path, file };
        writer.append(&Entry::SessionStarted {
            id: writer.id.clone(),
            workspace: workspace.display().to_string(),
            profile: profile.to_string(),
            started_at: time::date_time(now),
        })?;
        Ok(writer)
    }

    /// Opens an existing session: rebuilds its conversation and returns a
    /// writer that appends to the same file.
    pub fn resume(&self, workspace: &Path, id: &str) -> Result<(Restored, Writer), SessionError> {
        let path = self.file(workspace, id);
        let io = |action| {
            let path = path.clone();
            move |source| SessionError::Io {
                action,
                path,
                source,
            }
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(SessionError::NotFound { id: id.to_string() });
            }
            Err(source) => return Err(io("read the session file")(source)),
        };
        let (mut restored, complete_bytes) = replay(&text, &path)?;

        // Cut off a last line that was never finished, so that what is
        // appended next starts on a line of its own. (Through its own handle:
        // on Windows a file opened only for appending cannot be shortened.)
        if complete_bytes < text.len() {
            OpenOptions::new()
                .write(true)
                .open(&path)
                .and_then(|file| file.set_len(complete_bytes as u64))
                .map_err(io("repair the session file"))?;
        }
        let file = OpenOptions::new()
            .append(true)
            .open(&path)
            .map_err(io("open the session file"))?;
        let mut writer = Writer {
            id: id.to_string(),
            path: path.clone(),
            file,
        };
        // If the session stopped between a tool request and its result, a
        // result is made up and recorded, so the file is whole again.
        if let Some(results) = answer_unanswered_requests(&restored.messages) {
            restored.warnings.push(
                "The session ended while tools were running. Their results were not recorded."
                    .to_string(),
            );
            writer.append(&Entry::Message {
                message: results.clone(),
            })?;
            restored.messages.push(results);
        }
        Ok((restored, writer))
    }

    /// The identifier of the workspace's most recent session.
    pub fn latest(&self, workspace: &Path) -> Result<String, SessionError> {
        self.list(workspace)
            .pop()
            .map(|info| info.id)
            .ok_or(SessionError::NoSessions)
    }

    /// The workspace's sessions, oldest first.
    pub fn list(&self, workspace: &Path) -> Vec<SessionInfo> {
        let Ok(entries) = std::fs::read_dir(self.folder(workspace)) else {
            return Vec::new();
        };
        let mut sessions: Vec<SessionInfo> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "jsonl")
            })
            .filter_map(|path| {
                let id = path.file_stem()?.to_string_lossy().into_owned();
                let text = std::fs::read_to_string(&path).ok()?;
                Some(describe(id, &text))
            })
            .collect();
        // Identifiers begin with the start time, so this is oldest first.
        sessions.sort_by(|a, b| a.id.cmp(&b.id));
        sessions
    }
}

/// Reads the start time and the first user input out of a transcript.
fn describe(id: String, text: &str) -> SessionInfo {
    let mut info = SessionInfo {
        id,
        started_at: String::new(),
        first_prompt: String::new(),
    };
    for entry in text
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
    {
        match entry {
            Entry::SessionStarted { started_at, .. } => info.started_at = started_at,
            Entry::Message { message } if message.role == Role::User => {
                if let Some(ContentBlock::Text { text }) = message.content.first() {
                    info.first_prompt = text.clone();
                    break;
                }
            }
            _ => {}
        }
    }
    info
}

/// Rebuilds a conversation from the text of a transcript. Also returns how
/// many bytes of the text are complete lines.
fn replay(text: &str, path: &Path) -> Result<(Restored, usize), SessionError> {
    let mut restored = Restored::default();
    let mut complete_bytes = 0;
    let mut lines = text.split_inclusive('\n').enumerate().peekable();
    while let Some((index, line)) = lines.next() {
        let is_last = lines.peek().is_none();
        match serde_json::from_str::<Entry>(line) {
            Ok(entry) => {
                apply(entry, &mut restored);
                complete_bytes += line.len();
            }
            Err(_) if line.trim().is_empty() => complete_bytes += line.len(),
            // The process was killed while writing this line.
            Err(_) if is_last => restored.warnings.push(
                "The last line of the session file was incomplete and has been ignored. \
                 Whatever was being recorded when tack last stopped is lost."
                    .to_string(),
            ),
            Err(error) => {
                return Err(SessionError::Damaged {
                    path: path.to_path_buf(),
                    line: index + 1,
                    reason: error.to_string(),
                });
            }
        }
    }
    Ok((restored, complete_bytes))
}

fn apply(entry: Entry, restored: &mut Restored) {
    match entry {
        Entry::SessionStarted { .. } => {}
        Entry::Message { message } => restored.messages.push(message),
        Entry::Compaction { replaced, summary } => {
            let replaced = replaced.min(restored.messages.len());
            restored
                .messages
                .splice(..replaced, [summary_message(&summary)]);
        }
        Entry::Todos { todos } => restored.todos = todos,
    }
}

/// The message that stands in for compacted messages.
pub fn summary_message(summary: &str) -> Message {
    Message::user_text(format!(
        "[Summary of the earlier part of this conversation]\n{summary}"
    ))
}

/// If the conversation ends with the model asking for tools, returns a
/// message holding a result for each request, so that no request is left
/// without one.
fn answer_unanswered_requests(messages: &[Message]) -> Option<Message> {
    let last = messages
        .last()
        .filter(|last| last.role == Role::Assistant)?;
    let results: Vec<ContentBlock> = last
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::ToolUse { id, .. } => Some(ContentBlock::ToolResult {
                tool_use_id: id.clone(),
                content: "The session ended before this tool finished. It may or may not have                           run."
                    .to_string(),
                is_error: true,
            }),
            _ => None,
        })
        .collect();
    (!results.is_empty()).then_some(Message {
        role: Role::User,
        content: results,
    })
}

/// Appends entries to one session's transcript.
#[derive(Debug)]
pub struct Writer {
    id: String,
    path: PathBuf,
    file: File,
}

impl Writer {
    /// The session's identifier.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Appends one entry as a line and flushes it.
    pub fn append(&mut self, entry: &Entry) -> Result<(), SessionError> {
        self.append_redacted(entry, &Secrets::default())
    }

    /// Appends one entry, with every secret in it replaced by `[redacted]`.
    pub fn append_redacted(
        &mut self,
        entry: &Entry,
        secrets: &Secrets,
    ) -> Result<(), SessionError> {
        let io = |source| SessionError::Io {
            action: "write to the session file",
            path: self.path.clone(),
            source,
        };
        let line = serde_json::to_string(entry).map_err(|error| io(error.into()))?;
        let mut line = secrets.redact(&line);
        line.push('\n');
        // One write per entry, so a line is never interleaved with another.
        self.file.write_all(line.as_bytes()).map_err(io)?;
        self.file.flush().map_err(io)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn message(role: Role, text: &str) -> Entry {
        Entry::Message {
            message: Message {
                role,
                content: vec![ContentBlock::Text {
                    text: text.to_string(),
                }],
            },
        }
    }

    #[test]
    fn a_session_can_be_written_listed_and_resumed() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::new(data.path());
        let workspace = Path::new("some").join("project");
        assert!(matches!(
            store.latest(&workspace),
            Err(SessionError::NoSessions)
        ));

        let mut writer = store.create(&workspace, "default").unwrap();
        writer
            .append(&message(Role::User, "first question"))
            .unwrap();
        writer
            .append(&message(Role::Assistant, "first answer"))
            .unwrap();
        let id = writer.id().to_string();
        drop(writer);

        let listed = store.list(&workspace);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, id);
        assert_eq!(listed[0].first_prompt, "first question");
        assert_eq!(listed[0].started_at.len(), "2026-12-03 01:48:52".len());
        // Another workspace sees none of it.
        assert!(store.list(Path::new("elsewhere")).is_empty());

        let (restored, mut writer) = store
            .resume(&workspace, &store.latest(&workspace).unwrap())
            .unwrap();
        assert_eq!(restored.messages.len(), 2);
        assert!(restored.warnings.is_empty());
        writer
            .append(&message(Role::User, "second question"))
            .unwrap();
        let (restored, _) = store.resume(&workspace, &id).unwrap();
        assert_eq!(restored.messages.len(), 3);

        assert!(matches!(
            store.resume(&workspace, "no-such-session"),
            Err(SessionError::NotFound { .. })
        ));
    }

    #[test]
    fn replay_applies_compactions_and_todos() {
        let lines = [
            message(Role::User, "one"),
            message(Role::Assistant, "two"),
            message(Role::User, "three"),
            Entry::Compaction {
                replaced: 2,
                summary: "they counted".to_string(),
            },
            Entry::Todos {
                todos: serde_json::from_value(json!([{ "content": "count", "status": "pending" }]))
                    .unwrap(),
            },
        ];
        let text: String = lines
            .iter()
            .map(|entry| serde_json::to_string(entry).unwrap() + "\n")
            .collect();
        let (restored, complete) = replay(&text, Path::new("t")).unwrap();
        assert_eq!(complete, text.len());
        assert_eq!(restored.messages.len(), 2);
        assert_eq!(restored.messages[0], summary_message("they counted"));
        assert_eq!(restored.todos.len(), 1);
    }

    #[test]
    fn a_cut_off_last_line_is_ignored_but_a_damaged_middle_line_is_not() {
        let good = serde_json::to_string(&message(Role::User, "hello")).unwrap() + "\n";

        let cut_off = format!("{good}{}", &good[..20]);
        let (restored, complete) = replay(&cut_off, Path::new("t")).unwrap();
        assert_eq!(restored.messages.len(), 1);
        assert_eq!(restored.warnings.len(), 1);
        assert_eq!(complete, good.len());

        let damaged = format!("{good}not json\n{good}");
        let error = replay(&damaged, Path::new("t")).unwrap_err().to_string();
        assert!(error.contains("damaged at line 2"), "{error}");
    }

    #[test]
    fn resuming_repairs_a_cut_off_file_and_answers_open_tool_requests() {
        let data = tempfile::tempdir().unwrap();
        let store = Store::new(data.path());
        let workspace = Path::new("project");
        let mut writer = store.create(workspace, "default").unwrap();
        writer
            .append(&Entry::Message {
                message: Message {
                    role: Role::Assistant,
                    content: vec![ContentBlock::ToolUse {
                        id: "call_1".to_string(),
                        name: "shell".to_string(),
                        input: json!({ "command": "sleep 100" }),
                    }],
                },
            })
            .unwrap();
        let id = writer.id().to_string();
        drop(writer);
        // The process dies part-way through the next line.
        let path = store.file(workspace, &id);
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str("{\"type\":\"mess");
        std::fs::write(&path, &text).unwrap();

        let (restored, mut writer) = store.resume(workspace, &id).unwrap();
        assert_eq!(restored.warnings.len(), 2);
        assert_eq!(restored.messages.len(), 2);
        assert!(matches!(
            &restored.messages[1].content[0],
            ContentBlock::ToolResult { tool_use_id, is_error: true, .. } if tool_use_id == "call_1"
        ));

        // What is appended now starts on its own line, so the file loads cleanly.
        writer.append(&message(Role::User, "carry on")).unwrap();
        let (again, _) = store.resume(workspace, &id).unwrap();
        assert!(again.warnings.is_empty());
        assert_eq!(again.messages.len(), 3);
    }
}
