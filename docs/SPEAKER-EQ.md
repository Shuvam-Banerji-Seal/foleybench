# Speaker EQ

An equaliser for everything your computer plays. Every speaker and pair of headphones has its own settings, and they apply by themselves when you switch.

![The window: speakers on top, presets on the left, a curve with points to drag, a slider for each point, and level meters](images/speaker-eq.webp)

## Using it

Start **Speaker EQ** from the menu of your desktop, or run `speaker-eq`. The speaker your computer plays on comes first. Click another one to prepare it for later.

- **Headphones** in the socket of a laptop appear by themselves when you plug them in, with settings of their own.
- **Pick a preset** on the left, or move the sliders. It switches on by itself.
- **Drag the points** on the curve to shape the sound freely. Double-click adds a point, or flattens one. Scrolling makes it wider or narrower. Shift keeps its pitch.
- **Hold to hear without** plays the sound without the equaliser, just as loud as with it. That matters: of two sounds, the louder one nearly always seems better.
- **Save** keeps your settings as a preset. Right-click it to delete it.
- Ctrl+Z goes back.

The bars behind the curve are what you hear right now, after the equaliser.

| | |
|---|---|
| Level | Louder or quieter as a whole. The volume keys still work as always |
| Balance | More left or more right |
| Fuller when quiet | Ears hear less bass at low volume. This gives it back, and follows the volume of the speaker by itself. A thin line in the graph shows how much |
| Bass for small speakers | Adds overtones of deep notes, so you hear them although the speaker cannot play them |
| Width | How far apart left and right are. Voices in the middle stay as they are |
| Headphone blend | Lets each ear hear some of the other side, as with speakers. Less tiring with headphones |
| Night | Evens out loud and quiet, so voices stay clear and effects do not wake anybody |
| Same loudness | Brings videos, music and calls to one loudness. Loud ones get quieter, quiet ones up to 10 dB louder, and the ups and downs inside the music stay. After a big jump to something quieter, it takes about ten seconds |
| Mono | Both sides play the same |
| Make room for boosts | A boost can push loud music past what a speaker can take. This turns everything down by as much, so it stays clean. Without it, a limiter catches the peaks |

Closing the window does not stop the equaliser. To have it after every login, choose **Start with the computer** in the menu at the top right. *Stop the equaliser and quit* is there too.

## Measuring a speaker

**Measure this speaker** plays a rising tone three times, listens with a microphone, and suggests a curve that evens out what arrives where you sit.

![What was heard, and what the suggested curve makes of it](images/speaker-eq-measure.webp)

Put the microphone, or the laptop, where your head usually is. Between the tones, move it a hand's width: echoes make holes that are different at every spot, and three spots together show what belongs to the speaker.

Take it as a starting point for your ears. Built-in microphones are not exact, above all in the highs, so highs are corrected less. With a measuring microphone, open its calibration file first. Lows the speaker cannot play are left alone, and holes are filled up only a little.

On the computer it was made on, a soundbar went from 4.6 dB of unevenness to 2.6 dB, measured again at the same spot with the curve switched on.

`speaker-eq measure` does the same in a terminal, and `speaker-eq measure --check` only listens, so you can compare before and after. `--save FILE` writes down what was heard.

## Settings for your headphones

[AutoEq](https://autoeq.app) has measured settings for thousands of headphones. Download one as *Equalizer APO ParametricEQ*, and open it with **Import** in the menu at the top right. Other files of Equalizer APO work if they use its usual filters.

## By command

Good for shortcuts of your desktop:

```sh
speaker-eq toggle                # on or off, for the speaker in use
speaker-eq preset "Clear voices"
speaker-eq next                  # the next preset
speaker-eq save curve.txt        # a file for Equalizer APO
speaker-eq status
speaker-eq autostart on          # start at every login
```

In Hyprland, for example: `bind = SUPER, E, exec, speaker-eq toggle`

## How it works

It needs PipeWire and WirePlumber 0.5 or later. WirePlumber puts it between all programs and the speaker. Your default speaker stays the same, and nothing in the settings of your system changes. If the equaliser stops for any reason, sound goes straight to the speaker again.

It adds about 2 ms of delay. When it is switched off, sound passes through unchanged, bit for bit. Speakers that never had an equaliser are left alone.

**Combined outputs**, which play on several speakers at once, are left as they are and play without the equaliser. A speaker that is part of one gets its equaliser while it is your output by itself.

It works with two channels, and stays away from outputs with more, so surround sound is not folded down.

Settings are in `~/.config/speaker-eq/settings.json`.
