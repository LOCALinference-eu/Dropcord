# Models and names

## The name auto

By default a provider shares one model under one fixed name, `auto`. It means **the model that is loaded in the provider's engine right now**.

| Where | What you see |
|---|---|
| Dropcord window | the real name, for example `flash-next` |
| OpenCode | **flash-next (Tom)**, the real name and [whose it is](providers.md#names) |
| OpenCode settings and commands | `dropcord/auto` |
| Codex, Claude Code | `auto`. Claude Code also shows **Dropcord (Tom)** in `/model` |
| Any other app | `auto`, some apps show **flash-next (Tom)** |

You set up an app once. When the provider loads a different model, the name `auto` stays and nothing has to be set up again.

## When the provider changes the model

1. The provider loads another model in their engine. In Dropcord they do nothing.
2. The next request to `auto` goes to the new model. An answer in progress depends on the engine, Dropcord does not interrupt it.
3. The Dropcord window on the client shows the new name within about 5 seconds.
4. OpenCode shows the new name, context length and image support within about 10 seconds, without a restart.
5. Codex and Claude Code get the new context length the next time you start them, because they read their settings only once.

A conversation can continue with the new model, because apps send the whole conversation with every request. If it is longer than the context of the new model, the engine refuses it. Start a new conversation or let the agent shorten the old one.

## When no model is loaded

Requests get the error [`model_not_loaded`](errors.md#errors-in-your-app). Dropcord never loads, unloads or switches a model, so nobody can change what runs on the provider's computer. OpenCode keeps the last name it knew.

## Exact names

A provider can also share models under their exact names. This is done on the command line:

```
dropcord devices set "Anna's laptop" --model auto --model flash-next
dropcord devices set "Anna's laptop" --all-models
```

- The device then sees `flash-next` next to `auto`, in OpenCode as `dropcord/flash-next`.
- An exact name works only while that model is loaded. Otherwise the request gets an error, it is never answered by a different model.
- `--model` replaces the whole list. To keep `auto`, name it too.
- If the engine names a model by the path to its file, devices see and use only the last part, for example `model.gguf`. On your side, use the full name as the engine reports it.
- `--all-models` covers every model loaded now or later, including `auto`.

Use an exact name when the answer must come from that model. Otherwise use `auto`.

## Which model counts as loaded

| Engine | How Dropcord knows |
|---|---|
| Basalt and others that report the state of each model | It uses the reported state. A model put to sleep does not count as loaded |
| oMLX | It asks the engine for the state separately. An older version may not have it, then you choose the model yourself |
| An engine started with a single model, such as llama.cpp or vLLM | That model is shared |
| Ollama, LM Studio | They load models on request and do not say here what is loaded. You choose the model yourself |

You choose the model in the window or with `dropcord setup --model <name>`. Until you do, nothing is shared. An engine that reports the state of its models takes precedence over your choice.

If **several models are loaded**, `auto` is the one you chose, otherwise the first one in the engine's list.

## Is it really that model?

The name, context length and reasoning levels come from the provider's engine. Neither Dropcord nor you can verify them from the outside. The same name on two computers does not guarantee the same model or the same quantization.

## Context length

Context is how much text the model can work with at once, in tokens. The provider's engine sets it, Dropcord only passes the number on.

- OpenCode, Codex and Claude Code get the number from Dropcord.
- If the engine does not report it, Dropcord uses 32,768 tokens for these three.
- In other apps enter the number yourself if they ask. You can see it in the window next to the model.
- For OpenCode and Claude Code, Dropcord reserves a quarter of the context for the answer, at most 32,000 tokens.

## Reasoning effort

Some models can think longer before they answer. Each has different levels.

- If your app sends no level, the provider's default applies.
- If it sends a level the model does not have, Dropcord uses the nearest lower one. If there is none, it uses the lowest one the model has. So a setting made for one model does not break with the next one.
- If the engine does not report the levels, the request is passed on unchanged.

The order is `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`. `dropcord connect` prints the levels of the current model.
