# Speaker EQ

An equaliser for everything your computer plays. Every speaker and pair of headphones has its own settings, and they apply by themselves when you switch.

![The window: speakers on top, presets on the left, a curve with points to drag, a slider for each point, and level meters](images/speaker-eq.webp)

## Using it

Start **Speaker EQ** from the menu of your desktop, or run `speaker-eq`. The speaker your computer plays on comes first. Click another one to prepare it for later.

- **Pick a preset** on the left, or move the sliders. It switches on by itself.
- **Drag the points** on the curve to shape the sound freely. Double-click adds a point, or flattens one. Scrolling makes it wider or narrower. Shift keeps its pitch.
- **Hold to hear without** shows what the equaliser does.
- **Save** keeps your settings as a preset. Right-click it to delete it.
- Ctrl+Z goes back.

The bars behind the curve are what you hear right now, after the equaliser.

| | |
|---|---|
| Level | Louder or quieter as a whole. The volume keys still work as always |
| Balance | More left or more right |
| Night | Evens out loud and quiet, so voices stay clear and effects do not wake anybody |
| Mono | Both sides play the same |
| Make room for boosts | A boost can push loud music past what a speaker can take. This turns everything down by as much, so it stays clean. Without it, a limiter catches the peaks |

Closing the window does not stop the equaliser. To have it after every login, choose **Start with the computer** in the menu at the top right. *Stop the equaliser and quit* is there too.

## Settings for your headphones

[AutoEq](https://autoeq.app) has measured settings for thousands of headphones. Download one as *Equalizer APO ParametricEQ*, and open it with **Import** in the menu at the top right. Other files of Equalizer APO work if they use its usual filters.

## By command

Good for shortcuts of your desktop:

```sh
speaker-eq toggle                # on or off, for the speaker in use
speaker-eq preset "Clear voices"
speaker-eq status
speaker-eq autostart on          # start at every login
```

In Hyprland, for example: `bind = SUPER, E, exec, speaker-eq toggle`

## How it works

It needs PipeWire and WirePlumber 0.5 or later. WirePlumber puts it between all programs and the speaker. Your default speaker stays the same, and nothing in the settings of your system changes. If the equaliser stops for any reason, sound goes straight to the speaker again.

It adds about 2 ms of delay. When it is switched off, sound passes through unchanged, bit for bit. Speakers that never had an equaliser are left alone.

It handles two channels. Do not switch it on for a surround system, or everything is mixed down to stereo.

Settings are in `~/.config/speaker-eq/settings.json`.
