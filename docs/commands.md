# Commands

Everything the window does also works on the command line, and both share the same settings. AI agents should start with `dropcord guide`.

## For every command

| Option | Meaning |
|---|---|
| `--json` | print one JSON object, for scripts and agents. Not for `serve` and `connect` |
| `--data-dir <folder>` | use other [settings](files.md), also `DROPCORD_DATA_DIR` |
| `--help` | describe the command |

A command that succeeds ends with code 0, a failure with 1 and a wrong option with 2. With `--json`, a failure prints `{"error": "…"}` to the standard error output. If the result contains `warnings`, read them.

Pass secrets in variables, because other users of the computer can see the command line: `RELAY_TOKEN`, `ENGINE_API_KEY`, `DROPCORD_LINK`.

### Rarely needed

| Option | For | Meaning |
|---|---|---|
| `--relay-token`, `--engine-key` | `setup` | the same as `RELAY_TOKEN` and `ENGINE_API_KEY`, but visible to other users of the computer |
| `--bind <ip:port>` | `serve`, `connect`, `sandbox` | local UDP address for direct connections, all by default |
| `--relay-ca <file>` | `serve`, `connect`, `sandbox` | certificate authority of a relay for testing |

## Sharing a model

### dropcord setup

Saves the settings and prints them. It changes only what you enter.

