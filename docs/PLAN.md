# Foleybench: the plan

A Linux app for putting sound to motion graphics, written in Rust.

The idea comes from AudioFx, a paid After Effects panel for Windows and macOS. After Effects does not run on Linux, so a panel is not possible here. Foleybench is a standalone app that shows your video, lets you build the sound against it, and hands the result to whichever tool made the picture.

- What it will do: [FEATURES.md](FEATURES.md)
- How it gets built: this file

## 1. Goals

1. **Everything AudioFx does**, on Linux, without After Effects.
2. **Sound that lands where you see it.** Picture and sound stay together, even through a Bluetooth speaker.
3. **Fast to use.** Dropping a sound on a hit, fading it and balancing it should take seconds.
4. **Good sound with nothing else installed.** Effects are built in.
5. **No lock-in.** Readable projects, and exports to other editors.

Not goals: composing with MIDI and instruments, live show playback, editing the picture, surround mixing in 1.0.

## 2. Rules

- Foleybench is original work. AudioFx is not downloaded, inspected or copied; only its public feature list is used as a comparison.
- Source files are never changed. Every edit is undoable.
- The audio thread never allocates, locks, waits or touches the disk.
- Playback and export use the same code, so they sound the same.
- A step is done when its test passes, not when it looks right.
- Tests on real speakers run at about 20% volume, set on our own stream. The system volume is not touched.

## 3. Main decisions

| Topic | Choice | Why |
|---|---|---|
| Time | Whole numbers of 1/705,600,000 second ("flicks") | Divides evenly by every common sample rate and frame rate, 23.976 and 29.97 included, so nothing drifts |
| Interface | egui with wgpu | Suits a custom-drawn timeline, and can be tested off-screen |
| Audio output | cpal with its PipeWire backend, ALSA as fallback | Native, and lets the app pick a speaker by itself |
| Decoding | Symphonia first, the `ffmpeg` program for the rest | Pure Rust for common files, wide coverage for others, and no break when the system FFmpeg changes version |
| Video | `ffmpeg` makes a small preview copy in which every frame is a full image | Instant scrubbing in both directions |
| Undo | Whole-project snapshots that share unchanged parts | Simple, cheap and hard to get wrong |
| Project file | JSON with a version number | Readable, works with git, easy to migrate |
| Loudness | `ebur128` crate | An established implementation of the standard |
| Plugins | CLAP first, LV2 next, each in its own process | A crashing plugin must not lose work |
| Licence | MIT | Same as Inkleaf; Rubber Band is avoided because it is GPL |

## 4. Structure

```
crates/
  foley-core     time, project, clips, edits, undo, snapping, automation   (no I/O)
  foley-dsp      effects, filters, meters, stretch, analysis               (no I/O)
  foley-media    decoding, resampling, waveform cache, encoding, video
  foley-engine   mixer graph, playback, devices, offline render
  foley-link     import and export for other apps
  foley-plugins  CLAP and LV2 hosting, separate plugin process
  foleybench     the app and the command line
```

How sound flows:

```
clip -> clip gain and volume line -> fades -> clip effects -+
clip -> ...                                                 +-> track effects -> fader, pan -> bus -> master effects -> limiter guard -> speakers
                                                            +-> sends -> bus
```

Threads:

| Thread | Job | Talks through |
|---|---|---|
| Interface | Drawing, editing the project | Owns the project |
| Builder | Turns a project snapshot into a mixer graph | Channel in, lock-free swap out |
| Audio | Runs the graph | Lock-free queues only |
| Reader | Loads long files ahead of the playhead | Ring buffers |
| Workers | Import, waveforms, analysis, export | Channels with progress and cancel |

### When clips overlap

This rule decides how the app sounds, so it is fixed before any code.

1. If two clips overlap at their ends, the overlap is a crossfade, equal power by default.
2. If a clip lies completely inside another, the upper clip plays and the lower one is silent there. The joins get a 3 ms fade so they do not click. The lower clip is not cut.
3. If more than two overlap, the uppermost wins wherever rule 1 does not apply to it.
4. With automatic crossfades off, the upper clip always wins.
5. A muted clip counts as absent.

