//! Drawing: turns an [`AppState`] into what is on the screen.
//!
//! [`render`] reads the state and nothing else, so the same state always
//! draws the same screen. That is what the snapshot tests rely on.
//!
//! Meaning is never carried by colour alone. Every status is a word
//! (`[ok]`, `[FAILED]`, `[DENIED]`), every diff line starts with `-` or `+`,
//! and every choice in a dialog names its key. Colour only repeats what the
//! text already says.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Paragraph};
use serde_json::Value;
use tack_core::event::ToolStatus;
use tack_core::tools::todo::{TodoItem, TodoStatus};
use unicode_width::{UnicodeWidthChar as _, UnicodeWidthStr as _};

use crate::state::{AppState, Dialog, Item, Status, ToolCard};

/// Below this width the task panel is left out and the status bar shortened.
const NARROW: u16 = 70;
/// The width of the task panel.
const TASKS_WIDTH: u16 = 32;
/// The most lines the input box grows to.
const MAX_INPUT_LINES: usize = 5;
/// The most lines of a tool's output, or of a new file, shown at once.
const MAX_DETAIL_LINES: usize = 15;

/// How a line of the transcript is styled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    User,
    Assistant,
    Tool,
    Detail,
    Removed,
    Added,
    Error,
    Notice,
    Blank,
}

impl Kind {
    fn style(self) -> Style {
        match self {
            Self::User => Style::new().add_modifier(Modifier::BOLD),
            Self::Tool => Style::new().fg(Color::Cyan),
            Self::Detail => Style::new().add_modifier(Modifier::DIM),
            Self::Removed | Self::Error => Style::new().fg(Color::Red),
            Self::Added => Style::new().fg(Color::Green),
            Self::Notice => Style::new().fg(Color::Yellow),
            Self::Assistant | Self::Blank => Style::new(),
        }
    }
}

/// Draws the whole interface.
pub fn render(state: &AppState, frame: &mut Frame) {
    let area = frame.area();
    let input_lines = state
        .input
        .text
        .split('\n')
        .count()
        .clamp(1, MAX_INPUT_LINES);
    let [main, input, status] = Layout::vertical([
        Constraint::Min(1),
        Constraint::Length(input_lines as u16 + 2),
        Constraint::Length(1),
    ])
    .areas(area);

    if state.show_todos && area.width >= NARROW {
        let [transcript, tasks] =
            Layout::horizontal([Constraint::Min(1), Constraint::Length(TASKS_WIDTH)]).areas(main);
        render_transcript(state, frame, transcript);
        render_tasks(&state.todos, frame, tasks);
    } else {
        render_transcript(state, frame, main);
    }
    render_input(state, frame, input);
    render_status(state, frame, status);
    if let Some(dialog) = &state.dialog {
        render_dialog(dialog, frame, area);
    }
}

fn render_transcript(state: &AppState, frame: &mut Frame, area: Rect) {
    let width = usize::from(area.width).max(1);
    let height = usize::from(area.height);

    // Lay every item out as wrapped lines, then show the last screenful,
    // moved up by however far the user has scrolled.
    let mut lines: Vec<(String, Kind)> = Vec::new();
    for item in &state.items {
        for (text, kind) in item_lines(item, state.expand_tools) {
            lines.extend(wrap(&text, width).into_iter().map(|part| (part, kind)));
        }
        lines.push((String::new(), Kind::Blank));
    }
    if lines.is_empty() {
        let hint = "Type a message and press Enter. /help lists the commands.";
        lines.push((hint.to_string(), Kind::Notice));
    }
    let scroll = state.scroll.min(lines.len().saturating_sub(height));
    let end = lines.len() - scroll;
    let start = end.saturating_sub(height);

    let visible: Vec<Line> = lines[start..end]
        .iter()
        .map(|(text, kind)| Line::styled(text.clone(), kind.style()))
        .collect();
    frame.render_widget(Paragraph::new(visible), area);
}

/// The lines of one transcript item, before wrapping.
fn item_lines(item: &Item, expand_tools: bool) -> Vec<(String, Kind)> {
    match item {
        Item::User(text) => prefixed("You: ", text, Kind::User),
        Item::Assistant(text) => text
            .lines()
            .map(|line| (line.to_string(), Kind::Assistant))
            .collect(),
        Item::Notice(text) => prefixed("-- ", text, Kind::Notice),
        Item::Tool(card) => card_lines(card, expand_tools),
    }
}

