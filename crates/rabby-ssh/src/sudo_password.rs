use regex::Regex;
use std::sync::OnceLock;

const SUDO_PROMPT_MARKER: &str = "[sudo";
const MAX_PROMPT_LENGTH: usize = 4096;

const PASTE_HINT_LABEL: &str = " Tabby ";
const PASTE_HINT_PROMPT: &str = "Press Enter to paste saved password";
const PASTE_HINT_LENGTH: usize = PASTE_HINT_LABEL.len() + 1 + PASTE_HINT_PROMPT.len();

fn sudo_prompt_patterns() -> &'static [Regex] {
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let patterns = [
            r"(?i)^\[sudo\] password for ([^:]+):\s*$",
            r"(?i)^\[sudo\] Passwort für ([^:]+):\s*$",
            r"(?i)^\[sudo\] Mot de passe de ([^:]+)\s+:\s*$",
            r"(?i)^\[sudo\] [Cc]ontraseña para ([^:]+):\s*$",
            r"(?i)^\[sudo\] [Ss]enha para ([^:]+):\s*$",
            r"(?i)^\[sudo\] [Pp]assword di ([^:]+):\s*$",
            r"(?i)^\[sudo\] ([^\s]+) 的密码[：:]\s*$",
            r"(?i)^\[sudo\] ([^\s]+) 的密碼[：:]\s*$",
            r"(?i)^\[sudo\] ([^\s]+) のパスワード[：:]\s*$",
            r"(?i)^\[sudo\] ([^\s]+) 암호[：:]\s*$",
            r"(?i)^\[sudo\] пароль для ([^:]+):\s*$",
            r"(?i)^\[sudo\] hasło użytkownika ([^:]+):\s*$",
            r"(?i)^\[sudo\] ([^\s]+) için parola:\s*$",
            r"(?i)^\[sudo\] [Hh]eslo pro ([^:]+):\s*$",
            r"(?i)^\[sudo\] lösenord för ([^:]+):\s*$",
            r"(?i)^\[sudo\] adgangskode for ([^:]+):\s*$",
            r"(?i)^\[sudo\] kata sandi untuk ([^:]+):\s*$",
            r"(?i)^\[sudo\] пароль до ([^:]+):\s*$",
            r"(?i)^\[sudo\] lozinka za ([^:]+):\s*$",
            r"(?i)^\[sudo: .*\]\s+\S.*[：:]\s*$",
        ];
        patterns
            .into_iter()
            .map(|pattern| Regex::new(pattern).expect("sudo prompt pattern must compile"))
            .collect()
    })
}

