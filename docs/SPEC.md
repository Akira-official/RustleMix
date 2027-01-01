# RustleMix specification

RustleMix is an original desktop app for Windows and Linux, in Rust, for game audio, clips, aim
practice and connected gear. SteelSeries GG 126.0.0 was studied to decide which
jobs the app should do. No code, artwork, text, presets, device specification
files, firmware or drivers from it are used or included here.

## Modules

| Module | Job | How it works |
| --- | --- | --- |
| Mixer | Default input and output pickers, master volume, volume and mute for every open app, four app groups, two-group balance | WASAPI sessions on every output; a level set for a silent app is kept until it makes a sound. Picking a default uses the undocumented Windows policy call |
| Whole computer | Sends all sound through the Play channel | Windows' default moves to a spare virtual output, which RustleMix captures and plays on the real one. The way back is saved first and used on stop, exit, crash (guard process) and next sign-in (RunOnce) |
| Sound | Play, Talk and Mic channels, each with a 10-band parametric EQ, tone controls, noise removal, gate, de-esser, compressor, loudness levelling, limiter, spatial sound (not Mic), presets, favourites and preset codes | Own DSP (`dsp.rs`, `clean.rs`, `studio.rs`); each channel captures one device and plays to another |
| Equaliser extras | Make changes easy to hear and undo | Gliding filters, smart bands, loudness matching (src/eq.rs), quick fixes, before/after view, Strength 0-200%, undo/redo, reset, Original toggle during playback, and Tune to my voice, which compares a short cleaned recording with average speech levels (src/tune.rs) |
| Look and motion | Black woven cloth with white controls, or a light theme; one light follows the mouse | Generated weave, lit edges, eased scrolling, knobs, faders and rack modules (src/app/skin.rs, src/app/parts.rs). Windows' own fonts. Motion has a switch and obeys the Windows animation setting |
| Steady live sound | No crackle when two devices drift apart or the computer is busy | Real-time audio threads, windowed-sinc rate conversion, and a 25-60 ms reserve that grows after a dropout (src/feed.rs) |
| RustleMix microphone | Lets Discord and other apps use the cleaned voice | Real mic, then the Mic channel, then VB-CABLE, whose recording end is renamed RustleMix and made the default input. Undone on stop, exit, crash and next sign-in, like whole-computer sound |
| Presets | 53 built-in starting points (23 Play, 8 Talk, 22 Mic), tuned for RustleMix from common mixing practice | `presets.rs`; tests check range and clipping, and an ignored test measures loudness and noise on real speech |
| Clips | Rolling replay buffer, save-last-N-seconds, gallery, trim | ffmpeg segments, stream copy on save |
| Aim | Reaction time test, sensitivity converter, target practice with score history | Own maths and own 2D range |
| Games | Find installed games, link a Play preset to a game | Steam and Epic manifests, process watch |
| Events | Local HTTP endpoint so games and scripts can trigger clips | Loopback only, JSON |
| Gear | List connected HID devices | Read-only enumeration |
| Updates | Find and install new versions | A small `update.json` attached to each release, SHA-256 check, swap by renaming, then the new program waits for the old one to close (src/update.rs). The old file is kept until the new one opens |
| Settings | Hotkeys, clip quality, storage folder, start with Windows | JSON file, HKCU Run key |

## Windows and Linux

Everything that differs sits behind the same names in `src/system/` (fonts, hotkeys,
startup, downloads, screen capture) and `src/mixer/` (devices and volumes).

| Job | Windows | Linux |
| --- | --- | --- |
| Volumes and devices | WASAPI sessions | `pactl`, which speaks to PulseAudio and PipeWire |
| Virtual devices | Found if installed (VB-CABLE, Steam) | Made when RustleMix opens, removed when it closes or crashes |
| Hotkeys | RegisterHotKey | X11 key grabs |
| Screen clips | Desktop duplication through ffmpeg | X11 capture through ffmpeg |
| Start at sign-in | Run key | Autostart entry |

## Deliberate limits

- **No virtual audio devices on Windows.** Those need a signed kernel driver. Each
  channel therefore needs a source device separate from its output, such as a
  spare output or a virtual cable the user installs. Apps set to their own
  output in Windows bypass whole-computer sound.
- **No writes to gear.** Lighting, button remapping and firmware need a protocol
  per device and the hardware to test on. A wrong write can brick a device.
- **No accounts, shop, news or giveaways.** These belong to the vendor's service.
- **Two kinds of noise removal.** "Voice AI" is a small neural network trained on
  speech (RNNoise, through the BSD-3-Clause `nnnoiseless` crate). It adds about
  20 ms, works at 44.1 and 48 kHz, and is for voices only. "Any sound" learns
  steady noise per frequency and adds about 11 ms.
- **Spatial sound is a stereo effect** (width, ear blending, early reflections).
  It does not decode surround channels into measured head positions.

## Safety rules

- Clip recording is off until the user turns it on. Whole-computer sound is on by
  default, but starts only when a real output is chosen and a spare one exists.
- The events endpoint binds to 127.0.0.1 and rejects oversized requests.
- An update is installed only after a click, only from this project's releases, and
  only when its checksum matches. This trusts GitHub and the account that publishes:
  releases carry no separate signature.
- Clip saving never deletes a finished clip; only buffer segments are recycled.
