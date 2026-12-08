# Providers

A provider turns Leeway's transcript into one model API's request format and the reply back. Three are built in,
and a [plugin](extending.md#provider) can add more. `leeway providers` lists what is registered.

| `provider` | API | Default base URL | Key variable | Default model |
|------------|-----|------------------|--------------|---------------|
| `openai-responses` (default) | OpenAI Responses, `POST /responses` | `https://api.openai.com/v1` | `OPENAI_API_KEY` | `gpt-6-astra` |
| `openai-chat` | Chat Completions, `POST /chat/completions` | `https://api.openai.com/v1` | `OPENAI_API_KEY` | `gpt-6-astra` |
| `anthropic` | Anthropic Messages, `POST /messages` | `https://api.anthropic.com/v1` | `ANTHROPIC_API_KEY` | `claude-opus-5-5` |

Pick one with `--provider` or `"provider"` in `config.json`. If you pick a provider without a model, its default
model is used.

## API keys

Each provider reads its key from an environment variable. Change which variable with `--api-key-env` or
`"api_key_env"`:

```sh
export WORK_OPENAI_KEY=...
leeway --api-key-env WORK_OPENAI_KEY
```

`anthropic` needs a key. The two OpenAI providers send one only when it is set, so a local server that needs no key
works without one.

Programs that embed Leeway, such as the [desktop app](desktop.md), can hand a key to the providers in memory
instead (`leeway_providers::http::set_api_key`), so it never enters the environment that commands get.

## Chat Completions gateways and local models

Any API that speaks Chat Completions works through `openai-chat` with a different base URL:

```sh
# OpenRouter
leeway --provider openai-chat --api-base https://openrouter.ai/api/v1 --api-key-env OPENROUTER_API_KEY \
       --model some/model -p "..."

# Ollama on this machine
leeway --provider openai-chat --api-base http://localhost:11434/v1 --model qwen3 -p "..."
```

The base URL includes the version path (`/v1`); a trailing slash is ignored.

## Model options

| Key | Applies to | What it does |
|-----|------------|--------------|
| `reasoning_effort` (`--effort`) | `openai-responses` | Sent as the request's reasoning effort: `low`, `medium` or `high`. |
| `max_output_tokens` | all | Cap on output tokens per call. `anthropic` uses 32,000 when it is unset. |
| `keep_reasoning` | providers that return reasoning (`openai-responses`, `anthropic`) | Default `true`. Keep the model's opaque reasoning items in the transcript and send them back on the next call. |
| `request_extra` | all | Fields merged into every request body, for anything a provider doesn't expose, e.g. `{"temperature": 0.2}`. |

Reasoning a provider returns is kept in the transcript tagged with that provider's name. If you switch provider on
a resumed session, the other provider's reasoning items are skipped.

## Retries and timeouts

A request that fails with HTTP 408, 409, 429 or 5xx, or with a network error, is retried with backoff, honouring
`Retry-After` (up to 120 seconds). `request_max_retries` (default 4) sets how many times, and `request_timeout_s`
(default 600) how long one request may take. Each retry shows as a `retry` event and is written to the journal.

If the API rejects a transcript the model has just edited, Leeway restores the last transcript the API accepted,
tells the model, and carries on. If it rejects an attached image, the images are removed and the model is told.

## Proxies

`HTTPS_PROXY` (for `https://` URLs), `HTTP_PROXY` (for `http://`), `ALL_PROXY` and `NO_PROXY` are honoured, in
upper or lower case. `NO_PROXY` takes a comma-separated list of hosts or domain suffixes, or `*`.

## Cost

The meter prices each call from the model's built-in price, if Leeway knows the model. For any other model, set
`pricing_per_token` in `config.json` (US dollars per token):

```json
{"pricing_per_token": {"input": 1e-6, "cached_input": 1e-7, "cache_write": 1.25e-6, "output": 8e-6}}
```

Without a known price, the meter shows tokens but no cost, and `max_cost_usd` can't stop the run.
