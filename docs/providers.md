# Several providers

You can use models from as many people and computers as you like. Each one is a **provider** with its own invite link and its own address on your computer.

## Addresses

| Provider | Address |
|---|---|
| the first one you add | `http://127.0.0.1:11435/v1` |
| the second one | `http://127.0.0.1:11436/v1` |
| the next ones | the first unused number |

[Automatic switching](#automatic-switching) has one more address, chosen in the same way when you turn it on. An address is chosen once and never changes afterwards. After you forget a provider or turn switching off, the number can be used again. The window shows the address under **Use in an app**, the command line in `dropcord hosts`.

## Names

A provider is saved under the name of their computer. If the name is already taken, a number is added, for example `Office` and `Office 2`. On the command line you can choose your own name with `dropcord connect "<link>" --name tom`.

The name is only yours, the provider does not learn it. It shows in the window and in brackets after the model in your apps, for example `flash-next (Tom)`.

### Renaming

You can change the name at any time, for example once you see where it shows:

- **In the window:** open the menu at the model and choose **Rename**.
- **On the command line:** `dropcord hosts --rename Office Tom`.

The connection stays, you need no new link, and the model you chose in an app stays chosen. OpenCode shows the new name within about 10 seconds, Claude Code the next time you start it. The names in commands, for example `dropcord-office`, stay as they are.

## Two providers with the same model

- They stay separate. In the window you see the same model twice, **From Tom** and **From Office**.
- Your apps cannot see whose model it is, only the address differs.
- Dropcord does not check whether it is really the same model. [Nobody can tell from the outside](models.md#is-it-really-that-model).

## Several providers in one agent

OpenCode, Codex and Claude Code can use **all your providers side by side**. Open **Use in an app** at each provider you want there and click Connect. Connecting another one never replaces the previous ones.

| Agent | How you tell the providers apart |
|---|---|
| OpenCode | the name is in brackets after the model, for example **flash-next (Tom)** and **flash-next (Office)**, in the list and at the model you chose |
| Codex | each provider has its own command, for example `codex --profile dropcord` and `codex --profile dropcord-office`. In `/status` you see the same name as the provider |
| Claude Code | each provider has its own command with its own settings file. In `/model` you see **Dropcord (Tom)** |

- In commands, the first provider you connect is `dropcord` and the next ones have their name added, for example `dropcord-office`. These names do not change later.
- When a provider loads a different model, only the name of the model at that provider changes. OpenCode takes it over within about 10 seconds, the others stay as they are.
- **Disconnect** removes only that one provider from the agent.
- The window shows it as **used by OpenCode** under the model.
- On the command line it is `dropcord configure opencode Office` and `dropcord unconfigure opencode Office`. Without a name, `unconfigure` removes all of them.

In other apps you can add each provider separately, with its own address.

[Automatic switching](#automatic-switching) is one more item in the same list.

## Automatic switching

Your apps get one more address. Behind it are the providers you choose, in the order you choose. A request goes to the first one that can answer.

**It is off until you turn it on.** Whoever answers can read what your app sends, so Dropcord never adds anybody by itself, not even a provider you connect later. Choose only people you trust with everything your apps send.

To turn it on, you need at least two providers:

- **In the window:** click **Switch automatically when one is not available**, tick the providers and move them into order.
- **On the command line:** `dropcord backup "Office" "Home"`. Then `dropcord connect` without a name connects all of them, and `dropcord configure <app>` without a name uses the common address.

Agents that were connected to one of the chosen providers get **Automatic switching** as one more choice, the providers themselves stay there too. Choose it in OpenCode with `/models` as **Automatic switching**, for Codex and Claude Code the window shows its command. When you turn switching off, this choice disappears. An agent that would have none of the chosen providers left gets the first one. In other apps enter the new address yourself.

### When it switches

| What happens at the first provider | What Dropcord does |
|---|---|
| Computer off or offline, sharing paused, no model loaded, engine not running | The request goes to the next one right away. If that is noticed only after the request was sent, it is sent again to the next one |
| The connection is lost before the answer begins | After about 5 seconds of silence the same request goes to the next one |
| The connection is lost in the middle of an answer | The answer breaks off, because another model could not continue it. The next request goes elsewhere |
| Daily limit or requests per minute used up | The next one answers, until the limit resets. Dropcord tries again at least every 10 minutes |
| Too many requests at the same time | Only the extra request goes to the next one, your conversation stays |
| The engine is busy for more than 5 minutes | The request goes to the next one |
| The request itself is wrong, for example longer than the context | Your app gets the error. It would end the same way elsewhere |

If nobody can answer, your app gets [`no_provider_available`](errors.md#errors-in-your-app) with the reason for each provider.

A provider who lost the connection may still compute the answer for a few seconds, so its tokens can count towards your limit there.

### When it returns to the first one

After 5 minutes without requests. Until then your work stays with the provider that took over, even if the first one is back. Agents send the whole conversation with every request, and a different computer has to read it all from the beginning, which can take minutes. The window and `dropcord connect` show who answers now and why the others are skipped.

### What your app sees

- One model named `auto`. The list of models describes the one that would answer now.
- **The shortest context** of all chosen providers. If one has 262,144 tokens and another 65,536, the app counts with 65,536, so that the conversation fits everywhere. A provider whose engine does not report the context counts as 32,768. For long tasks, use the big one at its own address.
- Another model answers differently and may be weaker. It may also not accept images.
- Exact model names work only with providers who have that model loaded. A provider who shares [only exact names](models.md#exact-names), without `auto`, is skipped.

Requests are not divided to make things faster. One provider answers as long as it can.

## When a provider is not available

This applies to a provider at its own address. Nothing switches there: if the provider turns the computer off, your app gets an error. To avoid that, turn on [automatic switching](#automatic-switching).

| What happens | What your app gets |
|---|---|
| The provider disappears while you are not asking for anything | Nothing. Dropcord notices within 15 seconds and shows it in the window |
| You send a request while they are away | Dropcord waits a moment for them, at most about 15 seconds, then returns [`provider_unreachable`](errors.md#errors-in-your-app) |
| The provider disappears in the middle of an answer | The answer breaks off. Send the request again |
| They paused sharing | [`sharing_paused`](errors.md#errors-in-your-app) with a time to try again |
| They come back | Dropcord connects by itself within 30 seconds, or right away when an app sends a request |

You lose nothing from the conversation, your app keeps it. Until the provider is back, switch the agent to another one as described above.

## Forgetting a provider

**Forget** in the window removes the provider from this computer, also from automatic switching, and disconnects the agents that used it. If only one provider would be left in the order, switching turns off and its agents stay with that one. On the command line, `dropcord hosts --remove <name>` does the same. The provider still sees your device in their list until they remove it. To come back, you need a new invite link.

## Usage

If a provider set limits for you, the window shows them under the model, for example **1.2M of 5M tokens today**. `dropcord hosts` and `dropcord status` show them too. The numbers update within 10 seconds, a day starts at midnight UTC. A provider with an older version of Dropcord does not send its limits, but they still apply.

`dropcord usage` and the Usage page show tokens for each provider and model separately. The provider counts them and sends you your part.
