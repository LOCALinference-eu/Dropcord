# Models and names

## The name auto

One computer shares one model at a time, under one fixed name, `auto`. It means **the model that is loaded in the provider's engine right now**.

Sharing one model is on purpose. It gets all the memory and power of the computer, several people can use it at the same time, and the engine keeps what it has already read of each conversation, so agents do not wait for it again. To share more models, share each from its own computer. Whoever uses them sees them side by side, each with [the name of its source](providers.md#names).

| Where | What you see |
|---|---|
| Dropcord window | the real name, for example `flash-next` |
| OpenCode | **flash-next (Tom)**, the real name and [whose it is](providers.md#names) |
| OpenCode settings and commands | `dropcord/auto` |
| Codex, Claude Code | `auto`. Claude Code also shows **Dropcord (Tom)** in `/model` |
| Any other app | `auto`, some apps show **flash-next (Tom)** |

You set up an app once. When the provider loads a different model, the name `auto` stays and nothing has to be set up again.

## When the provider changes the model

1. The provider clicks **Change model** in the Dropcord window, or runs `dropcord model <name>`. The engine loads the new model. Loading it in the engine itself works too.
2. The next request to `auto` goes to the new model. Dropcord does not interrupt answers in progress. When the change starts in Dropcord, new requests wait until the model is loaded.
3. The Dropcord window on the client shows the new name within about 5 seconds.
4. OpenCode shows the new name, context length and image support within about 10 seconds, without a restart.
5. Codex and Claude Code get the new context length the next time you start them, because they read their settings only once.

This is the same for everyone who may use `auto`. Their links and limits stay, nobody has to be invited again.

Changing the model from Dropcord works with Basalt, oMLX and llama.cpp that serves several models. With other engines, load the model in the engine.

**If the old model comes back,** another program on the provider's computer asked the engine for it. Often it is a coding agent that has the old model as its default. Requests from invited devices never do this. Change the model in that program too.

A conversation can continue with the new model, because apps send the whole conversation with every request. If it is longer than the context of the new model, the engine refuses it. Start a new conversation or let the agent shorten the old one.

## When no model is loaded

Requests get the error [`model_not_loaded`](errors.md#errors-in-your-app). Only the provider can load or change the model. A request from an invited device never does. OpenCode keeps the last name it knew.

## Exact names

A provider can also share the model under its exact name. This is done on the command line:

```
dropcord devices set "Anna's laptop" --model auto --model flash-next
dropcord devices set "Anna's laptop" --all-models
```

- The device then sees `flash-next` next to `auto`, in OpenCode as `dropcord/flash-next`.
- An exact name works only while that model is shared. Otherwise the request gets an error, it is never answered by a different model.
- `--model` replaces the whole list. To keep `auto`, name it too.
- If the engine names a model by the path to its file, devices see and use only the last part, for example `model.gguf`. On your side, use the full name as the engine reports it.
- `--all-models` allows whatever is shared now or later, as `auto` and under its exact name.

Use an exact name when the answer must come from that model. Otherwise use `auto`.

## Which model counts as loaded

| Engine | How Dropcord knows |
|---|---|
| Basalt and others that report the state of each model | It uses the reported state. A model put to sleep does not count as loaded |
| oMLX | It asks the engine for the state separately. An older version may not have it, then you choose the model yourself |
| An engine started with a single model, such as llama.cpp or vLLM | That model is shared |
| Ollama, LM Studio | They load models on request and do not say here what is loaded. You choose the model yourself |

You choose the model in the window or with `dropcord setup --model <name>`. Until you do, nothing is shared. An engine that reports the state of its models takes precedence over your choice.

If **several models are loaded**, only the one you chose is shared, otherwise the first one in the engine's list.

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
