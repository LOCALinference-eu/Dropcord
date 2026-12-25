# Building Dropcord

Dropcord is written in Rust. The connection is built on [iroh](https://github.com/n0-computer/iroh), the window on [Tauri](https://tauri.app). Comments in the code are in Czech.

| Folder | Content |
|---|---|
| `crates/dropcord-core` | connection, pairing, limits, gateway to the engine |
| `crates/dropcord-cli` | the command `dropcord` |
| `crates/dropcord-desktop` | the window, its pages are plain HTML and JavaScript in `ui` |
| `deploy` | packages for each system and files for a relay server |
| `relay` | a relay with a token in Docker, with a guide |
| `tests` | tests of the whole connection and of the relay |

## The command

You need [Rust](https://rustup.rs) 1.91 or newer and a C compiler.

```
cargo build --release
cargo test
```

The result is `target/release/dropcord`.

## The window

On Linux, first install the [libraries for Tauri](https://v2.tauri.app/start/prerequisites/). Windows needs WebView2, which is part of Windows 11. You do not need npm.

```
cargo build --release -p dropcord-desktop
```

To try it without touching your own settings, set the variable `DROPCORD_DATA_DIR` to an empty folder.

## Packages

GitHub builds the released packages by [release.yml](.github/workflows/release.yml), which shows every step and the exact versions of the tools. The Linux packages need only Docker:

```
docker build -f deploy/linux/desktop.Dockerfile --output dist/linux .
docker build -f deploy/linux/Dockerfile --output dist/linux .
```
