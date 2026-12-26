use crate::text;

/// The text shown while someone is still talking. A word shows once two guesses in a row agree on it, and
/// changes only when two in a row agree on something else: the first guess at a word is often wrong, and
/// text that keeps rewriting itself can't be read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveText {
    /// Text of finished stretches: it won't change.
    committed: String,
    current: Vec<String>,
    last: Vec<String>,
}

impl LiveText {
    /// Seconds of speech before the first guess. A shorter beginning is often taken for another language.
    pub const FIRST_GUESS: f64 = 1.0;

    pub fn full(&self) -> String {
        text::join([&self.committed, &self.current.concat()])
    }

    /// Words of the current stretch.
    pub fn words(&self) -> Vec<String> {
        self.current.concat().split_whitespace().map(String::from).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.committed.is_empty() && self.current.is_empty()
    }

    /// A new guess at the stretch being spoken.
    pub fn update(&mut self, guess: &str) {
        let new = text::pieces(guess);
        let agreed = common(&new, &self.last);
        let kept = common(&new, &self.current);
        // Either everything on screen still holds, or two guesses agree past the point where it doesn't.
        if kept == self.current.len() || agreed > kept {
            self.current = new[..agreed.max(kept)].to_vec();
        }
        self.last = new;
    }

    /// The stretch is over and `text` is its final text.
    pub fn commit(&mut self, text: &str) {
        self.committed = text::join([self.committed.as_str(), text.trim()]);
        self.current.clear();
        self.last.clear();
    }
}

/// How many words from the start are the same, whatever their case and punctuation.
fn common(a: &[String], b: &[String]) -> usize {
    a.iter().zip(b).take_while(|(a, b)| text::bare(a.trim()) == text::bare(b.trim())).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_show_once_two_guesses_agree() {
        let mut live = LiveText::default();
        live.update("Привет как");
        assert!(live.is_empty());
        live.update("Привет, как дела");
        assert_eq!(live.full(), "Привет, как");
        live.commit("Привет, как дела?");
        live.update("Hello");
        live.update("Hello there");
        assert_eq!(live.full(), "Привет, как дела? Hello");
    }

    #[test]
    fn scripts_without_spaces_grow_letter_by_letter() {
        let mut live = LiveText::default();
        live.update("今日は天");
        live.update("今日は天気が");
        assert_eq!(live.full(), "今日は天");
        live.commit("今日は天気がいい。");
        live.update("散歩 with Tom");
        live.update("散歩 with Tom");
        assert_eq!(live.full(), "今日は天気がいい。散歩 with Tom");
    }

    #[test]
    fn one_odd_guess_changes_nothing() {
        let mut live = LiveText::default();
        for (guess, shown) in [
            ("one two three four", ""),
            ("one two three four", "one two three four"),
            ("won too", "one two three four"),
            ("one two three four five", "one two three four"),
            ("one two free for", "one two three four"),
            ("one two free for all", "one two free for"),
        ] {
            live.update(guess);
            assert_eq!(live.full(), shown);
        }
    }
}
