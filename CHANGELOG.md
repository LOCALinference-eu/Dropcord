# What is new in Dropcord

## 0.2.9 (2026-12-29)

- **Dropcord can update itself.** On Windows and macOS it asks once whether you want that. It then installs a new version when nobody has used the model for 10 minutes and the window is closed, and the connection comes back by itself after a few seconds. A new version waits two days after its release, a security fix does not. Change it any time in Settings.
- **You learn about a new version without opening the window.** If the version waits for you, the system shows a notification. On Linux it always does, because the system asks for a password.
- **The free relay servers have written terms.** The link is where you choose a server. It also leads to what the servers see and for how long.

## 0.2.8 (2026-12-29)

- **Please update both computers.** The free relay servers will soon need version 0.2.8 or newer. Update the one that shares and the one that connects. Your links stay valid and nobody has to be invited again. Your own relay is not affected.
- **Dropcord says when it is too old.** If a relay server needs a newer version, the window and the command line tell you to update.
- **Linux: a security fix in a library.** Another program on the same computer could stop Dropcord's notifications. It could not reach your data.

## 0.2.7 (2026-12-28)

- **The closest relay server is offered first.** Dropcord measures how far each free server is and sorts the list by it. When you start sharing, the closest one is already chosen. If you share already, your server stays as it is. The command `dropcord relays` sorts them the same way and shows the milliseconds and the load.
- **Choose between several engines.** If more engines run on your computer, Dropcord lists them with their models and you choose the one to share, also later in Settings. If it has more models, you choose the model too, and the engine loads it if needed. The one with a loaded model is offered first and engines without any model are left out.
- **The right copy starts when you sign in.** If you first ran Dropcord from a ZIP file or moved it, Windows, macOS or Linux kept starting the old copy. Now the copy you run takes over by itself.

## 0.2.6 (2026-12-28)

- **A free relay server in the USA.** It is called CentrixNodes.net and it is in Buffalo, New York. If the model is used in America, choose it in Settings. From Europe the servers in Prague and Nuremberg are much closer. Devices you already invited learn about the change by themselves.

## 0.2.5 (2026-12-27)

- **Change the model you share.** Click Change model in the window and choose another one. Your engine loads it, everyone you invited gets it automatically, and nobody needs a new link. Requests that come in the meantime wait. It works with Basalt, oMLX and llama.cpp, on the command line it is dropcord model.
- **One computer shares one model.** It gets all the memory and power, so several people can use it at once and long conversations continue quickly. To share more models, share each from its own computer.
- **A second free relay server, in Prague.** It is called VPS.cz. The one in Nuremberg was called Test until now and its new name is Netcup.com. If you share a model, choose the closer one in Settings. Devices you already invited learn about it by themselves.
- **You see where each server is.** The list shows the city and the flag of the country. We look after all servers in it.
- **AI in ONLYOFFICE.** The AI Tools in ONLYOFFICE Desktop Editors can use a shared model. Choose OpenAI Compatible there and enter the address from Any other app.
- **Easier to get a relay server of your own.** Where you choose a server, there are links to where to rent one and how to set it up.

## 0.2.3 (2026-12-26)

- **You can see when a model is not available.** OpenCode and other apps that reload the list of models show OFFLINE before its name, for example OFFLINE flash-next (Tom), and take it away when the model is back. OpenCode also remembers the last known model and its context length, so it no longer shows 32K while the other computer is off.
- **OpenChamber works too.** It is built on OpenCode, so connect OpenCode and choose the model in OpenChamber.

## 0.2.2 (2026-12-26)

- **The model is listed under its real name with the person who shares it.** In OpenCode you now see for example flash-next (Tom) instead of auto. Other apps that load the list of models get the same name, and Claude Code shows Dropcord (Tom) in its list. The model you chose stays chosen.
- **Rename whoever shares a model with you.** Open the menu at the model and choose Rename, at any time. The new name also shows in your apps and nothing has to be connected again. On the command line it is dropcord hosts --rename.
- **Check for updates when you want.** There is a button at the bottom of Settings, and Dropcord also asks when you open its window. If you turned the regular check off, only the button asks.
- **Safer by default.** Websites in your browser cannot reach the address on your computer at all, a provider cannot redirect you to a server on your own computer, and names cannot contain invisible characters that imitate somebody else.

## 0.2.1 (2026-12-26)

- **Models from several people side by side.** Connecting OpenCode, Codex or Claude Code to a second person no longer replaces the first one. In OpenCode each of them is listed under their own name, for example Dropcord: Tom. If you connected more people before, open Use in an app at each one that is missing and click Connect once more.
- **Automatic switching is one more choice.** Turning it on adds Dropcord: Automatic switching to OpenCode. The people you connected before stay there too.

## 0.2.0 (2026-12-26)

- **Updates in one click.** When there is a new version, Update now in the window downloads it, checks its signature, waits for answers in progress and installs it. You still decide when.
- **What is new, right in the app.** After an update the window shows what changed, together with every version you skipped. The whole list is in Settings, or run dropcord updates --notes.
- **Your own work can go first.** Turn on My own use goes first in Settings, and requests from others wait while you use the model on this computer yourself. It works with engines that report what they are doing, for example Basalt.
- **More notifications.** Dropcord tells you when a new device connects, when a device uses up its daily tokens and when sharing pauses because the computer runs on battery.
- **Starts when you sign in.** Dropcord turns this on when you first share or add a model. If you turn it off, it stays off. If you already use Dropcord, nothing changes for you, see Start when I sign in in Settings.

## 0.1.0 (2026-12-25)

- The first public version. Share the AI model that runs on your computer with your other devices or with friends over an encrypted connection, without an account and without opening ports.
- Apps for Windows, Mac and Linux, and a command for servers, containers and sandboxes.
- OpenCode, Codex and Claude Code connect to a shared model in one click.