## 5. Interface

```
+--------------------------------------------------------------------------+
| File Edit Clip Track View   |<  >  O  Rec   00:00:04:12   Laptop v   CPU  |
+------------+-----------------------------------------+-------------------+
| Library    |  Video preview                          | Inspector         |
| Media      |                                         | selected clip,    |
| Search     |                                         | track, effects    |
+------------+-----------------------------------------+-------------------+
| Tools V B N C Y P H    Snap    overview of the whole project             |
+------------+-------------------------------------------------------------+
| Track head |  ruler, markers, regions                                    |
| name  M S  |  clips with waveforms, fades and volume lines               |
| fader pan  |                                                             |
| Master     |  waveform of the mix                                        |
+------------+-------------------------------------------------------------+
| Mixer / Effects / Meters (drawer)                                        |
+--------------------------------------------------------------------------+
```

- **Look:** warm dark grey, one amber accent for the playhead and anything live, quiet track colours. Waveforms are tinted by pitch content, so lows, voice and air can be told apart.
- **Type:** Inter for labels, JetBrains Mono for time and levels so digits do not jump.
- **Movement:** short and only where it explains something. Off when reduced motion is set.
- **Discoverable:** every action is in a menu, in the command palette and in a tooltip with its shortcut.
- **Precise:** fine-drag key, double-click to reset, type any value, and a readout beside the pointer.
- **Forgiving:** nothing asks "are you sure?" when undo can answer instead.

## 6. Steps

Each milestone ends in a state that can be used and pushed.

### M0: Repository

1. Create the workspace, the crates above, `.gitignore`, `.editorconfig` and formatting rules.
2. Forbid `unsafe` everywhere except the plugin crate; turn on Clippy warnings as errors in CI.
3. Add README, MIT licence, changelog, contributing and security notes, issue templates.
4. CI on every push: formatting, Clippy, tests, release build. The jobs run side by side.
5. Create the public GitHub repository and push.

**Done when** CI is green on GitHub.

### M1: Project and editing rules

1. `Time`: flicks, conversion to samples, frames, timecode with drop-frame, and beats. *Test: round trips at every frame rate and sample rate; one hour at 29.97 has no drift.*
2. Data: project, scene, track, bus, clip, fade, automation, effect settings, marker, region, media reference. Stable IDs.
3. Undo: named snapshots, grouping of a whole drag into one step, history list. *Test: random edits, then undo all, gives back the exact start.*
4. Basic edits: add, move, trim, split, delete, duplicate, mute, group.
5. Timeline tools: ripple, roll, slip, slide, rate stretch, close gap, ripple delete with sync lock. *Test: roll keeps total length; slip keeps position; ripple keeps gaps on locked tracks.*
6. Overlap rule from section 4, as one pure function that returns the gain of every clip at a moment. *Test: equal-power gains always sum to a power of 1; no jump is faster than 3 ms.*
7. Snapping: gather targets, choose the nearest within a pixel distance, report which was hit.
8. Automation curves: step, linear and bezier; evaluate, insert, simplify. *Test: curves pass through their points and never go back in time.*
9. Save and load, with a version number and a migration path. *Test: save, load, compare; damaged files give a clear message.*

**Done when** the editing rules are covered by tests, with no interface yet.

### M2: Media

1. Probe and decode with Symphonia; fall back to `ffmpeg` for anything else, including video.
2. Resample to the project rate once, at import. *Test: a sine stays a sine, with distortion below -100 dB.*
3. Waveform cache: minimum, maximum, RMS and pitch content at several zoom levels, stored on disk by file checksum.
4. Media pool: shared in memory, long files read from a decoded cache on disk.
5. Background import with progress, cancel and errors per file. *Test: broken, empty and wrongly named files are reported and never crash.*

**Done when** a folder of mixed formats imports correctly, checked against `ffmpeg`.

### M3: Playback

