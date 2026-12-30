# Contributing

Bug reports are the most useful thing you can send, above all about opening exports in After Effects, Blender, REAPER, Resolve, Shotcut and Kdenlive, and about desktops other than Hyprland.

## Building

```sh
cargo build                       # the app
cargo test --workspace            # needs ffmpeg
cargo clippy --workspace --all-targets
cargo run --example shots -- /tmp/shots     # pictures of the app, drawn off-screen
```

## Where things are

| Crate | What |
|---|---|
| `foley-core` | Project and editing rules. No sound, no window |
| `foley-dsp` | Effects, analysis, sound maker |
| `foley-media` | Reading and writing files, video |
| `foley-engine` | Mixer, playback, recording, export |
| `foley-link` | Other apps' formats |
| `foley-drop` | Files dropped on Wayland |
| `foleybench` | The app and the command line |

## Rules

- The audio thread never allocates, locks or waits. Tests enforce the first.
- A new effect needs a test that measures it. `every_effect_behaves` checks the basics for all of them.
- Every edit goes through `History`, so it can be undone.
- `unsafe` is allowed in `foley-drop` only.