/// Removes terminal escape sequences (CSI, OSC, DCS and other ESC sequences)
/// so shell integration markers placed before a prompt do not hide it from the
/// anchored prompt patterns.
fn strip_ansi_escapes(text: &str) -> String {
    let mut cleaned = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.next() {
                Some(']') => {
                    while let Some(next) = chars.next() {
                        if next == '\x07' {
                            break;
                        }
                        if next == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some('[') => {
                    for next in chars.by_ref() {
                        if ('\x40'..='\x7e').contains(&next) {
                            break;
                        }
                    }
                }
                Some('P' | 'X' | '^' | '_') => {
                    while let Some(next) = chars.next() {
                        if next == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                Some('(' | ')' | '*' | '+' | '-' | '.' | '/') => {
                    chars.next();
                }
                Some(_) | None => {}
            }
        } else if ch != '\x07' {
            cleaned.push(ch);
        }
    }
    cleaned
}

/// Incremental UTF-8 decoder that keeps an incomplete trailing sequence for
/// the next chunk, mirroring Node's `StringDecoder`.
#[derive(Debug, Default)]
struct Utf8Buffer {
    pending: Vec<u8>,
}

impl Utf8Buffer {
    fn decode(&mut self, data: &[u8]) -> String {
        self.pending.extend_from_slice(data);
        let mut text = String::new();
        let mut rest: &[u8] = &self.pending;
        loop {
            match std::str::from_utf8(rest) {
                Ok(valid) => {
                    text.push_str(valid);
                    rest = &[];
                    break;
                }
                Err(error) => {
                    let valid_up_to = error.valid_up_to();
                    if valid_up_to > 0 {
                        if let Ok(valid) = std::str::from_utf8(&rest[..valid_up_to]) {
                            text.push_str(valid);
                        }
                    }
                    match error.error_len() {
                        Some(invalid_len) => {
                            text.push('\u{FFFD}');
                            rest = &rest[valid_up_to + invalid_len..];
                        }
                        None => {
                            rest = &rest[valid_up_to..];
                            break;
                        }
                    }
                }
            }
        }
        self.pending = rest.to_vec();
        text
    }

    fn reset(&mut self) {
        self.pending.clear();
    }
}

/// Matches a sudo password prompt at the end of the current output line.
///
/// Returns the prompted username, or an empty string for prompts that do not
/// include one (such as sudo-rs).
#[derive(Debug, Default)]
pub struct SudoPromptMatcher {
    decoder: Utf8Buffer,
    text: String,
    overlong_line: bool,
    last_matched_pattern_index: usize,
}

impl SudoPromptMatcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, data: &[u8]) -> Option<String> {
        let text = self.decoder.decode(data);
        let tail = match text.rfind(&['\n', '\r'][..]) {
            Some(index) => {
                self.text.clear();
                self.overlong_line = false;
                &text[index + 1..]
            }
            None => text.as_str(),
        };
        if self.overlong_line
            || self.text.chars().count() + tail.chars().count() > MAX_PROMPT_LENGTH
        {
            self.text.clear();
            self.overlong_line = true;
            return None;
        }
        self.text.push_str(tail);
        if !self.text.to_lowercase().contains(SUDO_PROMPT_MARKER) {
            return None;
        }
        let cleaned = strip_ansi_escapes(&self.text);
        let patterns = sudo_prompt_patterns();
        for offset in 0..patterns.len() {
            let index = (self.last_matched_pattern_index + offset) % patterns.len();
            let username = patterns[index].captures(&cleaned).map(|captures| {
                captures
                    .get(1)
                    .map(|matched| matched.as_str().to_string())
                    .unwrap_or_default()
            });
            if let Some(username) = username {
                self.last_matched_pattern_index = index;
                self.text.clear();
                return Some(username);
            }
        }
        None
    }

    pub fn reset(&mut self) {
        self.decoder.reset();
        self.text.clear();
        self.overlong_line = false;
    }
}

/// ANSI sequence showing the "press Enter to paste" offer after a sudo prompt.
pub fn paste_hint() -> Vec<u8> {
    format!("\x1b[30;100m{PASTE_HINT_LABEL}\x1b[0m \x1b[90m{PASTE_HINT_PROMPT}\x1b[0m").into_bytes()
}

/// Erases the paste hint already drawn on the terminal.
pub fn clear_paste_hint() -> Vec<u8> {
    let mut bytes = vec![0x08; PASTE_HINT_LENGTH];
    bytes.extend(std::iter::repeat(b' ').take(PASTE_HINT_LENGTH));
    bytes.extend(std::iter::repeat(0x08).take(PASTE_HINT_LENGTH));
    bytes
}

/// Terminal-side effects of feeding session output into the middleware.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SessionOutput {
    /// Emit [`clear_paste_hint`] before forwarding the output.
    pub clear_hint: bool,
    /// Emit [`paste_hint`] after forwarding the output.
    pub show_hint: bool,
}

/// Session middleware that offers to paste the saved SSH password when the
/// remote prints a sudo password prompt, and sends it when Enter is pressed.
pub struct SudoPasswordMiddleware {
    user: String,
    password: Option<String>,
    pending_password: Option<String>,
    matcher: SudoPromptMatcher,
}

impl SudoPasswordMiddleware {
    pub fn new(user: impl Into<String>, password: Option<String>) -> Self {
        Self {
            user: user.into(),
            password: password.filter(|password| !password.is_empty()),
            pending_password: None,
            matcher: SudoPromptMatcher::new(),
        }
    }

    fn password_for(&self, username: &str) -> Option<String> {
        let password = self.password.as_deref()?;
        let username = username.trim();
        let prompted_user = if username.is_empty() {
            self.user.as_str()
        } else {
            username
        };
        (prompted_user == self.user).then(|| password.to_string())
    }