1. Mixer graph built from a project snapshot, run in blocks. *Test: the output is identical for block sizes from 1 to 4096.*
2. Lock-free hand-over of new graphs, with a short fade so edits during playback do not click.
3. Transport: play, stop, seek, loop, speed, scrub, with fades at every jump.
4. Device list, choice, switching while playing, and recovery when a device disappears.
5. Position reporting: which moment is being heard now, from the device's own clock.
6. Checks for the audio thread: allocation is made to fail in tests; a load meter and dropout counter are shown.
7. Offline render through the same graph. *Test: matches playback bit for bit.*
8. Speaker test at 20%: laptop speakers and the EnBar, one after the other and together, checking level, dropouts and switching.

**Done when** ten minutes of playback through each speaker has no dropout.

### M4: Timeline and app

1. Window, theme, fonts, icons, docking, menus and settings.
2. Timeline view: ruler, tracks, scrolling, zooming, overview, playhead. Draw only what is visible. *Target: 60 frames per second with 1,000 clips.*
3. Waveform drawing with pitch tint, and decibel or linear scale.
4. Selection, dragging, trimming, smart edges and tools, with a live readout.
5. Drag and drop from file managers, showing where the clip will land.
6. Transport bar, J-K-L, scrubbing, loop range.
7. Shortcuts: After Effects, Premiere and our own set, all from one action table.
8. Command palette from the same table.
9. Media bin and inspector.
10. Off-screen interface tests: load, drag, trim, split, undo, with stored pictures.

**Done when** a short mix can be edited using only the mouse, and again using only the keyboard.

### M5: Levels and fades

1. Fade handles, curves and curve dragging.
2. Crossfade display and adjustment.
3. Clip gain, normalize, reverse, loop by extending, speed with pitch change.
4. Volume line: drag, type, Alt-click for keyframes.
5. Pen tool with bezier handles; box-select, move, copy and delete keyframes.
6. The same edits on many clips at once.

**Done when** the picture of every fade matches the rendered audio, checked by measuring it.

### M6: Mixer and effects

1. Track headers and mixer strips: meters, fader, pan, mute, solo, colour, height, pin, sync lock.
2. Buses, folders and sends; loops in the routing are refused with an explanation.
3. Effect interface: parameters with ranges and units, smoothing, delay report, state, presets.
4. Effects marked M6 in the catalogue. *Test for each: measured response against theory, silence in gives silence out, no invalid numbers, no clicks on bypass or parameter change, same result at any block size.*
5. Racks on clips, tracks, buses and master: add, drag to reorder, bypass, copy, A/B.
6. Automation lanes for every parameter.
7. Latency compensation. *Test: an impulse through a delayed and an undelayed path arrives together.*

**Done when** a mix using every effect plays without dropouts and exports identically.

### M7: Export and safety, release 0.1

1. Export to WAV, AIFF, FLAC, MP3, AAC, Opus and Ogg, with dither.
2. Loudness meter and targets with a true-peak ceiling. *Test: against reference signals from the standard and against `ffmpeg`.*
3. Stems, and mixing the sound back into a video without re-encoding the picture.
4. Pre-export check: clipping, silence, missing files, loudness.
5. Autosave, crash recovery, missing-media window, collect project. *Test: kill the app during a save and recover.*
6. Command line: `render`, `stems`, `measure`, `inspect`.
7. Freeze and unfreeze.
8. Install script, desktop entry, icon, file type, Arch package, AppImage. Release 0.1.0 from CI.

**Done when** section 1 of the catalogue is complete and 0.1.0 can be downloaded.

### M8: Picture

1. Import video, build the preview copy in the background, show frames from the first second.
2. Lock the picture to the heard position. *Test: a clip with a flash and a beep; the offset must be under half a frame.*
3. Delay calibration: clicks from the chosen speaker, recorded by the microphone, compared and stored per device. The recording stays in memory and is dropped after measuring.
4. Markers and regions, marker tapping, scene-cut detection.
5. Motion lane, and dropping sounds by their loudest moment.
6. Separate video window and full screen.

**Done when** a flash and beep line up on the laptop speakers and on the EnBar.

### M9: Other apps

