# Apps and agents

Every app talks to an address on its own computer, usually `http://127.0.0.1:11435/v1`. Dropcord carries the requests to the provider. It must be running on the client, but its window can be closed.

## What Connect changes

| Agent | File Dropcord adds | How you use the model |
|---|---|---|
| OpenCode 2, OpenChamber | `plugins/dropcord.js` | `/models`, then the model with the name of the provider, for example **flash-next (Tom)** |
| Codex | `dropcord.config.toml` | `codex --profile dropcord` |
| Claude Code | `dropcord.json` | `claude --settings "<path to the file>"` |

It is one new file for each provider. The next providers have their name in it, for example `dropcord-office.js`, and [work side by side](providers.md#several-providers-in-one-agent). Your own settings, accounts and other models are not touched. Disconnect deletes the file of that provider.

The file goes to the settings folder of the agent:

| Agent | Folder | Different if you set |
|---|---|---|
| OpenCode | `.config/opencode` in your home folder | `XDG_CONFIG_HOME` |
| Codex | `.codex` in your home folder | `CODEX_HOME` |
| Claude Code | `.claude` in your home folder | `CLAUDE_CONFIG_DIR` |

- **If you edit the file**, Dropcord no longer changes or deletes it and tells you. Delete it yourself and connect again.
- **If a file of that name already exists** and is not from Dropcord, it is left alone.
- On Linux and Mac these folders are in the same place, in your home folder.

## OpenCode

- **Model:** the real name and in brackets whose it is, for example **flash-next (Tom)**. The provider next to it is **Dropcord**. You can [rename the source](providers.md#renaming) at any time.
- **In settings and commands:** `dropcord/auto` for the first provider, `dropcord-office/auto` and so on for the next ones. These never change, so the model you chose stays chosen.
- **OFFLINE before the name**, for example **OFFLINE flash-next (Tom)**, means that the model cannot be used right now: the other computer is off, has no model loaded, or Dropcord is not running on yours. You see the last known model and its context length. The word disappears within about 10 seconds after the model is back.
- **Before the first connection** you see **OFFLINE Shared model (Tom)**.
- **OpenChamber**, the app built on OpenCode, needs nothing extra. Connect OpenCode and choose the model in OpenChamber.
- **Default model:** Dropcord does not change it. To start with the shared model, choose it in `/models` or run `opencode run -m dropcord/auto "<task>"`.
- **Versions:** OpenCode 2 is required. Version 1 would stop working with the file, so Dropcord refuses to connect it.
- **If the model is not in the list,** restart OpenCode after connecting.

## Codex

- The file is a separate profile. Plain `codex` works as before, with your account.
- Codex cannot show the real name of the model or whose it is. In `/status` you see the model `auto` and the provider from the command, for example `dropcord-office`.
- Codex says it has **no metadata for the model auto**. That is expected, the context length is in the profile.
- Web search is off in this profile, because it would have to run on the provider's computer.
- It needs a Codex version that knows profile files, at least 0.134. If it does not know the profile, update it.
- The provider's engine has to support the Responses interface.

## Claude Code

- The file is used only with `--settings`. Plain `claude` works as before, with your account.
- All model choices inside it (Opus, Sonnet, Haiku and subagents) lead to the shared model. In `/model` they are called **Dropcord (Tom)**.
- The **cost it shows is not real**. Nobody bills you for a shared model.
- Anthropic [does not support](https://code.claude.com/docs/en/llm-gateway) Claude Code with other models. It works in our tests, but an update may break it.
- It needs a model with a context of at least 64K tokens and an engine that supports the Messages interface.
- Dropcord cannot share a Claude subscription. It shares only models that run in an engine.

## Any other app

Look for a provider called OpenAI-compatible, custom or local.

| Setting | Value |
|---|---|
| Base URL | the address from the window. If the app adds `/v1` itself, leave it out |
| Model | `auto`. Apps that load the list of models by themselves can show it as `flash-next (Tom)` |
| API key | any text, it is not checked and never leaves your computer |
| Context length | the number shown next to the model |

- **ONLYOFFICE Desktop Editors** from version 10 work too, from Dropcord 0.2.5. In AI Tools add a model with the provider OpenAI Compatible. [Step by step](https://dropcord.localinference.eu/onlyoffice-local-ai/).
- **Web pages** cannot use the address, not even local ones opened in a browser. A desktop or server app can. A web interface works if its server part sends the requests.
- **Apps that send requests through their own servers** cannot reach an address on your computer.
- **A container on your computer** has its own `127.0.0.1`, so it cannot reach Dropcord outside. For an agent, run [`dropcord sandbox`](commands.md#dropcord-sandbox) inside it. For an app such as n8n or Open WebUI, run `dropcord connect` in a second container that shares its network, see [the Compose file](https://dropcord.localinference.eu/n8n-local-llm/#docker).
- **If you use a proxy** (`HTTP_PROXY`), add `127.0.0.1` to `NO_PROXY`.

## Agents and safety

An agent opens files and runs commands the model asks for. Whoever runs the model controls what it asks for. Connect an agent only to a provider you trust and let it ask you before it runs anything.
