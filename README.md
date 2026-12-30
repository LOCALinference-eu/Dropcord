> [!IMPORTANT]
> **Dropcord has moved to [github.com/Dropcord-net/Dropcord](https://github.com/Dropcord-net/Dropcord) and [www.dropcord.net](https://www.dropcord.net/).** New versions, source code and issues are only there. This repository stays so that older versions of the app can update.

# Dropcord: share your local LLM, free and encrypted

Dropcord is a free, open source app that lets friends, colleagues or your own laptop use the AI model running on your computer. The connection is end-to-end encrypted, and you need no account, no port forwarding and no VPN.

Think of it as an extension cord for local AI. One computer runs the model, the others get an OpenAI-compatible address on `127.0.0.1` and use it as if the model were theirs.

**[Download for Windows, macOS and Linux](https://www.dropcord.net/download/)** · [Website](https://www.dropcord.net) · [Help](https://www.dropcord.net/help/) · [Documentation](docs/README.md) · [Report a problem](https://github.com/Dropcord-net/Dropcord/issues)

[![Latest version](https://img.shields.io/github/v/release/Dropcord-net/Dropcord?label=latest%20version&color=175c54)](https://github.com/Dropcord-net/Dropcord/releases/latest)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/share-dark.webp">
  <img src="images/share-light.webp" width="470" alt="Dropcord window sharing a local LLM with two invited devices">
</picture>

## Contents

- [What it is for](#what-it-is-for)
- [Features](#features)
- [Quick start](#quick-start)
- [Coding agents: OpenCode, Codex and Claude Code](#coding-agents-opencode-codex-and-claude-code)
- [Any app with an OpenAI-compatible API](#any-app-with-an-openai-compatible-api)
- [Supported engines](#supported-engines)
- [How it works](#how-it-works)
- [Security and privacy](#security-and-privacy)
- [Compared with Tailscale, ngrok, Cloudflare Tunnel and LM Link](#compared-with-tailscale-ngrok-cloudflare-tunnel-and-lm-link)
- [Run your own relay](#run-your-own-relay)
- [Questions and answers](#questions-and-answers)
- [Status](#status)

## What it is for

- **[Remote access to your home LLM](https://www.dropcord.net/remote-access/).** The model runs on the desktop with the GPU, you work on a laptop anywhere.
- **[Sharing with friends](https://www.dropcord.net/share-with-friends/).** Send one link to somebody without a graphics card and set how much they can use.
- **[A private LLM for a team or company](https://www.dropcord.net/team/).** One GPU server or mini PC in the office serves colleagues, also from home, with limits and token counts for each device.
- **[Coding agents](https://www.dropcord.net/coding-agents/).** Code on the laptop, compute on the desktop.
- **[Sandboxes, containers and CI jobs](https://www.dropcord.net/sandbox/).** An agent in Docker or in the cloud uses your own model with one command and no open port.
- **[GPU servers without a screen](https://www.dropcord.net/gpu-server/).** Everything works from the command line, so an AI agent can set it up for you.
- **[AI that does not depend on a cloud provider](https://www.dropcord.net/ai-sovereignty/).** Self-hosted models keep answering when a big service fails or changes its rules.

## Features

- **End-to-end encryption** between the two computers. The relay in the middle forwards data it cannot read.
- **Direct peer-to-peer connection** when the networks allow it, a relay when they do not. It works behind NAT and CGNAT, because both sides connect outwards.
- **Invite links.** Each works for one device, once, and only for the time you choose.
- **Limits for each device:** tokens per day, requests per minute, length of an answer, requests at once, and the day when the access ends.
- **Usage statistics** by model and by device, kept only on your computers.
- **Request queue**, so that several people can share one GPU fairly.
- **Models from several people side by side**, each under its own name.
- **Automatic switching** to another provider when one is not available. You choose who is in the order.
- **Only the model you choose is shared.** If several engines run on the computer, you choose the engine too. Nobody can load, delete or change your models, or reach anything else on your network.
- **Pause at any time**, share only at certain hours, and pause automatically on battery.
- **Updates in one click.** On Windows and macOS, Dropcord can also update itself when nobody is using the model. The invited devices reconnect on their own.
- **A window and a command line.** Commands can answer in `--json` for scripts and agents.
- **No telemetry and no account.** The app only asks our website whether there is a new version, and you can turn that off.

## Quick start

### With the window

1. Install [Dropcord](https://www.dropcord.net/download/) on both computers.
2. On the computer with the model, choose **Share a model from this computer**, then **Invite device**, and copy the link.
3. On the other computer, choose **Use a shared model** and paste the link.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/use-dark.webp">
  <img src="images/use-light.webp" width="470" alt="Dropcord window using a local LLM shared from another computer">
</picture>

### On the command line

On the computer or server that runs the model:

```
dropcord setup --relay netcup
dropcord serve
```

`netcup` is one of the free relay servers. `dropcord relays` lists all of them, the closest first. While `serve` is running, create a link in another terminal:

```
dropcord pair "Anna" --valid-for 7d --tokens-per-day 5000000
```

On the computer that will use the model:

```
dropcord connect "<link>"
```

All commands are in the [command line reference](docs/commands.md). If an AI agent is doing this for you, let it start with `dropcord guide`.

## Coding agents: OpenCode, Codex and Claude Code

Dropcord connects these agents to the shared model by adding one separate file. Your own settings, accounts and other models stay untouched.

| Agent | Connect it | Use the model |
|---|---|---|
| [OpenCode 2](https://www.dropcord.net/opencode-local-llm/), [OpenChamber](https://openchamber.dev) | `dropcord configure opencode` | `/models`, then the model with the name of the provider, for example **flash-next (Tom)** |
| [Codex](https://www.dropcord.net/codex-claude-code-local-llm/) | `dropcord configure codex` | `codex --profile dropcord` |
| [Claude Code](https://www.dropcord.net/codex-claude-code-local-llm/) | `dropcord configure claude` | `claude --settings "<path to the file>"` |

In the window it is one click on **Connect**. OpenChamber is built on OpenCode, so connect OpenCode and choose the model there. The engine has to support the Responses interface for Codex and the Messages interface for Claude Code. Anthropic does not support Claude Code with other models, so an update may break it. More in [Apps and agents](docs/apps.md).

## Any app with an OpenAI-compatible API

Editors, chat apps, [ONLYOFFICE](https://www.dropcord.net/onlyoffice-local-ai/), [n8n](https://www.dropcord.net/n8n-local-llm/) and scripts that accept a custom OpenAI-compatible provider need these values:

| Setting | Value |
|---|---|
| Base URL | `http://127.0.0.1:11435/v1` |
| Model | `auto` |
| API key | any text, it is not checked |

```
curl http://127.0.0.1:11435/v1/chat/completions \
  -H "Content-Type: application/json" \
  -d '{"model": "auto", "messages": [{"role": "user", "content": "Hello"}]}'
```

`auto` means the model that is loaded right now, so nothing has to change in your apps when the provider loads a different one. Dropcord passes on chat completions, completions, responses, Anthropic messages and embeddings, as long as the engine supports them. Details are in the [API reference](docs/api.md).

## Supported engines

Dropcord does not run models itself. It finds the inference engine you already use and shares the model it has loaded.

| Engine | Typical hardware | State |
|---|---|---|
| [Basalt](https://www.dropcord.net/basalt-remote-access/) | NVIDIA | tested |
| [Gufo](https://github.com/gufo-org/gufo) | AMD Ryzen AI, such as Strix Halo | detected, not tested yet |
| oMLX | Mac with Apple silicon | detected, not tested yet |
| llama.cpp, vLLM, LM Studio, Ollama | various | detected, not tested yet |
| another server with an OpenAI-compatible API | | enter its address, not tested yet |

If you try one that is not tested yet, please [tell us how it went](https://github.com/Dropcord-net/Dropcord/issues).

## How it works

```
your app  →  Dropcord  →  encrypted connection  →  Dropcord  →  engine with the model
      your laptop         direct or by relay         the other computer
```

1. Both computers connect outwards, so the router needs no changes and the engine stays closed to the internet.
2. A relay server helps them find each other. Then they talk directly if the networks allow it. In the same home or office network, the prompts do not leave it.
3. If a direct connection is not possible, the data goes through the relay, still encrypted.

The connection is built on [iroh](https://github.com/n0-computer/iroh) and the QUIC protocol. Dropcord is written in Rust and its window uses [Tauri](https://tauri.app). More about ports, proxies and timeouts is in [Network](docs/network.md).

## Security and privacy

- **Whoever runs the model can read what you send to it.** It could not answer otherwise. Connect only to people you trust.
- **The relay** sees the IP addresses, the time and the amount of data, never the content.
- **Invited devices** reach only the model requests, not your files, network or the settings of the engine.
- **Removing a device** ends its access at once, even in the middle of an answer.
- **Dropcord does not save** prompts or answers.

Nobody independent has audited Dropcord yet. Read [what it protects and what it does not](https://www.dropcord.net/security/) and [what our servers and website learn about you](https://www.dropcord.net/privacy/). If you find a security problem, [report it privately](SECURITY.md).

## Compared with Tailscale, ngrok, Cloudflare Tunnel and LM Link

| | What others can reach | What the other person needs |
|---|---|---|
| Port forwarding | your engine, open to the internet unless you add a login | the address |
| ngrok, Cloudflare Tunnel | a public address, which you have to secure yourself | the address and the login |
| Tailscale | the computer you share, narrowed down by rules you write | an account and the app |
| LM Link | models in LM Studio, on devices you own | LM Studio on each device |
| **Dropcord** | the model you have loaded, only for devices you invited | the app and your link |

Tailscale is the better choice if you also need files or remote desktop, a tunnel if you are building a public service, and LM Link if you use LM Studio on all your own devices. The [full comparison](https://www.dropcord.net/compare/) has sources.

## Run your own relay

The relays in the app are free, only for Dropcord and with fair use limits. We look after them ourselves, under these [short terms](https://www.dropcord.net/relay-terms/). If you would rather depend on nobody, run your own on a [small VPS](https://www.dropcord.net/relay-hosting/):

- [Private relay with a token](https://www.dropcord.net/self-hosted-relay/) for you or your company, with files in [relay](relay/README.md)
- [Relay open to everyone](https://www.dropcord.net/open-relay/), with limits against abuse, including the domain and HTTPS

## Questions and answers

### How do I use my local LLM from another computer?

Install Dropcord on both, share the model on the first one and paste the invite link on the second one. Your apps then use `http://127.0.0.1:11435/v1` on the second computer.

### Can I access Ollama or LM Studio remotely without opening a port?

That is what Dropcord is made for: the engine keeps listening only on its own computer. It looks for both on their usual ports, but we have tested only Basalt so far.

### Is it safe to share a local LLM over the internet?

Safer than opening the port of the engine, because many engines ask for no password. With Dropcord only invited devices get in, only to the model, and the way between is encrypted. The owner of the computer with the model can still read the prompts.

### Does the other computer need a GPU?

No. It only sends requests and receives answers, so an old laptop is enough.

### Does Dropcord split one large model across several computers?

No. Each request is answered by one computer that has the whole model.

### How many people can share one GPU?

It depends on the model and the card. Requests wait in a queue, and you can limit each device.

### Can I use it from a phone?

No, and no phone app is planned.

### Is it really free, also for companies?

Yes. The app is under the MIT license, and there is no price per token, because the model runs on your own hardware.

## Status

Dropcord is young and new versions come out often. See the [latest version](https://github.com/Dropcord-net/Dropcord/releases/latest) and [what is new](CHANGELOG.md). If something does not work, please [open an issue](https://github.com/Dropcord-net/Dropcord/issues).

It runs on Windows 10 or newer, macOS 11 or newer, Ubuntu 22.04 or newer, Debian 12 or newer, Fedora and openSUSE, on Intel, AMD and ARM processors. The command without a window runs on any Linux.

## Documentation

- [Models and names](docs/models.md), [apps and agents](docs/apps.md), [several providers](docs/providers.md)
- [Sharing, invites and limits](docs/sharing.md), [network](docs/network.md), [API](docs/api.md)
- [Error messages](docs/errors.md), [files, backup and removal](docs/files.md), [commands](docs/commands.md)
- [Build it from source](BUILDING.md)

## License

[MIT](LICENSE)
