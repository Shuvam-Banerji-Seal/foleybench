# Feature catalogue

Every feature considered for Foleybench, and the milestone that delivers it.
The steps for each milestone are in [PLAN.md](PLAN.md).

- **M1 to M7** make up version 0.1, which covers everything AudioFx lists on its product page, plus the basics a standalone app needs.
- **M8 to M14** go further.
- **Later** means wanted, but not scheduled. **No** means decided against, with the reason.

## 1. Matching AudioFx

The left column comes from the public product page. Foleybench is written from scratch: no code, artwork, text or name is taken from it.

| AudioFx | Foleybench | What is better | When |
|---|---|---|---|
| Panel inside After Effects on Windows and macOS | Standalone Linux app with its own synced video preview | Works with any animation tool, including Blender, Natron, Kdenlive, Resolve and After Effects | M4, M8 |
| Drop files onto the panel | Drop files or folders, paste from a file manager, or drag from the sound library | Shows where the clip will land and its waveform before you let go | M4, M10 |
| One mix per comp | Several scenes per project, each with its own mix | Scenes can share buses and be exported together | M9 |
| Move, trim, change track | Same | Live crossfade preview while dragging, and a readout in frames, time or beats | M4 |
| Ripple, Roll, Razor, Slip, Pen, Select, Hand | Same, plus Slide, Rate stretch and Range | Smart edges: the pointer position picks trim, roll or fade, so you rarely change tools | M4, M5 |
| Shift to snap to edges, playhead, markers | Same, plus transients, beats, grid, zero crossings and video cuts | Each snap target can be switched on or off, and a line shows what was hit | M4, M12 |
| Select a gap and delete it | Same, plus close all gaps on a track | | M4 |
| A covering clip mutes what is under it | Same | The covered part is drawn hatched, so you can see what is silent | M4 |
| Overlaps crossfade automatically, can be turned off | Same, per project and per join | Adjustable curve and length after the fact | M5 |
| Volume line, fade handles, Alt-click for keyframes | Same | Type an exact dB value; fade curves can be dragged into shape | M5 |
| Equal power or linear fades | Also S-curve, logarithmic, exponential and custom | | M5 |
| Bezier keyframes with the Pen | Same, for any parameter and not only volume | Draw freehand, then simplify to a few points | M5, M6 |
| Track rack, Master rack, clip effects, fx badge | Same, plus buses and sends | | M6 |
| Uses the host's audio effects | Built-in effects, then CLAP and LV2 plugins | Works on a fresh install with no plugins | M6, M11 |
| Bypass, drag to reorder, open controls | Same, plus A/B compare, presets, wet/dry and copy a whole chain | | M6 |
| Clip Gain, Normalize to -1 dB | Same, plus true peak and loudness targets | Works on many clips at once | M5, M12 |
| Time stretch | Stretch and pitch separately, by dragging or typing | Keeps attacks sharp | M12 |
| Mute clip, delete, ripple delete, copy effects | Same, plus paste attributes with a choice of which | | M4, M6 |
| Track fader, mute, solo, sync lock, pin | Same, plus pan, width, polarity, colour, folders, record arm | | M6 |
| Type a dB value such as -3, +2 or -inf | Same, plus sums such as `-3-1.5` | | M6 |
| Master row shows the mix waveform | Same, plus loudness over time | | M6, M12 |
| Other comp audio drawn grey behind | Reference audio from the video drawn behind the timeline | | M8 |
| After Effects or Premiere shortcuts | Both sets, plus REAPER and our own | Every shortcut can be changed, with conflict warnings | M4, M14 |
| Audio scrubbing | Same, plus tape, frame-loop and jog modes | | M4 |
| Undo through the host | Unlimited undo with a history list | Click any step to go back to it | M1, M4 |
| Projects render without the plugin | Projects are readable text, and export to open formats | A mix can always be rebuilt elsewhere | M7, M9 |
| Wheel scroll, Shift+wheel, Alt+wheel | Same, plus pinch, middle-drag and an overview strip | | M4 |
| User guide and video | Guide, tooltips with shortcuts, and a sample project | | M14 |

