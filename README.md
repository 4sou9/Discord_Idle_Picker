# Discord Idle Picker

Show games as "Playing" on Discord without running them.

![Screenshot](01.png)

## Features

- Pick up to 32 games from about 19,000 Discord-detectable titles
- Search, favorites and filters
- Dummy processes stop with the app and leftovers are cleaned up

## Getting Started

Requires Windows 10/11 and the Discord desktop app (plus Steam for Steam-detected games).

1. Download the installer (`-setup.exe`) from [Releases](../../releases) and run it. If there is a `-portable.zip`, you can extract that and run the EXE inside instead
2. Launch Discord Idle Picker
3. Check the games you want to show
4. Click the play button

## Before You Install

### What it does to your PC

- **Files**: the installer writes to `%LOCALAPPDATA%\Discord Idle Picker`. Settings and the game list are kept in `%APPDATA%\com.discordidlepicker.app`, and dummy programs and WebView2 window data in `%LOCALAPPDATA%\com.discordidlepicker.app`.
- **Steam games**: only while such a game is started, a dummy program is placed in its Steam folder. For a game that is not installed, a temporary folder is created, along with an app manifest and a registry value that are removed once Discord has detected the game. Existing files are never overwritten.
- **Discord**: it reads Discord's local log to see whether a game was detected. It does not sign in, read your token or modify Discord.
- **Network**: it downloads the public list of detectable games from `discord.com`, at most once a day unless you refresh it. The installer downloads Microsoft WebView2 if your PC does not have it.
- **Permissions**: administrator rights are not needed.

Because it starts small programs named after games, antivirus software may flag it by mistake.

### Checking the download

The app is not code-signed, so Windows may show "Windows protected your PC". You do not have to take the file on trust:

- **SHA-256**: compare the output of `Get-FileHash <file>` in PowerShell with the value GitHub shows next to the file on the release page.
- **Build origin**: releases with a `SHA256SUMS.txt` are built by [GitHub Actions](.github/workflows/release.yml) from the source in this repository. Confirm it with the [GitHub CLI](https://cli.github.com/):

  ```powershell
  gh attestation verify Discord.Idle.Picker_<version>_x64-setup.exe --repo 4sou9/Discord_Idle_Picker
  ```

If both match and you trust this repository, choose **More info** → **Run anyway**. PCs with Smart App Control turned on may block the app without offering that choice. Turning Smart App Control off just for this app is not recommended.

### Removing it

Uninstall it from Windows **Settings → Apps**, and tick the option to delete app data to remove your settings too. For the zip version, delete the folder, `%APPDATA%\com.discordidlepicker.app` and `%LOCALAPPDATA%\com.discordidlepicker.app`.
