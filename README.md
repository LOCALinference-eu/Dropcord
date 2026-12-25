# Dropcord

Share your local LLM with friends, colleagues or your own devices, free and encrypted.

Dropcord is an extension cord for AI models. Your computer or server runs the model, and others use it over the internet. You need no account and open no ports.

**[Download for Windows, Mac and Linux](https://dropcord.localinference.eu/download/)**

- **Encrypted between the two computers.** The relay in the middle cannot read it. Whoever runs the model can.
- **Invite links.** Each works for one device and only for the time you choose.
- **No telemetry.** The app only asks our website for the number of the newest version, and you can turn that off.
- **Limits and usage** for every device. You can remove any of them at any time or let its access end on a certain day.
- **Works with OpenCode, Codex, Claude Code** and most apps that accept an OpenAI-compatible address.
- **A window and a command.** Everything also works in a terminal, so an AI agent can set it up on a server.

## Status

Version 0.1.0 is the first public one. The engine we have tested is [Basalt](https://basaltllm.com). Dropcord also looks for Halogen, oMLX, llama.cpp, vLLM, LM Studio and Ollama, which we have not tried yet. The Mac and Linux apps passed automatic tests, but nobody has used them for long. If something does not work, please [open an issue](https://github.com/LOCALinference-eu/Dropcord/issues).

## Links

- [Website](https://dropcord.localinference.eu)
- [Help, step by step](https://dropcord.localinference.eu/help/)
- [Documentation](docs/): models and names, several providers, limits, network, API, error messages, commands
- [How it is secured](https://dropcord.localinference.eu/security/)
- [Run your own relay](relay/)
- [Build it from source](BUILDING.md)

## License

[MIT](LICENSE)