## 2. Projects and files

- Readable, versioned project file that works well with git (M1)
- Media stored by relative path and checksum, so a moved project still opens (M2)
- Missing-media window that searches a folder and relinks everything it recognises (M7)
- Collect project: copy all used media into one folder or archive (M7)
- Autosave and crash recovery (M7)
- Project versions: save a named snapshot and compare it by ear with the current mix (M14)
- Templates with tracks, buses and effects set up (M14)
- Recent projects with a mini waveform (M4)
- Project notes, and a to-do list tied to timeline positions (Later)
- Open a project from the command line, the file manager or a link (M7, M14)

## 3. Import and media

- WAV, AIFF, FLAC, MP3, Ogg Vorbis, AAC, ALAC, and Opus (M2)
- Audio from video files (M2, M8)
- Any sample rate, 8 to 32 bit and float, mono to 7.1 with a fold-down rule (M2)
- High-quality resampling once at import, so playback stays cheap (M2)
- Background import with progress, cancel and a clear error per file (M2)
- Media bin with duration, format, peak, loudness, used or unused (M4)
- Watch a source file, and reload it when it changes on disk (M10)
- BWF time stamps honoured, so field recordings land where they belong (M9)
- MIDI import (No: it needs instruments, which is another product)

## 4. Timeline

- Time shown as timecode, frames, seconds, samples or bars and beats (M4)
- All common frame rates including 23.976, 29.97 drop-frame, 59.94 and custom (M1)
- Frame-accurate and sample-accurate editing at the same time (M1)
- Zoom to fit, selection or pointer; zoom steps that can be undone separately from edits (M4)
- Overview strip of the whole project (M4)
- Follow playhead: page, smooth or off (M4)
- Loop a range, play selection, play around the edit point, play from pointer (M4)
- Markers and regions with names, colours and notes (M8)
- Playback at half, normal and double speed, and J-K-L shuttle (M4)
- Spectrogram view per clip or track (M12)
- Waveforms coloured by pitch content, so a thump and a whoosh look different (M4)
- Waveform vertical zoom, stereo split, and a decibel or linear scale (M4)

## 5. Editing

- Split at playhead, at pointer, at range, or on all tracks (M4)
- Duplicate, repeat N times, duplicate to the next marker (M4)
- Group and ungroup; link clips so they move together (M4)
- Insert, overwrite, and replace a clip while keeping timing and effects (M4)
- Trim to playhead, extend to playhead, trim start or end by frames (M4)
- Slip by sample, frame or pixel (M4)
- Align clips by start, end, peak or first attack (M12)
- Reverse, in place and without a new file (M5)
- Loop a clip by dragging its edge past the end (M5)
- Takes: stack alternatives in one clip and switch between them (M13)
- Bounce or freeze a selection to a new clip, and restore it later (M7)
- Remove silence with threshold, padding and preview (M12)
- Copy between projects (M9)
- Paste to a chosen track, at the playhead or in place (M4)
- Multi-clip edits: change gain, fades, pitch or speed of a whole selection (M5)

## 6. Levels, fades and automation

- Clip gain, clip volume line, track fader, bus fader, master fader (M5, M6)
- Automation for every parameter, shown under the track (M6)
- Automation modes: read, touch, latch, write, trim (M13)
- Bezier, linear and step keyframes, with a value box (M5)
- Scale, shift, thin and copy keyframes (M6)
- LFO and envelope follower as automation sources (Later)
- Link parameters, so one knob drives several (Later)

## 7. Mixer

- Channel strips with peak and RMS meters, fader, pan, mute, solo, effects and sends (M6)
- Buses and track folders that sum (M6)
- Pre-fader and post-fader sends (M6)
- Solo-safe, solo-in-place, exclusive solo (M6)
- Stereo pan with a choice of law, balance, width, polarity, mono check, swap (M6)
- Latency compensation across the whole graph (M6, tested again in M11)
- Side-chain input to any compressor or gate (M6)
- Gain staging view that shows the level at each step (M12)
- VCA-style control groups (Later)
- Surround and Dolby Atmos (No for 1.0: motion design is nearly all stereo; the engine keeps channel counts variable so it stays possible)

