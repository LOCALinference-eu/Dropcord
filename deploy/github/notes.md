Dropcord is an extension cord for local AI models: your computer runs the model, and your other devices or friends use it over an encrypted connection. No account, no open ports and no telemetry.

Tested on Windows and Linux. The engine we have tested is [Basalt](https://basaltllm.com). Dropcord also looks for Halogen, oMLX, llama.cpp, vLLM, LM Studio and Ollama, which we have not tried yet. The Mac app has passed automatic tests, but nobody has used it for long. If something does not work, please [open an issue](https://github.com/LOCALinference-eu/Dropcord/issues).

## Which file to download

| System | File |
|---|---|
| Windows 10 and 11, Intel or AMD | `Dropcord-{version}-windows-x64-setup.exe` |
| Windows 11, ARM | `Dropcord-{version}-windows-arm64-setup.exe` |
| macOS 11 or newer, Apple and Intel | `Dropcord-{version}-macos.dmg` |
| Ubuntu 22.04, Debian 12 and newer, Intel or AMD | `dropcord_{version}_amd64.deb` |
| Ubuntu 22.04, Debian 12 and newer, ARM | `dropcord_{version}_arm64.deb` |
| Fedora, openSUSE | `dropcord-{version}.x86_64.rpm` or `dropcord-{version}.aarch64.rpm` |
| Linux servers, the command without a window | `dropcord-linux-x86_64.tar.gz` or `dropcord-linux-aarch64.tar.gz` |

The ZIP files are for Windows without installing.

- **Windows:** if the browser warns you, choose to keep the file, and if Windows does, click **More info**, then **Run anyway**.
- **Mac:** the first time, allow it in **System Settings → Privacy & Security → Open Anyway**.

## Check the file

GitHub built these files from the source code of this version, installed each one on a clean computer and started it. `SHA256SUMS` lists their checksums. With the GitHub command line you can verify where a file comes from:

```
gh attestation verify <file> --repo LOCALinference-eu/Dropcord
```

[Help](https://dropcord.localinference.eu/help/) · [Documentation](https://dropcord.localinference.eu/docs/) · [How it is secured](https://dropcord.localinference.eu/security/)
