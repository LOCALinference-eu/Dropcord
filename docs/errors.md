# Error messages

## Errors in your app

Errors have the same shape as those from OpenAI and Anthropic, so apps can show them. `Retry-After` says in how many seconds it makes sense to try again.

| Status | Code | Message | What to do |
|---|---|---|---|
| 400 | `invalid_request` | the field model is missing | set the model to `auto` |
| 400 | `invalid_request` | links to files are not allowed, send the content directly as data: | attach the image itself, not its address |
| 400 | `invalid_request` | remote MCP servers are not allowed | configure the MCP server in your agent, not in the request |
| 400 | `invalid_request` | a request can contain only one prompt | send the prompts one by one |
| 400 | `context_length_exceeded` | prompt is too long: … | shorten the conversation, most agents do it by themselves |
| 400 | `engine_error` | the provider's engine refused the request, it may not support something the app sent | try without images or tools, or ask the provider to look at the messages of their engine |
| 403 | `browser_refused` | requests from web pages are not allowed | use a desktop app, or a web app whose server part sends the requests. The address has to be `127.0.0.1` or `localhost`, another name is refused too. ONLYOFFICE Desktop Editors need Dropcord 0.2.5 or newer on the same computer |
| 403 | `device_not_allowed` | this device is not allowed | the provider removed your access, ask for a new link |
| 403 | `access_ended` | your access has ended, ask the provider to extend it | the provider gave you access [until a certain day](sharing.md#when-the-access-ends). When they extend it, it works again without a new link |
| 403 | `device_paused` | the provider paused access for this device | ask the provider |
| 404 | `model_not_found` | the model … is not offered, see /v1/models for the list | set the model to `auto`, or ask the provider to share that name |
| 404 | `not_found` | … is not available | the app uses a [path that Dropcord does not pass on](api.md#supported-paths), check whether the Base URL contains `/v1` exactly once |
| 408 | `request_timeout` | the request body did not arrive in time | send it again |
| 413 | `body_too_large` | the request is larger than 32 MB | send fewer or smaller attachments |
| 415 | `invalid_request` | the body must be uncompressed application/json | the app has to send JSON with the header `Content-Type: application/json` |
| 429 | `rate_limit_exceeded` | the daily token limit is used up | wait until midnight UTC, or ask for a higher limit |
| 429 | `rate_limit_exceeded` | too many requests per minute | wait as long as `Retry-After` says |
| 429 | `rate_limit_exceeded` | too many requests at the same time | run fewer agents at once, or ask for a higher limit |
| 500 | `engine_error` | the provider's engine failed to answer | the provider has to look at the messages of their engine |
| 502 | `provider_unreachable` | the provider is not connected right now, try again later | their computer is off or offline, see [several providers](providers.md#when-a-provider-is-not-available) |
| 502 | `engine_unavailable` | the provider's engine is not responding correctly | the provider has to start or check the engine |
| 503 | `model_not_loaded` | the provider has no model loaded right now | wait until they load one |
| 503 | `model_not_loaded` | the provider has not chosen a model to share yet | they have to choose the model in Dropcord |
| 503 | `model_not_loaded` | the provider does not share the model … right now | use `auto` |
| 503 | `sharing_paused` | the provider paused sharing, try again later | they need the model, are on battery, share only at certain times or are just updating Dropcord |
| 503 | `no_provider_available` | no provider can answer right now (…) | with [automatic switching](providers.md#automatic-switching), nobody in the order could answer. The brackets say why for each of them |
| 503 | `queue_timeout` | the engine is busy, try again later | too many people use it at once, or the provider [uses the model alone](sharing.md#your-own-use-first) |

Codes `context_length_exceeded` and `engine_error` stand for an error of the provider's engine. They keep its status, so it can also be a different one than in the table. The original text stays on the provider's computer, because it could describe that computer.

**Connection refused** means that nothing listens at the address. Start Dropcord on the same computer as the app and compare the number at the end of the address.

## When you use an invite link

| Message | What to do |
|---|---|
| the invite link is no longer valid, ask for a new one | It was already used, expired or was cancelled. If you did not use it, tell the person who sent it |
| the provider is not reachable, sharing must be running on their computer | They have to turn sharing on. The link is not used up, try it again |
| cannot reach the relay server … | Check the internet connection. A firewall has to allow [HTTPS to that address](network.md#what-has-to-be-allowed) |
| this version of Dropcord is too old for the relay server … | [Update Dropcord](https://dropcord.localinference.eu/download/). The link stays valid |
| the relay rejected the token | The private relay changed its token before this computer could [learn the new one](network.md#a-new-token-of-a-private-relay). Ask for a new link |

## When you share

`dropcord status` lists every problem with a solution. The window shows the same in plain words.

| Problem | What to do |
|---|---|
| sharing is not set up | `dropcord setup`, or choose Share a model in the window |
| sharing is not running | `dropcord serve`, or open the window |
| the engine at … is not responding correctly | start the engine, or correct its address |
| no model is loaded | load a model in the engine |
| the engine does not say which model is loaded | choose it in the window or with `dropcord setup --model <name>` |
| the relay is not reachable | check the internet connection, Dropcord keeps trying |
| this version of Dropcord is too old for the relay server | [update Dropcord](https://dropcord.localinference.eu/download/), nobody has to be invited again |
| the relay rejected the token | enter the current token of the private relay. If you use a free server and have version 0.2.7 or older, update Dropcord instead |
| sharing is paused | click the play button, or `dropcord resume` |
| the computer is on battery | plug it in, or allow sharing on battery |
| sharing is allowed only … | wait, or change the [schedule](sharing.md#share-only-at-certain-times) in Settings or with `dropcord setup --share-hours` |
| sharing with these settings is already running | the window and `dropcord serve` do the same, use only one of them |

## When you use a shared model

`dropcord status` lists these for each provider.

| Problem | What to do |
|---|---|
| not connected, nothing is running at its address | open the Dropcord window, or run `dropcord connect` |
| the provider does not answer | sharing must be running on their computer, Dropcord keeps trying |
| the provider has no model loaded | wait until they load one |

## When you connect an agent

| Message | What to do |
|---|---|
| this needs OpenCode 2, you have version … | update OpenCode |
| … has no settings folder here, start it once first | start the agent once, it creates the folder, then connect again |
| choose a provider: … | you have several, add the name at the end of the command |
| … was not created by Dropcord or was edited, so it was left unchanged | delete that file if you do not need it, then connect again |
| a backup needs at least two different providers | name two or more saved providers, each only once |
| cannot listen on 127.0.0.1:… | another program uses the port, or Dropcord already runs in a window. Close one of them |

## Report a problem

If nothing here helps, [tell us on GitHub](https://github.com/LOCALinference-eu/Dropcord/issues/new?template=bug.yml). In the app, open **Settings** and click **Report a problem** at the bottom, the version is then filled in for you. You need a GitHub account.

Write what you did, what you expected and the whole message. Everyone can read it, so never include invite links, relay tokens or your prompts.
