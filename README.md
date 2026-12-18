<p align="center"><img src="crates/sable-app/resources/sable-dock.png" width="92" alt="Sable Dock mark"></p>

# Sable Dock

A compact liquid-glass dock for Windows with a local view of your coding activity. Pin apps, manage windows, launch games, and see Codex and Claude Code token counts without connecting a provider account.

**1.0.0 · Windows x64 · Native Rust and Direct3D 12**

## First run

1. [Build from source](BUILD.md) and put `sable-dock.exe` in a permanent folder. Keep the license notices with the app.
2. Open the executable. Review the launch-at-login and Windows taskbar settings. The default setup can hide the native taskbar completely.
3. To show usage, open **Settings → Local usage → Read local usage logs**. This switch starts off. Add the ChatGPT and Claude tiles from the widget picker if needed.
4. Click either tile for input, output, cache reads and cache writes. The first scan can take a while. The dock stays usable during the scan.

**Press Ctrl + Alt + Shift + R to bring back the Windows taskbar.** You can also run `.\sable-dock.exe --quit` from its folder. A second copy of the same executable watches for crashes and restores the taskbar. The optional Windows key and Alt+Tab handler also runs from this executable under the current user.

## What counts as usage

| Tile | Files on this PC | Figures |
| --- | --- | --- |
| ChatGPT | `%USERPROFILE%\.codex\sessions` | Codex tokens and a timestamped quota snapshot when the log contains an unexpired one |
| Claude | `%USERPROFILE%\.claude\projects` | Claude Code tokens, including subagents and cache creation |

The counters use local calendar days. Seven days includes today. Totals include cached tokens once and can be large in long sessions. A token total is neither a bill nor the percentage of a subscription used. The tiles cannot see chats that have no matching local logs, including activity on other devices.

The reader checks for new records every minute. It ignores unfinished lines until they are complete. Missing, rotated, very large or unsupported records can make totals incomplete. See [privacy and limits](PRIVACY.md).

## Launching apps

Pin local executables, Windows shortcuts and supported Steam or Epic game shortcuts. Sable Dock passes a validated game command to the registered launcher when you click. Browser and game clients have their own network access. Arbitrary web shortcuts, network shares and online-only placeholder files are excluded.

## Source

- `crates/sable-app` contains the dock, shortcuts, settings, widgets and Windows resources.
- `crates/sable-core` contains the usage reader, SQLite storage and Windows integration.
- `crates/sable-render` contains the GPU renderer and embedded fonts.
- `vendor/glyphon` contains the patched text renderer.

Sable Dock is an independent derivative of [Lucent Obsidian](https://github.com/Ayoub-Yone/Lucent-Obsidian) by Ayoub-Yone. The original MIT notice is retained. See [LICENSE](LICENSE) and [credits](CREDITS.md).
