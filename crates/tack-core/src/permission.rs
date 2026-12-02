//! Permission rules: may this tool call run, must the user be asked, or is it
//! refused?
//!
//! This module exists to turn the `[permissions]` table of a profile into one
//! decision per tool call. Every rule that matches the call is collected, and
//! the strictest wins: `deny`, then `ask`, then `allow`. If no rule matches,
//! the profile's `default` applies.
//!
//! Rules are separate from workspace confinement ([`crate::workspace`]),
//! which always applies to file tools and cannot be switched off.

use globset::GlobBuilder;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::workspace::Workspace;

/// What to do with a tool call. The order is the precedence: a later variant
/// beats an earlier one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Run it.
    Allow,
    /// Ask the user first.
    Ask,
    /// Refuse it.
    Deny,
}

/// One `[[permissions.rules]]` entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// The tool the rule is about, by exact name.
    pub tool: String,
    /// What to do when the rule matches.
    pub action: Action,
    /// Glob on the call's `path` input, relative to the workspace with `/`
    /// between parts. `*` stays within one folder and `**` crosses folders.
    /// A rule with `path` matches only calls that have a `path` input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Glob on the call's `command` input, where `*` matches anything. A rule
    /// with `command` matches only calls that have a `command` input.
    ///
    /// Beware that `git status*` also matches `git status; rm -rf .`: a
    /// pattern ending in `*` allows whatever a shell lets follow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

/// The `[permissions]` table of a profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    /// What to do when no rule matches.
    #[serde(default = "ask")]
    pub default: Action,
    /// The rules. Their order does not matter.
    #[serde(default)]
    pub rules: Vec<Rule>,
}

fn ask() -> Action {
    Action::Ask
}

impl Default for Permissions {
    fn default() -> Self {
        Self {
            default: Action::Ask,
            rules: Vec::new(),
        }
    }
}

/// A rule whose pattern is not a valid glob.
#[derive(Debug, Error)]
#[error("the permission rule for `{tool}` has an invalid pattern `{pattern}`: {source}")]
pub struct InvalidRule {
    /// The rule's tool.
    pub tool: String,
    /// The pattern as written.
    pub pattern: String,
    /// What is wrong with it.
    pub source: globset::Error,
}

impl Permissions {
    /// Checks that every pattern is a valid glob. Call this when loading a
    /// profile so mistakes are reported before anything runs.
    pub fn validate(&self) -> Result<(), InvalidRule> {
        for rule in &self.rules {
            for (pattern, is_path) in [(&rule.path, true), (&rule.command, false)] {
                if let Some(pattern) = pattern {
                    compile(pattern, is_path).map_err(|source| InvalidRule {
                        tool: rule.tool.clone(),
                        pattern: pattern.clone(),
                        source,
                    })?;
                }
            }
        }
        Ok(())
    }

    /// Decides what to do with a call to `tool` with `input`.
    ///
    /// A rule with an invalid pattern counts as `deny` for its tool, so a
    /// mistake in a profile can make tack stricter but never more permissive.
    pub fn decide(&self, tool: &str, input: &Value, workspace: &Workspace) -> Action {
        self.rules
            .iter()
            .filter(|rule| rule.tool == tool)
            .filter_map(|rule| match rule_matches(rule, input, workspace) {
                Ok(true) => Some(rule.action),
                Ok(false) => None,
                Err(_) => Some(Action::Deny),
            })
            .max()
            .unwrap_or(self.default)
    }
}

fn rule_matches(rule: &Rule, input: &Value, workspace: &Workspace) -> Result<bool, globset::Error> {
    if let Some(pattern) = &rule.command {
        let Some(command) = input.get("command").and_then(Value::as_str) else {
            return Ok(false);
        };
        if !compile(pattern, false)?.is_match(command) {
            return Ok(false);
        }
    }
    if let Some(pattern) = &rule.path {
        // A path that cannot be resolved is outside the workspace. No path
        // rule matches it, and the tool itself will refuse it.
        let Some(resolved) = input
            .get("path")
            .and_then(Value::as_str)
            .and_then(|path| workspace.resolve(path).ok())
        else {
            return Ok(false);
        };
        if !compile(pattern, true)?.is_match(workspace.display(&resolved)) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn compile(pattern: &str, is_path: bool) -> Result<globset::GlobMatcher, globset::Error> {
    Ok(GlobBuilder::new(pattern)
        .literal_separator(is_path)
        .build()?
        .compile_matcher())
}

/// The key under which "allow for this session" is remembered: the tool, and
/// for calls with a `command` input that exact command. Approving one shell
/// command for the session therefore does not approve other commands.
pub fn session_key(tool: &str, input: &Value) -> String {
    match input.get("command").and_then(Value::as_str) {
        Some(command) => format!("{tool}\n{command}"),
        None => tool.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn rule(tool: &str, action: Action, path: Option<&str>, command: Option<&str>) -> Rule {
        Rule {
            tool: tool.to_string(),
            action,
            path: path.map(String::from),
            command: command.map(String::from),
        }
    }

    #[test]
    fn strictest_matching_rule_wins_and_default_fills_in() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::new(dir.path()).unwrap();
        let permissions = Permissions {
            default: Action::Ask,
            rules: vec![
                rule("read", Action::Allow, None, None),
                rule("write", Action::Allow, Some("src/**"), None),
                rule("write", Action::Deny, Some("src/secret/*"), None),
                rule("shell", Action::Allow, None, Some("git status*")),
                rule("edit", Action::Allow, Some("[bad"), None),
            ],
        };
        let decide = |tool: &str, input: Value| permissions.decide(tool, &input, &workspace);

        assert_eq!(decide("read", json!({ "path": "anything" })), Action::Allow);
        // Path globs: `**` crosses folders; deny beats allow.
        assert_eq!(
            decide("write", json!({ "path": "src/a/b.rs" })),
            Action::Allow
        );
        assert_eq!(
            decide("write", json!({ "path": "./src/../src/b.rs" })),
            Action::Allow
        );
        assert_eq!(decide("write", json!({ "path": "docs/b.md" })), Action::Ask);
        assert_eq!(
            decide("write", json!({ "path": "src/secret/key" })),
            Action::Deny
        );
        // Command globs: a match and a near miss.
        assert_eq!(
            decide("shell", json!({ "command": "git status -s" })),
            Action::Allow
        );
        assert_eq!(
            decide("shell", json!({ "command": "git stash" })),
            Action::Ask
        );
        // No rule for the tool at all.
        assert_eq!(decide("glob", json!({ "pattern": "*" })), Action::Ask);
        // An invalid pattern denies rather than being skipped.
        assert_eq!(decide("edit", json!({ "path": "a" })), Action::Deny);
        assert!(permissions.validate().is_err());
    }
}
