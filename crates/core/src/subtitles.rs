use crate::{Transcript, text};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Format {
    Text,
    Timestamped,
    Srt,
    Vtt,
}

impl Format {
    pub const ALL: [Format; 4] = [Format::Text, Format::Timestamped, Format::Srt, Format::Vtt];

    pub fn extension(self) -> &'static str {
        match self {
            Format::Text | Format::Timestamped => "txt",
            Format::Srt => "srt",
            Format::Vtt => "vtt",
        }
    }
}

pub fn render(transcript: &Transcript, format: Format) -> String {
    let segments = transcript.segments.iter();
    match format {
        Format::Text => paragraphs(transcript),
        Format::Timestamped => segments.map(|s| format!("[{}] {}\n", clock(s.start), s.text)).collect(),
        Format::Srt => segments
            .enumerate()
            .map(|(i, s)| format!("{}\n{} --> {}\n{}\n", i + 1, time(s.start, ','), time(s.end, ','), s.text))
            .collect::<Vec<_>>()
            .join("\n"),
        Format::Vtt => {
            let cues: Vec<_> = segments.map(|s| format!("{} --> {}\n{}\n", time(s.start, '.'), time(s.end, '.'), s.text)).collect();
            format!("WEBVTT\n\n{}", cues.join("\n"))
        }
    }
}

/// Running text, with a new paragraph after a long pause or, at the end of a sentence, a long stretch.
pub fn paragraphs(transcript: &Transcript) -> String {
    let mut result: Vec<Vec<&str>> = vec![];
    let mut length = 0;
    let mut previous_end = 0.0;
    for segment in &transcript.segments {
        let sentence_over = result.last().and_then(|p| p.last()).is_some_and(|t| t.ends_with(['.', '?', '!', '…', '。', '？', '！']));
        if result.is_empty() || segment.start - previous_end > 2.0 || sentence_over && length > 500 {
            result.push(vec![]);
            length = 0;
        }
        result.last_mut().expect("one was just added").push(&segment.text);
        length += segment.text.chars().count();
        previous_end = segment.end;
    }
    result.iter().map(text::join).collect::<Vec<_>>().join("\n\n")
}

/// `1:02:03`, or `2:03` within the first hour.
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn time(seconds: f64, separator: char) -> String {
    let ms = (seconds.max(0.0) * 1000.0).round() as u64;
    format!("{:02}:{:02}:{:02}{separator}{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Segment;

    fn transcript() -> Transcript {
        Transcript { segments: vec![Segment::new(0.0, 1.5, "Раз."), Segment::new(3661.25, 3662.0, "Два.")], language: None }
    }

    #[test]
    fn srt() {
        let expected = "1\n00:00:00,000 --> 00:00:01,500\nРаз.\n\n2\n01:01:01,250 --> 01:01:02,000\nДва.\n";
        assert_eq!(render(&transcript(), Format::Srt), expected);
    }

    #[test]
    fn other_formats() {
        assert!(render(&transcript(), Format::Vtt).starts_with("WEBVTT\n\n00:00:00.000 --> 00:00:01.500\n"));
        assert_eq!(render(&transcript(), Format::Text), "Раз.\n\nДва.");
        assert_eq!(render(&transcript(), Format::Timestamped), "[0:00] Раз.\n[1:01:01] Два.\n");
        let chinese = Transcript { segments: vec![Segment::new(0.0, 1.0, "你好。"), Segment::new(1.0, 2.0, "再见。")], language: None };
        assert_eq!(render(&chinese, Format::Text), "你好。再见。");
        assert!(render(&Transcript::default(), Format::Srt).is_empty());
    }
}
