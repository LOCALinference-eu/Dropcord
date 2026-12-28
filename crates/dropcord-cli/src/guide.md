# Dropcord guide for AI agents

Dropcord shares the AI model loaded on one computer with invited devices, over an end-to-end encrypted connection. No ports are opened. To share the model of this computer, start with "Set up sharing". To use a model that someone shares with this computer, go to "Connect apps to a shared model".

## Rules

- An invite link gives access to the model. Give it only to the person who asked for it. Do not write it to logs, tickets or shared files.
- Ask the owner before you invite, remove or pause anyone they did not mention.
- Pass secrets in the variables RELAY_TOKEN and ENGINE_API_KEY, never as options.
- Do not edit the files in the data folder. Use the commands.

## Reading the output

Add `--json` to any command except `serve` and `connect`. Success prints one JSON object to standard output and exits with 0. Failure prints `{"error": "..."}` to standard error and exits with 1. Wrong options exit with 2 and plain text. If the object has `warnings`, tell the owner.

## Set up sharing

1. `dropcord status --json`. If `ready` is true, sharing already works. Otherwise `problems` lists what is wrong, and `fix` says what to do. `configured` is false until `setup` has run.
2. `dropcord relays --json` lists the free relay servers with their countries, the one closest to this computer first (`ping` in milliseconds). Choose the one closest to the people who will use the model, or use the owner's own relay.
3. `dropcord setup --relay <id or https address> --json`. The engine on this computer is found automatically if it has a model. If several are found, the error lists them with their loaded models, choose one with `--engine 127.0.0.1:8000`.
4. If `shared_models` is empty although the engine has a model loaded, choose it: `dropcord setup --model <name> --json`.
5. Keep `dropcord serve` running. It works in the foreground until it is stopped, so run it as a background service under the same user who ran setup, on Linux as described below. If the Dropcord window is open on this computer, it shares by itself and `serve` is not needed.
6. Repeat `dropcord status --json` until `ready` is true.

## Run as a service on Linux

The download contains `dropcord.service`. No root rights are needed:

    mkdir -p ~/.local/bin ~/.config/systemd/user
    cp dropcord ~/.local/bin/ && cp dropcord.service ~/.config/systemd/user/
    systemctl --user daemon-reload && systemctl --user enable --now dropcord
    loginctl enable-linger

The last command keeps it running when nobody is logged in. After changing the settings, run `systemctl --user restart dropcord`. The output is in `journalctl --user -u dropcord`. Do not pass the relay token in the service file, `setup` has already saved it.

## Invite people

One link connects one device, once. Create a link for each device:

    dropcord pair "Anna's laptop" --valid-for 7d --json

- `link` is what you hand over. It is shown only once.
- `--valid-for` takes minutes, hours or days: `30m`, `24h`, `7d`. The default is `1d`, the most is `30d`. Choose a time in which the person will surely get to it.
- Limits are optional: `--tokens-per-day`, `--requests-per-minute`, `--max-output-tokens`, `--max-concurrent`. Coding agents use millions of tokens a day.
- `--ends 30d` or `--ends 2027-01-31` ends the access by itself, a date means until the end of that day. This is not `--valid-for`, which only limits how long the link waits for its first use. Without it the access lasts until the device is removed.
- The person installs Dropcord, chooses "Use a shared model" and pastes the link. On the command line it is `dropcord connect "<link>"`.
- When they have used it, the name moves from `invites` to `devices` in `dropcord devices --json`.
- If the link was lost but still valid, run `dropcord devices remove "Anna's laptop"`, then create a new one. Links that expired unused are in `expired_invites` for 7 days. They do not work and their name is free, so just create a new one.

## Several providers

`dropcord backup "Office" "Home"` gives apps one more address. Requests go to Office, and to Home when Office is off, paused or over a limit. Whoever answers can read what the apps send, so set this up only when the user names the providers. `dropcord backup --json` shows the `address` and `order`, or `null` when it is off, and `--off` turns it off. Without a provider name, `dropcord connect` and `dropcord configure` then use it. Restart a running `dropcord connect` after a change. Apps get the shortest context of all chosen providers.