| Option | Meaning |
|---|---|
| `--relay <id or address>` | a server from `dropcord relays`, or the `https://` address of your own. Invited devices [move by themselves](network.md#changing-the-relay) |
| `--forget-old-relay` | stop waiting for devices that have not moved to the new relay yet |
| `--relay-name <name>` | name of your own relay shown to invited people |
| `--relay-only true` | [hide your IP address](network.md#direct-or-through-the-relay) |
| `--engine <ip:port>` | address of the engine, found automatically the first time |
| `--model <name>` | model to share if the engine does not report it, an empty value clears it |
| `--parallel <number>` | requests the engine handles at once, 4 by default |
| `--share-on-battery true` | share on battery too |
| `--owner-first true` | [your own use goes first](sharing.md#your-own-use-first), others wait |
| `--share-hours <from-to>` | share only at [this time of day](sharing.md#share-only-at-certain-times), for example `18:00-08:00`, an empty value means all day |
| `--share-days <days>` | share only on these days, for example `mon,tue`, an empty value means every day |
| `--name <name>` | name of this computer shown to others |

`--model`, `--share-on-battery`, `--owner-first`, `--share-hours` and `--share-days` apply right away, the rest after a restart of `serve`. The variables `RELAY_TOKEN` and `ENGINE_API_KEY` set the token of a private relay and the key of the engine.

### dropcord serve

Shares until you stop it. If the Dropcord window is running, it shares by itself and you do not need this command. On Linux, run it as a service with the file `dropcord.service` from the download:

```
mkdir -p ~/.local/bin ~/.config/systemd/user
cp dropcord ~/.local/bin/ && cp dropcord.service ~/.config/systemd/user/
systemctl --user daemon-reload && systemctl --user enable --now dropcord
loginctl enable-linger
```

The last line keeps it running when nobody is signed in. The output is in `journalctl --user -u dropcord`.

### dropcord status

Says whether sharing works. If not, it lists the problems and what to do. In `--json`, `ready` is `true` when everything works. `relay_slowed` says [whom a relay slows down](network.md#when-a-relay-slows-down) and `moving_from` which devices have not [moved to a new relay](network.md#changing-the-relay) yet. `update` is `null`, or it describes [a newer version](#dropcord-updates). It does not change `ready`.

It also shows every provider you use: its address, whether the window or `dropcord connect` serves it, the model offered right now and your [limits](sharing.md#limits-of-a-device). In `--json` they are in `providers`. The command only looks, it does not connect anything.

On a computer that only uses models of others, `ready` is `true` when at least one of them can be used. On a computer that shares, `ready` speaks only about sharing.

### dropcord relays

Lists the relay servers you can choose from, with their countries. The one closest to this computer is first, with its distance in milliseconds and its load. In `--json` they are in `ping` and `load`, and both are `null` when a server does not respond. The command also shows the address of [recommended services for your own relay](https://dropcord.localinference.eu/relay-hosting/).

### dropcord pair

`dropcord pair "Anna's laptop"` creates an invite link for one device.

| Option | Meaning |
|---|---|
| `--valid-for <time>` | `30m`, `24h` or `7d`, 1 day by default, at most `30d` |
| `--tokens-per-day <number>` | input and output together, since midnight UTC |
| `--requests-per-minute <number>` | requests in 60 seconds |
| `--max-output-tokens <number>` | longest answer |
| `--max-concurrent <number>` | requests at once, 2 by default |
| `--ends <when>` | [when the access ends](sharing.md#when-the-access-ends): `30d`, `12h`, a day like `2027-01-31`, or `never`, which is the default |
| `--model <name>` | [exact names](models.md#exact-names), can be repeated, `auto` by default |
| `--all-models` | whatever you share, also under its exact name |

For the first three limits, 0 means no limit.

### dropcord devices

| Command | Meaning |
|---|---|
| `dropcord devices` | list devices, limits, today's use, unused links and links that expired in the last 7 days |
| `dropcord devices set <name>` | change models and limits, with the same options as `pair` |
| `dropcord devices pause <name>` | stop one device, it stays paired |
| `dropcord devices resume <name>` | let it continue |
| `dropcord devices remove <name>` | remove the device or cancel its unused link |

Changes apply within a second.

### dropcord model

`dropcord model` shows which model is shared and which others the engine has. `dropcord model <name>` lets the engine load another one and shares it with everyone instead. Links and limits stay. It ends when the model is ready, which can take a few minutes. It works with [Basalt, oMLX and llama.cpp](models.md#when-the-provider-changes-the-model).

### dropcord pause and resume

`dropcord pause` stops sharing for everyone until `dropcord resume`. `dropcord pause --minutes 60` ends by itself.

## Using a shared model

### dropcord connect

`dropcord connect "<link>"` pairs with a provider and stays connected until you stop it. Next time run it without the link. If you have several providers, add the name, or set the order with [`dropcord backup`](#dropcord-backup) and connect to all of them at once. If the Dropcord window is running, it connects by itself.

| Option | Meaning |
|---|---|
| `--name <name>` | save the provider under your own name |
| `--listen <ip:port>` | address for your apps, only on this computer |
| `--relay-only` | never connect directly |

`--listen` and `--relay-only` are saved when pairing. Without a link they apply to that run only.

To keep the link out of the command line, put it in the variable `DROPCORD_LINK` and run `dropcord connect` alone. It pairs the first time and later connects to the same provider, so the variable can stay set. A link or name in the command takes precedence, and no other command except `dropcord sandbox` uses the variable.

### dropcord hosts

Lists the providers you use, the address of each, the backup order and, while it is connected, the limits they gave you and what you used today. `dropcord hosts --rename <name> <new name>` [renames](providers.md#renaming) one, also while it is connected. `dropcord hosts --remove <name>` forgets one. If an agent still points to it, the command tells you how to disconnect it.

### dropcord backup

Sets up [automatic switching](providers.md#automatic-switching).

| Command | Meaning |
|---|---|
| `dropcord backup` | show the order and the common address |
| `dropcord backup "Office" "Home"` | requests go to Office, and to Home when Office cannot answer. At least two names |
| `dropcord backup --off` | turn it off, connected agents keep the single providers |

If `dropcord connect` is running, start it again after a change. The window takes the change over by itself.

### dropcord configure and unconfigure

`dropcord configure opencode`, `codex` or `claude` [connects an agent](apps.md). If you have several providers, add the name: `dropcord configure codex tom`. Each one is [added next to the others](providers.md#several-providers-in-one-agent), and the command prints how to choose it. Without a name, the agent gets the common address from `dropcord backup`, if you set one. `dropcord unconfigure codex tom` removes one provider, `dropcord unconfigure codex` all of them. The context length is filled in within a few seconds while `dropcord connect` or the window is running. The agent has to be started at least once before, so that its settings folder exists.

### dropcord sandbox

For a container, cloud sandbox or CI job. It connects, waits for the model, runs your command and ends with the same code. It saves no keys.

```
dropcord sandbox --app opencode -- opencode run -m dropcord/auto "<task>"
```

| Option | Meaning |
|---|---|
| `DROPCORD_LINK` | variable with the invite link |
| `--app <app>` | connect `opencode`, `codex` or `claude`, can be repeated |
| `--wait <seconds>` | how long to wait for the model, 60 by default |
| `--listen <ip:port>` | local address, `127.0.0.1:11435` by default |

The command gets `OPENAI_BASE_URL` and `OPENAI_API_KEY`, but not the link. Without a command, Dropcord stays connected. Use one link for one running sandbox. More on [sandboxes](https://dropcord.localinference.eu/sandbox/).

## Both sides

### dropcord usage

Shows requests, input and output tokens by model and device or provider. `--days 7` limits it to a week, the default is 30 and the history has 90 days.

### dropcord updates

Asks our website and says whether there is a newer version than yours, or that the website did not answer. Nothing is downloaded or installed, [one-click and automatic updates](files.md#updating) are only in the window.

| Option | Meaning |
|---|---|
| `--check false` | never [ask our website](network.md#new-versions), also in the window |
| `--check true` | ask again, this is the default |
| `--notes` | also print what is new in this version and in the previous ones, in `--json` as `releases` |

`dropcord serve` prints the same line after it starts and then once a day. In `--json`, `update` has the `version`, the address of the `notes` that say what is new, and `safety`, which is `true` when the new version fixes a security problem in yours.

### dropcord guide

Prints instructions for an AI agent that sets up sharing or connects apps. It works without the internet.
