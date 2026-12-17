//! Streaming splitter that separates the brief chat reply from the detailed
//! side-panel content.
//!
//! Protocol: the model writes its chat reply first, then (optionally) a marker
//! `<<<PANEL>>>` or `<<<PANEL title="…">>>`, then the full markdown for the panel.

pub const DEFAULT_MARKER: &str = "<<<PANEL";
const MARKER_END: &str = ">>>";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplitEvent {
    Chat(String),
    PanelOpen { title: Option<String> },
    Panel(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Chat,
    /// Marker start seen; waiting for `>>>`.
    InMarker,
    /// In panel; still skipping leading whitespace/newlines.
    PanelStart,
    Panel,
}

#[derive(Debug, Clone)]
pub struct ResponseSplitter {
    marker: String,
    state: State,
    buf: String,
    chat: String,
    panel: Option<(Option<String>, String)>,
}

impl Default for ResponseSplitter {
    fn default() -> Self {
        Self::new(DEFAULT_MARKER)
    }
}

impl ResponseSplitter {
    /// `marker` is the opening of the delimiter, e.g. `<<<PANEL`. It is closed by `>>>`.
    pub fn new(marker: impl Into<String>) -> Self {
        Self {
            marker: marker.into(),
            state: State::Chat,
            buf: String::new(),
            chat: String::new(),
            panel: None,
        }
    }

    pub fn push(&mut self, chunk: &str) -> Vec<SplitEvent> {
        let mut out = Vec::new();
        self.buf.push_str(chunk);
        loop {
            match self.state {
                State::Chat => {
                    if let Some(pos) = self.buf.find(&self.marker) {
                        let before: String = self.buf[..pos].to_string();
                        self.emit_chat(&before, &mut out);
                        self.buf.drain(..pos + self.marker.len());
                        self.state = State::InMarker;
                        continue;
                    }
                    // Hold back any suffix that might be the start of the marker.
                    let keep = longest_suffix_prefix(&self.buf, &self.marker);
                    let emit_len = self.buf.len() - keep;
                    if emit_len > 0 {
                        let text: String = self.buf.drain(..emit_len).collect();
                        self.emit_chat(&text, &mut out);
                    }
                    break;
                }
                State::InMarker => {
                    if let Some(end) = self.buf.find(MARKER_END) {
                        let attrs: String = self.buf[..end].to_string();
                        self.buf.drain(..end + MARKER_END.len());
                        let title = parse_title(&attrs);
                        self.panel = Some((title.clone(), String::new()));
                        out.push(SplitEvent::PanelOpen { title });
                        self.state = State::PanelStart;
                        continue;
                    }
                    // Guard against a runaway "marker" that never closes.
                    if self.buf.len() > 512 || self.buf.contains('\n') {
                        let text = format!("{}{}", self.marker, std::mem::take(&mut self.buf));
                        self.emit_chat(&text, &mut out);
                        self.state = State::Chat;
                    }
                    break;
                }
                State::PanelStart => {
                    let trimmed = self.buf.trim_start_matches([' ', '\t', '\r', '\n']);
                    if trimmed.is_empty() {
                        self.buf.clear();
                        break;
                    }
                    self.buf = trimmed.to_string();
                    self.state = State::Panel;
                    continue;
                }
                State::Panel => {
                    if !self.buf.is_empty() {
                        let text = std::mem::take(&mut self.buf);
                        if let Some((_, body)) = self.panel.as_mut() {
                            body.push_str(&text);
                        }
                        out.push(SplitEvent::Panel(text));
                    }
                    break;
                }
            }
        }
        out
    }

    /// Flush anything held back. Call once the message is complete.
    pub fn finish(&mut self) -> Vec<SplitEvent> {
        let mut out = Vec::new();
        let rest = std::mem::take(&mut self.buf);
        match self.state {
            State::Chat => self.emit_chat(&rest, &mut out),
            State::InMarker => {
                let text = format!("{}{}", self.marker, rest);
                self.emit_chat(&text, &mut out);
                self.state = State::Chat;
            }
            State::PanelStart | State::Panel => {
                if !rest.is_empty() {
                    if let Some((_, body)) = self.panel.as_mut() {
                        body.push_str(&rest);
                    }
                    out.push(SplitEvent::Panel(rest));
                }
            }
        }
        out
    }

    pub fn chat_text(&self) -> &str {
        &self.chat
    }

    pub fn panel(&self) -> Option<(Option<&str>, &str)> {
        self.panel.as_ref().map(|(t, b)| (t.as_deref(), b.as_str()))
    }

    fn emit_chat(&mut self, text: &str, out: &mut Vec<SplitEvent>) {
        if text.is_empty() {
            return;
        }
        self.chat.push_str(text);
        out.push(SplitEvent::Chat(text.to_string()));
    }
}

/// Length of the longest suffix of `s` that is a proper prefix of `marker`.
fn longest_suffix_prefix(s: &str, marker: &str) -> usize {
    let max = marker.len().saturating_sub(1).min(s.len());
    (1..=max)
        .rev()
        .find(|&n| s.is_char_boundary(s.len() - n) && marker.starts_with(&s[s.len() - n..]))
        .unwrap_or(0)
}

fn parse_title(attrs: &str) -> Option<String> {
    let idx = attrs.find("title=")?;
    let rest = attrs[idx + 6..].trim_start();
    let quote = rest.chars().next()?;
    if quote == '"' || quote == '\'' {
        let inner = &rest[1..];
        let end = inner.find(quote).unwrap_or(inner.len());
        let t = inner[..end].trim();
        (!t.is_empty()).then(|| t.to_string())
    } else {
        let t = rest.split_whitespace().next()?.trim();
        (!t.is_empty()).then(|| t.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Panel = Option<(Option<String>, String)>;

    fn run(chunks: &[&str]) -> (String, Panel, Vec<SplitEvent>) {
        let mut s = ResponseSplitter::default();
        let mut events = Vec::new();
        for c in chunks {
            events.extend(s.push(c));
        }
        events.extend(s.finish());
        let panel = s.panel().map(|(t, b)| (t.map(String::from), b.to_string()));
        (s.chat_text().to_string(), panel, events)
    }

    #[test]
    fn no_marker_is_all_chat() {
        let (chat, panel, _) = run(&["Hello ", "there <<", "< not a marker"]);
        assert_eq!(chat, "Hello there <<< not a marker");
        assert!(panel.is_none());
    }

    #[test]
    fn splits_on_marker() {
        let (chat, panel, events) = run(&["It's a race.\n\n<<<PANEL>>>\n# Details\ncode"]);
        assert_eq!(chat, "It's a race.\n\n");
        assert_eq!(panel, Some((None, "# Details\ncode".into())));
        assert!(events.contains(&SplitEvent::PanelOpen { title: None }));
    }

    #[test]
    fn marker_split_across_chunks_with_title() {
        let (chat, panel, _) =
            run(&["Short.", "\n<<", "<PAN", "EL title=\"Bug ", "analysis\">", ">>", "\n\n", "Body", " more"]);
        assert_eq!(chat, "Short.\n");
        assert_eq!(panel, Some((Some("Bug analysis".into()), "Body more".into())));
    }

    #[test]
    fn unterminated_marker_falls_back_to_chat() {
        let (chat, panel, _) = run(&["a <<<PANEL oops\nmore"]);
        assert_eq!(chat, "a <<<PANEL oops\nmore");
        assert!(panel.is_none());
    }

    #[test]
    fn handles_multibyte_text() {
        let (chat, panel, _) = run(&["héllo ✓ <", "<<PANEL>>>ünï"]);
        assert_eq!(chat, "héllo ✓ ");
        assert_eq!(panel.unwrap().1, "ünï");
    }
}
