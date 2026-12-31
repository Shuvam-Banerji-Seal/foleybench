# Changelog

## 0.5.2 (2026-12-31)

Speaker EQ:

- A damaged or hand-edited settings file can no longer send broken sound to a speaker. Tested with thousands of random settings, sensible and absurd.
- A change made right before shutting down or logging out is kept.

## 0.5.1 (2026-12-31)

Speaker EQ:

- **Combined outputs stay whole.** With an output that plays on several speakers at once (PipeWire's combine-stream), a speaker could play everything twice, and dropped out of the combined output when the equaliser stopped, until PipeWire was restarted. All versions before this one are affected.
- An interrupted measurement no longer leaves the equaliser switched off.

## 0.5.0 (2026-12-31)

Speaker EQ:

- **Same loudness** brings videos, music and calls to one loudness, without flattening the music itself.
- Curves can be saved as files for Equalizer APO, in the menu or with `speaker-eq save`.
- `speaker-eq next` loads the next preset, for a key on your keyboard.

## 0.4.3 (2026-12-31)

- Speaker EQ: "Hold to hear without" plays just as loud as with the equaliser. Before, it could be more than 5 dB louder, which made it seem better than it was.

## 0.4.2 (2026-12-31)

- Speaker EQ: headphones in the socket of a laptop have their own settings now. Before, they got those of its speakers.

## 0.4.1 (2026-12-31)

- Speaker EQ: commands no longer wait forever when the system names no speaker in use.
- `speaker-eq measure --save FILE` writes down what was heard.

## 0.4.0 (2026-12-31)

Speaker EQ:

- **Measure this speaker.** Plays a tone, listens with a microphone, and suggests a curve. Reads calibration files of measuring microphones. Also as `speaker-eq measure`.
- **Fuller when quiet** gives back the bass that ears lose at low volume, following the volume of the speaker.
- **Bass for small speakers** adds overtones of deep notes.
- **Width**, and a **blend** for headphones. Both leave the middle untouched.
- Outputs with more than two channels are left alone.

## 0.3.2 (2026-12-31)

- Speaker EQ: `speaker-eq autostart on` starts it at every login, like the setting in the window.

## 0.3.0 (2026-12-31)

- **Speaker EQ**, a new app: an equaliser for everything your speakers play. Separate settings for every speaker, sliders and a curve to drag, presets, night mode, a limiter, import from AutoEq and Equalizer APO, and commands for shortcuts.

## 0.2.1 (2026-12-31)

- Settings of plugins are shown one per row, with their names. Switches had none before.

## 0.2.0 (2026-12-31)

- **CLAP effects.** Plugins you have installed appear under Plugins. Each runs in its own process, so one that crashes cannot take your work with it. Their settings are shown in Foleybench itself; plugin windows are not shown yet.
- **Draft sounds from the picture.** Places a sound on every cut and movement as a starting point.
- **Sounds follow a changed video.** Swap in a new version of the video and the sounds move with their moments.
- **Sound check.** Lists what could go wrong in the mix, such as clipping, harsh highs or an abrupt ending, and can repair several of these.
- **Listening checks.** Hear the mix in mono, or as on a phone, on a laptop or from the next room.
- Effect chains: ready-made ones, and your own.
- Metronome and tap tempo.
- Convolution reverb with built-in spaces or your own recordings, click repair, clipping repair, and a tape drift.
- Spectrograms on clips.
- Better whooshes and hits.
- Sound output has real-time priority, so a busy computer no longer causes gaps.

## 0.1.0 (2026-12-31)

First release.

- Multitrack editing with crossfades, ripple, roll, slip, slide and stretch, volume lines, automation and unlimited undo.
- Video preview in time with the sound, cut detection, and a lane that shows movement.
- 25 effects, buses, sends, side-chaining and delay compensation.
- A maker for 28 kinds of sounds.
- Recording, and measuring how late a speaker is.
- Export to seven sound formats, stems, video and keyframes, with loudness targets.
- Exchange with After Effects, Blender, FCPXML, OpenTimelineIO, MLT, REAPER and EDL.
- Search in your own sound folders, with similar sounds and variations.
- Shortcut sets from After Effects and Premiere Pro, a command palette, dark, light and high-contrast looks.