/// `text` with `prefix` on its first line and matching indentation after.
fn prefixed(prefix: &str, text: &str, kind: Kind) -> Vec<(String, Kind)> {
    let indent = " ".repeat(prefix.len());
    text.lines()
        .enumerate()
        .map(|(index, line)| {
            let lead = if index == 0 { prefix } else { &indent };
            (format!("{lead}{line}"), kind)
        })
        .collect()
}

/// A tool card: one line saying what was called and how it ended, then, when
/// expanded, the diff (for `edit` and `write`) and the output. A failure
/// always shows its first lines, expanded or not, because the reason matters.
fn card_lines(card: &ToolCard, expanded: bool) -> Vec<(String, Kind)> {
    let status = match &card.result {
        None => "[running]",
        Some(result) => match (result.status, result.is_error) {
            (ToolStatus::Ran, false) => "[ok]",
            (ToolStatus::Ran, true) => "[FAILED]",
            (ToolStatus::Invalid, _) => "[INVALID CALL]",
            (ToolStatus::Denied, _) => "[DENIED]",
            (ToolStatus::Blocked, _) => "[BLOCKED BY HOOK]",
            (ToolStatus::Cancelled, _) => "[CANCELLED]",
        },
    };
    let header = format!(
        "Tool {} {} {status}",
        card.name,
        summary(&card.name, &card.input)
    );
    let mut lines = vec![(header, Kind::Tool)];

    if expanded && matches!(card.name.as_str(), "edit" | "write") {
        // The header already names the file, so the path line is skipped.
        for (text, kind) in call_details(&card.name, &card.input).into_iter().skip(1) {
            lines.push((format!("    {text}"), kind));
        }
    }
    if let Some(result) = &card.result {
        let kind = if result.is_error {
            Kind::Error
        } else {
            Kind::Detail
        };
        let shown = match (expanded, result.is_error) {
            (true, _) => MAX_DETAIL_LINES,
            (false, true) => 2,
            (false, false) => 0,
        };
        let total = result.content.lines().count();
        for line in result.content.lines().take(shown) {
            lines.push((format!("    {line}"), kind));
        }
        if shown > 0 && total > shown {
            let more = format!("    ... {} more lines", total - shown);
            lines.push((more, Kind::Detail));
        }
    }
    lines
}

/// The most telling part of a tool's input, for the card's one-line header.
fn summary(name: &str, input: &Value) -> String {
    let field = match name {
        "read" | "write" | "edit" => "path",
        "shell" => "command",
        "glob" | "grep" => "pattern",
        "web_fetch" => "url",
        "web_search" => "query",
        _ => "",
    };
    let text = match input.get(field).and_then(Value::as_str) {
        Some(text) => text.to_string(),
        None if input.as_object().is_some_and(serde_json::Map::is_empty) => String::new(),
        None => input.to_string(),
    };
    // One line, and not a long one.
    let one_line = text.replace('\n', " ");
    if one_line.chars().count() > 60 {
        let cut: String = one_line.chars().take(57).collect();
        format!("{cut}...")
    } else {
        one_line
    }
}

/// What a tool call would do, in full: the command for `shell`, a diff for
/// `edit` and `write`, and the input as JSON for anything else. The first
/// line of a diff is the file's path.
fn call_details(name: &str, input: &Value) -> Vec<(String, Kind)> {
    let text = |field: &str| input.get(field).and_then(Value::as_str).unwrap_or_default();
    let marked = |mark: &str, text: &str, kind: Kind| -> Vec<(String, Kind)> {
        let total = text.lines().count();
        let mut lines: Vec<(String, Kind)> = text
            .lines()
            .take(MAX_DETAIL_LINES)
            .map(|line| (format!("{mark} {line}"), kind))
            .collect();
        if total > MAX_DETAIL_LINES {
            let more = format!("{mark} ... {} more lines", total - MAX_DETAIL_LINES);
            lines.push((more, kind));
        }
        lines
    };
    match name {
        "shell" => vec![(format!("$ {}", text("command")), Kind::Assistant)],
        "edit" => {
            let mut lines = vec![(text("path").to_string(), Kind::Assistant)];
            lines.extend(marked("-", text("old_string"), Kind::Removed));
            lines.extend(marked("+", text("new_string"), Kind::Added));
            lines
        }
        "write" => {
            let mut lines = vec![(text("path").to_string(), Kind::Assistant)];
            lines.extend(marked("+", text("content"), Kind::Added));
            lines
        }
        _ => serde_json::to_string_pretty(input)
            .unwrap_or_default()
            .lines()
            .map(|line| (line.to_string(), Kind::Assistant))
            .collect(),
    }
}

