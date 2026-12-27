//! Everything the sound page can do, with the keys for it. Buttons, tooltips, the list of shortcuts and the keyboard
//! all read from here.

use crate::{
    shortcut::{self, Modifiers},
    words::t,
};

macro_rules! commands {
    ($($name:ident $title:literal $icon:literal [$($key:expr),+]),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Command { $($name),+ }

        impl Command {
            const ALL: &[Command] = &[$(Command::$name),+];

            /// The first one is shown; the others are for habit's sake.
            fn keys(self) -> &'static [Key] {
                match self { $(Command::$name => const { &[$($key),+] }),+ }
            }
            pub fn title(self) -> String {
                t(match self { $(Command::$name => $title),+ })
            }
            pub fn icon(self) -> &'static str {
                match self { $(Command::$name => $icon),+ }
            }
        }
    };
}

/// A key by its `shortcut::identity`, and what is held with it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Key(&'static str, Modifiers);

const fn key(name: &'static str) -> Key {
    Key(name, Modifiers::NONE)
}
const fn main(name: &'static str) -> Key {
    Key(name, Modifiers::MAIN)
}
const fn shift(name: &'static str) -> Key {
    Key(name, Modifiers::SHIFT)
}
const fn option(name: &'static str) -> Key {
    Key(name, Modifiers::OPTION)
}

commands! {
    Play "Play or pause" "play" [key("Space")],
    Record "Record" "circle-dot" [key("R")],
    Back "Back 1 second" "rotate-ccw" [key("ArrowLeft")],
    Forward "Forward 1 second" "rotate-cw" [key("ArrowRight")],
    BackABit "Back 0.1 seconds" "rotate-ccw" [option("ArrowLeft")],
    ForwardABit "Forward 0.1 seconds" "rotate-cw" [option("ArrowRight")],
    ToStart "To the start" "skip-back" [main("ArrowLeft"), key("Home")],
    ToEnd "To the end" "skip-forward" [main("ArrowRight"), key("End")],
    Loop "Repeat" "repeat" [key("L")],
    Slower "Slower" "chevron-left" [key("[")],
    Faster "Faster" "chevron-right" [key("]")],
    SelectAll "Select all" "move-horizontal" [main("A")],
    SelectNone "Clear the selection" "x" [key("Escape")],
    SelectFrom "Start the selection here" "chevron-right" [key("I")],
    SelectTo "End the selection here" "chevron-left" [key("O")],
    ExtendBack "Select backwards" "chevron-left" [shift("ArrowLeft")],
    ExtendForward "Select forwards" "chevron-right" [shift("ArrowRight")],
    Delete "Delete" "trash-2" [key("Backspace"), key("Delete")],
    Split "Split" "scissors" [key("S")],
    DeleteOther "Delete the other way" "trash-2" [shift("Backspace")],
    CloseGap "Close the gap" "fold-horizontal" [key("J")],
    Keep "Trim" "crop" [key("T")],
    Silence "Silence" "volume-x" [key("M")],
    FadeIn "Fade in" "trending-up" [key("F")],
    FadeOut "Fade out" "trending-down" [key("G")],
    Louder "Louder" "volume-2" [key("ArrowUp")],
    Quieter "Quieter" "volume-1" [key("ArrowDown")],
    Normalise "Normalise" "audio-lines" [key("N")],
    ShortenPauses "Cut pauses" "fold-horizontal" [key("P")],
    Cut "Cut" "x" [main("X")],
    Copy "Copy" "copy" [main("C")],
    Paste "Paste" "plus" [main("V")],
    Duplicate "Duplicate" "copy" [main("D")],
    Undo "Undo" "undo-2" [main("Z")],
    Redo "Redo" "redo-2" [Key("Z", Modifiers::MAIN.and(Modifiers::SHIFT)), main("Y")],
    ZoomIn "Zoom in" "zoom-in" [key("="), main("="), shift("=")],
    ZoomOut "Zoom out" "zoom-out" [key("-"), main("-")],
    ZoomToSelection "Zoom to the selection" "zoom-in" [key("Z")],
    ZoomToFit "Show everything" "move-horizontal" [key("0"), main("0")],
    Open "Open a sound or video" "folder" [main("O")],
    Export "Export" "share" [main("S")],
    Transcribe "Get the text" "text-quote" [main("Enter")],
    Help "Shortcuts" "keyboard" [key("H")],
    RecordAtEnd "Record at the end" "circle-dot" [shift("R")],
    RecordOnTop "Record on a new track" "circle-dot" [option("R")],
    AddFile "Add a file here" "file-plus" [key("A")],
    AddFileAtEnd "Add a file at the end" "file-plus" [shift("A")],
    AddFileOnTop "Add a file on a new track" "layers" [option("A")],
    NewTrack "New track" "plus" [main("T")],
    DeleteTrack "Delete the track" "trash-2" [main("Backspace")],
    TrackAbove "Track above" "chevron-up" [main("ArrowUp")],
    TrackBelow "Track below" "chevron-down" [main("ArrowDown")],
    Mute "Mute the track" "volume-x" [shift("M")],
    Solo "Only this track" "headphones" [shift("S")],
    MoveUp "Move clips up a track" "chevron-up" [option("ArrowUp")],
    MoveDown "Move clips down a track" "chevron-down" [option("ArrowDown")],
    NudgeBack "Move clips 0.1 seconds back" "chevron-left" [key(",")],
    NudgeForward "Move clips 0.1 seconds on" "chevron-right" [key(".")],
    Snap "Snap to clips" "magnet" [key("Q")],
}