    /// Feed bytes received from the remote session.
    pub fn feed_from_session(&mut self, data: &[u8]) -> SessionOutput {
        let mut output = SessionOutput::default();
        if (data.contains(&b'\n') || data.contains(&b'\r'))
            && self.pending_password.take().is_some()
        {
            output.clear_hint = true;
        }
        if let Some(username) = self.matcher.push(data) {
            if let Some(password) = self.password_for(&username) {
                self.pending_password = Some(password);
                output.show_hint = true;
            }
        }
        output
    }

    /// Feed bytes typed by the user.
    ///
    /// Returns bytes to draw on the terminal (clearing a stale hint) and the
    /// bytes to send to the session. Pressing Enter while an offer is pending
    /// replaces the keystroke with the saved password followed by a newline.
    pub fn feed_from_terminal(&mut self, data: &[u8]) -> (Option<Vec<u8>>, Vec<u8>) {
        self.matcher.reset();
        if let Some(password) = self.pending_password.take() {
            let clear = clear_paste_hint();
            if data.len() == 1 && data[0] == b'\r' {
                let mut payload = password.into_bytes();
                payload.push(b'\n');
                return (Some(clear), payload);
            }
            return (Some(clear), data.to_vec());
        }
        (None, data.to_vec())
    }

    pub fn reset(&mut self) {
        self.matcher.reset();
        self.pending_password = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_every_byte_split_of_known_prompts() {
        for (prompt, expected) in [
            ("[sudo] password for test:", "test"),
            ("[sudo] Mot de passe de élève :", "élève"),
            ("[sudo] 用户 的密码：", "用户"),
            ("[sudo: authenticate] Password:", ""),
            ("[sudo: authenticate] 密码：", ""),
            ("[sudo: 验证] 密码：", ""),
            ("[sudo: mitogen-sudo-prompt:] 密码：", ""),
            ("[sudo: authenticate] Mot de passe\u{a0}:", ""),
        ] {
            let data = prompt.as_bytes();
            for split in 1..data.len() {
                let mut matcher = SudoPromptMatcher::new();
                assert_eq!(matcher.push(&data[..split]), None, "prompt {prompt}");
                assert_eq!(
                    matcher.push(&data[split..]),
                    Some(expected.to_string()),
                    "prompt {prompt} split at {split}"
                );
            }
        }
    }

    #[test]
    fn recognizes_one_byte_fragments_and_does_not_rematch_trailing_whitespace() {
        let mut matcher = SudoPromptMatcher::new();
        let mut matches = Vec::new();
        for byte in b"[sudo] password for test: " {
            if let Some(result) = matcher.push(&[*byte]) {
                matches.push(result);
            }
        }
        assert_eq!(matches, vec!["test".to_string()]);
        assert_eq!(matcher.push(b"   "), None);
    }

    #[test]
    fn resets_on_carriage_return_and_only_matches_current_line() {
        let mut matcher = SudoPromptMatcher::new();
        assert_eq!(
            matcher.push(b"[sudo] password for old: \nnormal output"),
            None
        );
        assert_eq!(
            matcher.push(b"\r[sudo] password for new: "),
            Some("new".to_string())
        );
    }

    #[test]
    fn bounds_long_lines_and_recovers_at_next_newline() {
        let mut matcher = SudoPromptMatcher::new();
        matcher.push(&vec![b'x'; 1024 * 1024]);
        assert_eq!(matcher.push(b"[sudo] password for test: "), None);
        assert_eq!(
            matcher.push(b"\n[sudo] password for test: "),
            Some("test".to_string())
        );
    }

    #[test]
    fn reset_prevents_partial_prompt_from_spanning_an_interaction() {
        let mut matcher = SudoPromptMatcher::new();
        matcher.push(b"[sudo] password for ");
        matcher.reset();
        assert_eq!(matcher.push(b"test: "), None);
    }

    #[test]
    fn hint_plain_length_matches_clear_width() {
        let hint = paste_hint();
        let stripped = strip_ansi(&hint);
        assert_eq!(stripped.chars().count(), PASTE_HINT_LENGTH);
        let clear = clear_paste_hint();
        assert_eq!(clear.len(), PASTE_HINT_LENGTH * 3);
        assert_eq!(
            &clear[..PASTE_HINT_LENGTH],
            vec![0x08; PASTE_HINT_LENGTH].as_slice()
        );
    }

    fn strip_ansi(bytes: &[u8]) -> String {
        let text = String::from_utf8_lossy(bytes);
        let mut out = String::new();
        let mut chars = text.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\x1b' {
                if chars.peek() == Some(&'[') {
                    chars.next();
                    for next in chars.by_ref() {
                        if next.is_ascii_alphabetic() {
                            break;
                        }
                    }
                }
            } else {
                out.push(ch);
            }
        }
        out
    }

    #[test]
    fn middleware_offers_hint_and_pastes_password_on_enter() {
        let mut middleware = SudoPasswordMiddleware::new("alice", Some("s3cret".to_string()));
        let output = middleware.feed_from_session(b"[sudo] password for alice: ");
        assert!(output.show_hint);
        assert!(!output.clear_hint);

        let (to_terminal, to_session) = middleware.feed_from_terminal(b"\r");
        assert_eq!(to_terminal, Some(clear_paste_hint()));
        assert_eq!(to_session, b"s3cret\n");
    }

    #[test]
    fn strips_terminal_escape_sequences_before_matching() {
        for prompt in [
            "\x1b]3008;start=abc;type=command;user=chenfeng;hostname=gitlab-server;cwd=/home/chenfeng\x1b\\[sudo: authenticate] Password: ",
            "\x1b]133;A\x07[sudo: authenticate] Password: ",
            "\x1b[32m[sudo] password for test:\x1b[0m ",
        ] {
            let mut matcher = SudoPromptMatcher::new();
            assert!(matcher.push(prompt.as_bytes()).is_some(), "prompt {prompt:?}");
        }
    }

    #[test]
    fn matches_sudo_prompt_split_inside_shell_integration_sequence() {
        let mut matcher = SudoPromptMatcher::new();
        assert_eq!(matcher.push(b"\x1b]3008;start=abc\x1b"), None);
        assert_eq!(
            matcher.push(b"\\[sudo: authenticate] Password: "),
            Some(String::new())
        );
    }

    #[test]
    fn recognizes_sudo_rs_prompt_with_nested_brackets() {
        let mut matcher = SudoPromptMatcher::new();
        assert_eq!(
            matcher.push(b"[sudo: [sudo via ansible, key=test] password:] Password: "),
            Some(String::new())
        );
    }

    #[test]
    fn middleware_pastes_password_for_anonymous_sudo_rs_prompt() {
        for prompt in [
            "[sudo: authenticate] Password: ",
            "[sudo: 验证] 密码：",
            "[sudo: custom-prompt] Password: ",
        ] {
            let mut middleware = SudoPasswordMiddleware::new("alice", Some("s3cret".to_string()));
            let output = middleware.feed_from_session(prompt.as_bytes());
            assert!(output.show_hint, "prompt {prompt}");
        }
    }

    #[test]
    fn middleware_ignores_other_users_prompts() {
        let mut middleware = SudoPasswordMiddleware::new("alice", Some("s3cret".to_string()));
        let output = middleware.feed_from_session(b"[sudo] password for bob: ");
        assert!(!output.show_hint);
        let (to_terminal, to_session) = middleware.feed_from_terminal(b"\r");
        assert!(to_terminal.is_none());
        assert_eq!(to_session, b"\r");
    }

    #[test]
    fn middleware_clears_hint_when_typing_other_input() {
        let mut middleware = SudoPasswordMiddleware::new("alice", Some("s3cret".to_string()));
        middleware.feed_from_session(b"[sudo] password for alice: ");
        let (to_terminal, to_session) = middleware.feed_from_terminal(b"x");
        assert_eq!(to_terminal, Some(clear_paste_hint()));
        assert_eq!(to_session, b"x");
        let (to_terminal, to_session) = middleware.feed_from_terminal(b"\r");
        assert!(to_terminal.is_none());
        assert_eq!(to_session, b"\r");
    }

    #[test]
    fn middleware_clears_hint_when_session_prints_newline() {
        let mut middleware = SudoPasswordMiddleware::new("alice", Some("s3cret".to_string()));
        middleware.feed_from_session(b"[sudo] password for alice: ");
        let output = middleware.feed_from_session(b"\r\nPassword incorrect");
        assert!(output.clear_hint);
        assert!(!output.show_hint);
    }
}
