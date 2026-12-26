# Dropcord documentation

This is the detailed reference: exact names, numbers, files and messages. For step-by-step instructions, see the [help](https://dropcord.localinference.eu/help/).

In these pages, the **provider** is the computer that runs the model and shares it. The **client** is the computer that uses it. One computer can be both.

## Contents

- [Models and names](models.md): what `auto` means, what happens when the model changes, context length, reasoning levels
- [Apps and agents](apps.md): how the model appears in OpenCode, Codex, Claude Code and other apps, and which files Dropcord writes
- [Several providers](providers.md): addresses, duplicate names, outages and automatic switching
- [Sharing, invites and limits](sharing.md): settings, links, limits, the queue, pausing, how tokens are counted
- [Network](network.md): ports, firewalls, proxies, direct and relayed connections, timeouts
- [API](api.md): supported addresses and what Dropcord changes in a request
- [Error messages](errors.md): every message your app can get and what to do about it
- [Files, backup and removal](files.md): where everything is stored, moving to a new computer, uninstalling
- [Commands](commands.md): the complete command line

## What has been tested

Dropcord is a new project, its first public version came out in December 2026. The tested combination is Windows on ARM64 as the provider, the Basalt engine, Windows and Linux containers as clients, and OpenCode 2.6, Codex 0.180 and Claude Code 2.1. Other engines and apps should work where this documentation says so, but they have not been tried yet. The Mac and Linux apps were installed and started automatically on clean computers, but nobody has used them every day yet.
