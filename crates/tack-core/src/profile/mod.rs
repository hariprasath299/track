//! Profiles: the settings that make up a harness.
//!
//! This module exists because tack's promise is that a user changes how the
//! agent behaves by editing TOML, not code. A [`Profile`] holds every such
//! setting. [`load`] builds one from layered files; this file defines what a
//! profile contains and what makes one valid.
//!
//! Every struct here rejects unknown keys, so a typo in a profile is an
//! error, never a setting that is silently ignored.

mod load;
pub mod trust;

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use globset::Glob;
use regex::Regex;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use self::load::{Flags, Loaded, ProfileError, ProjectCommands, Sources, Trust, list, load};
use crate::permission::Permissions;
use crate::tools::shell::ShellSettings;

/// The built-in profiles, embedded at compile time: (name, TOML text).
pub const BUILTIN: &[(&str, &str)] = &[
    ("default", include_str!("../../../../profiles/default.toml")),
    ("plan", include_str!("../../../../profiles/plan.toml")),
];

/// A complete set of harness settings.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    /// The profile's name. Always the name it was loaded under.
    pub name: String,
    /// One line saying what the profile is for.
    pub description: String,
    /// Another profile to start from. Resolved while loading.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extends: Option<String>,
    /// `[model]`: which model to call.
    pub model: ModelSection,
    /// `[prompt]`: what the system prompt says.
    pub prompt: PromptSection,
    /// `[loop]`: limits on the agent loop.
    #[serde(rename = "loop")]
    pub loop_settings: LoopSection,
    /// `[context]`: managing the context window.
    pub context: ContextSection,
    /// `[tools]`: which tools exist.
    pub tools: ToolsSection,
    /// `[permissions]`: which tool calls may run.
    pub permissions: Permissions,
    /// `[hooks]`: commands run at fixed points.
    pub hooks: HooksSection,
    /// `[web]`: the web tools.
    pub web: WebSection,
    /// The permission rules a project asked for, when the project is not
    /// trusted. They are applied on top of `permissions` and can only make a
    /// decision stricter, never looser (see [`trust`]). Set by the loader,
    /// never read from a file.
    #[serde(skip)]
    pub project_restrictions: Option<Permissions>,
}

/// Which kind of model provider to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderKind {
    /// The fake provider that replays a script.
    #[default]
    Scripted,
    /// Anthropic's Messages API.
    Anthropic,
    /// Any server speaking the OpenAI Chat Completions API.
    OpenaiCompatible,
}

impl ProviderKind {
    /// The name as written in a profile.
    pub fn name(self) -> &'static str {
        match self {
            Self::Scripted => "scripted",
            Self::Anthropic => "anthropic",
            Self::OpenaiCompatible => "openai-compatible",
        }
    }
}

/// The `[model]` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModelSection {
    /// Which provider to use.
    pub provider: ProviderKind,
    /// The model's identifier. Required for real providers.
    pub model: String,
    /// The provider's address, to override its default.
    pub base_url: String,
    /// Name of the environment variable holding the API key. The key itself
    /// never appears in a profile.
    pub api_key_env: String,
    /// Upper limit on tokens in one reply.
    pub max_output_tokens: u32,
    /// Scripted provider only: the TOML file of replies.
    pub script: String,
}

impl Default for ModelSection {
    fn default() -> Self {
        Self {
            provider: ProviderKind::Scripted,
            model: String::new(),
            base_url: String::new(),
            api_key_env: String::new(),
            max_output_tokens: 8192,
            script: String::new(),
        }
    }
}

/// The `[prompt]` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PromptSection {
    /// A file whose content replaces the built-in system prompt. A relative
    /// path is relative to the workspace.
    pub system_file: String,
    /// Text added after the system prompt.
    pub append: String,
    /// Whether to add `AGENTS.md` from the workspace root to the prompt.
    pub load_agents_md: bool,
}

impl Default for PromptSection {
    fn default() -> Self {
        Self {
            system_file: String::new(),
            append: String::new(),
            load_agents_md: true,
        }
    }
}

