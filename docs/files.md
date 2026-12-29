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
| `app.json` | whether to [check for new versions](network.md#new-versions) and the version whose news you have seen | no |
| `update` | folder with a downloaded update, deleted at the next start | no |
| `notices.json` | whether to show [notifications](sharing.md#notifications) and when it last did, including names of devices that reached their limit | no |
| `autostart-decided` | empty, says that **Start when I sign in** was already turned on or off once | no |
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
- **Mac:** open the downloaded file and drag Dropcord to Applications. Open it there. The first time, macOS refuses and you have to [allow it](#the-first-start-on-a-mac).
- **Ubuntu and Debian:** `sudo apt install ./dropcord_*.deb`.
- **Fedora:** `sudo dnf install ./dropcord-*.rpm`. **openSUSE:** `sudo zypper install --allow-unsigned-rpm ./dropcord-*.rpm`.
- **Other Linux, servers, containers and sandboxes:** the `dropcord` command without a window. It is one file that needs no other packages.

To install without a browser, open **Or install it from a terminal** under your system on the [download page](https://dropcord.localinference.eu/download/). For a container or sandbox, also on a Mac, it is this one command:

```
curl -fsSL https://github.com/LOCALinference-eu/Dropcord/releases/latest/download/dropcord-linux-$(uname -m).tar.gz | tar -xz -C /usr/local/bin --strip-components=1 dropcord-linux-$(uname -m)/dropcord
```

If Windows says that **Smart App Control** blocked the program, there is no button to allow it. Use another computer, or ask your administrator. Turning this protection off lowers the security of the whole computer.

### The first start on a Mac

macOS refuses to open Dropcord, because it cannot check who made it. Close the message with **Done**, not with **Move to Trash**, and allow the app:

| System | Where |
|---|---|
| macOS 13 and newer | Apple menu, **System Settings**, **Privacy & Security**, scroll down to **Security**, **Open Anyway** |
| macOS 11 and 12 | Apple menu, **System Preferences**, **Security & Privacy**, the tab **General**, **Open Anyway** |

- **If macOS asks once more,** confirm it. Newer versions also want your password.
- **The button is there only after you have tried to open the app,** for about an hour. If you do not see it, open Dropcord again.
- **On a Mac in another language** the names are translated, see the table below.
- macOS asks again after each new version you download yourself.

The same in other languages, for macOS 13 and newer:

| Language | Where in the Apple menu | Button |
|---|---|---|
| Chinese, simplified | 系统设置, 隐私与安全 | **仍要打开** |
| Chinese, traditional | 系統設定, 隱私權與安全性 | **強制打開** |
| Czech | Nastavení systému, Soukromí a zabezpečení | **Přesto otevřít** |
| Danish | Systemindstillinger, Anonymitet & sikkerhed | **Åbn alligevel** |
| Dutch | Systeeminstellingen, Privacy en beveiliging | **Open toch** |
| Finnish | Järjestelmäasetukset, Tietosuoja ja suojaus | **Avaa kuitenkin** |
| French | Réglages Système, Confidentialité et sécurité | **Ouvrir quand même** |
| German | Systemeinstellungen, Datenschutz & Sicherheit | **Dennoch öffnen** |
| Greek | Ρυθμίσεις συστήματος, Απόρρητο και ασφάλεια | **Άνοιγμα οπωσδήποτε** |
| Hungarian | Rendszerbeállítások, Adatvédelem és biztonság | **Megnyitás mindenképp** |
| Italian | Impostazioni di Sistema, Privacy e Sicurezza | **Apri comunque** |
| Japanese | システム設定, プライバシーとセキュリティ | **このまま開く** |
| Korean | 시스템 설정, 개인정보 보호 및 보안 | **그래도 열기** |
| Norwegian | Systeminnstillinger, Personvern og sikkerhet | **Åpne likevel** |
| Polish | Ustawienia systemowe, Prywatność i ochrona | **Otwórz mimo to** |
| Portuguese, Brazil | Ajustes do Sistema, Privacidade e Segurança | **Abrir Mesmo Assim** |
| Portuguese, Portugal | Definições do Sistema, Privacidade e Segurança | **Abrir** |
| Romanian | Configurări sistem, Intimitate și securitate | **Deschideți oricum** |
| Russian | Системные настройки, Конфиденциальность и безопасность | **Все равно открыть** |
| Slovak | Systémové nastavenia, Súkromie a bezpečnosť | **Otvoriť aj tak** |
| Spanish | Ajustes del Sistema, Privacidad y seguridad | **Abrir igualmente** |
| Swedish | Systeminställningar, Integritet och säkerhet | **Öppna ändå** |
| Turkish | Sistem Ayarları, Gizlilik ve Güvenlik | **Yine de Aç** |
| Ukrainian | Системні параметри, Приватність і безпека | **Все одно відкрити** |

All names come from [the guide of Apple](https://support.apple.com/guide/mac-help/open-a-mac-app-from-an-unknown-developer-mh40616/mac), where you can also choose your language.

## Updating

When there is [a new version](network.md#new-versions), the window shows it at the top. Your settings, devices and links stay.

**With one click**, from version 0.2.0 on. **Update now**:

1. downloads the list of files from our website and checks its signature. The app accepts only a list signed with our key,
2. downloads the file for your system from GitHub and compares its size and SHA-256 with the signed list,
3. waits for answers in progress, 3 minutes at most. New requests get [`sharing_paused`](errors.md#errors-in-your-app) meanwhile,
4. installs the new version and opens it. On Linux your system asks for the administrator password, before step 3.

If you use a model from someone else, your apps lose the connection for the moment when Dropcord restarts. If anything fails, the previous version stays and the window says what happened.

**Automatically**, from version 0.2.9 on, on Windows and macOS. Dropcord asks once and you can change it in Settings under **Install new versions automatically**. It takes the same steps when all of this is true:

- nobody has used a model through this computer for 10 minutes, neither you nor the people you share with. An app that only loads the list of models does not count,
- the window is closed. Dropcord opens again without it,
- the version was released at least two days ago, so we can take back one with a mistake. A security fix does not wait, and neither does a version that your relay server requires.

If the download fails, Dropcord tries again after a day. If the installation fails, it does not try the same version again by itself. On Linux the system asks for a password, so you get a notification instead and click **Update now**.

**By hand**, run the new installer over the old version. You need this for the update from 0.1.0, for the ZIP version for Windows and for the command on a server. The button is also missing if you use another data folder or if `pkexec` is missing on Linux.

After an update the window shows **what is new**, including the versions you skipped. All of it is in Settings under **What is new**, or in `dropcord updates --notes`.

## Uninstalling

On Windows, uninstall Dropcord in the Windows settings. The uninstaller disconnects OpenCode, Codex and Claude Code, turns off the automatic start and removes the program. Then it asks whether to delete your data too. If you say no, everything works again after you install Dropcord again.

On Linux, disconnect agents first with `dropcord unconfigure <app>`. Then:

- **The app with a window:** turn off **Start when I sign in** in Settings, choose **Quit and disconnect** and run `sudo apt remove dropcord`, on Fedora `sudo dnf remove dropcord`, on openSUSE `sudo zypper remove dropcord`.
- **The command only:** stop the service and delete the program.

On a Mac, disconnect agents and turn off **Start when I sign in** in the window, choose **Quit and disconnect** in Settings and move Dropcord from Applications to the Trash.

On Linux and Mac your data folder stays. Delete it if you do not want to come back.