## 8. Built-in effects

Every effect has presets, wet/dry, bypass without clicks, A/B, automation and a drawn display.

| Group | Effects | When |
|---|---|---|
| Tone | Parametric EQ (8 bands with live spectrum), high-pass and low-pass, tilt, bass and treble | M6 |
| Dynamics | Compressor, limiter with true peak, gate and expander, transient shaper | M6 |
| Dynamics | Multiband compressor, de-esser | M12 |
| Space | Reverb, delay with tempo sync, stereo widener | M6 |
| Space | Convolution reverb with your own impulse files | M12 |
| Character | Saturation, bit crusher, telephone and radio, lo-fi | M6 |
| Movement | Chorus, flanger, phaser, tremolo, auto-pan, ring modulator | M12 |
| Movement | Doppler: pitch, level and pan from a pass-by you draw | M12 |
| Pitch | Pitch shift, formant shift, tape stop and start | M12 |
| Utility | Gain, tone and noise generator, channel tools | M6 |
| Repair | Noise reduction, hum removal, click removal, clip repair | M12 |

## 9. Built for motion design

These are the reasons to choose Foleybench over a general audio editor.

- **Video preview locked to the audio**, corrected for the delay of the speaker in use, Bluetooth included (M8)
- **Drop on the hit**: a sound's loudest moment, not its file start, is what lands on the playhead or marker (M8)
- **Marker tapping**: tap a key while the video plays, then nudge the markers by frame (M8)
- **Scene-cut detection** that places markers on cuts (M8)
- **Motion peaks**: a lane drawn from how much the picture moves, showing where a whoosh belongs (M8)
- **Beat and tempo detection** with an editable grid (M12)
- **Variations**: one key swaps a clip for a similar sound, or shifts pitch and timing slightly, so repeated clicks do not sound copied (M10)
- **Sound stacks**: a whoosh, impact and tail saved as one item with its own controls (M10)
- **Whoosh and riser maker**: draw a curve, get a whoosh that fits the move exactly (M12)
- **UI sound maker**: clicks, pops, ticks and chimes from a few controls (M12)
- **Auto-ducking**: music drops under voice or effects, written as keyframes you can edit (M12)
- **Fit music to length**: shorten or extend a track by cutting on matching bars (Later)
- **Audio to keyframes**: export volume, bands or beats to After Effects, Blender, CSS, Lottie or JSON (M9)
- **Follow a changed cut**: give it the new video, and it finds what moved and shifts the sounds with it (M14)
- **Cue sheet** of every sound with its time, source and licence (M9)

## 10. Sound library

- Index your own sound folders, watching for changes (M10)
- Search by name, tags, folder, length, loudness, pitch and brightness (M10)
- UCS category names understood in file names (M10)
- Ratings, favourites, collections, recently used (M10)
- Preview in time with the video, at the playhead, through the track's effects (M10)
- Find similar sounds by how they sound, fully offline (M10)
- Freesound search with your own key; licence and author are stored with the clip (M10)
- Licence warnings at export, with ready-made credit text (M10)
- A small starter pack of sounds generated by the app itself, free of any licence questions (M10)

## 11. Recording

- Record voice or Foley to any armed track, from any input (M13)
- Count-in, pre-roll, punch in and out, loop recording into takes (M13)
- Input level meter, with a warning before clipping (M13)
- Monitoring with effects, and latency-corrected placement (M13)
- Script view with large scrolling text for voice-over (M13)
- Choose the best parts of several takes and join them (M13)

## 12. Playback and devices

