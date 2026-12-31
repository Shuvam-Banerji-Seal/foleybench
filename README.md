<img src="assets/icon.svg" width="88" align="right" alt="">

# Foleybench

Two sound apps for Linux, free and written in Rust:

- **[Speaker EQ](#speaker-eq)**: an equaliser for everything your speakers play.
- **[Foleybench](#foleybench-1)**: an editor that puts sound to motion graphics.

## Speaker EQ

![The Speaker EQ window: speakers on top, presets on the left, a curve with points to drag, sliders, and level meters](docs/images/speaker-eq.webp)

- **Each speaker has its own settings.** Laptop, soundbar and headphones each keep theirs, and they apply by themselves when you switch.
- **Sliders and a curve.** Ten sliders to start with, or up to 20 points to drag, with the sound you hear drawn behind them.
- **Hears your speaker.** Plays a tone, listens with a microphone where you sit, and suggests a curve that evens it out.
- **Fuller when quiet.** Ears lose bass at low volume. It gives it back, following the volume keys.
- **Clean.** Boosts make room for themselves, and a limiter catches the rest.
- **Out of the way.** Works with every program. Volume keys and your choice of speaker stay as they are, and it keeps going when the window is closed.
- **One loudness for everything.** Videos, music and calls stop jumping in volume.
- Bass for small speakers, width, a blend for headphones, night mode, balance, mono, your own presets, files from AutoEq and Equalizer APO, and commands for shortcuts.

It needs PipeWire and WirePlumber 0.5 or later. **[Try it in your browser](https://shuvam-banerji-seal.github.io/foleybench/speaker-eq/)** · [How to use it](docs/SPEAKER-EQ.md) · [Download](https://github.com/Shuvam-Banerji-Seal/foleybench/releases/latest)

## Foleybench

Put sound to motion graphics. Load your video, drop sounds on the hits, fade and balance them, and put the mix back into the video.

**[Website, with a film to try it on](https://shuvam-banerji-seal.github.io/foleybench/)** · [Guide](docs/GUIDE.md) · [Download](https://github.com/Shuvam-Banerji-Seal/foleybench/releases/latest)

![The Foleybench window: video on top, tracks with clips below, sounds on the left and details on the right](docs/images/main.webp)

### What it does

- **Edits like a video editor.** Trim, ripple, roll, slip, slide, stretch, razor. Overlapping clips crossfade by themselves. Volume lines, fades you can bend, automation for every knob, unlimited undo.
- **Keeps picture and sound together.** The preview follows what you *hear*, not what the computer sends. One click measures how late your speaker really is, Bluetooth included.
- **Helps you hit.** Cuts in the video are found for you, a lane shows where the picture moves, and sounds can snap by their loudest moment.
- **Makes sounds.** 28 kinds of whooshes, hits, clicks, chimes and textures from a few sliders, with no licence to check.
- **Mixes.** 28 built-in effects, your CLAP plugins, buses, sends, side-chaining, and delay compensation. Loudness of the whole mix is measured after every change.
- **Records.** Voice or foley straight onto a track, placed where you heard it.
- **Exports.** WAV, AIFF, FLAC, MP3, AAC, Opus, Ogg, stems, or a copy of your video with the new sound and the untouched picture, at the loudness a platform asks for.
- **Works with others.** After Effects, Blender, Resolve, Final Cut, REAPER, Shotcut, Kdenlive and OpenTimelineIO. Turns sound into keyframes for your animation.

It works offline, has no account and collects nothing.

## Install

You need a graphics driver with Vulkan or OpenGL, and PipeWire or ALSA. Install `ffmpeg` too: it is used for video and for most export formats.

Both apps are separate downloads. For Speaker EQ, use `speaker-eq` in place of `foleybench` below.

**Debian 13, Ubuntu 24.04 or later:** download the `.deb` from the [latest release](https://github.com/Shuvam-Banerji-Seal/foleybench/releases/latest), then

```sh
sudo apt install ./foleybench_*_amd64.deb
```

Speaker EQ needs Debian 13 or Ubuntu 24.10 or later, because older ones have an older WirePlumber. Installing was tried on Debian 13, Ubuntu 25.10 and Fedora 43, and Foleybench on Ubuntu 24.04.

**Arch, Fedora and others:** download the `.tar.gz`, then

```sh
tar xf foleybench-*-x86_64-linux.tar.gz
cd foleybench-*/ && ./install.sh          # into ~/.local; ./install.sh --uninstall removes it
```

**From source:** needs Rust 1.95 and Clang, plus the headers of ALSA and PipeWire
(Arch: `pacman -S rust clang alsa-lib pipewire dbus`; Debian: `apt install clang libdbus-1-dev libasound2-dev libpipewire-0.3-dev libspa-0.2-dev libclang-dev pkg-config libxkbcommon-dev libwayland-dev`).

```sh
git clone https://github.com/Shuvam-Banerji-Seal/foleybench
cd foleybench && cargo build --release && ./install.sh
```

## First steps

1. Open **Help > Open the sample project** and press Space.
2. Or drop your own video on the window, then drop sounds on the timeline.
3. No sounds? Open the **Make** tab, pick one, and press **Put on the timeline**.
4. Press **Export** and choose *Video with new sound*.

The [guide](docs/GUIDE.md) covers the rest.

## Command line

```sh
foleybench render project.foley -o mix.wav --lufs -14
foleybench render project.foley -o final.mp4 --video
foleybench make Whoosh -o whoosh.wav --seconds 0.8 --peak 0.6
foleybench keys song.mp3 -o beat.json --fps 60
foleybench convert project.foley -o comp.jsx
foleybench measure *.wav
```

`foleybench --help` lists everything.

## How far along it is

This is version 0.5. It is tested on every change: editing with random sequences of edits, effects against theory, playback against export sample by sample, and the interface with simulated clicks. What has **not** been tried yet:

- The exports for After Effects, Blender, REAPER, Shotcut and Kdenlive have not been opened in those programs. The After Effects script ran in a stand-in, FCPXML passes Apple's definition, and OpenTimelineIO was read with the official library. [Reports are welcome](https://github.com/Shuvam-Banerji-Seal/foleybench/issues).
- It was developed on Arch Linux with Hyprland. Other desktops should work, but have not been tested.
- Speaker EQ was compared with its own curve on the running system, and tried with laptop speakers and a Bluetooth soundbar. Its measuring was tried with the soundbar and a built-in microphone. Switching to the headphone socket was tried without headphones in it, and files of AutoEq for three models were read and compared. Real headphones, USB devices and measuring microphones have not been tried. Surround outputs are left alone.
- CLAP effects work, but their own windows are not shown; you get a control for every setting. The LSP and Dragonfly plugins load, and a mix through the LSP equaliser was compared sample by sample. Others have not been tried. What a plugin keeps outside its settings, such as a loaded file, is not saved. LV2 and VST3 are not there.

See the [plan](docs/PLAN.md) and the [feature list](docs/FEATURES.md).

## Thanks

The idea of an audio panel for motion designers comes from AudioFx, a plugin for After Effects by AnvilFX. Foleybench is independent and shares no code or design with it.

It is built with [egui](https://github.com/emilk/egui), [cpal](https://github.com/RustAudio/cpal), [Symphonia](https://github.com/pdeljanov/Symphonia), [Signalsmith Stretch](https://github.com/Signalsmith-Audio/signalsmith-stretch), [ebur128](https://github.com/sdroege/ebur128) and [FFmpeg](https://ffmpeg.org). Typefaces: Inter and JetBrains Mono. Icons: Phosphor.

## Licence

[MIT](LICENSE)
