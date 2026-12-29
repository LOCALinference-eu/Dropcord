# Network

## What has to be allowed

| Who | Direction | What | Needed |
|---|---|---|---|
| Provider and client | out | TCP 443 (HTTPS) to the relay server | always |
| Provider and client | out | UDP | only for direct connections, which are usually faster |
| Whoever runs a relay | in | TCP 80 and 443, UDP 7842 | on the relay server only |

Nothing has to be opened on your router, neither for the provider nor for the client. The address of the relay is shown in Settings and in the invite dialog. The free servers are [Netcup.com](https://www.netcup.com/en/server/vps-lite?ref=502765) in Germany, `dc00.localinference.eu`, [VPS.cz](https://vps.cz/) in Czechia, `dc01.localinference.eu`, and [CentrixNodes.net](https://billing.centrixnodes.net/aff.php?aff=164&gid=43) in the USA, `dc02.localinference.eu`. We look after all of them.

Local addresses never leave the computer: the engine keeps its own port and apps on the client use `127.0.0.1:11435` and higher.

## Direct or through the relay

Dropcord tries both and uses a direct connection whenever it can. It can change during a conversation and your apps do not notice. The window shows which one is in use:

| Shown | Meaning |
|---|---|
| connected directly | data goes between the two computers, in the same network it does not leave it |
| connected through the relay | encrypted data passes through the relay server |
| ms | the way to the other computer and back, measured every 5 seconds |

In a direct connection the two computers see each other's IP address. **Hide my IP address** in the provider's settings, or `--relay-only` on the client, sends everything through the relay.

## Company networks and proxies

- Dropcord respects `HTTPS_PROXY`, `ALL_PROXY` and `NO_PROXY`. SOCKS proxies are not supported.
- If the proxy inspects HTTPS traffic with its own certificate, set `SSL_CERT_FILE` to that certificate. The proxy still cannot read your prompts and answers. It can read the token of a private relay.
- If only certain addresses are allowed, add the address of the relay with port 443.

## New versions

Dropcord has no telemetry: it does not measure how you use it and sends no statistics or crash reports.

Dropcord reads `https://dropcord.localinference.eu/version.json`, a small file with the number of the newest version. This is the only thing it asks our website for by itself.

| Who asks | When |
|---|---|
| the app and `dropcord serve` | after they start and then once a day. If the website cannot be reached, again in an hour |
| the window | when you open it, at most once in 5 minutes, and when you click **Check for updates** at the bottom of Settings |
| `dropcord status` | each time you run it. It waits 2 seconds at most |
| `dropcord updates` | each time you run it. It waits 10 seconds at most |
| `dropcord connect` and `dropcord sandbox` | never |

- The request contains nothing about you, your version or your models. The website sees your IP address, like with any visit.
- Nothing is downloaded or installed until you click [Update now](files.md#updating) or allow automatic updates. If there is no answer, Dropcord says nothing and works as before.
- To turn it off, clear **Check for new versions** in Settings, or run `dropcord updates --check false`. Both change the same setting. A running `dropcord serve` stops asking too. The button **Check for updates** works even then, because you ask yourself.
- In a company network, allow `dropcord.localinference.eu` with port 443, or turn the check off. The proxy settings above apply here too.

## Limits of the free servers

After 1 GB in 24 hours from one address, the server slows that address down to 50 kB per second. It does not cut anybody off. The limits may change. They apply only to the free servers, to each of them separately. If that is not enough, [run your own relay](https://dropcord.localinference.eu/self-hosted-relay/), where you decide and there is no daily limit by default. If you need a server for it, see [where to rent one](https://dropcord.localinference.eu/relay-hosting/).

## When a relay slows down

Dropcord tells you when a server from the list slows somebody down. It never says so in advance or about a direct connection, which has no such limit.

| Cause | Who is slow | When it ends |
|---|---|---|
| a lot of data from one address in 24 hours | everyone behind that address | by itself within a day |
| the server used up its data for the month | everyone who uses the server | when the next month starts |

- **Both sides see it**, because a slow connection of one side makes the answers slow on the other. The message says whose connection it is.
- **In the window** there is a message on the main page, and the icon near the clock has an orange dot for as long as it lasts.
- **The system shows one notification**, at most once a day for each server. To turn it off, clear [Show notifications](sharing.md#notifications) in Settings.
- **On the command line** it is among the `warnings` of `dropcord status`. With `--json`, `relay_slowed` lists the `relay`, `who` (`null` means this computer) and the `cause`, `address` or `server`.

The two sides tell each other over their encrypted connection. Dropcord reads the state of a server from the list at the address where the server reports its load. Your own relay has no such limit, so nothing is asked there.

## Changing the relay

Only the provider chooses the relay. You can change it at any time, and invited devices **do not need new links**:

1. Change the server in Settings, or run `dropcord setup --relay <id or address>` and restart `dropcord serve`.
2. Your computer can now be reached through both servers. A device that connects gets the new address, checks that it works and saves it. An answer in progress is not interrupted.
3. When the last device has moved, Dropcord stops using the old server by itself.

- **Keep the old server running until then**, 90 days at most. The main page and `dropcord status` say who is still missing. A device that did not connect in that time needs a new link.
- An invite link nobody has used yet works too. The device moves right after pairing.
- If a device cannot reach the new server, it stays on the old one and tries again at the next connection.
- **Stop waiting** in the window, or `dropcord setup --forget-old-relay`, ends the move at once. Whoever is still on the old server then needs a new link.
- A [sandbox](commands.md#dropcord-sandbox) saves nothing, so it cannot remember the new server. Create new links for sandboxes before the move ends.
- A device with an older version of Dropcord that cannot move yet needs an update first.

### A new token of a private relay

It works the same way, as long as the relay accepts both tokens for a while. How to set that up is in the [guide to your own relay](https://dropcord.localinference.eu/self-hosted-relay/#new-token). If the relay stops accepting the old token before a device connects, the device needs a new link.

## Times

| What | How long |
|---|---|
| An unresponsive other side counts as disconnected | 15 seconds |
| A request waits for a lost connection | 10 seconds, or 15 if the loss was not noticed yet |
| Pause between attempts to connect | 1 second at first, 30 at most |
| A request waits in the queue of the provider | 5 minutes |
| An app does not read an answer that is ready | 1 minute, then the answer ends |
| A request has to arrive complete | 2 minutes |