- PipeWire natively, with ALSA as a fallback (M3)
- Choose the output in the app without changing the system default (M3)
- Switch outputs while playing, and recover when a Bluetooth speaker drops out (M3)
- Two outputs at once, to compare laptop speakers with a soundbar or headphones (M3)
- Listening checks: mono, laptop, phone, small speaker, one ear (M12)
- **Delay calibration** per device: clicks from the speaker, heard by the microphone (M8)
- App volume separate from system volume, and never above full scale (M3)
- JACK applications work through PipeWire (M3)
- Media keys and desktop playback controls (M14)

## 13. Meters and analysis

- Peak, RMS and true-peak meters with hold and clip light (M6)
- Loudness: momentary, short-term, integrated and range, by EBU R 128 (M7)
- Spectrum analyser, with overlay of a reference track (M12)
- Spectrogram, stereo scope and correlation (M12)
- Masking view: which tracks fight for the same frequencies (Later)
- Mix check before export: clipping, silence, loudness, mono problems, missing files (M7, M12)
- Match loudness to a reference track (M12)

## 14. Speech

- Offline transcription with word times (Later, as an optional download)
- Edit speech by editing its text; find filler words and long pauses (Later)
- Export subtitles as SRT or VTT (Later)
- Voice clean-up in one step: hum, noise, tone and level (M12)

## 15. Export

- WAV and AIFF at 16, 24 and 32-bit float, with dither (M7)
- FLAC, MP3, AAC, Opus, Ogg Vorbis (M7)
- Loudness targets: -14, -16, -23, -24 LUFS or custom, with a true-peak ceiling (M7)
- **Put the mix back into the video without re-encoding the picture** (M7)
- Stems by track, bus or selection, all the same length (M7)
- Export each region or scene as its own file, with name patterns (M9)
- Seamless loops, with the tail wrapped to the start (M9)
- Render in the background, faster than real time, while you keep editing (M7)
- Export presets and a queue (M9)
- What you export is exactly what you heard (M3, tested in M7)

## 16. Working with other apps

- After Effects: a `.jsx` script that rebuilds clips, fades, volume keyframes and markers (M9)
- OpenTimelineIO in and out (M9)
- FCPXML for DaVinci Resolve and Final Cut (M9)
- Kdenlive and Shotcut project files (M9)
- Blender: a script that fills the video editor (M9)
- REAPER project (M9)
- EDL and CSV markers (M9)
- AAF for Pro Tools (Later: large, closed-ended format)
- Live link: playhead follows Blender over OSC (Later)

## 17. Plugins

- CLAP effects with their own windows (M11)
- LV2 effects with generated controls (M11)
- Each plugin runs in a separate process, so a crash cannot take the app down (M11)
- Background scan, with a list of blocked plugins and why (M11)
- VST3 (Later: worth doing after CLAP and LV2 are solid)
- VST2 (No: it cannot be licensed any more)

## 18. Automation and scripting

- Command line: render, export stems, measure loudness, inspect, convert (M7)
- Batch processing of folders (M9)
- Scripting with access to the full edit model, undoable in one step (Later)
- OSC and MIDI controllers with learn (Later)

## 19. Interface

- Command palette: every action by name, with its shortcut (M4)
- Dockable panels, saved layouts, a compact mode and a second window for video (M4, M14)
- Dark, light and high-contrast themes; accent colour; follows the system (M4, M14)
- Sharp at any display scale, on Wayland and X11 (M4)
- All icons have text labels in tooltips, and every action is in a menu (M4)
- Full keyboard use, visible focus, screen-reader names (M4, checked in M14)
- Colour is never the only signal; palettes are safe for colour-blind users (M4)
- Reduced motion setting (M4)
- Precise dragging: hold a key for fine steps; double-click resets; type any value (M4)
- Messages say what went wrong and what to do next (all)
- Helpful empty states, and a sample project (M4, M14)
- Touchpad gestures, pen tablet and touch (M4, M14)
- Languages, starting with English, ready for Bengali and Hindi (M14 for the groundwork)
- Mini-map of recent edits, and a "what changed" view between versions (Later)

## 20. Trust

- Works fully offline; no account, no tracking (all)
- Network use only for Freesound, only when asked (M10)
- Source files are never modified (all)
- Free software under the MIT licence (M0)
