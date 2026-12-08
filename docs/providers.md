# Providers

A provider turns Leeway's transcript into one model API's request format and the reply back. Seven are built in,
and a [plugin](extending.md#provider) can add more. `leeway providers` lists what is registered.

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
| `max_output_tokens` | all but `chatgpt` | Cap on output tokens per call. `anthropic` uses 32,000 when it is unset. |
| `stream` | all | Default `true`. Show the reply as it arrives. Providers that can't stream answer in one piece. |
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
