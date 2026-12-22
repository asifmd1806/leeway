# Providers

A provider turns Leeway's transcript into one model API's request format and the reply back. Each has its own
address, key variable and list of models. Seven speak an API of their own, ten more are well-known services that
speak Chat Completions ([below](#services-that-speak-chat-completions)), you can add your own in `config.json`
([Your own providers](#your-own-providers)), and a [plugin](extending.md#provider) can add more.
`leeway providers` lists them all, and `leeway models PROVIDER` shows a provider's models with their context size,
prices and abilities ([Model lists](#model-lists)). The desktop and web apps show the same under Settings >
Providers, where each provider is tagged with what its models make (Chat, Speech to text, Video to text, Speech,
Images, Video, Sound) and with Local, for one at an address on your computer or your network, or Hosted. The chips
above the list show only the providers with one tag. **Add model** on a provider's page asks what the model does,
then its ID, a name, and its context size and prices for chat or its price for a media model.

| `provider` | API | Signs in with | Default model |
|------------|-----|---------------|---------------|
| `openai-responses` (default) | OpenAI Responses, `POST /responses` | `OPENAI_API_KEY` | `gpt-6-astra` |
| `openai-chat` | Chat Completions, `POST /chat/completions` | `OPENAI_API_KEY` | `gpt-6-astra` |
| `anthropic` | Anthropic Messages, `POST /messages` | `ANTHROPIC_API_KEY` | `claude-opus-5-5` |
| `chatgpt` | OpenAI Responses, with your ChatGPT plan | your ChatGPT account (`leeway login`) | `gpt-6.2-sol` |
| `bedrock` | Amazon Bedrock Converse | your AWS sign-in, or `AWS_BEARER_TOKEN_BEDROCK` | `global.anthropic.claude-opus-5-5` |
| `vertex` | Google Cloud Vertex AI | your Google Cloud sign-in | `claude-opus-5-5` |
| `azure-openai` | Azure OpenAI v1 (Responses or Chat Completions) | your Azure sign-in, or `AZURE_OPENAI_API_KEY` | `gpt-6-astra` (a deployment name) |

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
works without one. The account and cloud providers sign in as described below; for `bedrock` and `azure-openai` an
API key is optional.

Programs that embed Leeway, such as the [desktop app](desktop.md), can hand a key to the providers in memory
instead (`leeway_providers::http::set_api_key`), so it never enters the environment that commands get.

## Signing in with an account

### ChatGPT

With a ChatGPT plan you can use it instead of an API key:

```sh
leeway login                 # opens OpenAI's sign-in page in your browser
leeway --provider chatgpt
leeway login --status        # who is signed in
leeway logout                # revokes the sign-in and forgets its tokens
```

Leeway signs in the way OpenAI documents for open-source apps that run on your own computer: a browser sign-in with
PKCE that returns to `http://127.0.0.1:1455/auth/callback`, an ID token checked against OpenAI's published keys,
and tokens that refresh themselves. They are kept in `~/.leeway/auth/chatgpt.json`, readable only by you. Use
`--new` to add a second account, `--account EMAIL` to sign one back in, and `--no-browser` to print the address
instead of opening it. Requests count against your plan's limits; when a limit is reached, the run stops with
OpenAI's message. The desktop and web apps have the same sign-in under Settings.

### Services Leeway doesn't offer account sign-in for

Leeway checked each service's terms and leaves these out:

| Service | Why | Use instead |
|---------|-----|-------------|
| Claude.ai accounts and Claude subscriptions | Anthropic does not allow other apps to sign in with them. | An Anthropic API key, or Claude on Bedrock or Vertex AI. |
| Google accounts (Antigravity sign-in) | Google does not allow third-party apps to use it. | Vertex AI, or a Gemini API key through `openai-chat`. |
| GitHub Copilot | Its sign-in is offered only to apps GitHub partners with. | Any other provider. |

`leeway login anthropic` (or `google`, `copilot`) prints the same explanation.

## Cloud providers

The cloud providers sign in the way that cloud's own tools do, so if you are already signed in with `aws`, `gcloud`
or `az`, there is nothing more to set up. Their settings go in a section of `config.json` named after the cloud, or
in that cloud's usual environment variables.

### Amazon Bedrock

```sh
aws sso login            # or aws configure, or set AWS_BEARER_TOKEN_BEDROCK to a Bedrock API key
leeway --provider bedrock --model global.anthropic.claude-opus-5-5
```

```json
{"provider": "bedrock", "bedrock": {"region": "us-west-2", "profile": "dev"}}
```

Credentials come from, in order: `AWS_BEARER_TOKEN_BEDROCK` (or the variable named by `"api_key_env"` in the
section), `AWS_ACCESS_KEY_ID` and `AWS_SECRET_ACCESS_KEY`, the profile's keys in `~/.aws/credentials`, then
`aws configure export-credentials`, which covers SSO, roles and every other kind of AWS sign-in. The region comes
from the section, `AWS_REGION`, `AWS_DEFAULT_REGION` or the profile, else `us-east-1`. The model is any Bedrock model
or inference profile id. Leeway uses the Converse API, so every Bedrock model works the same way, and it adds prompt
caching for Claude and Nova models.

### Google Cloud Vertex AI

```sh
gcloud auth application-default login
leeway --provider vertex                                   # Claude
leeway --provider vertex --model GEMINI_MODEL              # Gemini, through Vertex's OpenAI-compatible endpoint
```

```json
{"provider": "vertex", "vertex": {"project": "my-project", "region": "global"}}
```

The token comes from `GOOGLE_APPLICATION_CREDENTIALS` or the Application Default Credentials file (a service
account key or `gcloud auth application-default login`), else `gcloud auth print-access-token`, else the metadata
server when running on Google Cloud. The project comes from the section, `GOOGLE_CLOUD_PROJECT` (and the other usual
variables), the credentials file, or gcloud's default project. The region comes from the section, `CLOUD_ML_REGION`
or `GOOGLE_CLOUD_LOCATION`, else `global`. Models whose name starts with `claude-` use Vertex's Anthropic endpoint;
any other model uses its OpenAI-compatible endpoint, with the `google/` prefix added.

### Azure OpenAI

```sh
az login                                                   # or set AZURE_OPENAI_API_KEY
export AZURE_OPENAI_ENDPOINT=https://NAME.openai.azure.com
leeway --provider azure-openai --model my-deployment
```

```json
{"provider": "azure-openai", "azure": {"endpoint": "https://NAME.openai.azure.com", "api": "responses"}}
```

The model is the name of your deployment. With `AZURE_OPENAI_API_KEY` set, it is sent as the `api-key` header;
otherwise Leeway gets a Microsoft Entra ID token from a service principal (`AZURE_TENANT_ID`, `AZURE_CLIENT_ID`,
`AZURE_CLIENT_SECRET`) or from the Azure CLI. `api` is `responses` (the default) or `chat` for deployments that only
serve Chat Completions.

## Services that speak Chat Completions

These are `openai-chat` with the service's own address and key variable already set, so naming one is enough:

| `provider` | Service | Address | Key variable | Default model |
|------------|---------|---------|--------------|---------------|
| `openrouter` | OpenRouter | `https://openrouter.ai/api/v1` | `OPENROUTER_API_KEY` | none |
| `gemini` | Google Gemini API | `https://generativelanguage.googleapis.com/v1beta/openai` | `GEMINI_API_KEY` | `gemini-4-carbon` |
| `deepseek` | DeepSeek | `https://api.deepseek.com/v1` | `DEEPSEEK_API_KEY` | `deepseek-chat` |
| `xai` | xAI | `https://api.x.ai/v1` | `XAI_API_KEY` | `grok-4` |
| `mistral` | Mistral | `https://api.mistral.ai/v1` | `MISTRAL_API_KEY` | none |
| `groq` | Groq | `https://api.groq.com/openai/v1` | `GROQ_API_KEY` | none |
| `together` | Together AI | `https://api.together.xyz/v1` | `TOGETHER_API_KEY` | none |
| `fireworks` | Fireworks AI | `https://api.fireworks.ai/inference/v1` | `FIREWORKS_API_KEY` | none |
| `ollama` | Ollama on this computer | `http://localhost:11434/v1` | `OLLAMA_API_KEY` (optional) | none |
| `lmstudio` | LM Studio on this computer | `http://localhost:1234/v1` | `LMSTUDIO_API_KEY` (optional) | none |

```sh
export GROQ_API_KEY=...
leeway models groq                      # see what Groq serves
leeway --provider groq --model MODEL -p "..."
```

Where a service has no default model, pick one from `leeway models NAME`. `--api-base` and `--api-key-env` still
override the address and key variable. Any other API that speaks Chat Completions works through `openai-chat` with
its address, or as a provider of your own:

```sh
leeway --provider openai-chat --api-base https://example.com/v1 --api-key-env EXAMPLE_KEY --model some-model -p "..."
```

The base URL includes the version path (`/v1`); a trailing slash is ignored.

## Your own providers

`providers` in `config.json` adds providers, gives them models, and fills in details about models that a provider's
API doesn't give:

```json
{
  "providers": {
    "work-gateway": {
      "type": "openai-chat",
      "label": "Work gateway",
      "api_base": "https://llm.example.com/v1",
      "api_key_env": "WORK_LLM_KEY",
      "headers": {"X-Team": "search", "Authorization": "Bearer ${WORK_LLM_TOKEN}"},
      "default_model": "fast-model",
      "picker": ["fast-model", "smart-model"],
      "models": {
        "fast-model": {"context_window": 128000, "max_output_tokens": 16000, "tools": true,
                       "pricing_per_million": {"input": 0.2, "output": 0.8}},
        "smart-model": {"context_window": 400000, "reasoning": true, "tools": true}
      }
    },
    "anthropic": {
      "models": {"claude-opus-5-5": {"description": "Our default for code review."}}
    }
  }
}
```

An entry with a `type` is a new provider that speaks that provider's API (`openai-chat`, `openai-responses`,
`anthropic`, `bedrock`, `vertex`, `azure-openai`), with its own `label`, `api_base`, `api_key_env` and
`default_model`; one with the name of a service above replaces it. An entry without a `type` changes the provider of
that name in place: its models, and any of `label`, `api_base`, `api_key_env`, `headers` and `default_model` it sets
(for example, to send OpenRouter's requests through a company proxy). `models` is an object keyed by model id (or a list of ids) with any of `name`, `description`,
`context_window`, `max_output_tokens`, `reasoning`, `tools`, `vision`, and the price as `pricing_per_million`
(US dollars per million tokens: `input`, `output`, `cached_input`, `cache_write`) or `pricing_per_token`.
`"list_models": false` stops Leeway asking the provider's API for its list. `models_url` is the whole address the
list is asked for when it isn't `api_base` + `/models` (for an OpenAI- or Anthropic-style API; Settings > Providers
calls it Models URL).

When neither the app's settings nor `config.json` pick a provider, and Leeway's own default (OpenAI) has no key, new
sessions start with the first provider added here, on its default model or the first one in its `picker`.

`headers` are sent with every request to the provider, the model list included. A value of `$NAME`, or `${NAME}`
inside a value, is read from the key saved in the app under NAME, else the environment variable NAME; a header whose
variable is unset is left out. A header of the same name as one Leeway sends (such as `Authorization`) replaces it.
A top-level `headers` in `config.json` applies to the session's own provider instead.

Voice mode talks to a provider's speech-to-speech models with the same address, key and headers; see
[Speech-to-speech models from your providers](bots.md#speech-to-speech-models-from-your-providers).

### Keys from a command

When a provider's key is a short-lived token that a command gives you (a login tool, a script, a secrets manager),
give Leeway the command instead of the key. Leeway runs it when it needs a key and again when the token is old or
turned down, so you never paste a new one or restart:

```json
{
  "providers": {
    "work-gateway": {
      "type": "openai-chat",
      "label": "Work gateway",
      "api_base": "https://llm.example.com/v1",
      "api_key_command": "acme-cli auth print-token",
      "key_command_ttl_s": 1800,
      "default_model": "fast-model"
    },
    "anthropic": {
      "api_base": "https://llm.example.com/anthropic",
      "headers_command": "acme-cli auth print-headers --format json"
    },
    "vertex": {
      "api_key_command": "gcloud auth print-access-token --impersonate-service-account=llm@my-project.iam.gserviceaccount.com"
    },
    "azure-openai": {
      "api_key_command": "az account get-access-token --resource https://cognitiveservices.azure.com --query accessToken -o tsv"
    }
  }
}
```

- `api_key_command` prints the key; surrounding spaces and line breaks are trimmed.
- `headers_command` prints extra headers, as a JSON object of strings (`{"Authorization": "Bearer …"}`) or as
  `Name: value` lines. They're sent with `headers` and replace a header of the same name, including one Leeway sends,
  so a gateway that wants its token in a header of its own gets it there.
- `key_command_ttl_s` is how long, in seconds, what a command printed is reused: an hour when unset, `0` to run it
  before every request. Set it a little shorter than the token lasts.

When the provider answers 401 or 403, Leeway runs the command again and repeats the request once, so a token that
expired early is replaced too. A provider of your own (with a `type`) and any of the services above (an entry
without a `type`) can have either command, and the key goes where that provider's API takes it:

| Provider type | The command's output is sent as |
|---|---|
| `openai-chat`, `openai-responses` and the Chat Completions services | `Authorization: Bearer …` |
| `anthropic` | `x-api-key` |
| `bedrock` | a Bedrock API key (`Authorization: Bearer …`), in place of AWS credentials |
| `vertex` | the Google access token, in place of Google credentials |
| `azure-openai` | `api-key`, or `Authorization: Bearer …` when it prints a Microsoft Entra ID token |

The model list is fetched with the same key and headers.

Commands run in your shell (`sh -c`, or `cmd /C` on Windows) with no input, in the terminal and in the desktop app
alike, so a command that needs you to approve a sign-in should do it in the browser or a system dialog; Leeway waits
up to five minutes for it. If a command fails, prints nothing or takes longer, the request fails with an error that
names the provider and shows what the command printed, for example:

```
couldn't get the API key for work-gateway: `acme-cli auth print-token` failed (exit code 1): session expired, run `acme-cli login`
```

In the desktop app, Settings > Providers > a provider > API key has a Command choice that sets `api_key_command`.

On an SSH host, the desktop app runs the commands on your computer, where the sign-in is approved, and gives the host
what they printed. While a host is connected, the app checks every minute and hands the host a new key as soon as a
command prints one, so the host's chats, running ones included, go on with it. After a command fails there, the app
tries it again ten minutes later.

`picker` lists the models the desktop app's model picker offers for the provider. Without it the picker offers the
provider's default model once it has a key; an empty list leaves the provider out of the picker.

What you write here wins over what the provider's API says and over Leeway's own notes. A price set here is the one
the meter uses for that model.

## Media models

Providers also hold media models: models that make pictures, speech, video or sound, or text from sound. Each says
what it takes in (`input`: `text`, `image`, `audio`, `video`) and what it makes (`output`: `image`, `video`,
`speech`, `sound`, `music`, or `text`), and may have a `price` for each use: `{"usd": 0.04, "per": "image"}`, where
`per` is `image`, `second`, `minute`, `1K characters`, `run` or the unit the provider's list gives. Studio picks from
them in Settings > Studio (see [the studio workbench](workbenches.md#the-studio-workbench)). A provider's chat and
media models are one list, in the same `models` entries and the same cached list, and Settings > Providers shows
what each model does beside it.

Leeway runs no models of its own. To use a model on your own computer, run it in a server that speaks one of these
APIs, such as one that answers OpenAI's `/audio/transcriptions` and `/audio/speech`, and add it as a custom endpoint
with its models: it is tagged Local, and Studio offers its models like any other provider's.

These services make media only, so they have no chat models and the model picker leaves them out:

| `provider` | Service | Key variable | Makes |
|------------|---------|--------------|-------|
| `elevenlabs` | ElevenLabs | `ELEVENLABS_API_KEY` | speech to text, text to speech, sound effects |
| `deepgram` | Deepgram | `DEEPGRAM_API_KEY` | speech to text |
| `cohere` | Cohere | `COHERE_API_KEY` | speech to text (Cohere Transcribe; the text comes as one line, without word times) |
| `fal` | fal | `FAL_KEY` | pictures, video, sound (any model on fal, by its id) |
| `replicate` | Replicate | `REPLICATE_API_TOKEN` | pictures, video, sound (`owner/name`, or `owner/name:version`) |
| `runway` | Runway | `RUNWAYML_API_SECRET` | text to image, text to video, image to video |

`openai-responses` (OpenAI) makes speech to text, text to speech, pictures and video beside its chat models,
`gemini` makes pictures and video (Gemini Omni) and watches video (video to text) through Google's own API, and `groq`
makes speech to text (Whisper).

A provider's media models come from its own list, Leeway's notes on the services above, models.dev, and its
`models` in `config.json` that name an `output`, which win. Each service's list says this much:

| Service | Its list | What each model does | Price |
|---------|----------|----------------------|-------|
| OpenAI | `GET /models` | from the model's name | set it |
| Gemini | `GET /models` on the Gemini API (names, token limits, what each model supports) | from what it supports, then its name | set it |
| ElevenLabs | `GET /v1/models` (speech models) | text to speech | set it |
| Deepgram | `GET /v1/models` | speech to text | set it |
| Cohere | `GET /v1/models` (Transcribe models) | speech to text | set it |
| fal | `GET /v1/models` on `api.fal.ai`, by category | from the category | `GET /v1/models/pricing` |
| Replicate | `GET /collections/SLUG` (text-to-image, image-editing, text-to-video, image-to-video, ai-music-generation) | from the collection | set it |
| Runway | `GET /organization` (the models the account may use) | from Leeway's notes | set it |

A model added by hand in Settings > Providers asks what it does first, then its context window and prices per
million tokens for a chat model, or its price for each use for a media model:

```json
{
  "providers": {
    "elevenlabs": {"models": {"eleven_v3": {"input": "text", "output": "speech"}}},
    "work-gateway": {
      "type": "openai-chat",
      "api_base": "https://llm.example.com/v1",
      "media_api": "openai",
      "models": {
        "sora-2": {"input": ["text", "image"], "output": "video"},
        "acme-image": {"input": "text", "output": "image", "price": {"usd": 0.02, "per": "image"}}
      }
    },
    "fal-proxy": {"type": "fal", "label": "fal proxy", "api_base": "https://fal.example.com", "api_key_env": "FAL_PROXY_KEY"}
  }
}
```

A media model is called the way its provider's API makes that kind of media: OpenAI's API for `openai-chat` and
`openai-responses` providers, a media service's own for one whose `type` names it, or the API `media_api` names
(`openai`, `gemini`, `elevenlabs`, `deepgram`, `cohere`, `fal`, `replicate`, `runway`). An endpoint with
`media_api` is also asked for its model list, where that API lists models. Media calls use the provider's address,
key, key command and headers, as its other calls do.

## Model lists

`leeway models PROVIDER` and Settings > Providers show a provider's models. The list comes from, in order:

1. The provider's own API, where it has one that lists models: OpenAI, Anthropic, Bedrock (foundation models and
   inference profiles for the region), and every Chat Completions service. Lists are cached in
   `~/.leeway/cache/models/PROVIDER.json` and fetched again when a day old, or now with `--refresh` (the Refresh
   button in the apps). If a fetch fails, the cached list is kept and the error is shown with it.
2. Leeway's own notes on well-known models: the context window, output limit, abilities and list price, where
   known. Each provider's default and best-known models are in its list even when its API can't be asked.
3. `providers` in `config.json`, which wins over both.

What an API gives varies: OpenRouter gives context sizes and prices, Groq and Gemini give token limits, Anthropic
gives limits and abilities, and OpenAI gives only names. What is still missing is filled from
[models.dev](https://models.dev)'s public catalog of models and prices, fetched once a day (no key, nothing about you
is sent) and kept in `~/.leeway/cache/models.dev.json`: first the provider's own list there, then the model makers'
lists, so a gateway or a custom endpoint serving `gpt-...` or `anthropic/claude-...` gets the maker's details. Ollama
and LM Studio models run on your computer and get no price. Set `LEEWAY_MODELS_DEV_URL` to a copy of `api.json` (a
company mirror, say), or to `off` to never fetch it. Details nobody gives show as unknown. Vertex AI, Azure OpenAI
and the ChatGPT plan don't list models here, so their lists are Leeway's notes and your `config.json`.

```sh
leeway models                          # the provider new sessions use
leeway models anthropic --refresh      # fetch the list again
leeway models anthropic claude-opus-5-5  # one model in detail
leeway models openrouter --json        # for scripts
```

A session's meter uses what these say about its model: the context window, unless `context_window` is set, and
the price, unless `pricing_per_token` is set.

## Model options

| Key | Applies to | What it does |
|-----|------------|--------------|
| `reasoning_effort` (`--effort`) | models that reason | Sent as the request's reasoning effort, fitted to the levels the model takes (`low`, `medium`, `high` and so on). |
| `max_output_tokens` | all but `chatgpt` | Cap on output tokens per call. `anthropic` uses 32,000 when it is unset. |
| `stream` | all | Default `true`. Show the reply as it arrives. Providers that can't stream answer in one piece. |
| `keep_reasoning` | providers that return reasoning (`openai-responses`, `anthropic`) | Default `true`. Keep the model's opaque reasoning items in the transcript and send them back on the next call. |
| `request_extra` | all | Fields merged into every request body, for anything a provider doesn't expose, e.g. `{"temperature": 0.2}`. |

Some models take reasoning effort together with tools only on the Responses API, and refuse the pair on Chat
Completions. When an `openai-chat` provider gets that refusal, it sends the call to the Responses API at the same
address, keeping the effort; if the address has no Responses API, it calls Chat Completions again with effort
`none`. The choice is kept for that address and model until Leeway restarts. `azure-openai` with `"api": "chat"`
retries with effort `none`.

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

The meter prices each call from `pricing_per_token` when it is set, else the model's price under
[`providers`](#your-own-providers), else the price in the provider's cached list, else Leeway's built-in price for
well-known models. For any other model, set its price under `providers`, or set `pricing_per_token` (US dollars per
token, for whatever model the session uses):

```json
{"pricing_per_token": {"input": 1e-6, "cached_input": 1e-7, "cache_write": 1.25e-6, "output": 8e-6}}
```

Cached input and cache writes are charged at their own rates, so prompt caching shows in the cost.

## Prompt caching

Every call starts with the same system prompt and tools, and the conversation only grows at the end, so each call
can reuse what the one before it sent. Leeway asks for that wherever the API takes a request for it:

| Provider | What Leeway sends |
| --- | --- |
| Anthropic, and Claude on Vertex AI | cache marks after the system prompt, at the end of the previous call and at the end |
| Bedrock (Claude and Nova) | cache points in the same three places |
| OpenAI (Responses and Chat Completions), ChatGPT plan, Azure (Responses), xAI | `prompt_cache_key` set to the session's id, so a session's calls reach the same cache |
| OpenRouter | `prompt_cache_key`, and for `anthropic/` models a top-level `cache_control` |
| Gemini, DeepSeek and others | nothing: they cache repeated input by themselves |

A field you set yourself in `request_extra` is kept as you set it.

Some APIs say what a call cost, and then that figure is used instead of the price: OpenRouter (`usage.cost`, plus the
upstream cost when you use your own key there) and xAI (`usage.cost_in_usd_ticks`). Calls on a ChatGPT sign-in are
counted as $0, since your plan covers them. Every other provider reports tokens only, and the cost is worked out
from the price.

Without a known price or a reported cost, the meter shows tokens but no cost, and `max_cost_usd` and
the [spend limit](desktop.md#spend-limit) can't stop the run.
