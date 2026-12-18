# Build Sable Dock

## Windows x64

Use a recent stable Rust toolchain with Cargo, Visual Studio C++ build tools, and the Windows SDK including the resource compiler. Run these commands in a developer PowerShell window at the repository root.

```powershell
cargo build --release --locked -p sable-app --bin sable-dock
cargo test --release --locked -p sable-core local_usage
cargo test --release --locked -p sable-core offline_tests
cargo test --release --locked -p sable-core game_shortcut
cargo test --release --locked -p sable-app widgets::ai::tests
```

The executable is `target\release\sable-dock.exe`. The first build downloads the crates listed in `Cargo.lock`. Use `--frozen` for a build from a populated local cache. The executable has no dependency on a running Rust installation.

The Windows tests above use synthetic fixtures. The ignored `local_usage_live_check` and `local_game_targets` tests read the current user's logs and installed game metadata. Run those only when intentionally testing your own machine. Never post personal logs or unredacted test output to a public repository.

## Tested alternative toolchain

The first build used Rust and Cargo 1.100.1 for `x86_64-pc-windows-gnu` and LLVM-MinGW with Clang 23.1.8. Put both toolchains on PATH, using the Windows GNU Rust distribution with its self-contained linker for build helpers. Use Clang for the final link. The following PowerShell settings apply to the current window.

```powershell
$env:CC = 'x86_64-w64-mingw32-clang'
$env:AR = 'llvm-ar'
$env:RUSTFLAGS = '-C link-self-contained=yes'
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = Join-Path (rustc --print sysroot) 'lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained\x86_64-w64-mingw32-gcc.exe'
$env:CARGO_PROFILE_RELEASE_LTO = 'false'
$env:CARGO_PROFILE_RELEASE_OPT_LEVEL = '2'
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '12'
$env:CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_OPT_LEVEL = '0'
cargo rustc --locked --release -p sable-app --bin sable-dock -- -C linker=x86_64-w64-mingw32-clang -C link-self-contained=yes
```

For this toolchain the test executables also need the Clang linker. Compile each with `cargo rustc --locked --release --tests -p sable-core -- -C linker=x86_64-w64-mingw32-clang -C link-self-contained=yes` and the equivalent command for `sable-app`. Run the resulting test executables with the filters above.

## Removing a local installation

Disable launch at login in Settings and quit using the dock menu or `.\sable-dock.exe --quit`. Confirm the Windows taskbar is back. If you installed an optional sign-in task, remove the matching `Sable Dock - <Windows username>` entry in Task Scheduler after checking its action points to this installation. Then remove the application folder and its shortcut. Local preferences and saved items live separately in `%APPDATA%\SableDock`. Back up any notes and layouts you want before removing a profile.
