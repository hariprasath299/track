//! Slash commands: what the user can type instead of a message to the model.

/// The text shown by `/help`.
pub const HELP: &str = "\
Commands:
  /help              show this list
  /profile [name]    list the profiles, or switch to one
  /compact           summarise older turns now to free up context
  /undo              put back the files changed since your last message
  /sessions          list this folder's saved sessions
  /config            show the active profile
  /clear             clear the screen (the conversation is kept)
  /quit              leave tack
Keys:
  Enter              send                 Alt+Enter   new line
  Up / Down          earlier inputs       PgUp/PgDn   scroll
  Ctrl+T             task list            Ctrl+O      tool output
  Ctrl+C             cancel the current turn; press twice to quit";

/// A parsed slash command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlashCommand {
    /// `/help`
    Help,
    /// `/profile` lists the profiles; `/profile name` switches.
    Profile(Option<String>),
    /// `/compact`
    Compact,
    /// `/undo`
    Undo,
    /// `/sessions`
    Sessions,
    /// `/config`
    Config,
    /// `/clear`
    Clear,
    /// `/quit`
    Quit,
}

/// Parses a line that starts with `/`. The error is a message for the user.
pub fn parse(line: &str) -> Result<SlashCommand, String> {
    let mut words = line.split_whitespace();
    let name = words.next().unwrap_or_default();
    let argument = words.next().map(String::from);
    Ok(match name {
        "/help" => SlashCommand::Help,
        "/profile" => SlashCommand::Profile(argument),
        "/compact" => SlashCommand::Compact,
        "/undo" => SlashCommand::Undo,
        "/sessions" => SlashCommand::Sessions,
        "/config" => SlashCommand::Config,
        "/clear" => SlashCommand::Clear,
        "/quit" | "/exit" => SlashCommand::Quit,
        other => {
            return Err(format!(
                "There is no command `{other}`. Type /help for the list."
            ));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_command() {
        assert_eq!(parse("/help"), Ok(SlashCommand::Help));
        assert_eq!(parse("/profile"), Ok(SlashCommand::Profile(None)));
        assert_eq!(
            parse("/profile  plan "),
            Ok(SlashCommand::Profile(Some("plan".to_string())))
        );
        assert_eq!(parse("/compact"), Ok(SlashCommand::Compact));
        assert_eq!(parse("/undo"), Ok(SlashCommand::Undo));
        assert_eq!(parse("/sessions"), Ok(SlashCommand::Sessions));
        assert_eq!(parse("/config"), Ok(SlashCommand::Config));
        assert_eq!(parse("/clear"), Ok(SlashCommand::Clear));
        assert_eq!(parse("/quit"), Ok(SlashCommand::Quit));
        assert!(parse("/nope").unwrap_err().contains("no command `/nope`"));
    }
}
