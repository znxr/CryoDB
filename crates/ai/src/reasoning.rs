const THINK_OPEN: &str = "<think>";
const THINK_CLOSE: &str = "</think>";

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Piece {
    Text(String),
    Reasoning(String),
}

pub fn split_reasoning(text: &str) -> (String, String) {
    let mut reasoning = String::new();
    let mut answer = String::new();
    let mut rest = text;
    while let Some(open) = rest.find(THINK_OPEN) {
        answer.push_str(&rest[..open]);
        rest = &rest[open + THINK_OPEN.len()..];
        match rest.find(THINK_CLOSE) {
            Some(close) => {
                reasoning.push_str(&rest[..close]);
                rest = &rest[close + THINK_CLOSE.len()..];
            }
            None => {
                reasoning.push_str(rest);
                return (reasoning, answer);
            }
        }
    }
    answer.push_str(rest);
    (reasoning, answer)
}

fn partial_tag_len(text: &str) -> usize {
    let max = THINK_CLOSE.len().min(text.len());
    (1..=max)
        .rev()
        .find(|len| {
            let start = text.len() - len;
            if !text.is_char_boundary(start) {
                return false;
            }
            let tail = &text[start..];
            THINK_OPEN.starts_with(tail) || THINK_CLOSE.starts_with(tail)
        })
        .unwrap_or(0)
}

#[derive(Default, Debug)]
pub struct ReasoningSplitter {
    inside: bool,
    pending: String,
}

impl ReasoningSplitter {
    pub fn push(&mut self, text: &str) -> Vec<Piece> {
        self.pending.push_str(text);
        let hold = partial_tag_len(&self.pending);
        let ready: String = self.pending.drain(..self.pending.len() - hold).collect();

        let mut pieces = Vec::new();
        let mut rest = ready.as_str();
        loop {
            let tag = if self.inside { THINK_CLOSE } else { THINK_OPEN };
            let Some(index) = rest.find(tag) else {
                break;
            };
            if index > 0 {
                pieces.push(self.piece(&rest[..index]));
            }
            self.inside = !self.inside;
            rest = &rest[index + tag.len()..];
        }
        if !rest.is_empty() {
            pieces.push(self.piece(rest));
        }
        pieces
    }

    pub fn flush(&mut self) -> Vec<Piece> {
        if self.pending.is_empty() {
            return Vec::new();
        }
        let rest = std::mem::take(&mut self.pending);
        vec![self.piece(&rest)]
    }

    fn piece(&self, text: &str) -> Piece {
        if self.inside {
            Piece::Reasoning(text.to_string())
        } else {
            Piece::Text(text.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_think_tags_are_split_out_of_the_answer() {
        assert_eq!(
            split_reasoning("<think>weighing</think>SELECT 1"),
            (String::from("weighing"), String::from("SELECT 1"))
        );
        assert_eq!(
            split_reasoning("<think>still going"),
            (String::from("still going"), String::new())
        );
        assert_eq!(
            split_reasoning("SELECT 1"),
            (String::new(), String::from("SELECT 1"))
        );
    }

    #[test]
    fn a_think_tag_split_across_chunks_is_still_routed_to_reasoning() {
        let mut splitter = ReasoningSplitter::default();
        assert_eq!(
            splitter.push("SELECT <thi"),
            vec![Piece::Text(String::from("SELECT "))]
        );
        assert_eq!(
            splitter.push("nk>weighing</think>1"),
            vec![
                Piece::Reasoning(String::from("weighing")),
                Piece::Text(String::from("1"))
            ]
        );
        assert!(splitter.flush().is_empty());
    }

    #[test]
    fn a_held_partial_tag_that_never_completes_is_flushed_as_text() {
        let mut splitter = ReasoningSplitter::default();
        assert_eq!(splitter.push("a <"), vec![Piece::Text(String::from("a "))]);
        assert_eq!(splitter.flush(), vec![Piece::Text(String::from("<"))]);
    }

    #[test]
    fn multibyte_text_near_the_tail_does_not_panic() {
        let mut splitter = ReasoningSplitter::default();
        assert_eq!(splitter.push("añ"), vec![Piece::Text(String::from("añ"))]);
        assert_eq!(
            splitter.push("日本"),
            vec![Piece::Text(String::from("日本"))]
        );
    }
}
