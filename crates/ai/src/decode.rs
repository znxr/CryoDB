use crate::error::AiError;

const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Default, Debug)]
pub(crate) struct LineBuffer {
    buffer: Vec<u8>,
}

impl LineBuffer {
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<Vec<String>, AiError> {
        self.buffer.extend_from_slice(bytes);
        let mut lines = Vec::new();
        let mut start = 0usize;
        while let Some(offset) = self.buffer[start..].iter().position(|byte| *byte == b'\n') {
            let end = start + offset;
            lines.push(decode_line(&self.buffer[start..end]));
            start = end + 1;
        }
        self.buffer.drain(..start);
        if self.buffer.len() > MAX_LINE_BYTES {
            self.buffer = Vec::new();
            return Err(AiError::Parse(String::from(
                "a streamed line exceeded 8 MB",
            )));
        }
        Ok(lines)
    }

    pub(crate) fn finish(&mut self) -> Option<String> {
        if self.buffer.is_empty() {
            return None;
        }
        let line = decode_line(&self.buffer);
        self.buffer = Vec::new();
        Some(line)
    }
}

fn decode_line(bytes: &[u8]) -> String {
    let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct SseEvent {
    pub(crate) event: Option<String>,
    pub(crate) data: String,
}

#[derive(Default, Debug)]
pub(crate) struct SseDecoder {
    lines: LineBuffer,
    event: Option<String>,
    data: String,
    has_data: bool,
}

impl SseDecoder {
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<Vec<SseEvent>, AiError> {
        let mut events = Vec::new();
        for line in self.lines.push(bytes)? {
            self.line(&line, &mut events);
        }
        Ok(events)
    }

    pub(crate) fn finish(&mut self) -> Vec<SseEvent> {
        let mut events = Vec::new();
        if let Some(line) = self.lines.finish() {
            self.line(&line, &mut events);
        }
        self.dispatch(&mut events);
        events
    }

    fn line(&mut self, line: &str, events: &mut Vec<SseEvent>) {
        if line.is_empty() {
            self.dispatch(events);
            return;
        }
        if line.starts_with(':') {
            return;
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "event" => {
                if self.has_data {
                    self.dispatch(events);
                }
                self.event = Some(value.to_string());
            }
            "data" => {
                if self.has_data && is_complete_json(&self.data) {
                    let event = self.event.clone();
                    self.dispatch(events);
                    self.event = event;
                }
                if self.has_data {
                    self.data.push('\n');
                }
                self.data.push_str(value);
                self.has_data = true;
            }
            _ => {}
        }
    }

    fn dispatch(&mut self, events: &mut Vec<SseEvent>) {
        if self.has_data {
            events.push(SseEvent {
                event: self.event.take(),
                data: std::mem::take(&mut self.data),
            });
        }
        self.event = None;
        self.has_data = false;
    }
}

fn is_complete_json(data: &str) -> bool {
    let trimmed = data.trim();
    (trimmed.starts_with('{') || trimmed.starts_with('['))
        && serde_json::from_str::<serde::de::IgnoredAny>(trimmed).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_held_until_complete_and_crlf_is_stripped() {
        let mut lines = LineBuffer::default();
        assert!(lines.push(b"{\"a\":").unwrap().is_empty());
        assert_eq!(
            lines.push(b"1}\r\n{\"b\"").unwrap(),
            vec![String::from("{\"a\":1}")]
        );
        assert_eq!(lines.finish(), Some(String::from("{\"b\"")));
    }

    #[test]
    fn multibyte_characters_split_across_chunks_survive() {
        let text = "{\"t\":\"é\"}\n".as_bytes();
        let split = text.iter().position(|byte| *byte == 0xC3).unwrap() + 1;
        let mut lines = LineBuffer::default();
        assert!(lines.push(&text[..split]).unwrap().is_empty());
        assert_eq!(
            lines.push(&text[split..]).unwrap(),
            vec![String::from("{\"t\":\"é\"}")]
        );
    }

    #[test]
    fn sse_events_carry_their_names_and_skip_comments() {
        let mut decoder = SseDecoder::default();
        let events = decoder
            .push(b": keepalive\nevent: ping\ndata: {\"type\":\"ping\"}\n\ndata: [DONE]\n\n")
            .unwrap();
        assert_eq!(
            events,
            vec![
                SseEvent {
                    event: Some(String::from("ping")),
                    data: String::from("{\"type\":\"ping\"}"),
                },
                SseEvent {
                    event: None,
                    data: String::from("[DONE]"),
                },
            ]
        );
    }

    #[test]
    fn back_to_back_data_lines_without_blank_separators_are_split() {
        let mut decoder = SseDecoder::default();
        let events = decoder.push(b"data: {\"a\":1}\ndata: {\"b\":2}\n").unwrap();
        assert_eq!(events.len(), 1);
        let rest = decoder.finish();
        assert_eq!(rest.len(), 1);
        assert_eq!(events[0].data, "{\"a\":1}");
        assert_eq!(rest[0].data, "{\"b\":2}");
    }

    #[test]
    fn multi_line_data_is_joined() {
        let mut decoder = SseDecoder::default();
        let events = decoder.push(b"data: {\"a\":\ndata: 1}\n\n").unwrap();
        assert_eq!(events[0].data, "{\"a\":\n1}");
    }
}