## Connect apps to a shared model

This part runs on the computer that uses the model.

1. `dropcord status --json` lists in `providers` who this computer is paired with, the `address` of each, whether something is `serving` it, the `model` offered right now, your `limits` and what you used `today`. If the model cannot be used, `problem` and `fix` say why. On a computer that does not share (`configured` is false), `ready` is true when at least one provider can be used. If the list is empty, ask the user for an invite link and run `dropcord connect "<link>"`, or `dropcord connect` with the link in the variable `DROPCORD_LINK`, which keeps it out of the process list. Pairing in the Dropcord window works too.
2. The connection has to run. The Dropcord window keeps it running by itself, otherwise keep `dropcord connect` running in the background.
3. Read `<address>/models`, usually `http://127.0.0.1:11435/v1/models`. It shows the real name of the model, `context_length`, whether it accepts images and its reasoning levels, as far as the engine reports them. An empty list means the provider has nothing loaded now.
4. Set up each app the user asked for:

| Setting of the app | Value |
|---|---|
| Provider type | OpenAI compatible, custom or local |
| Base URL | the `address`. If the app adds `/v1` by itself, leave it out |
| Model | `auto`, it always means the model loaded right now |
| API key | any text, for example `dropcord`. It is not checked |
| Context length, if the app asks | `context_length` from step 3 |

- OpenCode 2, Codex and Claude Code: run `dropcord configure opencode`, `codex` or `claude`, nothing else. It adds one file and changes no settings of the user. With several providers, run it once for each one with its name: `dropcord configure opencode "Office"`. They stay side by side. `dropcord unconfigure <app> "Office"` removes one, without a name it removes all.
- OpenCode then offers the `model` that `configure --json` returns, `dropcord/auto` for the first provider and for example `dropcord-office/auto` for the next one. In its list they are named after the model and the source, for example `flash-next (Office)`. The user can change the name of a source at any time with `dropcord hosts --rename <name> <new name>`, nothing has to be set up again. Codex and Claude Code use the shared model only when started with the `command` that `configure --json` returns. Tell the user that command. Without it they work as before.
- Codex reports missing metadata for the model `auto`. That is expected. If it does not know the profile, it needs an update.
- Anthropic does not support Claude Code with other models. It works in our tests, but tell the user that an update may break it and that the cost it shows is not real.
- Other apps: look up in their documentation how the installed version adds a custom provider. Never invent a setting. If you cannot look it up, write only what you are sure of and tell the user what is not verified.
- Some apps want the provider in front of the model name. Aider, for example, uses `openai/auto` together with `OPENAI_API_BASE` and `OPENAI_API_KEY`.
- Apps that speak `/v1/chat/completions`, `/v1/responses` or `/v1/messages` work if the engine of the provider supports that interface. For `/v1/messages` the base URL is usually without `/v1`.
- Back up a settings file before you change it. Add a new provider next to the others and do not change the default model unless the user wants that. Never put the invite link into the settings of an app.
- The app has to send requests from this computer. Apps that send them through their own servers cannot reach the address.
- If the environment has `HTTP_PROXY`, add `127.0.0.1` to `NO_PROXY`.

5. Test every app with one short question. If it fails, try the address directly:

       curl <address>/chat/completions -H "Content-Type: application/json" -d '{"model":"auto","messages":[{"role":"user","content":"Say hi"}]}'

   If this works, the fault is in the settings of the app. Tell the user what you changed and where the backup is, and that whoever runs the model can read what the apps send.

## Use the model from a sandbox

This part runs on the other side, inside a sandbox, container or CI job whose agent needs the model. The Linux download is one file without dependencies. It needs no root rights, no writable disk and no open ports. Only `--app` writes one file to the settings folder of the agent.

1. The owner of the model creates a link for the sandbox: `dropcord pair "CI sandbox" --json`.
2. Store the link as a secret of the sandbox and pass it in the variable `DROPCORD_LINK`.
3. In the sandbox, start the agent through Dropcord:

       dropcord sandbox --app opencode -- opencode run -m dropcord/auto "<task>"
       dropcord sandbox --app codex -- codex exec --profile dropcord "<task>"
       dropcord sandbox --app claude -- sh -c 'claude --settings ~/.claude/dropcord.json -p "<task>"'
       dropcord sandbox -- <any command that reads OPENAI_BASE_URL>

