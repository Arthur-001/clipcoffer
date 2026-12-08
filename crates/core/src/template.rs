use chrono::Local;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpandedTemplate {
    pub text: String,
    /// Number of Left-arrow keystrokes needed after pasting to place the caret at `{cursor}`.
    pub cursor_back_steps: usize,
}

/// Expands dynamic placeholders inside a text replacement snippet:
/// - `{date}` -> `YYYY-MM-DD`
/// - `{date:<strftime>}` -> custom formatted local date/time
/// - `{time}` -> `HH:MM:SS`
/// - `{datetime}` -> `YYYY-MM-DD HH:MM`
/// - `{uuid}` -> random UUID v4
/// - `{clipboard}` -> current clipboard plain text (if any)
/// - `{cursor}` -> removes the marker and records how many characters remain after it
pub fn expand_template(raw: &str, clipboard_text: Option<&str>) -> ExpandedTemplate {
    let now = Local::now();
    let mut out = String::with_capacity(raw.len() + 32);
    let mut cursor_char_pos: Option<usize> = None;

    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        if chars[i] == '{' {
            if let Some(end_rel) = chars[i + 1..].iter().position(|&c| c == '}') {
                let end = i + 1 + end_rel;
                let token: String = chars[i + 1..end].iter().collect();
                let handled = match token.as_str() {
                    "date" => {
                        out.push_str(&now.format("%Y-%m-%d").to_string());
                        true
                    }
                    "time" => {
                        out.push_str(&now.format("%H:%M:%S").to_string());
                        true
                    }
                    "datetime" => {
                        out.push_str(&now.format("%Y-%m-%d %H:%M").to_string());
                        true
                    }
                    "uuid" => {
                        out.push_str(&Uuid::new_v4().to_string());
                        true
                    }
                    "clipboard" => {
                        if let Some(clip) = clipboard_text {
                            out.push_str(clip);
                        }
                        true
                    }
                    "cursor" => {
                        cursor_char_pos = Some(out.chars().count());
                        true
                    }
                    other if other.starts_with("date:") => {
                        let fmt = &other["date:".len()..];
                        if !fmt.is_empty() {
                            out.push_str(&now.format(fmt).to_string());
                            true
                        } else {
                            false
                        }
                    }
                    _ => false,
                };

                if handled {
                    i = end + 1;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }

    let total_chars = out.chars().count();
    let cursor_back_steps = cursor_char_pos
        .map(|pos| total_chars.saturating_sub(pos))
        .unwrap_or(0);

    ExpandedTemplate {
        text: out,
        cursor_back_steps,
    }
}