fn render_tasks(todos: &[TodoItem], frame: &mut Frame, area: Rect) {
    let block = Block::bordered().title(" Tasks (Ctrl+T) ");
    let width = usize::from(area.width.saturating_sub(2)).max(1);
    let mut lines: Vec<Line> = Vec::new();
    if todos.is_empty() {
        lines.push(Line::from("No tasks yet."));
    }
    for todo in todos {
        // The same marks the `todo` tool shows the model.
        let (mark, style) = match todo.status {
            TodoStatus::Completed => ("[x]", Style::new().add_modifier(Modifier::DIM)),
            TodoStatus::InProgress => ("[~]", Style::new().add_modifier(Modifier::BOLD)),
            TodoStatus::Pending => ("[ ]", Style::new()),
        };
        // A long task wraps under its own text, not under its mark.
        let parts = wrap(&todo.content, width.saturating_sub(4).max(1));
        for (index, part) in parts.into_iter().enumerate() {
            let lead = if index == 0 { mark } else { "   " };
            lines.push(Line::styled(format!("{lead} {part}"), style));
        }
    }
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_input(state: &AppState, frame: &mut Frame, area: Rect) {
    let title = if state.running {
        " Working... Ctrl+C cancels "
    } else {
        " Message (Enter sends, /help lists commands) "
    };
    // Where the cursor is, as a row and a column of characters.
    let before_cursor = &state.input.text[..state.input.cursor];
    let cursor_row = before_cursor.matches('\n').count();
    let cursor_column = before_cursor
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .width();
    // With more lines than fit, show the ones around the cursor.
    let first_row = cursor_row.saturating_sub(MAX_INPUT_LINES - 1);

    let lines: Vec<Line> = state
        .input
        .text
        .split('\n')
        .skip(first_row)
        .take(MAX_INPUT_LINES)
        .map(|line| Line::from(line.to_string()))
        .collect();
    frame.render_widget(
        Paragraph::new(lines).block(Block::bordered().title(title)),
        area,
    );

    if state.dialog.is_none() {
        let inner_width = area.width.saturating_sub(2);
        let x = area.x + 1 + (cursor_column as u16).min(inner_width.saturating_sub(1));
        let y = area.y + 1 + (cursor_row - first_row) as u16;
        frame.set_cursor_position(Position::new(x, y));
    }
}

fn render_status(state: &AppState, frame: &mut Frame, area: Rect) {
    let text = status_text(&state.status, &state.todos, usize::from(area.width));
    let style = Style::new().add_modifier(Modifier::REVERSED);
    frame.render_widget(Paragraph::new(text).style(style), area);
}

/// The status bar: as many facts as fit, most important first.
fn status_text(status: &Status, todos: &[TodoItem], width: usize) -> String {
    let mut parts = vec![format!("profile {}", status.profile), status.model.clone()];
    // How full the context is, as a share of the size that triggers
    // compaction. Left out while that size is not known (it is zero).
    if let Some(percent) = (status.context_tokens * 100).checked_div(status.context_limit) {
        parts.push(format!("context {percent}%"));
    }
    parts.push(format!(
        "tokens {} in, {} out",
        status.input_tokens, status.output_tokens
    ));
    if !todos.is_empty() {
        let done = todos
            .iter()
            .filter(|todo| todo.status == TodoStatus::Completed)
            .count();
        parts.push(format!("tasks {done}/{}", todos.len()));
    }
    parts.push(status.workspace.clone());

    let mut text = String::new();
    for part in parts {
        let next = if text.is_empty() {
            format!(" {part}")
        } else {
            format!("{text} | {part}")
        };
        if next.width() > width && !text.is_empty() {
            break;
        }
        text = next;
    }
    text
}

fn render_dialog(dialog: &Dialog, frame: &mut Frame, area: Rect) {
    let (title, mut lines, choices) = match dialog {
        Dialog::Permission(request) => {
            let mut lines = vec![
                (
                    format!("The agent wants to use the tool `{}`:", request.tool),
                    Kind::Assistant,
                ),
                (String::new(), Kind::Blank),
            ];
            lines.extend(call_details(&request.tool, &request.input));
            (
                " Permission needed ",
                lines,
                "[a] allow once   [s] allow for this session   [d] deny",
            )
        }
        Dialog::Trust(commands) => {
            let mut lines = vec![
                (
                    "This project's profile defines the following. They would run commands on \
                     your machine, or change what the agent may do without asking:"
                        .to_string(),
                    Kind::Assistant,
                ),
                (String::new(), Kind::Blank),
            ];
            lines.extend(commands.iter().map(|command| (command.clone(), Kind::Tool)));
            (
                " Trust this project? ",
                lines,
                "[t] trust this project and put them into effect   [n] not now",
            )
        }
    };

    // A box in the middle of the screen, as tall as its content allows. On
    // a narrow screen it takes the full width, so nothing shows beside it.
    let width = if area.width < NARROW {
        area.width
    } else {
        area.width.saturating_sub(4).min(78)
    };
    let room = usize::from(area.height.saturating_sub(6)).max(1);
    if lines.len() > room {
        let hidden = lines.len() - (room - 1);
        lines.truncate(room - 1);
        lines.push((format!("... {hidden} more lines"), Kind::Detail));
    }
    lines.push((String::new(), Kind::Blank));
    lines.push((choices.to_string(), Kind::User));

    let inner_width = usize::from(width.saturating_sub(2)).max(1);
    let wrapped: Vec<Line> = lines
        .iter()
        .flat_map(|(text, kind)| {
            wrap(text, inner_width)
                .into_iter()
                .map(|part| Line::styled(part, kind.style()))
        })
        .collect();
    let height = (wrapped.len() as u16 + 2).min(area.height);
    let popup = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(wrapped).block(Block::bordered().title(title)),
        popup,
    );
}

