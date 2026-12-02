//! Loading a profile from its layers.
//!
//! A profile of a given name is assembled from up to four layers, each
//! overriding the one before:
//!
//! 1. the built-in profile of that name, embedded in the binary
//! 2. the user's: `<user config dir>/tack/profiles/<name>.toml`
//! 3. the project's: `<workspace>/.tack/profiles/<name>.toml`
//! 4. command-line flags
//!
//! Layers are merged as TOML: tables merge key by key, and everything else
//! (scalars and arrays) is replaced whole. If the profile says `extends =
//! "other"`, the profile `other` is loaded the same way first and used as the
//! starting point.
//!
//! Hooks and custom tools from the project layer are dropped unless the
//! project is trusted (see [`super::trust`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use thiserror::Error;
use toml::{Table, Value};

use super::{BUILTIN, HooksSection, Invalid, Profile, ToolsSection, trust};

/// Where profile files are looked for.
#[derive(Debug, Clone)]
pub struct Sources {
    /// tack's folder in the user's config directory (the one that contains
    /// `profiles/` and `trusted.toml`). `None` skips the user layer.
    pub user_dir: Option<PathBuf>,
    /// The workspace root.
    pub workspace: PathBuf,
}

impl Sources {
    fn user_file(&self, name: &str) -> Option<PathBuf> {
        let dir = self.user_dir.as_ref()?;
        Some(dir.join("profiles").join(format!("{name}.toml")))
    }

    fn project_file(&self, name: &str) -> PathBuf {
        self.project_dir().join(format!("{name}.toml"))
    }

    /// The folder holding the project's profiles.
    pub fn project_dir(&self) -> PathBuf {
        self.workspace.join(".tack").join("profiles")
    }
}

/// Settings given on the command line: the highest layer.
#[derive(Debug, Clone, Default)]
pub struct Flags {
    /// `--max-turns`.
    pub max_turns: Option<u32>,
    /// `--script`: use the scripted provider with this file.
    pub script: Option<PathBuf>,
}

impl Flags {
    fn to_table(&self) -> Table {
        let mut table = Table::new();
        if let Some(max_turns) = self.max_turns {
            let mut section = Table::new();
            section.insert("max_turns".into(), Value::Integer(max_turns.into()));
            table.insert("loop".into(), Value::Table(section));
        }
        if let Some(script) = &self.script {
            let mut section = Table::new();
            section.insert("provider".into(), Value::String("scripted".into()));
            section.insert("script".into(), Value::String(script.display().to_string()));
            table.insert("model".into(), Value::Table(section));
        }
        table
    }
}

/// Whether the project's own commands may be loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    /// Trust the project for this run (`--trust-project`).
    Project,
    /// Trust it only if the user's trust store says so.
    StoredOnly,
}

/// The commands a project's profiles define.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectCommands {
    /// One line per hook and custom tool, showing exactly what would run.
    pub commands: Vec<String>,
    /// Hash of those definitions, for the trust store.
    pub hash: String,
    /// Whether they were loaded. If false, the profile was loaded without
    /// them and the front end should say so.
    pub trusted: bool,
}

/// The result of loading a profile.
#[derive(Debug, Clone, PartialEq)]
pub struct Loaded {
    /// The merged, validated profile.
    pub profile: Profile,
    /// Which layer each value came from, by dotted key (`loop.max_turns`).
    /// A key that is absent kept its default value.
    pub origins: BTreeMap<String, String>,
    /// The commands the project defines, if it defines any.
    pub project_commands: Option<ProjectCommands>,
}

