<img src="assets/rustlemix.png" width="88" alt="">

# RustleMix

Game sound, a cleaner mic, screen clips and aim practice in one app for Windows and Linux, written in Rust.

| System | Download | Then |
| --- | --- | --- |
| Windows 10 or 11, 64-bit | [RustleMix.exe](https://github.com/Akira-official/RustleMix/releases/latest/download/RustleMix.exe) | Put it in a folder you can write to, and open it |
| Linux, 64-bit | [RustleMix-linux-x86_64.tar.gz](https://github.com/Akira-official/RustleMix/releases/latest/download/RustleMix-linux-x86_64.tar.gz) | Unpack it and run `./install.sh`, or just run `./rustlemix` |

Later versions arrive inside the app.

**Want your RustleMix voice in Discord on Windows?** Also install the free VB-CABLE:
**[Download VB-CABLE](https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip)**
([official page](https://vb-audio.com/Cable/)), then follow [the steps below](#use-the-rustlemix-mic-in-discord).

![The Sound page: presets and the equaliser on black woven cloth](docs/screens/sound.jpg)

> Windows may show "Windows protected your PC" the first time, because the program has no paid
> signing certificate. Every release is built from this code by GitHub, and its checksum is on the
> release page.

## What it does

| Page | What it does |
| --- | --- |
| Mixer | Device pickers, a volume for every open app, four groups, Play/Talk balance |
| Sound | Play, Talk and Mic channels: whole-computer sound, a 10-band equaliser, 53 presets, voice noise removal, de-esser, compressor, loudness and spatial sound |
| Clips | Replay buffer, save by hotkey, loud moment or game event, trim |
| Aim | Reaction test, sensitivity converter and two drills |
| Games | Finds Steam and Epic games and links a Play preset to each |
| Gear | Read-only list of connected devices |
| Settings | Updates, colours, motion, hotkeys, clip folder, start with Windows |

Some features use free programs that you install yourself:

- **A RustleMix microphone for Discord** needs [VB-CABLE](#use-the-rustlemix-mic-in-discord) on Windows. Linux needs nothing extra.
- **Clips** need [ffmpeg](https://ffmpeg.org/download.html) on your PATH.

## Use the RustleMix mic in Discord

On Windows, install VB-CABLE first. On Linux, start at step 4.

1. [Download VB-CABLE](https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip) and
   unpack the whole zip.
2. Right-click `VBCABLE_Setup_x64.exe`, choose **Run as administrator**, then click **Install Driver**.
3. Restart the computer. If your sound is gone afterwards, choose your speakers or headphones again
   as the output device in Windows.
4. In RustleMix, open **Sound > Mic**, pick your real microphone, and click **Turn on my mic**.
5. In Discord, open **Settings > Voice & Video** and set **Input Device** to **RustleMix**. Turn off
   Discord's own **Noise Suppression**, because RustleMix already does that.

Keep RustleMix open while you talk. VB-CABLE is made by [VB-Audio](https://vb-audio.com/Cable/) and is
not part of RustleMix. It is donationware, so please support them if you find it useful.

## On Linux

RustleMix needs PipeWire or PulseAudio with `pactl` (the package `pulseaudio-utils`), on X11 also
`libxkbcommon-x11` (most desktops have it), and glibc 2.35 or newer, such as Ubuntu 22.04 or Fedora 36. A few things differ from Windows:

- Clips and global hotkeys need an X11 session. Wayland does not let apps do either this way.
- The Mixer sets each app's volume but cannot show how loud each app is.
- Only Steam games are found.

## Updates and privacy

RustleMix asks GitHub for the newest version twice a day, which you can switch off in Settings. An
update is installed only when you click, and only if the file matches the SHA-256 checksum GitHub
lists for it. There are no accounts and no tracking, and your sound and clips stay on your computer.

## Build it yourself

You need [Rust](https://rustup.rs), plus the Visual Studio C++ build tools with the Windows SDK on
Windows, or `libasound2-dev` and `pkg-config` on Linux.

    cargo build --release
    cargo test
    cargo test -- --ignored    # records the screen and uses real audio devices

[docs/SPEC.md](docs/SPEC.md) covers the design and its limits.

**To publish a version:** change `version` in `Cargo.toml`, add a section to `CHANGELOG.md`, run
`node scripts/third-party.mjs`, commit, then push a tag such as `v1.1.0`. GitHub builds and releases it.

## Licence

[Apache License 2.0](LICENSE). Libraries keep their own licences, listed in
[THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt).

RustleMix is an independent project. It is not connected to or endorsed by SteelSeries, VB-Audio,
Discord, Valve or Epic Games, whose names belong to them.
