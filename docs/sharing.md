# Sharing, invites and limits

## Settings

| Setting | Default | Applies |
|---|---|---|
| Engine address | found automatically | when sharing starts again |
| Engine API key | none | when sharing starts again |
| Model, only for engines that do not report it | none | right away |
| Relay server | you choose it at the start | when sharing starts again, [invited devices move by themselves](network.md#changing-the-relay) |
| Access token, only for a private relay | none | when sharing starts again, [invited devices learn it](network.md#a-new-token-of-a-private-relay) |
| Display name of your own relay | none | only in new links |
| Name of this computer | the computer name | only in new links |
| Requests at once from everyone | 4 | when sharing starts again |
| Hide my IP address | off | when sharing starts again |
| Share while on battery | off | right away |
| Share only at certain times | off, so any time | right away |
| [My own use goes first](#your-own-use-first) | off | right away |
| [Show notifications](#notifications) | on | right away |
| [Start when I sign in](#when-sharing-runs) | on after you first share or add a model, off in version 0.1.0 | at the next sign-in |
| [Check for new versions](network.md#new-versions) | on | right away |

The window restarts sharing for you when you save. On the command line restart `dropcord serve`.

## Finding the engine

Dropcord looks at the usual ports on the same computer, for example 8080 (Basalt, Gufo, llama.cpp before October 2026), 8000 (vLLM, oMLX), 1234 (LM Studio) and 11434 (Ollama). It asks only for the list of models, and leaves out engines that have none.

If several engines are running, you choose one of them. The window lists each with its model and offers the one with a loaded model first. On the command line, choose it with `--engine`. If the chosen engine has more models, you also choose the model, and the loaded one is offered first. If you choose a model that is not loaded, the engine loads it when you start sharing, which can take a few minutes. You can choose another engine later in Settings. The API key of the previous engine is not sent to the new one, so enter a new key if it needs one.

If your engine runs elsewhere, enter its address, for example `192.168.1.20:8000`. Newer versions of llama.cpp use port 9931, so enter `127.0.0.1:9931`. Dropcord does not encrypt the way between those two computers.

## Invite links

- One link connects **one device, once**. For another computer create another link.
- It works for 10 minutes, 1 hour, 1 day, 7 days or 30 days. The command line accepts any time from `1m` to `30d`. The default is 1 day.
- It is **shown only once**. Dropcord keeps just a fingerprint of it.
- The time limits only how long the link can be used. After pairing, the device keeps its access until you remove it, or until [the day you choose](#when-the-access-ends).
- A link nobody used in time stays in the list as **expired** for 7 days, then it disappears. It never works again. Its name is free, so you can create a new link for the same device. In the window, **Create a new link** keeps the name and the limits.
- Two devices cannot have the same name. A name can have up to 64 characters.
- The link contains the name of your computer, its public key, the address of the relay, a one-time secret and, for a private relay, its token. It does not contain your IP address.

The exception is a link used by [`dropcord sandbox`](commands.md#dropcord-sandbox). It works again in every fresh sandbox until you remove the device, because a sandbox saves nothing. Treat it like a password.

## Limits of a device

There are none by default, except for 2 requests at once. Devices you invited with an older version keep what they had.

| Limit | What exactly counts | When it is reached |
|---|---|---|
| Tokens per day | input and output tokens since midnight UTC | new requests are refused until midnight UTC |
| Requests per minute | requests in the last 60 seconds | refused, the error says how long to wait |
| Tokens per answer | output tokens of one answer, usually including thinking | the engine ends the answer there |
| Requests at once | running and waiting requests of the device | refused, try again in a second |

- The device sees its own limits and what it used today, not those of others.
- A changed limit applies within a second. The device does not need a new link.
- The daily limit is checked **before** a request. An answer in progress finishes, so the total can end slightly above the limit.
- An agent sends the whole conversation with every step. One small task in OpenCode used 32 thousand tokens in our test. For a whole day of coding, allow millions.

## When the access ends

You can give somebody access only for a time, for example for a month. Choose the day under **Access ends** when you create the link, or later in the limits of the device. On the command line:

```
dropcord pair "Anna's laptop" --ends 30d
dropcord devices set "Anna's laptop" --ends 2027-01-31
dropcord devices set "Anna's laptop" --ends never
```

- With a date, the access works **until the end of that day**, by the clock of the computer that shares. A time such as `12h` or `30d` is counted from now.
- After that, new requests get [`access_ended`](errors.md#errors-in-your-app). An answer in progress finishes.
- The device stays in the list. When you choose a later day or none, it works again right away without a new link.
- The device sees until when it has access.
- This is not the time in which the link has to be used. A link can work for a day and give access for a year.
- By default the access does not end.

## The queue

The setting **Requests at once from everyone** says how many requests your engine gets at the same time. The others wait in the order they came, for up to 5 minutes. After that they get [`queue_timeout`](errors.md#errors-in-your-app).

If your engine has its own setting for parallel requests, use the same number. 
## Your own use first

Your own apps talk to the engine directly, so Dropcord does not see their requests. With **My own use goes first** in Settings, or `dropcord setup --owner-first true`, it asks the engine before each request from others whether it works on something that did not come from Dropcord. While it does, the request waits.

- They continue when the engine has done nothing for you for 3 seconds. A coding agent makes short breaks between requests, and those do not let the others in.
- The wait counts into the 5 minutes of the queue. After that they get [`queue_timeout`](errors.md#errors-in-your-app).
- Answers that already started are not interrupted.
- The first request of yours after a longer break may meet an answer that is already running.
- **The engine must report what it is doing.** Basalt does, at `/v1/status`. Dropcord also understands `/slots` of llama.cpp, which we have not tried yet. With other engines the setting has no effect, and Dropcord says so.

If you do not want to share at all for a while, [pause sharing](#pausing) instead.

## Notifications

The system shows a short message when

- a new device used its invite link,
- a device used up its tokens for today,
- sharing paused because the computer runs on battery,
- [a relay server is slow](network.md#when-a-relay-slows-down).

You get the same message at most once a day, and none about devices and battery while you are looking at the window. Click a message to open Dropcord. To turn them all off, clear **Show notifications** in Settings. Only the app with a window shows them.

## Pausing

| | Answers in progress | New and waiting requests | Access |
|---|---|---|---|
| Pause everyone | finish | refused with `sharing_paused` | stays |
| Pause one device | finish | refused with `device_paused` | stays |
| On battery | finish | refused with `sharing_paused` | stays |
| Outside the [set times](#share-only-at-certain-times) | finish | refused with `sharing_paused` | stays |
| Remove a device | end at once | refused | gone, a new link is needed |

Reasons apply together: plugging the computer in does not cancel a pause you made yourself. The others learn that sharing is paused, not why.

## Share only at certain times

In Settings, turn on **Share only at certain times** and choose one time range and the days. On the command line:

```
dropcord setup --share-hours 18:00-08:00 --share-days mon,tue,wed,thu,fri
```

- The times follow the clock of the computer that shares, including summer time. Check the time zone on a server, it is often UTC.
- A range over midnight belongs to the day when it **starts**. Friday from 18:00 to 08:00 ends on Saturday morning.
- The same start and end means 24 hours. Only days without hours mean whole days, so `--share-days sat,sun` shares all weekend.
- Sharing starts and ends by itself, `serve` or the window just has to be running. At the end, answers in progress finish.
- To share outside these times, turn the schedule off. **Resume** ends only a pause you made yourself. An empty value clears the setting: `--share-hours "" --share-days ""`.

## How tokens are counted

- The numbers come from your engine. Text it still has in its cache counts as input too, although it costs almost no work.
- If an answer is interrupted before the engine reports the numbers, Dropcord estimates them.
- Requests refused by Dropcord or by the engine do not count.
- The history covers 90 days, for each device and model. It contains only numbers, never text.
- Each device sees only its own numbers. The relay and the authors of Dropcord see none.
- A day starts at midnight UTC.

## When sharing runs

- Closing the window does not stop it. To open it again, start Dropcord again or use its icon near the clock, if your system shows one. **Quit and disconnect** in Settings or in the menu of the icon ends it.
- When the computer sleeps, sharing sleeps too. Set Windows not to sleep if others depend on it.
- After a restart it runs again when you sign in, if **Start when I sign in** is on. The window turns it on once, when you first share or add a model. If you turn it off, it stays off. Version 0.1.0 does not turn it on by itself, and an update from it changes nothing, so check it in Settings. On a server, run it as [a service](commands.md#dropcord-serve).