/// Breaks `text` into lines at most `width` columns wide, at a space where
/// there is one. Continuation lines keep the indentation of the first, so an
/// indented block stays a block. Tabs become two spaces. An empty text is one
/// empty line.
///
/// Width is measured in terminal columns: most characters take one, and
/// Chinese, Japanese, and Korean characters and most emoji take two.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let text = text.replace('\t', "  ");
    let indent: String = text
        .chars()
        .take_while(|character| *character == ' ')
        .collect();
    // An indentation that leaves no room for text is given up.
    let indent = if indent.len() + 10 > width {
        ""
    } else {
        &indent
    };
    let room = width - indent.len();

    let mut lines = Vec::new();
    let mut rest: Vec<char> = text[indent.len()..].chars().collect();
    loop {
        // How many of the remaining characters fit on one line.
        let mut columns = 0;
        let fit = rest
            .iter()
            .take_while(|character| {
                columns += character.width().unwrap_or(0);
                columns <= room
            })
            .count();
        if fit == rest.len() {
            break;
        }
        // Break after the last space that fits, or mid-word if there is
        // none. Always take at least one character, so that a character
        // wider than the whole line cannot stop progress.
        let cut = rest[..=fit]
            .iter()
            .rposition(|character| *character == ' ')
            .filter(|position| *position > 0)
            .unwrap_or(fit.max(1));
        let line: String = rest[..cut].iter().collect();
        lines.push(format!("{indent}{line}"));
        let skip = usize::from(rest.get(cut) == Some(&' '));
        rest.drain(..cut + skip);
    }
    // What is left is the last line. (Nothing is left when a character too
    // wide for the line was the last one; an empty text is still one line.)
    if !rest.is_empty() || lines.is_empty() {
        let line: String = rest.into_iter().collect();
        lines.push(format!("{indent}{line}"));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_at_spaces_and_inside_long_words() {
        assert_eq!(wrap("", 5), [""]);
        assert_eq!(wrap("short", 10), ["short"]);
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("ab cdefgh", 4), ["ab", "cdef", "gh"]);
        // Indentation carries over, and tabs become spaces.
        assert_eq!(
            wrap("    one two three four", 16),
            ["    one two", "    three four"]
        );
        assert_eq!(wrap("1\tx", 10), ["1  x"]);
        // Wide characters take two columns each: four fit in eight columns.
        assert_eq!(
            wrap("\u{65e5}\u{672c}\u{8a9e}\u{3067}\u{66f8}\u{304f}", 8),
            ["\u{65e5}\u{672c}\u{8a9e}\u{3067}", "\u{66f8}\u{304f}"]
        );
        // A character wider than the line still gets a line.
        assert_eq!(wrap("\u{65e5}\u{672c}", 1), ["\u{65e5}", "\u{672c}"]);
    }

    #[test]
    fn the_status_bar_drops_what_does_not_fit() {
        let status = Status {
            profile: "default".to_string(),
            model: "scripted".to_string(),
            workspace: "project".to_string(),
            context_tokens: 250,
            context_limit: 1000,
            input_tokens: 10,
            output_tokens: 5,
        };
        assert_eq!(
            status_text(&status, &[], 200),
            " profile default | scripted | context 25% | tokens 10 in, 5 out | project"
        );
        assert_eq!(
            status_text(&status, &[], 45),
            " profile default | scripted | context 25%"
        );
        assert_eq!(status_text(&status, &[], 5), " profile default");
    }
}