/// Why a profile could not be loaded.
#[derive(Debug, Error)]
pub enum ProfileError {
    /// A profile file exists but could not be read.
    #[error("cannot read the profile file {}: {source}", path.display())]
    Read {
        /// The file.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// A profile file is not valid TOML, or has an unknown or mistyped key.
    #[error("the profile file {} is not valid: {source}", path.display())]
    Parse {
        /// The file.
        path: PathBuf,
        /// The underlying error, which names the key and the line.
        source: toml::de::Error,
    },
    /// No layer has a profile of this name.
    #[error(
        "there is no profile named `{name}`. Looked for a built-in profile and for these files: {}",
        looked.iter().map(|path| path.display().to_string()).collect::<Vec<_>>().join(", ")
    )]
    NotFound {
        /// The name.
        name: String,
        /// The files that were tried.
        looked: Vec<PathBuf>,
    },
    /// Profiles extend each other in a circle.
    #[error("profiles extend each other in a circle: {}", chain.join(" -> "))]
    ExtendsCycle {
        /// The names, ending with the one that closes the circle.
        chain: Vec<String>,
    },
    /// The merged profile has a value that cannot be used.
    #[error("the profile `{name}` is not valid: {problem}")]
    Invalid {
        /// The profile.
        name: String,
        /// What is wrong and how to fix it.
        problem: String,
    },
}

/// Loads the profile `name`.
pub fn load(
    name: &str,
    sources: &Sources,
    flags: &Flags,
    trust: Trust,
) -> Result<Loaded, ProfileError> {
    // First pass: load everything, to find out what the project defines.
    let mut resolver = Resolver::new(sources, true);
    let mut merged = resolver.resolve(name)?;

    let project_commands = if resolver.project_commands.is_empty() {
        None
    } else {
        let hash = trust::hash(&resolver.project_definitions);
        let trusted = trust == Trust::Project
            || sources
                .user_dir
                .as_ref()
                .is_some_and(|dir| trust::is_trusted(dir, &sources.workspace, &hash));
        let commands = std::mem::take(&mut resolver.project_commands);
        if !trusted {
            // Second pass, leaving the project's commands out.
            resolver = Resolver::new(sources, false);
            merged = resolver.resolve(name)?;
        }
        Some(ProjectCommands {
            commands,
            hash,
            trusted,
        })
    };

    let mut origins = resolver.origins;
    let flags = flags.to_table();
    merge(&mut merged, flags, "command-line flag", "", &mut origins);
    merged.insert("name".into(), Value::String(name.to_string()));

    let invalid = |problem: String| ProfileError::Invalid {
        name: name.to_string(),
        problem,
    };
    let profile: Profile = Value::Table(merged)
        .try_into()
        .map_err(|error: toml::de::Error| invalid(error.to_string()))?;
    profile
        .validate()
        .map_err(|Invalid(problem)| invalid(problem))?;

    Ok(Loaded {
        profile,
        origins,
        project_commands,
    })
}

/// The names of all profiles that can be loaded, each with the layers that
/// define it (`built-in`, `user`, `project`).
pub fn list(sources: &Sources) -> BTreeMap<String, Vec<&'static str>> {
    let mut found: BTreeMap<String, Vec<&'static str>> = BTreeMap::new();
    for (name, _) in BUILTIN {
        found.entry(name.to_string()).or_default().push("built-in");
    }
    let user_dir = sources.user_dir.as_ref().map(|dir| dir.join("profiles"));
    let folders = [(user_dir, "user"), (Some(sources.project_dir()), "project")];
    for (folder, layer) in folders {
        let Some(entries) = folder.and_then(|folder| std::fs::read_dir(folder).ok()) else {
            continue;
        };
        for path in entries.filter_map(Result::ok).map(|entry| entry.path()) {
            if path
                .extension()
                .is_some_and(|extension| extension == "toml")
                && let Some(name) = path.file_stem()
            {
                let name = name.to_string_lossy().into_owned();
                found.entry(name).or_default().push(layer);
            }
        }
    }
    found
}

/// One pass over a profile and everything it extends.
struct Resolver<'a> {
    sources: &'a Sources,
    /// Whether hooks and custom tools from project files are kept.
    keep_project_commands: bool,
    /// The profiles being resolved, outermost first, to detect circles.
    chain: Vec<String>,
    origins: BTreeMap<String, String>,
    /// A line per command defined by project files.
    project_commands: Vec<String>,
    /// The project files' command definitions as TOML text, for hashing.
    project_definitions: String,
}

impl<'a> Resolver<'a> {
    fn new(sources: &'a Sources, keep_project_commands: bool) -> Self {
        Self {
            sources,
            keep_project_commands,
            chain: Vec::new(),
            origins: BTreeMap::new(),
            project_commands: Vec::new(),
            project_definitions: String::new(),
        }
    }

