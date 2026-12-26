use regex::RegexBuilder;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A phrase that types something longer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snippet {
    #[serde(default = "Uuid::new_v4")]
    pub id: Uuid,
    pub trigger: String,
    pub text: String,
}

impl Snippet {
    pub fn new(trigger: impl Into<String>, text: impl Into<String>) -> Self {
        Self { id: Uuid::new_v4(), trigger: trigger.into(), text: text.into() }
    }
}

/// Replaces every spoken trigger with its text, whatever its case and the punctuation around it.
pub fn expand(text: &str, snippets: &[Snippet]) -> String {
    // The longest trigger first, so "my work address" wins over "my work". One pass over the
    // text: a snippet's own text is never searched for triggers.
    let mut usable: Vec<_> = snippets.iter().filter(|s| !s.trigger.trim().is_empty()).collect();
    usable.sort_by_key(|s| std::cmp::Reverse(s.trigger.chars().count()));
    if usable.is_empty() {
        return text.to_string();
    }
    let pattern: Vec<_> = usable
        .iter()
        .map(|s| format!("({})", s.trigger.split_whitespace().map(regex::escape).collect::<Vec<_>>().join(r"[\s,]+")))
        .collect();
    let Ok(regex) = RegexBuilder::new(&pattern.join("|")).case_insensitive(true).build() else { return text.to_string() };

    let mut result = String::new();
    let mut from = 0;
    let mut search = 0;
    while let Some(found) = regex.captures_at(text, search) {
        let whole = found.get(0).expect("group 0 always matches");
        let is_part_of_word = text[..whole.start()].ends_with(char::is_alphanumeric) || text[whole.end()..].starts_with(char::is_alphanumeric);
        if is_part_of_word {
            // A shorter trigger may still fit here, ending where a word does.
            let rest = &text[whole.start()..];
            let shorter = usable.iter().zip(&pattern).find_map(|(s, p)| {
                let single = RegexBuilder::new(&format!("^{p}")).case_insensitive(true).build().ok()?;
                let end = single.find(rest)?.end();
                (!text[..whole.start()].ends_with(char::is_alphanumeric) && !rest[end..].starts_with(char::is_alphanumeric))
                    .then_some((s, end))
            });
            if let Some((snippet, end)) = shorter {
                result.push_str(&text[from..whole.start()]);
                result.push_str(&snippet.text);
                from = whole.start() + end;
                search = from;
            } else {
                search = whole.start() + rest.chars().next().map_or(1, char::len_utf8);
            }
            continue;
        }
        let Some(index) = (0..usable.len()).find(|i| found.get(i + 1).is_some()) else { break };
        result.push_str(&text[from..whole.start()]);
        result.push_str(&usable[index].text);
        from = whole.end();
        search = from;
        // The recogniser ends a lone trigger with a full stop the snippet didn't ask for.
        if whole.start() == 0 && &text[from..] == "." {
            return result;
        }
    }
    result + &text[from..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands() {
        let snippets = [
            Snippet::new("my address", "12 Main St"),
            Snippet::new("my address book", "contacts.vcf"),
            Snippet::new("моя почта", "me@example.com ($1)"),
            Snippet::new(" ", "never"),
        ];
        for (input, expected) in [
            ("Send it to my address, please", "Send it to 12 Main St, please"),
            ("My address.", "12 Main St"),
            ("open my address book now", "open contacts.vcf now"),
            ("Моя, почта и my address", "me@example.com ($1) и 12 Main St"),
            ("my addresses", "my addresses"),
            ("my address bookish", "12 Main St bookish"),
        ] {
            assert_eq!(expand(input, &snippets), expected);
        }
    }
}
