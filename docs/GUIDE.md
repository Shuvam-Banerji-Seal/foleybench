# Guide

- [The window](#the-window)
- [Bringing in video and sound](#bringing-in-video-and-sound)
- [Editing](#editing)
- [Landing on a hit](#landing-on-a-hit)
- [Making sounds](#making-sounds)
- [Volume, fades and automation](#volume-fades-and-automation)
- [Effects and buses](#effects-and-buses)
- [Speakers, delay and recording](#speakers-delay-and-recording)
- [Exporting](#exporting)
- [Working with other apps](#working-with-other-apps)
- [Files, saving and recovery](#files-saving-and-recovery)
- [When something is wrong](#when-something-is-wrong)

Shortcuts here are the Foleybench set. Choose the After Effects or Premiere Pro set in **Settings**, and change single ones under **Help > Shortcuts**. Ctrl+Shift+P finds every command by name.

## The window

| Part | What is there |
|---|---|
| Top | Menus, transport, time, speaker, export |
| Left (F2) | *Sounds*: your own folders. *Media*: files in this project. *Make*: the sound maker |
| Middle | Video (F4), tools, timeline. At the bottom, the finished mix with its loudness |
| Right (F5) | Details and effects of the selected clip, its track, or the master |
| Below (F3) | Mixer |

Scroll for more tracks, Shift+scroll moves through time, Alt+scroll or Ctrl+scroll zooms. The middle button drags the view. F shows everything.

## Bringing in video and sound

Drop files on the window, copy them in a file manager and press Ctrl+V, or press Ctrl+I. A video becomes the picture, and its sound gets a track of its own. Its preview copy is made in the background and can be used from the first second.

Under **Sounds**, add folders of sound effects. Searching understands words with the same meaning (`whoosh` also finds `swoosh`), and `<2s`, `>5s`, `bright`, `dark`, `tonal` and `noisy`. Click a sound to hear it, drag it to a track, or double-click to put it at the playhead.

## Editing

| Do this | To |
|---|---|
| Drag a clip | Move it. Ctrl+drag copies it. Below the last track, a new track appears |
| Drag an edge | Trim it. On the join of two touching clips, both change (roll) |
| Overlap two clips | Crossfade them |
| Lay a clip over another | Hear only the upper one there. The covered part is hatched and comes back when you move the clip away |
| S | Split at the playhead. Shift+S splits all tracks |
| Q, W | Trim the start or end to the playhead |
| Shift+Delete | Delete and close the gap |
| Alt+drag inside a clip | Change which part of the sound is heard (slip) |

Tools: V select, E range, C razor, B ripple, N roll, Y slip, U slide, T stretch, P pen, H hand.

Clips snap to edges, markers, cuts in the video and the playhead. Hold Shift to turn snapping around for a moment. Settings can add hits inside sounds, beats and whole frames.

**Sync lock** in a track's menu makes it follow ripple edits on other tracks. **Pin** keeps a track at the top or bottom.

## Landing on a hit

- The lane under the ruler shows how much the picture moves. White lines are cuts.
- **Mark > Mark every cut in the video** turns cuts into markers. Press Enter while playing to add your own.
- The target button in the toolbar lines sounds up by their **loudest moment** instead of their start.
- Shift+[ moves the loudest moment of the selected clip to the playhead.
- Alt+Left and Alt+Right move clips by one frame.

## Making sounds

Pick a sound under **Make**, shape it with the sliders, and press **Put on the timeline**. **Another** keeps your settings and changes the random details. Select a range first (tool E) and press **Fit selection**: the sound lasts exactly as long, and peaks at the marker or cut inside the range.

To keep repeated clicks from sounding copied, select them and press Shift+V (**Make a variation**).

## Volume, fades and automation

Drag the line on a clip to change its volume. Alt+click adds a point; double-click a point to change how it travels to the next. The Pen draws freely. Drag the square handles in the upper corners for fades, drag the slope to bend it, and double-click it for the next shape.

Levels can be typed: `-3`, `+2`, `-inf`, or a sum such as `-3-1.5`.

The curve button on a track opens its automation. The plus beside it lists everything that can move, including every effect setting.

**Clip > Duck under the selected clips** lowers longer sounds while the selected ones play. It writes points you can adjust.

## Effects and buses

Add effects on the right, or type their name after Ctrl+Shift+P. They run from top to bottom; drag their names to reorder them. On a knob: Shift is finer, double-click resets, right-click lets you type.

A clip's effects come before its volume and fades. A track's effects come before its fader.

**Add bus** makes a track that sums others. Set it as the output of tracks, or add sends to it, for example for a shared reverb. A compressor or gate can **listen to** another track, so music dips under a voice.

### Plugins

CLAP effects from `~/.clap`, `/usr/lib/clap` and the folders in **Settings > Plugins** appear under **Plugins** when you add an effect. You get a control for every setting, and a search field when there are many. The plugin's own window is not shown.

Each plugin runs in its own process. If one crashes, a message appears, the sound passes it unchanged, and **Start again** in the list of effects brings it back. Plugins add 85 ms of delay, which is made up for: everything stays in time, but a change to a setting is heard that much later.

A project remembers the settings. It does not remember what a plugin keeps outside them, such as a loaded file. On a computer without the plugin, the sound passes unchanged and the settings are kept.

`foleybench plugins` lists what was found, and why a file does not work.

## Speakers, delay and recording

The speaker menu at the top right chooses the output for this app only.

Speakers play later than the computer thinks, Bluetooth ones by a tenth of a second or more. Choose **Measure its delay with the microphone**: five seconds of chirps, and the picture waits for the sound from then on. The recording is only used for measuring and is not kept. Measure again after reconnecting, because Bluetooth changes its mind.

F9 records onto the selected track from the playhead. Use headphones, or the microphone records the speakers too. The recording is placed where you heard yourself, with the delay removed.

## Exporting

- **Sound file:** choose a loudness and the mix is brought to it, with peaks held below the limit of that platform.
- **Video with new sound:** the picture is copied and not encoded again.
- **One file per track:** all equally long. They include the shared reverb each track sends to, but no master effects.

The window warns about missing files, soloed tracks and distortion before it starts. You can go on working while it runs.

## Working with other apps

**Export > Other apps** hands over the arrangement. Clips with effects, other speeds or reversed playback are rendered into new files first, in a folder beside the export. Effects on tracks and on the master stay behind, so export a sound file too if you need the exact mix.

**Export > Keyframes** measures volume, lows, mids and highs for every frame, to drive an animation.

OpenTimelineIO files can be opened with Ctrl+O.

## Files, saving and recovery

A project is a readable text file ending in `.foley`. It refers to your media and never changes it. Media in the project's folder is found again when you move the folder. **File > Collect media** copies everything into one place.

Unsaved work is kept every 20 seconds, and offered again after a crash. If files are missing, the Media tab can look for them in a folder.

## When something is wrong

| What you see | What helps |
|---|---|
| No sound | Look at the speaker menu. The slider beside it is the volume of this app only |
| Picture and sound apart | Measure the delay of your speaker |
| Crackling | The speaker menu shows the load and dropouts. Render heavy clips with Ctrl+B |
| "FFmpeg is needed" | Install `ffmpeg` |
| Files cannot be dropped | On X11 and Wayland this should work. Otherwise copy them and press Ctrl+V, and [tell us](https://github.com/Shuvam-Banerji-Seal/foleybench/issues) your desktop |
