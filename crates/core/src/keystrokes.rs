use unicode_segmentation::UnicodeSegmentation;

/// How to type a text with key events, which carry only a little text each.
#[derive(Clone, Debug, PartialEq)]
pub enum Keystroke {
    Text(String),
    /// A line break, typed as ⇧↩: a bare Return would send the message in a chat.
    LineBreak,
}

pub fn typing(text: &str) -> Vec<Keystroke> {
    const LIMIT: usize = 20;
    let mut result = vec![];
    let mut piece = String::new();
    let mut length = 0;
    for letter in text.graphemes(true) {
        let is_break = matches!(letter, "\n" | "\r\n" | "\r");
        let size = letter.encode_utf16().count();
        // Whole characters only: half an emoji is garbage.
        if !piece.is_empty() && (is_break || length + size > LIMIT) {
            result.push(Keystroke::Text(std::mem::take(&mut piece)));
            length = 0;
        }
        if is_break {
            result.push(Keystroke::LineBreak);
        } else {
            piece.push_str(letter);
            length += size;
        }
    }
    if !piece.is_empty() {
        result.push(Keystroke::Text(piece));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::{Keystroke::*, *};

    #[test]
    fn types_everything_in_small_pieces() {
        let text = "Привет, dünya 👩‍👩‍👧‍👦! ".repeat(6);
        let pieces: Vec<_> = typing(&text).into_iter().map(|k| if let Text(t) = k { t } else { "\n".into() }).collect();
        assert_eq!(pieces.concat(), text);
        assert!(pieces.iter().all(|p| p.encode_utf16().count() <= 20));
    }

    #[test]
    fn line_breaks_are_keys_of_their_own() {
        let text = |t: &str| Text(t.into());
        assert_eq!(typing("a\r\nb\n\nc"), [text("a"), LineBreak, text("b"), LineBreak, LineBreak, text("c")]);
        assert!(typing("").is_empty());
    }
}
