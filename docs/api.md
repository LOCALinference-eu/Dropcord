# API

The client offers an address compatible with OpenAI and Anthropic libraries, by default `http://127.0.0.1:11435`. There is no key. Every program on the computer can use it, web pages cannot.

## Supported paths

| Path | Method | Interface |
|---|---|---|
| `/v1/models` | GET | list of shared models |
| `/v1/chat/completions` | POST | OpenAI Chat Completions |
| `/v1/completions` | POST | OpenAI Completions |
| `/v1/responses` | POST | OpenAI Responses |
| `/v1/messages` | POST | Anthropic Messages |
| `/v1/embeddings` | POST | OpenAI Embeddings |

Everything else returns 404 and never reaches the engine. Dropcord does not translate one interface to another, so the provider's engine has to support the one your app uses.

## The list of models

`GET /v1/models` returns the loaded models, with `auto` first. This is what your apps read on your own computer. Dropcord passes on only these fields, the engine may know more:

| Field | Meaning |
|---|---|
| `id` | the name to use in requests, `auto` |
| `name` | a name for people: the real name of the model and [whose it is](providers.md#names), for example `flash-next (Tom)`. With automatic switching it is `Automatic switching` |
| `root` | the real name. If the engine uses a path to a file as the name, only the last part is shown and works in requests |
| `context_length` | context in tokens. Some engines use `meta.n_ctx` or `max_model_len` instead |
| `architecture.input_modalities` | whether it accepts images |
| `reasoning.supported_efforts`, `reasoning.default_effort` | reasoning levels |
| `created`, `owned_by` | as the engine reports them |

Fields the engine does not report are missing. An empty list means no model is loaded.

If the provider is not connected, you get the last known list. The names start with `OFFLINE` and `status.value` is `offline`. Until you have connected at least once since Dropcord started, you get an [error](errors.md) instead.

## Test it

```
curl http://127.0.0.1:11435/v1/chat/completions -H "Content-Type: application/json" -d '{"model":"auto","messages":[{"role":"user","content":"Say hi"}]}'
```

In Windows PowerShell:

```
Invoke-RestMethod http://127.0.0.1:11435/v1/chat/completions -Method Post -ContentType application/json -Body '{"model":"auto","messages":[{"role":"user","content":"Say hi"}]}'
```

If this works and your app does not, the fault is in the settings of the app.

## What Dropcord changes in a request

Text, messages and definitions of your own tools are passed on as they are. These things change:

- **Model:** `auto` is replaced with the real name.
- **Reasoning level:** [adjusted to what the model has](models.md#reasoning-effort).
- **Length of the answer:** lowered to the limit of the device, if it has one.
- **Headers:** only the type of the content is passed on. Keys and other headers stay on your computer.
- **Removed settings:** those that would get around the limits or change the engine, for example `n`, `best_of`, `num_predict`, `ignore_eos`, `num_ctx`, `options`, `keep_alive`, `lora`, `priority`, `chat_template`, `background` and `request_id`.
- **Removed tools:** those the engine would run itself, such as `web_search`, `web_fetch`, `code_interpreter`, `code_execution`, `file_search` and `image_generation`. They would run on the provider's computer. Tools that your app runs are not affected.

## What Dropcord refuses

- **Links to images and files.** Send the content directly as `data:`. Otherwise the provider's engine would open them from the provider's network.
- **Remote MCP servers** inside a request. MCP servers configured in your agent work, because the agent runs them itself.
- **Several prompts** in one request to `/v1/completions`.
- **Requests over 32 MB**, or with more than a million separate values.
- **Compressed requests.**

## What Dropcord changes in an answer

- **Type of the content:** always `application/json` or `text/event-stream`, so a browser never opens an answer as a page.
- **Errors of the engine:** the status stays, the text is replaced with a [general one](errors.md#errors-in-your-app). The original could describe the provider's computer. A prompt that is too long is still reported as such, because agents need to know when to shorten the conversation.
- **Name of the model:** if it is a path to a file, only its last part stays.

## Streaming and cancelling

Streaming works for all interfaces the engine supports. When your app cancels a request, Dropcord closes the connection to the engine too, so the engine can stop working on it. The opposite works too: when an app stops reading an answer for a minute, Dropcord ends it, so it does not block the engine for others. A model that takes long to think is not affected.