impl Command {
    /// The command for a key, by its place on the keyboard.
    pub fn for_key(code: &str, modifiers: Modifiers) -> Option<Command> {
        let name = shortcut::identity(code);
        Self::ALL.iter().copied().find(|c| c.keys().iter().any(|k| k.0 == name && k.1 == modifiers))
    }

    pub fn key(self) -> String {
        let Key(code, modifiers) = self.keys()[0];
        modifiers.label() + &shortcut::name(code)
    }

    /// The tooltip.
    pub fn help(self) -> String {
        let name = format!("{} ({})", self.title(), self.key());
        let detail = match self {
            Command::Record => "Records over the selection, or adds at the playhead when nothing is selected",
            Command::Keep => "Keeps only what’s selected",
            Command::Split => "Cuts the clip in two at the playhead, or around the selection",
            Command::CloseGap => "Moves what comes after the gap up to it",
            Command::RecordOnTop => "The other tracks play along; headphones keep them out of the recording",
            Command::Delete => "Selected time closes up; a selected clip leaves its place empty",
            Command::DeleteOther => "Selected time leaves a gap; what comes after a selected clip closes up",
            Command::FadeIn | Command::FadeOut => "A second time takes it off a clip again",
            Command::Louder => "2 dB louder",
            Command::Quieter => "2 dB quieter",
            Command::Normalise => "Brings speech to a good volume without distorting it",
            Command::ShortenPauses => "Shortens every pause longer than 0.7 seconds",
            Command::Loop => "Repeats the selection, or everything",
            _ => return name,
        };
        format!("{name}\n{}", t(detail))
    }

    /// Whether holding the key down goes on doing it.
    pub fn repeats(self) -> bool {
        use Command::*;
        matches!(
            self,
            Back | Forward | BackABit | ForwardABit | ExtendBack | ExtendForward | ZoomIn | ZoomOut | Louder | Quieter | Undo | Redo
                | NudgeBack | NudgeForward
        )
    }

    pub fn groups() -> [(&'static str, Vec<Command>); 8] {
        use Command::*;
        [
            ("Playback", vec![Play, Back, Forward, BackABit, ForwardABit, ToStart, ToEnd, Loop, Slower, Faster]),
            ("Selecting", vec![SelectAll, SelectNone, SelectFrom, SelectTo, ExtendBack, ExtendForward]),
            ("View", vec![ZoomIn, ZoomOut, ZoomToSelection, ZoomToFit, Snap]),
            ("Edits", vec![Split, Delete, DeleteOther, CloseGap, Keep, Silence, Cut, Copy, Paste, Duplicate, Undo, Redo]),
            ("Volume", vec![Louder, Quieter, Normalise, FadeIn, FadeOut, ShortenPauses]),
            ("Tracks and clips", vec![NewTrack, DeleteTrack, TrackAbove, TrackBelow, Mute, Solo, MoveUp, MoveDown, NudgeBack, NudgeForward]),
            ("Adding", vec![Record, RecordAtEnd, RecordOnTop, AddFile, AddFileAtEnd, AddFileOnTop]),
            ("File", vec![Open, Export, Transcribe, Help]),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_key_means_two_things_and_every_command_is_listed() {
        let mut seen = vec![];
        for command in Command::ALL {
            for key in command.keys() {
                assert!(!seen.contains(key), "{key:?}");
                seen.push(*key);
            }
            assert!(Command::groups().iter().any(|(_, all)| all.contains(command)), "{command:?}");
        }
    }
}