/// The `[loop]` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LoopSection {
    /// The most turns (model calls) one run may take.
    pub max_turns: u32,
    /// The most tool calls run from one model reply. Further calls in the
    /// same reply get an error result.
    pub max_tool_calls_per_turn: u32,
    /// How many times `on_finish` hooks may send the agent back in one run.
    pub max_finish_retries: u32,
}

impl Default for LoopSection {
    fn default() -> Self {
        Self {
            max_turns: 50,
            max_tool_calls_per_turn: 16,
            max_finish_retries: 3,
        }
    }
}

/// The `[context]` table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ContextSection {
    /// Size of the model's context window, in tokens.
    pub window_tokens: u64,
    /// Fraction of the window at which older turns are summarised.
    pub compact_at: f64,
    /// How many recent turns compaction leaves untouched.
    pub keep_recent_turns: u32,
    /// The size limit for one tool's output, in bytes.
    pub tool_output_max_bytes: usize,
}

impl Default for ContextSection {
    fn default() -> Self {
        Self {
            window_tokens: 200_000,
            compact_at: 0.80,
            keep_recent_turns: 6,
            tool_output_max_bytes: 30_000,
        }
    }
}

/// The `[tools]` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ToolsSection {
    /// Names of the built-in tools the model is given.
    pub enabled: Vec<String>,
    /// `[tools.shell]`: settings of the shell tool.
    pub shell: ShellSettings,
    /// `[[tools.custom]]`: tools defined by the profile.
    pub custom: Vec<CustomToolSpec>,
}

impl Default for ToolsSection {
    fn default() -> Self {
        Self {
            enabled: crate::tools::BUILTIN_NAMES.map(String::from).into(),
            shell: ShellSettings::default(),
            custom: Vec::new(),
        }
    }
}

/// One `[[tools.custom]]` entry: a tool that runs a command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomToolSpec {
    /// The name the model calls the tool by.
    pub name: String,
    /// What the tool does, written for the model.
    pub description: String,
    /// The program and its arguments. `{param}` is replaced by that
    /// parameter's value. The result is run directly, never through a shell.
    pub command: Vec<String>,
    /// The longest the command may run, in seconds.
    #[serde(default = "default_tool_timeout")]
    pub timeout_secs: u64,
    /// The tool's parameters, by name.
    #[serde(default)]
    pub params: BTreeMap<String, ParamSpec>,
}

fn default_tool_timeout() -> u64 {
    120
}

/// One parameter of a custom tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParamSpec {
    /// The JSON type of the value.
    #[serde(rename = "type")]
    pub kind: ParamKind,
    /// What the parameter means, written for the model.
    #[serde(default)]
    pub description: String,
    /// Whether the model must supply it.
    #[serde(default)]
    pub required: bool,
}

/// The type of a custom tool parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamKind {
    /// Text.
    String,
    /// A whole number.
    Integer,
    /// Any number.
    Number,
    /// True or false.
    Boolean,
}

impl ParamKind {
    /// The name of the type in a JSON schema.
    pub fn schema_name(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Integer => "integer",
            Self::Number => "number",
            Self::Boolean => "boolean",
        }
    }
}

/// The `[hooks]` table: commands run at four points. See [`crate::hooks`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HooksSection {
    /// Run once when a session starts.
    pub session_start: Vec<Hook>,
    /// Run before a tool. Can block it.
    pub pre_tool: Vec<Hook>,
    /// Run after a tool. Can add feedback to its result.
    pub post_tool: Vec<Hook>,
    /// Run when the model wants to stop. Can send it back to work.
    pub on_finish: Vec<Hook>,
}

impl HooksSection {
    /// Every hook with the name of its point, in file order.
    pub fn all(&self) -> impl Iterator<Item = (&'static str, &Hook)> {
        [
            ("session_start", &self.session_start),
            ("pre_tool", &self.pre_tool),
            ("post_tool", &self.post_tool),
            ("on_finish", &self.on_finish),
        ]
        .into_iter()
        .flat_map(|(point, hooks)| hooks.iter().map(move |hook| (point, hook)))
    }
}