1. Several scenes per project.
2. After Effects script, checked against the documented scripting rules. *I cannot run After Effects here, so this one needs a tester.*
3. OpenTimelineIO in and out, FCPXML, Kdenlive, REAPER, EDL, CSV, Blender.
4. Audio to keyframes: volume, bands and beats to JSON, CSS, Lottie, Blender and After Effects.
5. Cue sheet, region and loop export, presets, queue, batch.

**Done when** each format opens in its own app or passes that format's validator.

### M10: Sound library

1. Folder index with watching, search and filters.
2. Analysis: length, loudness, pitch, brightness, attack.
3. Preview in time with the picture and through the track's effects.
4. Similar sounds, variations, stacks.
5. Freesound with the user's own key; licence and credit tracking.
6. Starter pack generated by the app.

**Done when** 10,000 files index in the background and a search answers in under 50 ms.

### M11: Plugins

*Status in 0.2: steps for CLAP effects are done, with pipes instead of shared memory and generated controls. Plugin windows, saved plugin state and LV2 are open.*

1. Separate plugin process with shared memory; measure the added delay.
2. CLAP: scan, load, parameters, state, windows.
3. LV2: scan, load, generated controls, state.
4. Crash handling: the effect is bypassed, a message appears, the project stays intact. *Test: a plugin written to crash.*

**Done when** a set of free plugins passes load, play, save, reload and crash tests.

### M12: Sound tools

1. Stretch and pitch shift that keep attacks sharp.
2. Attack, beat and tempo detection; snapping to them.
3. Auto-ducking, silence removal, align, loudness matching.
4. Repair: noise, hum, clicks, clipping.
5. Whoosh, riser and UI sound makers; doppler.
6. Spectrum, spectrogram, stereo scope, listening checks.
7. Remaining effects.

**Done when** each tool is measured on signals with a known answer.

### M13: Recording

1. Input choice, level meter, arm, record, punch, count-in.
2. Placement corrected for delay. *Test: a click played and recorded returns to within 1 ms.*
3. Takes, joining takes, script view.
4. Automation modes.

### M14: Towards 1.0

1. Follow a changed cut.
2. Shortcut editor, layouts, themes, templates, versions.
3. Accessibility pass: keyboard only, screen reader, contrast, reduced motion.
4. Guide, sample project, website.
5. Speed and memory pass; long-run and random-edit tests.
6. Flatpak, and an AUR package.

## 7. Testing

| Kind | What |
|---|---|
| Rules | Unit and random-input tests for time, edits, overlaps, undo and files |
| Sound | Known signals in, measurements out: level, frequency, distortion, delay |
| Same result | Playback against export, across block sizes |
| Audio thread | Allocation forbidden, load measured, dropouts counted |
| Interface | Off-screen clicks and drags, with stored pictures |
| Real speakers | Laptop and EnBar at 20%, then unplugging and switching |
| Silent runs | The ALSA loopback device, so most checks make no noise |
| Files | Damaged, empty, huge and oddly named input |

Targets on this laptop:

| Measure | Target |
|---|---|
| Start to usable window | under 1 second |
| 50 tracks with EQ and compressor | under 25% of the audio time budget |
| Edit heard during playback | under 50 ms |
| Drawing | 60 frames per second with 1,000 clips |
| Export of a 3-minute mix | under 10 seconds |
| Memory with a 10-minute project | under 500 MB |

## 8. Risks

| Risk | Plan |
|---|---|
| Bluetooth delay is large and changes | Read the delay from the device, add measured calibration, check again after reconnecting |
| Plugin windows on Wayland | Plugins mostly use X11; give them their own X11 window, and always offer generated controls |
| After Effects cannot run here | Keep the script simple, test its structure, ask for a tester before calling it done |
| Heavy waveform drawing | Zoom-level cache, draw only what is visible |
| Little free memory on this laptop | Long files are read from disk, not held in memory |
| Too much planned | Every milestone can be released by itself; order beats completeness |

## 9. Order of work

M0 to M7 come first and in order, since each needs the one before. After 0.1 the order is M8, M9, M10, M12, M11, M13, M14: picture sync and exchange with other apps matter most to motion designers, and the sound tools help more people than plugin hosting does.
