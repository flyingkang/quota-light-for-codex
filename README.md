# Quota Light for Codex

[中文说明](./README.zh-CN.md)

Quota Light for Codex is an independent macOS menu bar app for monitoring Codex usage limits. It shows your 5-hour and weekly quota as a simple traffic-light status, refreshes in the background, and can notify you before usage gets too low.

This is a third-party tool. It is not affiliated with, endorsed by, or sponsored by OpenAI.

## Features

- Menu bar status for 5-hour and weekly Codex quota windows.
- Green/yellow/red status based on remaining quota.
- Optional macOS notifications when quota drops into warning or critical ranges.
- Local-first design: reads structured quota data from the locally signed-in Codex CLI.
- No credential collection, no analytics, and no third-party telemetry.

## How it works

The app connects to the local Codex CLI by running:

```sh
codex app-server --listen stdio://
```

On macOS, it tries common Codex CLI locations:

- `~/.local/bin/codex`
- `/opt/homebrew/bin/codex`
- `/usr/local/bin/codex`

You can also set a custom Codex CLI path in the app settings.

## Requirements

- macOS 12 or later.
- A local Codex CLI installation.
- A signed-in Codex CLI session.

## Usage

1. Install and sign in to the Codex CLI.
2. Open Quota Light for Codex.
3. The menu bar item shows a compact status, for example `5h 72% · W 41%`.
4. Click the menu bar item to open the detailed dashboard.
5. Open notification settings in the app and use the test notification once to grant macOS notification permission.

Default thresholds:

- Green: more than 30% remaining.
- Yellow: 11% to 30% remaining.
- Red: 10% or less remaining.

If the app cannot connect, the user is not signed in, or quota data is unavailable, the status turns gray and old values are clearly marked as stale.

## Mac App Store status

Quota Light for Codex is not currently suitable for Mac App Store distribution with its existing implementation.

The app is designed as a developer-tool companion and needs to launch the user's local Codex CLI and read Codex state from locations outside the Mac App Store sandbox, such as Homebrew or `~/.codex`. Apple's Mac App Store sandbox review does not grant the temporary filesystem exceptions required by this implementation.

Recommended distribution for public binaries is Developer ID signing and notarization, published through GitHub Releases or a project website.

## Development

Install dependencies:

```sh
pnpm install
```

Run the app in development mode:

```sh
pnpm tauri dev
```

If Rust is installed through Homebrew `rustup` and your current shell cannot find it, add it to `PATH` first:

```sh
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
```

## Validate

```sh
pnpm check
pnpm build
pnpm test
cd src-tauri
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
```

## Build

```sh
pnpm tauri build
```

The macOS app bundle is generated under:

```text
src-tauri/target/release/bundle/macos/Quota Light for Codex.app
```

## Privacy

Quota Light for Codex:

- Runs locally on your Mac.
- Uses your existing local Codex CLI session.
- Does not ask for or store your Codex credentials.
- Does not send quota data to this project's developer.
- Does not include analytics or telemetry.

## License

MIT License. See [LICENSE](./LICENSE).
