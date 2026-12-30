//! Everything the app can do, in one table. Menus, shortcuts and the command
//! palette all read from it.

use egui::{Key, KeyboardShortcut, Modifiers};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Keymap {
    #[default]
    Own,
    AfterEffects,
    Premiere,
}

impl Keymap {
    pub const ALL: [(Keymap, &'static str); 3] =
        [(Keymap::Own, "Foleybench"), (Keymap::AfterEffects, "After Effects"), (Keymap::Premiere, "Premiere Pro")];
}

macro_rules! actions {
    ($($id:ident $name:literal $group:literal $own:literal $ae:literal $pr:literal;)*) => {
        #[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Action { $($id),* }
        impl Action {
            pub const ALL: &'static [Action] = &[$(Action::$id),*];
            pub fn id(self) -> &'static str { match self { $(Action::$id => stringify!($id)),* } }
            pub fn name(self) -> &'static str { match self { $(Action::$id => $name),* } }
            pub fn group(self) -> &'static str { match self { $(Action::$id => $group),* } }
            /// Shortcuts of a set, separated by spaces. `=` means "same as our own".
            fn keys(self, map: Keymap) -> &'static str {
                let (own, ae, pr) = match self { $(Action::$id => ($own, $ae, $pr)),* };
                let k = match map { Keymap::Own => own, Keymap::AfterEffects => ae, Keymap::Premiere => pr };
                if k == "=" { own } else { k }
            }
        }
    };
}

actions! {
    New "New project" "File" "Ctrl+N" "=" "=";
    Open "Open project…" "File" "Ctrl+O" "=" "=";
    Save "Save" "File" "Ctrl+S" "=" "=";
    SaveAs "Save as…" "File" "Ctrl+Shift+S" "=" "=";
    Import "Import sound or video…" "File" "Ctrl+I" "=" "=";
    Export "Export…" "File" "Ctrl+M" "=" "=";
    Collect "Collect media into one folder…" "File" "" "=" "=";
    Settings "Settings…" "File" "Ctrl+Comma" "=" "=";
    Quit "Quit" "File" "Ctrl+Q" "=" "=";

    Undo "Undo" "Edit" "Ctrl+Z" "=" "=";
    Redo "Redo" "Edit" "Ctrl+Shift+Z Ctrl+Y" "=" "=";
    Cut "Cut" "Edit" "Ctrl+X" "=" "=";
    Copy "Copy" "Edit" "Ctrl+C" "=" "=";
    Paste "Paste at the playhead" "Edit" "Ctrl+V" "=" "=";
    Duplicate "Duplicate" "Edit" "Ctrl+D" "=" "Ctrl+Shift+Slash";
    Delete "Delete" "Edit" "Delete Backspace" "=" "=";
    RippleDelete "Delete and close the gap" "Edit" "Shift+Delete Shift+Backspace" "Shift+Delete" "Shift+Delete";
    SelectAll "Select all clips" "Edit" "Ctrl+A" "=" "=";
    SelectNone "Select nothing" "Edit" "Escape Ctrl+Shift+A" "=" "=";
    Palette "Find a command…" "Edit" "Ctrl+Shift+P Ctrl+P" "Ctrl+Shift+P" "Ctrl+Shift+P";

    Split "Split at the playhead" "Clip" "S Ctrl+K" "Ctrl+Shift+D" "Ctrl+K";
    SplitAll "Split all tracks at the playhead" "Clip" "Shift+S" "Ctrl+Alt+Shift+D" "Ctrl+Shift+K";
    TrimStart "Trim start to the playhead" "Clip" "Q" "Alt+OpenBracket" "Ctrl+Alt+Q";
    TrimEnd "Trim end to the playhead" "Clip" "W" "Alt+CloseBracket" "Ctrl+Alt+W";
    NudgeLeft "Move one frame left" "Clip" "Alt+Left" "Alt+PageUp" "Alt+Left";
    NudgeRight "Move one frame right" "Clip" "Alt+Right" "Alt+PageDown" "Alt+Right";
    NudgeLeftTen "Move ten frames left" "Clip" "Alt+Shift+Left" "Alt+Shift+PageUp" "Alt+Shift+Left";
    NudgeRightTen "Move ten frames right" "Clip" "Alt+Shift+Right" "Alt+Shift+PageDown" "Alt+Shift+Right";
    ToPlayhead "Move start to the playhead" "Clip" "OpenBracket" "=" "";
    PeakToPlayhead "Move the loudest moment to the playhead" "Clip" "Shift+OpenBracket" "=" "=";
    MuteClip "Mute or unmute clips" "Clip" "Shift+E" "=" "=";
    Crossfade "Crossfade to the next clip" "Clip" "X" "Ctrl+Alt+D" "Ctrl+Shift+D";
    FadeIn "Fade in up to the playhead" "Clip" "Shift+Q" "" "";
    FadeOut "Fade out from the playhead" "Clip" "Shift+W" "" "";
    NoFades "Remove fades" "Clip" "" "=" "=";
    LineKey "Add a volume point at the playhead" "Clip" "K" "" "";
    ClearLine "Clear the volume line" "Clip" "" "=" "=";
    GainUp "Louder by 1 dB" "Clip" "Ctrl+Up" "=" "CloseBracket";
    GainDown "Quieter by 1 dB" "Clip" "Ctrl+Down" "=" "OpenBracket";
    Normalize "Normalize peak to -1 dB" "Clip" "Ctrl+Shift+N" "=" "=";
    MatchLoudness "Make clips equally loud" "Clip" "" "=" "=";
    Reverse "Reverse" "Clip" "Ctrl+R" "Ctrl+Alt+R" "Ctrl+R";
    Loop "Repeat the sound when extended" "Clip" "" "=" "=";
    KeepPitch "Keep pitch when stretching" "Clip" "" "=" "=";
    ResetSpeed "Reset speed and pitch" "Clip" "" "=" "=";
    Variation "Make a variation" "Clip" "Shift+V" "=" "=";
    Similar "Swap for a similar sound" "Clip" "Shift+R" "=" "=";
    Group "Group" "Clip" "Ctrl+G" "=" "=";
    Ungroup "Ungroup" "Clip" "Ctrl+Shift+G" "=" "=";
    CloseGaps "Close all gaps on the track" "Clip" "" "=" "=";
    RemoveSilence "Remove silence" "Clip" "" "=" "=";
    SplitHits "Split at every hit" "Clip" "" "=" "=";
    Bounce "Render into a new file" "Clip" "Ctrl+B" "=" "=";
    Merge "Merge into one clip" "Clip" "Ctrl+J" "=" "=";
    CopyEffects "Copy effects" "Clip" "Ctrl+Alt+C" "=" "=";
    PasteEffects "Paste effects" "Clip" "Ctrl+Alt+V" "=" "=";
    Duck "Duck under the selected clips" "Clip" "" "=" "=";

    AddTrack "Add track" "Track" "Ctrl+T" "=" "=";
    AddBus "Add bus" "Track" "Ctrl+Shift+T" "=" "=";
    DuplicateTrack "Duplicate track" "Track" "" "=" "=";
    DeleteTrack "Delete track" "Track" "" "=" "=";
    MuteTrack "Mute or unmute track" "Track" "M" "" "";
    SoloTrack "Solo track" "Track" "Shift+M" "" "";
    TrackUp "Select the track above" "Track" "Up" "=" "Alt+Up";
    TrackDown "Select the track below" "Track" "Down" "=" "Alt+Down";
    ShowLanes "Show automation" "Track" "A" "=" "=";

    PlayPause "Play or pause" "Play" "Space" "Space" "Space";
    PlayRange "Play the selection or loop" "Play" "Shift+Space" "=" "=";
    PlayAround "Play around the playhead" "Play" "Ctrl+Space" "=" "=";
    Home "Go to the start" "Play" "Home" "=" "=";
    End "Go to the end" "Play" "End" "=" "=";
    FrameLeft "One frame back" "Play" "Left" "PageUp" "Left";
    FrameRight "One frame forward" "Play" "Right" "PageDown" "Right";
    TenLeft "Ten frames back" "Play" "Shift+Left" "Shift+PageUp" "Shift+Left";
    TenRight "Ten frames forward" "Play" "Shift+Right" "Shift+PageDown" "Shift+Right";
    PrevEdit "Previous edit or marker" "Play" "Ctrl+Left" "J" "Up";
    NextEdit "Next edit or marker" "Play" "Ctrl+Right" "K" "Down";
    Metronome "Metronome on or off" "Play" "Shift+C" "=" "=";
    TapTempo "Tap the tempo" "Play" "Shift+T" "=" "=";
    Record "Record onto the track" "Play" "F9" "=" "=";
    MeasureDelay "Measure the delay of the speaker" "Play" "" "=" "=";
    ShuttleBack "Play backwards, faster each time" "Play" "J" "" "J";
    ShuttleStop "Stop" "Play" "" "" "K";
    ShuttleOn "Play forwards, faster each time" "Play" "L" "" "L";
    LoopToggle "Loop on or off" "Play" "R" "Ctrl+Shift+L" "Ctrl+L";
    LoopSelection "Loop the selection" "Play" "Shift+L" "=" "=";
    LoopIn "Set loop start" "Play" "I" "B" "I";
    LoopOut "Set loop end" "Play" "O" "N" "O";

    AddMarker "Add marker" "Mark" "Enter" "Asterisk Enter" "M Enter";
    AddRegion "Make a region from the selection" "Mark" "Shift+Enter" "=" "=";
    CutsToMarkers "Mark every cut in the video" "Mark" "" "=" "=";
    ReplaceVideo "Replace the video and follow its changes…" "File" "" "=" "=";
    Draft "Draft sounds from the picture" "Mark" "" "=" "=";
    HitsToMarkers "Mark every hit in the clip" "Mark" "" "=" "=";
    FindTempo "Find the tempo of the clip" "Mark" "" "=" "=";
    ClearMarkers "Remove all markers" "Mark" "" "=" "=";

    ToolSelect "Select tool" "Tools" "V" "V" "V";
    ToolRipple "Ripple tool" "Tools" "B" "" "B";
    ToolRoll "Roll tool" "Tools" "N" "" "N";
    ToolRazor "Razor tool" "Tools" "C" "C" "C";
    ToolSlip "Slip tool" "Tools" "Y" "Y" "Y";
    ToolSlide "Slide tool" "Tools" "U" "U" "U";
    ToolStretch "Stretch tool" "Tools" "T" "T" "R";
    ToolPen "Pen tool" "Tools" "P G" "G P" "P";
    ToolRange "Range tool" "Tools" "E" "E" "E";
    ToolHand "Hand tool" "Tools" "H" "H" "H";

    ZoomIn "Zoom in" "View" "Plus Equals" "=" "=";
    ZoomOut "Zoom out" "View" "Minus" "=" "=";
    ZoomFit "Fit everything" "View" "F Ctrl+0" "Shift+Semicolon F" "Backslash F";
    ZoomSelection "Fit the selection" "View" "Z" "=" "=";
    Snap "Snapping on or off" "View" "Shift+N" "=" "S";
    Spectrogram "Spectrogram instead of waveform" "View" "Shift+A" "=" "=";
    Follow "Follow the playhead" "View" "Shift+F" "=" "=";
    ShowMixer "Mixer" "View" "F3" "=" "=";
    ShowVideo "Video" "View" "F4" "=" "=";
    ShowLeft "Sounds" "View" "F2" "=" "=";
    ShowRight "Inspector" "View" "F5" "=" "=";
    History "History" "View" "F6" "=" "=";
    VideoWindow "Video in its own window" "View" "Ctrl+F4" "=" "=";
    Fullscreen "Full screen" "View" "F11" "=" "=";
    Shortcuts "Shortcuts" "Help" "F1" "=" "=";
    Sample "Open the sample project" "Help" "" "=" "=";
    About "About Foleybench" "Help" "" "=" "=";
}

pub fn parse(text: &str) -> Option<KeyboardShortcut> {
    let mut m = Modifiers::NONE;
    let mut key = None;
    for part in text.split('+') {
        match part {
            "Ctrl" => m |= Modifiers::COMMAND,
            "Shift" => m |= Modifiers::SHIFT,
            "Alt" => m |= Modifiers::ALT,
            "Left" => key = Some(Key::ArrowLeft),
            "Right" => key = Some(Key::ArrowRight),
            "Up" => key = Some(Key::ArrowUp),
            "Down" => key = Some(Key::ArrowDown),
            // There is no key code for the star, but Shift+8 makes one nearly everywhere.
            "Asterisk" => (key, m) = (Some(Key::Num8), m | Modifiers::SHIFT),
            k => key = Some(Key::from_name(k)?),
        }
    }
    Some(KeyboardShortcut::new(m, key?))
}

/// What a key is called while Shift is held: Shift+[ arrives as {.
fn with_shift(k: Key) -> Option<Key> {
    Some(match k {
        Key::OpenBracket => Key::OpenCurlyBracket,
        Key::CloseBracket => Key::CloseCurlyBracket,
        Key::Slash => Key::Questionmark,
        Key::Semicolon => Key::Colon,
        Key::Backslash => Key::Pipe,
        Key::Equals => Key::Plus,
        Key::Num1 => Key::Exclamationmark,
        _ => return None,
    })
}

/// How a shortcut is written for people.
pub fn show(k: &KeyboardShortcut) -> String {
    let mut s = String::new();
    for (on, name) in [(k.modifiers.command || k.modifiers.ctrl, "Ctrl+"), (k.modifiers.alt, "Alt+"), (k.modifiers.shift, "Shift+")] {
        if on {
            s += name;
        }
    }
    s + match k.logical_key {
        Key::ArrowLeft => "←",
        Key::ArrowRight => "→",
        Key::ArrowUp => "↑",
        Key::ArrowDown => "↓",
        Key::Num8 if k.modifiers.shift && !k.modifiers.command => "8 (*)",
        k => k.symbol_or_name(),
    }
}

/// The shortcuts in use: the chosen set, with the user's own changes on top.
#[derive(Clone, Default)]
pub struct Keys(Vec<(KeyboardShortcut, Action)>);

impl Keys {
    pub fn new(map: Keymap, own: &BTreeMap<String, String>) -> Self {
        let mut list = vec![];
        for a in Action::ALL {
            let text = own.get(a.id()).map_or(a.keys(map), |s| s.as_str());
            list.extend(text.split_whitespace().filter_map(parse).map(|k| (k, *a)));
        }
        // More modifiers first, so Ctrl+S is not taken for S.
        list.sort_by_key(|(k, _)| {
            let m = k.modifiers;
            std::cmp::Reverse(m.alt as u8 + m.shift as u8 + (m.command || m.ctrl) as u8)
        });
        Keys(list)
    }
    pub fn of(&self, a: Action) -> Option<String> {
        self.0.iter().filter(|k| k.1 == a).map(|k| show(&k.0)).min_by_key(|s| s.len())
    }
    pub fn all_of(&self, a: Action) -> Vec<String> {
        self.0.iter().filter(|k| k.1 == a).map(|k| show(&k.0)).collect()
    }
    /// The name, with the shortcut if there is one. For tooltips.
    pub fn hint(&self, a: Action) -> String {
        match self.of(a) {
            Some(k) => format!("{}  ({k})", a.name()),
            None => a.name().into(),
        }
    }
    /// The actions whose keys were pressed in this frame.
    pub fn pressed(&self, ctx: &egui::Context) -> Vec<Action> {
        let mut out = vec![];
        ctx.input_mut(|i| {
            for (k, a) in &self.0 {
                let exact = i.modifiers.shift == k.modifiers.shift && i.modifiers.alt == k.modifiers.alt;
                let other = with_shift(k.logical_key).filter(|_| k.modifiers.shift).map(|key| KeyboardShortcut::new(k.modifiers, key));
                if exact && (i.consume_shortcut(k) || other.is_some_and(|o| i.consume_shortcut(&o))) {
                    out.push(*a);
                }
            }
        });
        out
    }
    pub fn clash(&self, k: &KeyboardShortcut, not: Action) -> Option<Action> {
        self.0.iter().find(|x| x.0 == *k && x.1 != not).map(|x| x.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shortcut_can_be_read_and_none_clash() {
        for (map, name) in Keymap::ALL {
            let mut seen: Vec<(KeyboardShortcut, Action)> = vec![];
            for a in Action::ALL {
                for t in a.keys(map).split_whitespace() {
                    let k = parse(t).unwrap_or_else(|| panic!("{name}: cannot read {t}"));
                    if let Some(o) = seen.iter().find(|s| s.0 == k) {
                        panic!("{name}: {t} is both {:?} and {a:?}", o.1);
                    }
                    seen.push((k, *a));
                }
            }
        }
    }

    #[test]
    fn a_changed_shortcut_replaces_the_old_one() {
        let keys = Keys::new(Keymap::Own, &[("Split".to_string(), "Ctrl+Alt+B".to_string())].into());
        assert_eq!(keys.all_of(Action::Split), vec!["Ctrl+Alt+B"]);
        assert_eq!(keys.of(Action::PlayPause).as_deref(), Some("Space"));
    }
}