/// One hook: a command and when it applies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hook {
    /// Glob on the tool name, for `pre_tool` and `post_tool`. Defaults to
    /// every tool.
    #[serde(rename = "match", default = "any_tool")]
    pub tool_match: String,
    /// The program and its arguments, run with the workspace as the working
    /// directory. Never passed through a shell.
    pub command: Vec<String>,
    /// The longest the hook may run, in seconds.
    #[serde(default = "default_hook_timeout")]
    pub timeout_secs: u64,
    /// `pre_tool` only: what to do when the hook crashes or times out.
    #[serde(default)]
    pub on_error: OnError,
}

fn any_tool() -> String {
    "*".to_string()
}

fn default_hook_timeout() -> u64 {
    30
}

/// What a failing `pre_tool` hook does to the tool call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnError {
    /// The tool does not run. The safe default: a broken guard blocks.
    #[default]
    Block,
    /// The tool runs, and a warning is shown.
    Continue,
}

/// The `[web]` table: settings of the web tools.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WebSection {
    /// Whether `web_fetch` may reach loopback, private, and link-local
    /// addresses.
    pub allow_private_addresses: bool,
    /// `[web.search]`: the search provider.
    pub search: WebSearchSection,
}

/// The `[web.search]` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WebSearchSection {
    /// `none` (no `web_search` tool), `fake` (made-up results), or `tavily`.
    pub provider: String,
    /// Name of the environment variable holding the search API key.
    pub api_key_env: String,
    /// The search service's address, to override its default.
    pub base_url: String,
}

impl Default for WebSearchSection {
    fn default() -> Self {
        Self {
            provider: "none".to_string(),
            api_key_env: String::new(),
            base_url: String::new(),
        }
    }
}

/// Something wrong with a profile's values. The message says what to change.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct Invalid(pub String);

impl Profile {
    /// Checks the values that the TOML structure alone cannot: patterns that
    /// must be valid, names that must exist, values that must be supplied.
    pub fn validate(&self) -> Result<(), Invalid> {
        let fail = |message: String| Err(Invalid(message));

        if self.model.provider != ProviderKind::Scripted {
            if self.model.model.is_empty() {
                return fail(
                    "`model.model` is required for a real provider. Add `model = \"<model \
                     id>\"` under `[model]`."
                        .into(),
                );
            }
            // A local server that speaks the OpenAI protocol may need no key.
            if self.model.api_key_env.is_empty() && self.model.provider == ProviderKind::Anthropic {
                return fail(
                    "`model.api_key_env` is required for the `anthropic` provider. Add \
                     `api_key_env = \"<NAME OF THE ENVIRONMENT VARIABLE HOLDING YOUR KEY>\"` \
                     under `[model]`."
                        .into(),
                );
            }
        }
        if !(self.context.compact_at > 0.0 && self.context.compact_at <= 1.0) {
            return fail(format!(
                "`context.compact_at` is {}, but it must be above 0 and at most 1.",
                self.context.compact_at
            ));
        }

        let search = &self.web.search;
        match search.provider.as_str() {
            "none" | "fake" => {}
            "tavily" if search.api_key_env.is_empty() => {
                return fail(
                    "`web.search.api_key_env` is required for the `tavily` search provider. Add \
                     `api_key_env = \"<NAME OF THE ENVIRONMENT VARIABLE HOLDING YOUR KEY>\"` \
                     under `[web.search]`."
                        .into(),
                );
            }
            "tavily" => {}
            other => {
                return fail(format!(
                    "`web.search.provider` is `{other}`, but it must be `none`, `fake`, or \
                     `tavily`."
                ));
            }
        }

        self.permissions
            .validate()
            .map_err(|error| Invalid(error.to_string()))?;
        if let Some(restrictions) = &self.project_restrictions {
            restrictions
                .validate()
                .map_err(|error| Invalid(error.to_string()))?;
        }

        for name in &self.tools.enabled {
            if !crate::tools::BUILTIN_NAMES.contains(&name.as_str()) {
                return fail(format!(
                    "`tools.enabled` lists `{name}`, which is not a built-in tool. The built-in \
                     tools are: {}.",
                    crate::tools::BUILTIN_NAMES.join(", ")
                ));
            }
        }

        let mut custom_names = HashSet::new();
        for tool in &self.tools.custom {
            let name = &tool.name;
            if name.is_empty() || crate::tools::BUILTIN_NAMES.contains(&name.as_str()) {
                return fail(format!(
                    "a custom tool is named `{name}`. Give it a name that is not empty and is \
                     not the name of a built-in tool."
                ));
            }
            if !custom_names.insert(name) {
                return fail(format!("two custom tools are named `{name}`."));
            }
            if tool.command.is_empty() {
                return fail(format!(
                    "the custom tool `{name}` has an empty `command`. Give the program and its \
                     arguments, for example `command = [\"cargo\", \"test\"]`."
                ));
            }
            for part in &tool.command {
                for placeholder in placeholders(part) {
                    if !tool.params.contains_key(placeholder) {
                        return fail(format!(
                            "the custom tool `{name}` uses `{{{placeholder}}}` in its command, \
                             but has no parameter of that name. Add `[tools.custom.params.\
                             {placeholder}]`."
                        ));
                    }
                }
            }
        }

        for (point, hook) in self.hooks.all() {
            if hook.command.is_empty() {
                return fail(format!(
                    "a `{point}` hook has an empty `command`. Give the program and its arguments."
                ));
            }
            if let Err(error) = Glob::new(&hook.tool_match) {
                return fail(format!(
                    "a `{point}` hook has an invalid `match` pattern `{}`: {error}",
                    hook.tool_match
                ));
            }
        }
        Ok(())
    }
}

