//! The `todo` tool: the agent's task list for the session.
//!
//! The list lives in the tool context. Each call replaces the whole list,
//! which keeps the tool simple and means the model always states the full
//! picture.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::parse_input;
use crate::tool::{BoxFuture, Tool, ToolContext, ToolOutput};

/// One task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TodoItem {
    /// What is to be done.
    pub content: String,
    /// How far along it is.
    pub status: TodoStatus,
}

/// The state of a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TodoStatus {
    /// Not started.
    Pending,
    /// Being worked on.
    InProgress,
    /// Done.
    Completed,
}

#[derive(Deserialize)]
struct Input {
    todos: Vec<TodoItem>,
}

/// The `todo` tool.
pub struct TodoTool;

impl Tool for TodoTool {
    fn name(&self) -> &str {
        "todo"
    }

    fn description(&self) -> &str {
        "Replace the task list for this session. Use it to plan work with several steps and \
         to show progress. Send the complete list every time, with each task's status."
    }

    fn input_schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "todos": {
                    "type": "array",
                    "description": "The complete task list, in order.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "content": { "type": "string", "description": "The task." },
                            "status": {
                                "type": "string",
                                "enum": ["pending", "in_progress", "completed"]
                            }
                        },
                        "required": ["content", "status"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["todos"],
            "additionalProperties": false
        })
    }

    fn run<'a>(&'a self, input: Value, context: &'a mut ToolContext) -> BoxFuture<'a, ToolOutput> {
        Box::pin(async move { todo(input, context).into() })
    }
}

fn todo(input: Value, context: &mut ToolContext) -> Result<String, String> {
    let Input { todos } = parse_input(input)?;
    context.todos = todos;
    Ok(render(&context.todos))
}

/// The task list as text. The marks do not rely on colour: `[x]` completed,
/// `[~]` in progress, `[ ]` pending.
pub fn render(todos: &[TodoItem]) -> String {
    if todos.is_empty() {
        return "The task list is empty.".to_string();
    }
    let done = todos
        .iter()
        .filter(|item| item.status == TodoStatus::Completed)
        .count();
    let mut out = format!("Task list ({done} of {} completed):", todos.len());
    for item in todos {
        let mark = match item.status {
            TodoStatus::Pending => "[ ]",
            TodoStatus::InProgress => "[~]",
            TodoStatus::Completed => "[x]",
        };
        out.push_str(&format!("\n{mark} {}", item.content));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::test_support::Sandbox;

    #[tokio::test]
    async fn replaces_the_list() {
        let mut sandbox = Sandbox::new(&[]);
        let first = json!({ "todos": [
            { "content": "read the code", "status": "completed" },
            { "content": "fix the bug", "status": "in_progress" },
            { "content": "run the tests", "status": "pending" },
        ] });
        let out = sandbox.run(&TodoTool, first).await;
        assert_eq!(
            out.content,
            "Task list (1 of 3 completed):\n[x] read the code\n[~] fix the bug\n[ ] run the tests"
        );
        assert_eq!(sandbox.context.todos.len(), 3);

        let out = sandbox.run(&TodoTool, json!({ "todos": [] })).await;
        assert_eq!(out.content, "The task list is empty.");
        assert!(sandbox.context.todos.is_empty());
    }
}
