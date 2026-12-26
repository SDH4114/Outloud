/// What the user typed as a name for a file, made fit for one on any system. `None` when nothing is left of it.
pub fn file_name(text: &str) -> Option<String> {
    let name: String = text
        .chars()
        .map(|c| match c {
            '/' | ':' | '\\' | '<' | '>' | '"' | '|' | '?' | '*' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    // A dot in front would hide the file; Windows refuses one at the end.
    let mut name = name.trim_start_matches(['.', ' ']).trim_end_matches(['.', ' ']).to_string();
    // Names end at 255 bytes, the extension included.
    while name.len() > 240 {
        name.pop();
    }
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_uppercase();
    let is_reserved = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit());
    if is_reserved {
        name.insert(0, '_');
    }
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    #[test]
    fn file_names() {
        let long = "я".repeat(300);
        for (input, expected) in [
            (" Идея для песни ", Some("Идея для песни")),
            ("a/b: c", Some("a-b- c")),
            ("..hidden", Some("hidden")),
            ("why?.", Some("why-")),
            ("nul", Some("_nul")),
            ("Console", Some("Console")),
            ("  ", None),
            ("...", None),
            (&long, Some(&long[..240])),
        ] {
            assert_eq!(super::file_name(input).as_deref(), expected);
        }
    }
}