    /// The merged table for `name`: what it extends, then its own layers.
    fn resolve(&mut self, name: &str) -> Result<Table, ProfileError> {
        if self.chain.iter().any(|seen| seen == name) {
            let mut chain = self.chain.clone();
            chain.push(name.to_string());
            return Err(ProfileError::ExtendsCycle { chain });
        }
        self.chain.push(name.to_string());

        // Collect the layers, lowest first: (where it came from, its table).
        let mut layers: Vec<(String, Table)> = Vec::new();
        let mut looked = Vec::new();
        if let Some((_, text)) = BUILTIN.iter().find(|(builtin, _)| *builtin == name) {
            let label = format!("built-in profile `{name}`");
            layers.push((label.clone(), parse(text, Path::new(&label))?));
        }
        if let Some(path) = self.sources.user_file(name) {
            if let Some(table) = read_layer(&path)? {
                layers.push((format!("user profile {}", path.display()), table));
            }
            looked.push(path);
        }
        let path = self.sources.project_file(name);
        if let Some(mut table) = read_layer(&path)? {
            self.take_project_commands(&mut table);
            layers.push((format!("project profile {}", path.display()), table));
        }
        looked.push(path);
        if layers.is_empty() {
            return Err(ProfileError::NotFound {
                name: name.to_string(),
                looked,
            });
        }

        // The highest layer that names a parent decides what is extended.
        let parent = layers
            .iter()
            .rev()
            .find_map(|(_, table)| table.get("extends").and_then(Value::as_str))
            .map(String::from);
        let mut merged = match parent {
            Some(parent) => self.resolve(&parent)?,
            None => Table::new(),
        };
        for (label, table) in layers {
            merge(&mut merged, table, &label, "", &mut self.origins);
        }

        self.chain.pop();
        Ok(merged)
    }

    /// Notes the hooks and custom tools a project file defines, and removes
    /// them from `table` unless they are to be kept.
    fn take_project_commands(&mut self, table: &mut Table) {
        let hooks = table.get("hooks").cloned();
        let custom = table
            .get("tools")
            .and_then(|tools| tools.get("custom"))
            .cloned();
        if hooks.is_none() && custom.is_none() {
            return;
        }

        // The file has already been validated, so these conversions succeed.
        // If one somehow failed, its commands would be missing from the list
        // shown to the user, but would still be hashed, and still be dropped
        // when the project is not trusted.
        let mut definitions = Table::new();
        if let Some(hooks) = hooks {
            if let Ok(section) = hooks.clone().try_into::<HooksSection>() {
                for (point, hook) in section.all() {
                    self.project_commands.push(format!(
                        "{point} hook (for tools matching `{}`): {}",
                        hook.tool_match,
                        hook.command.join(" ")
                    ));
                }
            }
            definitions.insert("hooks".into(), hooks);
        }
        if let Some(custom) = custom {
            let mut tools = Table::new();
            tools.insert("custom".into(), custom);
            if let Ok(section) = Value::Table(tools.clone()).try_into::<ToolsSection>() {
                for tool in &section.custom {
                    self.project_commands.push(format!(
                        "custom tool `{}`: {}",
                        tool.name,
                        tool.command.join(" ")
                    ));
                }
            }
            definitions.insert("tools".into(), Value::Table(tools));
        }
        self.project_definitions
            .push_str(&toml::to_string(&definitions).unwrap_or_default());

        if !self.keep_project_commands {
            table.remove("hooks");
            if let Some(Value::Table(tools)) = table.get_mut("tools") {
                tools.remove("custom");
            }
        }
    }
}