/// Matches `{name}` where the name is a word.
pub(crate) static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| {
    // The pattern is a constant and valid, so building it cannot fail.
    Regex::new(r"\{([A-Za-z_][A-Za-z0-9_]*)\}").expect("the placeholder pattern is valid")
});

/// The parameter names written as `{name}` in one part of a command.
fn placeholders(part: &str) -> impl Iterator<Item = &str> {
    PLACEHOLDER
        .captures_iter(part)
        .filter_map(|found| found.get(1))
        .map(|name| name.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_default_file_spells_out_the_code_defaults() {
        let (_, text) = BUILTIN[0];
        let mut from_file: Profile = toml::from_str(text).unwrap();
        assert_eq!(from_file.name, "default");
        assert_eq!(from_file.permissions.rules.len(), 4);
        from_file.validate().unwrap();

        // Apart from its name, description and rules, the file must say
        // exactly what the code defaults to, so it can serve as a reference.
        from_file.name.clear();
        from_file.description.clear();
        from_file.permissions.rules.clear();
        assert_eq!(from_file, Profile::default());
    }

    #[test]
    fn validation_explains_what_to_fix() {
        let invalid = |edit: fn(&mut Profile)| {
            let mut profile = Profile::default();
            edit(&mut profile);
            profile.validate().unwrap_err().0
        };

        let message = invalid(|profile| profile.model.provider = ProviderKind::Anthropic);
        assert!(message.contains("Add `model = "), "{message}");

        let message = invalid(|profile| profile.tools.enabled.push("teleport".into()));
        assert!(
            message.contains("`teleport`, which is not a built-in tool"),
            "{message}"
        );

        let message = invalid(|profile| {
            profile.tools.custom.push(CustomToolSpec {
                name: "run_tests".into(),
                description: String::new(),
                command: vec!["cargo".into(), "test".into(), "{filter}".into()],
                timeout_secs: 60,
                params: BTreeMap::new(),
            });
        });
        assert!(message.contains("uses `{filter}`"), "{message}");

        let message = invalid(|profile| profile.context.compact_at = 1.5);
        assert!(message.contains("compact_at"), "{message}");
    }
}
