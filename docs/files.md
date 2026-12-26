# Files, backup and removal

## Where Dropcord keeps its data

| System | Folder |
|---|---|
| Windows | `%LOCALAPPDATA%\dropcord` |
| Linux | `~/.local/share/dropcord` |
| Mac | `~/Library/Application Support/dropcord` |

Use another folder with `--data-dir` or the variable `DROPCORD_DATA_DIR`.

| File | Content | Secret |
|---|---|---|
| `host.json` | settings of sharing, engine key, relay token, devices and their limits | yes |
| `host.key` | identity of this computer as a provider | yes |
| `client.json` | providers you use, your keys for them, relay tokens, the order for automatic switching | yes |
| `app.json` | whether to [check for new versions](network.md#new-versions), created when you change it | no |
| `notices.json` | whether to notify you about [a slow relay](network.md#when-a-relay-slows-down) and when it did, created when needed | no |
| `shared.json` | tokens used by your devices, 90 days | no |
| `used.json` | tokens you used from others, 90 days | no |
| `status.json` | current state for `dropcord status` | no |

The files are not encrypted. On Linux and Mac, only your account can read them, and a folder that Dropcord creates opens only for you. An existing folder keeps its permissions. Never send the files to anyone. They contain no prompts and no answers.

Change settings in the window or with commands. If you edit `host.json` by hand and make a mistake, sharing reports it and keeps the previous settings.

## Backup and a new computer

1. On the old computer choose **Quit and disconnect** in Settings, or stop `dropcord serve`.
2. Copy the whole data folder to the same place on the new computer.
3. Install Dropcord there and start it.
4. If the engine has a different address there, correct it in Settings.

Invited devices then connect to the new computer without new links, because `host.key` is the identity they trust. **Never run both computers with the same files at once.** The relay delivers data only to the one that connected last.

If you lose `host.key`, all devices need new links. If you lose `client.json`, you need new links from your providers.

## Files in your agents

Connecting an agent adds [one file to its settings folder](apps.md#what-connect-changes). Disconnect deletes it.

## Installing

| System | Oldest version | Processor |
|---|---|---|
| Windows | 10 | Intel, AMD, ARM |
| Mac | macOS 11 | Apple, Intel |
| Ubuntu, Debian | Ubuntu 22.04, Debian 12 | Intel, AMD, ARM |
| Fedora, openSUSE | releases with WebKitGTK 4.1 | Intel, AMD, ARM |
| other Linux, command only | any | Intel, AMD, ARM |

An old computer can use a model from a faster one, it needs no graphics card. To share a model from a Mac you need an Apple processor, because oMLX runs only there.

All files are on the [download page](https://dropcord.localinference.eu/download/). The programs are not signed by a company that Windows and macOS know, so both ask before the first start. Download Dropcord only from our website or from our GitHub.

- **Windows:** you may have to confirm the file twice. First the browser can hold the download: in the list of downloads, Edge offers **Keep** under the three dots and Chrome **Download suspicious file**, and Edge may ask once more. Then run the installer. If you see **Windows protected your PC**, click **More info**, then **Run anyway**. If the browser does not let you keep the file at all, [download it in a terminal](https://dropcord.localinference.eu/download/#terminal).
- **Mac:** open the downloaded file and drag Dropcord to Applications. Open it there. When macOS says that it could not verify it, click **Done**. Then go to **System Settings**, **Privacy & Security**, scroll down, click **Open Anyway** and confirm with your password. macOS asks again after each new version you download.
- **Ubuntu and Debian:** `sudo apt install ./dropcord_*.deb`.
- **Fedora:** `sudo dnf install ./dropcord-*.rpm`. **openSUSE:** `sudo zypper install --allow-unsigned-rpm ./dropcord-*.rpm`.
- **Other Linux, servers, containers and sandboxes:** the `dropcord` command without a window. It is one file that needs no other packages.

To install without a browser, open **Or install it from a terminal** under your system on the [download page](https://dropcord.localinference.eu/download/). For a container or sandbox, also on a Mac, it is this one command:

```
curl -fsSL https://github.com/LOCALinference-eu/Dropcord/releases/latest/download/dropcord-linux-$(uname -m).tar.gz | tar -xz -C /usr/local/bin --strip-components=1 dropcord-linux-$(uname -m)/dropcord
```

If Windows says that **Smart App Control** blocked the program, there is no button to allow it. Use another computer, or ask your administrator. Turning this protection off lowers the security of the whole computer.

## Updating

Run the new installer over the old version. Your settings, devices and links stay. Dropcord tells you about [a new version](network.md#new-versions), but it does not install it by itself.

## Uninstalling

On Windows, uninstall Dropcord in the Windows settings. The uninstaller disconnects OpenCode, Codex and Claude Code, turns off the automatic start and removes the program. Then it asks whether to delete your data too. If you say no, everything works again after you install Dropcord again.

On Linux, disconnect agents first with `dropcord unconfigure <app>`. Then:

- **The app with a window:** turn off **Start when I sign in** in Settings, choose **Quit and disconnect** and run `sudo apt remove dropcord`, on Fedora `sudo dnf remove dropcord`, on openSUSE `sudo zypper remove dropcord`.
- **The command only:** stop the service and delete the program.

On a Mac, disconnect agents and turn off **Start when I sign in** in the window, choose **Quit and disconnect** in Settings and move Dropcord from Applications to the Trash.

On Linux and Mac your data folder stays. Delete it if you do not want to come back.
