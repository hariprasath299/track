//! Keeping API keys out of everything tack writes down or shows.
//!
//! A profile names the environment variables that hold keys. tack reads a
//! key only to send it to the service it belongs to. This module is the
//! guard for everywhere else:
//!
//! - commands tack starts (the shell tool, custom tools, hooks) do not get
//!   those variables at all, so a model cannot ask a command to print one;
//! - any text that is about to be given to the model, saved in a session
//!   file, or shown as an error has the key's value replaced by
//!   `[redacted]`, in case it got in some other way, such as a `.env` file
//!   the model read or an error message that echoes the request.

/// What to keep secret: the values, and the names of the variables they
/// came from.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secrets {
    /// The names of the environment variables that hold keys.
    pub variables: Vec<String>,
    /// The key values themselves. Never printed, including by `Debug`.
    values: Vec<String>,
}

/// What a secret is replaced with.
const REDACTED: &str = "[redacted]";

/// Values shorter than this are not treated as secrets. A real key is far
/// longer, and replacing a short string everywhere would mangle ordinary
/// text.
const SHORTEST_SECRET: usize = 8;

impl Secrets {
    /// The secrets held by the environment variables called `variables`.
    /// Empty names and variables that are not set are skipped.
    pub fn from_environment(variables: impl IntoIterator<Item = String>) -> Self {
        let mut secrets = Self::default();
        for variable in variables.into_iter().filter(|name| !name.is_empty()) {
            if let Ok(value) = std::env::var(&variable) {
                secrets.add_value(value);
            }
            secrets.variables.push(variable);
        }
        secrets
    }

    /// Adds a value to keep secret.
    pub fn add_value(&mut self, value: String) {
        if value.len() >= SHORTEST_SECRET && !self.values.contains(&value) {
            self.values.push(value);
        }
    }

    /// `text` with every secret value replaced by `[redacted]`.
    pub fn redact(&self, text: &str) -> String {
        self.values.iter().fold(text.to_string(), |text, secret| {
            text.replace(secret, REDACTED)
        })
    }
}

impl std::fmt::Debug for Secrets {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Secrets")
            .field("variables", &self.variables)
            .field("values", &format_args!("<{} hidden>", self.values.len()))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_values_and_never_prints_them() {
        let mut secrets = Secrets::default();
        secrets.add_value("sk-test-1234567890".to_string());
        secrets.add_value("short".to_string());

        assert_eq!(
            secrets.redact("key=sk-test-1234567890, again sk-test-1234567890."),
            "key=[redacted], again [redacted]."
        );
        // Too short to be a key: left alone.
        assert_eq!(secrets.redact("a short word"), "a short word");
        assert!(!format!("{secrets:?}").contains("sk-test"));
    }

    #[test]
    fn skips_unset_and_unnamed_variables() {
        let secrets = Secrets::from_environment([
            String::new(),
            "TACK_TEST_VARIABLE_THAT_IS_NOT_SET".to_string(),
        ]);
        assert_eq!(secrets.variables, ["TACK_TEST_VARIABLE_THAT_IS_NOT_SET"]);
        assert_eq!(secrets.redact("unchanged"), "unchanged");
    }
}