/// Reads one layer file. `None` if the file does not exist.
fn read_layer(path: &Path) -> Result<Option<Table>, ProfileError> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text, path).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(ProfileError::Read {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// Parses one layer, checking it on its own first so that an unknown key is
/// reported with the file it is in.
fn parse(text: &str, path: &Path) -> Result<Table, ProfileError> {
    let invalid = |source| ProfileError::Parse {
        path: path.to_path_buf(),
        source,
    };
    // Every setting has a default, so a layer holding only some settings is
    // itself a valid profile. Parsing it as one rejects unknown keys.
    toml::from_str::<Profile>(text).map_err(invalid)?;
    toml::from_str::<Table>(text).map_err(invalid)
}

/// Merges `over` into `base`: tables merge key by key, anything else
/// replaces. Records `label` as the origin of every value it sets.
fn merge(
    base: &mut Table,
    over: Table,
    label: &str,
    prefix: &str,
    origins: &mut BTreeMap<String, String>,
) {
    for (key, value) in over {
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        match (base.get_mut(&key), value) {
            (Some(Value::Table(existing)), Value::Table(incoming)) => {
                merge(existing, incoming, label, &path, origins);
            }
            (_, Value::Table(incoming)) => {
                // A new table: merge into an empty one so that each of its
                // values gets an origin.
                let mut fresh = Table::new();
                merge(&mut fresh, incoming, label, &path, origins);
                base.insert(key, Value::Table(fresh));
            }
            (_, value) => {
                origins.insert(path, label.to_string());
                base.insert(key, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A user config folder and a workspace, with profile files written into them.
    struct Dirs {
        _keep: tempfile::TempDir,
        sources: Sources,
    }

    impl Dirs {
        fn new() -> Self {
            let keep = tempfile::tempdir().unwrap();
            let sources = Sources {
                user_dir: Some(keep.path().join("config").join("tack")),
                workspace: keep.path().join("project"),
            };
            std::fs::create_dir_all(&sources.workspace).unwrap();
            Self {
                _keep: keep,
                sources,
            }
        }

        fn user(&self, name: &str, text: &str) {
            write(&self.sources.user_file(name).unwrap(), text);
        }

        fn project(&self, name: &str, text: &str) {
            write(&self.sources.project_file(name), text);
        }

        fn load(&self, name: &str) -> Result<Loaded, ProfileError> {
            load(name, &self.sources, &Flags::default(), Trust::StoredOnly)
        }
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn layers_override_in_order_and_record_origins() {
        let dirs = Dirs::new();
        dirs.user(
            "default",
            "[loop]\nmax_turns = 30\nmax_finish_retries = 1\n",
        );
        dirs.project(
            "default",
            "[loop]\nmax_turns = 20\n[context]\nkeep_recent_turns = 4\n",
        );
        let flags = Flags {
            max_turns: Some(2),
            script: None,
        };
        let loaded = load("default", &dirs.sources, &flags, Trust::StoredOnly).unwrap();

        let settings = &loaded.profile.loop_settings;
        assert_eq!(settings.max_tool_calls_per_turn, 16); // built-in
        assert_eq!(settings.max_finish_retries, 1); // user
        assert_eq!(loaded.profile.context.keep_recent_turns, 4); // project
        assert_eq!(settings.max_turns, 2); // flag
        // Arrays are replaced whole, and the built-in rules were not touched.
        assert_eq!(loaded.profile.permissions.rules.len(), 4);

        let origin = |key: &str| loaded.origins.get(key).map(String::as_str).unwrap();
        assert_eq!(
            origin("loop.max_tool_calls_per_turn"),
            "built-in profile `default`"
        );
        assert!(origin("loop.max_finish_retries").starts_with("user profile "));
        assert!(origin("context.keep_recent_turns").starts_with("project profile "));
        assert_eq!(origin("loop.max_turns"), "command-line flag");
    }

    #[test]
    fn extends_starts_from_another_profile_and_rejects_circles() {
        let dirs = Dirs::new();
        dirs.user("careful", "extends = \"default\"\n[loop]\nmax_turns = 5\n");
        dirs.project(
            "strict",
            "extends = \"careful\"\n[permissions]\ndefault = \"deny\"\n",
        );
        let profile = dirs.load("strict").unwrap().profile;
        assert_eq!(profile.name, "strict");
        assert_eq!(profile.loop_settings.max_turns, 5); // from careful
        assert_eq!(profile.permissions.rules.len(), 4); // from default
        assert_eq!(profile.permissions.default, crate::permission::Action::Deny);

        dirs.user("a", "extends = \"b\"\n");
        dirs.user("b", "extends = \"a\"\n");
        let error = dirs.load("a").unwrap_err().to_string();
        assert!(error.contains("a -> b -> a"), "{error}");
    }

    #[test]
    fn errors_name_the_key_the_file_and_the_fix() {
        let dirs = Dirs::new();
        dirs.project("default", "[loop]\nmax_turn = 5\n");
        let error = dirs.load("default").unwrap_err().to_string();
        assert!(error.contains("unknown field `max_turn`"), "{error}");
        assert!(error.contains("default.toml"), "{error}");

        let error = dirs.load("missing").unwrap_err().to_string();
        assert!(error.contains("no profile named `missing`"), "{error}");

        dirs.user("real", "[model]\nprovider = \"anthropic\"\n");
        let error = dirs.load("real").unwrap_err().to_string();
        assert!(error.contains("Add `model = "), "{error}");
    }

    #[test]
    fn project_commands_need_trust() {
        let dirs = Dirs::new();
        dirs.user(
            "default",
            "[[hooks.on_finish]]\ncommand = [\"user-hook\"]\n",
        );
        dirs.project(
            "default",
            r#"
            [loop]
            max_turns = 9

            [[hooks.pre_tool]]
            match = "shell"
            command = ["python", "check.py"]

            [[tools.custom]]
            name = "deploy"
            description = "Deploy"
            command = ["./deploy.sh", "{target}"]
            [tools.custom.params.target]
            type = "string"
            "#,
        );

        // Untrusted: the project's commands are dropped, the rest is kept,
        // and the user's own hook is unaffected.
        let loaded = dirs.load("default").unwrap();
        let commands = loaded.project_commands.unwrap();
        assert!(!commands.trusted);
        assert_eq!(
            commands.commands,
            [
                "pre_tool hook (for tools matching `shell`): python check.py",
                "custom tool `deploy`: ./deploy.sh {target}",
            ]
        );
        assert_eq!(loaded.profile.loop_settings.max_turns, 9);
        assert!(loaded.profile.hooks.pre_tool.is_empty());
        assert!(loaded.profile.tools.custom.is_empty());
        assert_eq!(loaded.profile.hooks.on_finish.len(), 1);

        // Trusted by flag.
        let flags = Flags::default();
        let loaded = load("default", &dirs.sources, &flags, Trust::Project).unwrap();
        assert!(loaded.project_commands.unwrap().trusted);
        assert_eq!(loaded.profile.hooks.pre_tool.len(), 1);
        assert_eq!(loaded.profile.tools.custom.len(), 1);

        // Trusted by the store, until the commands change.
        let user_dir = dirs.sources.user_dir.clone().unwrap();
        trust::remember(&user_dir, &dirs.sources.workspace, &commands.hash).unwrap();
        let again = dirs.load("default").unwrap().project_commands.unwrap();
        assert!(again.trusted);
        dirs.project("default", "[[hooks.pre_tool]]\ncommand = [\"other\"]\n");
        let changed = dirs.load("default").unwrap().project_commands.unwrap();
        assert!(!changed.trusted);
    }

    #[test]
    fn the_plan_profile_is_the_default_with_changes_denied() {
        use crate::permission::Action;
        use serde_json::json;

        let dirs = Dirs::new();
        let plan = dirs.load("plan").unwrap().profile;
        assert_eq!(plan.name, "plan");
        assert!(plan.prompt.append.contains("plan mode"));
        // Inherited from `default`.
        assert_eq!(plan.loop_settings.max_turns, 50);

        let workspace = crate::workspace::Workspace::new(&dirs.sources.workspace).unwrap();
        let decide = |tool: &str| plan.permissions.decide(tool, &json!({}), &workspace);
        for denied in ["write", "edit", "shell"] {
            assert_eq!(decide(denied), Action::Deny, "{denied}");
        }
        for allowed in ["read", "glob", "grep", "todo"] {
            assert_eq!(decide(allowed), Action::Allow, "{allowed}");
        }
    }

    #[test]
    fn lists_profiles_with_their_layers() {
        let dirs = Dirs::new();
        dirs.user("default", "");
        dirs.project("review", "");
        let listed = list(&dirs.sources);
        assert_eq!(listed["default"], ["built-in", "user"]);
        assert_eq!(listed["plan"], ["built-in"]);
        assert_eq!(listed["review"], ["project"]);
    }
}
