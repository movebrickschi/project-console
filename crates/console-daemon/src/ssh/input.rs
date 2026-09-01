//! Extracts complete commands from raw PTY keystrokes.

/// Reconstructs submitted lines from a stream of terminal input bytes.
///
/// Arrow keys, CSI sequences and other control characters are dropped so a
/// history of "what the operator meant to run" stays readable. Backspace,
/// Ctrl-C and Ctrl-U edit the in-progress buffer. A line is emitted when
/// Enter (`\r` / `\n`) arrives.
#[derive(Debug, Default)]
pub(crate) struct InputLineParser {
    buf: Vec<u8>,
    escape: Escape,
}

#[derive(Debug, Default)]
enum Escape {
    #[default]
    None,
    Esc,
    Csi,
}

impl InputLineParser {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn push(&mut self, data: &[u8]) -> Vec<String> {
        let mut lines = Vec::new();
        for &byte in data {
            if self.consume_escape(byte) {
                continue;
            }
            match byte {
                0x1b => self.escape = Escape::Esc,
                b'\r' | b'\n' => {
                    if let Some(line) = take_line(&mut self.buf) {
                        lines.push(line);
                    }
                }
                0x08 | 0x7f => {
                    self.buf.pop();
                }
                0x03 | 0x15 => self.buf.clear(),
                0x17 => trim_last_word(&mut self.buf),
                byte if byte >= 0x20 => self.buf.push(byte),
                _ => {}
            }
        }
        lines
    }
}

impl InputLineParser {
    fn consume_escape(&mut self, byte: u8) -> bool {
        match self.escape {
            Escape::None => false,
            Escape::Esc => {
                self.escape = if byte == b'[' || byte == b'O' {
                    Escape::Csi
                } else {
                    Escape::None
                };
                true
            }
            Escape::Csi => {
                if (0x40..=0x7e).contains(&byte) {
                    self.escape = Escape::None;
                }
                true
            }
        }
    }
}

fn take_line(buf: &mut Vec<u8>) -> Option<String> {
    if buf.is_empty() {
        return None;
    }
    let text = String::from_utf8_lossy(buf);
    let trimmed = text.trim();
    let line = if trimmed.is_empty() || trimmed.chars().count() > 8_192 {
        None
    } else {
        Some(trimmed.to_owned())
    };
    buf.clear();
    line
}

fn trim_last_word(buf: &mut Vec<u8>) {
    while buf.last().is_some_and(u8::is_ascii_whitespace) {
        buf.pop();
    }
    while buf.last().is_some_and(|byte| !byte.is_ascii_whitespace()) {
        buf.pop();
    }
}

/// Returns the target of a `cd` invocation, if this command is one.
pub(crate) fn path_from_cd(command: &str) -> Option<String> {
    let mut tokens = tokenize(command);
    if tokens.first().map(String::as_str) != Some("cd") {
        return None;
    }
    tokens.remove(0);
    while tokens
        .first()
        .is_some_and(|token| token == "-L" || token == "-P" || token == "--")
    {
        let flag = tokens.remove(0);
        if flag == "--" {
            break;
        }
    }
    if tokens.is_empty() {
        return Some("~".to_owned());
    }
    Some(tokens.remove(0))
}

fn tokenize(command: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut chars = command.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(ch) = chars.next() {
        match (quote, ch) {
            (None, ch) if ch.is_whitespace() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            (None, '\'' | '"') => quote = Some(ch),
            (Some(q), ch) if ch == q => quote = None,
            (Some('\''), ch) => current.push(ch),
            (_, '\\') => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
            }
            (_, ch) => current.push(ch),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

#[cfg(test)]
mod tests {
    use super::{InputLineParser, path_from_cd};

    #[test]
    fn emits_a_line_on_enter_and_applies_backspace() {
        let mut parser = InputLineParser::new();
        assert!(parser.push(b"ec").is_empty());
        assert!(parser.push(b"ho hi\x7fo\r").eq(&["echo ho".to_owned()]));
        assert!(parser.push(b"\n").is_empty());
    }

    #[test]
    fn drops_csi_arrow_keys() {
        let mut parser = InputLineParser::new();
        let lines = parser.push(b"ls \x1b[A\x1b[B.\r");
        assert_eq!(lines, vec!["ls .".to_owned()]);
    }

    #[test]
    fn ctrl_c_discards_the_buffer() {
        let mut parser = InputLineParser::new();
        assert!(parser.push(b"secret\x03yes\r").eq(&["yes".to_owned()]));
    }

    #[test]
    fn extracts_cd_targets() {
        assert_eq!(path_from_cd("cd /var/log"), Some("/var/log".to_owned()));
        assert_eq!(path_from_cd("cd"), Some("~".to_owned()));
        assert_eq!(path_from_cd("cd -P ~/src"), Some("~/src".to_owned()));
        assert_eq!(path_from_cd("ls /tmp"), None);
        assert_eq!(path_from_cd("cd -- /tmp"), Some("/tmp".to_owned()));
    }
}