It connects, waits for the model, runs the command with `OPENAI_BASE_URL` and `OPENAI_API_KEY` set, and exits with the same code. The model name is `auto`. Without a command it stays connected and serves `http://127.0.0.1:11435/v1`.

- Nothing is saved in the sandbox. The same link works again in the next fresh sandbox, until the owner removes the device. Treat it like a password.
- One link serves one sandbox at a time. For sandboxes that run together, create a link for each.
- The network has to allow HTTPS to the relay server, for the server Netcup.com it is `dc00.localinference.eu`, for VPS.cz `dc01.localinference.eu`, for CentrixNodes.net `dc02.localinference.eu`, port 443. Nothing else is needed. `HTTPS_PROXY`, `NO_PROXY` and `SSL_CERT_FILE` are respected.
- If the agent runs outside `dropcord sandbox` and the environment has `HTTP_PROXY`, add `127.0.0.1` to `NO_PROXY`.
- Set a daily token limit for the device, because nobody watches an agent in a sandbox.

## Look after it

- `dropcord devices --json`: who has access, whether they are connected, their limits and today's use.
- `dropcord devices set <name> --tokens-per-day 5000000`: change limits, 0 means no limit. Applies within a second. `--ends <30d, 2027-01-31 or never>` changes when the access ends, also after it has ended. The device needs no new link.
- `dropcord model --json`: the shared model in `shared_models` and the others the engine has in `other_models`. `dropcord model <name> --json` lets the engine load another one and shares it with everyone instead, their links stay. It can take minutes and it also replaces the model the owner works with, so ask first. One computer shares one model.
- `dropcord devices pause|resume|remove <name>`: one device.
- `dropcord pause --minutes 60`, `dropcord pause`, `dropcord resume`: everyone.
- `dropcord setup --share-hours 18:00-08:00 --share-days mon,tue --json`: share only at these times, by the clock of this computer. A range over midnight belongs to the day it starts. An empty value (`""`) removes the restriction. Outside these times `ready` is false.
- `dropcord usage --days 30 --json`: tokens by model and device.

- `relay_slowed` in `dropcord status --json`: the relay slows this computer (`who` is `null`) or somebody else down, because of a lot of data in 24 hours (`cause` is `address`) or because it used up its month (`server`). It passes by itself. If it happens often, offer the owner a relay of their own: https://dropcord.localinference.eu/self-hosted-relay/
- `update` in `dropcord status --json`: `null`, or a newer `version` with `notes` that say what is new. Tell the owner, and if `safety` is `true`, say that it fixes a security problem. Dropcord never updates itself. If the owner agrees, replace the program with the new one and restart it. The settings, devices and links stay.
- `dropcord updates --notes`: what is new in this version and in the previous ones.
- `dropcord updates --check false`: never ask the website about new versions.

Changes made with `setup`, except `--model`, `--share-on-battery`, `--owner-first`, `--share-hours` and `--share-days`, need a restart of `serve`.

## Change the relay

`dropcord setup --relay <new one> --json`, then restart `serve`. Paired devices need no new links: each learns the new relay when it connects. Until then this computer uses both.

- `moving_from` in `dropcord status --json` lists the `devices` and the number of `unused_links` that still depend on the old relay, and `until` when it stops, 90 days at most. Tell the owner that the old relay has to run until the list is empty.
- `dropcord setup --forget-old-relay` stops waiting. Devices that have not moved then need new links, so ask the owner first.
- Links used by `dropcord sandbox` cannot move, because a sandbox saves nothing. Create new ones.
- Changing only the token works the same way if the relay accepts both tokens until everyone has connected.

## Report a problem

If this guide and `dropcord status` do not explain a problem, offer the owner to report it at <https://github.com/LOCALinference-eu/Dropcord/issues>. Everyone can read it there, so ask before sending anything, and leave out invite links, relay tokens and prompts.
