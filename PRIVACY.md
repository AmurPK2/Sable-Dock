# What stays on this machine

Sable Dock has no provider sign-in flow, account updater, remote widget polling, automatic web search or usage-reporting service. A standard build does not change Windows Firewall rules.

## Local usage

When you enable local log access, the dock reads JSONL files under `.codex\sessions` and `.claude\projects` in the Windows user profile. The logs can contain private messages. The reader must scan file bytes to locate usage records. It does not extract message bodies for display, copy transcripts, or open credential files. It skips reparse points and offline placeholders. Paths, byte offsets, hashed deduplication keys and counters are held in memory. The UI receives totals and timestamps, plus numeric quota information if recorded. Switching the setting off stops further reading and clears the in-memory index.

The reader prefers Codex's last reported usage and ignores repeated cumulative counters. It separates cached input and avoids adding reasoning output a second time. Claude streams can repeat a message. The reader retains one usage vector per hashed message and request pair. These are estimates. Rewritten histories, forks, unsupported formats or an interrupted write can affect a count. A complete line over 4 MiB is skipped. Removing or editing source logs can change the next result.

## Other local data

- Preferences, layout, pins, optional notes and other local state live under `%APPDATA%\SableDock`. This can include sensitive information such as file paths, clipboard pins or usage history, depending on enabled features. Windows profile sync and backup settings are outside the dock's control.
- The dock uses Windows APIs for features such as app switching, previews, media, network status and optional clipboard history. Some features need access to local window titles, icons or clipboard content. Disable unwanted widgets and shortcuts in Settings.
- Programs opened through the dock, Windows components and other software can use their own network connections. The local reader cannot change how Codex, Claude Code or other clients send information when you use them.
- Keep databases, logs, exported layouts, screenshots, credentials and unrelated installers out of public issue reports and repositories.

## Optional Windows outbound block

Run this from an elevated PowerShell window **in the permanent folder of the executable** if you want a separate Windows Firewall rule. The rule applies to this path, including the taskbar guardian that uses the same executable. Check existing rules before adding another one.

```powershell
$exe = (Resolve-Path -LiteralPath '.\sable-dock.exe').Path
New-NetFirewallRule -DisplayName 'Sable Dock - Offline only (outbound)' -Program $exe -Direction Outbound -Action Block -Profile Any
```

Moving the executable requires updating its rule. This does not isolate other applications. See [Windows Firewall rules](https://learn.microsoft.com/en-us/windows/security/operating-system-security/network-security/windows-firewall/configure).
