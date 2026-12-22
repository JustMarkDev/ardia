# Ardia Discord Support Bot (`apps/bot`)

Customer-facing Discord support bot for Ardia powered by Vercel AI SDK, `gpt-6-luna`, current Ardia source and GitHub, and OpenTelemetry analytics.

## Inference modes

- **Local dev (`NODE_ENV=development` or `INFERENCE_MODE=vibeproxy`)**: routes `gpt-6-luna` through VibeProxy (`http://localhost:8317/v1`).
- **Production (`NODE_ENV=production` or `INFERENCE_MODE=codex`)**: authenticates with a Codex OAuth token (`CODEX_AUTH_JSON`, `CODEX_AUTH_FILE`, or `CODEX_TOKEN` + `CODEX_REFRESH_TOKEN`) against `https://chatgpt.com/backend-api/codex/responses`, with automatic token refresh.

## Setup

1. Copy `.env.example` to `.env` and set `DISCORD_BOT_TOKEN`.
2. In the Discord Developer Portal, enable **Message Content Intent** under Bot -> Privileged Gateway Intents.
3. Run locally:

```bash
pnpm -C apps/bot dev
```

Or test a question directly in the terminal (uses the model, source cache, and GitHub without Discord):

```bash
pnpm -C apps/bot ask "is there any way to use the spell checking?"
```

## Search and citations

The bot can cite Discord messages, GitHub issues and pull requests, and line links pinned to a commit on Ardia’s public `main` branch. The two Docker images include Git. For local use, have `git` on your PATH.

Discord search uses Discord’s server index. It covers up to 100 readable channels and public threads per query, plus the current public thread when eligible. General searches include active threads and up to five recent archived threads per eligible parent, checking up to eight parents. The bot can also target a public channel or thread by ID. Search excludes DMs, private threads, age-restricted channels, and any source whose history is restricted for any server members. The bot and requester both need View Channel and Read Message History. Voice and stage channels also require Connect for the bot, requester and server members. Results may be incomplete while Discord indexes older messages. Selected excerpts are processed by the configured model provider.

The bot prewarms a shallow bare cache at startup. Source lookups refresh it from GitHub when the last refresh is five minutes old. GitHub issue and PR lookups use the public REST API and are subject to its unauthenticated rate limits. Keyword queries are limited to standalone questions from server-wide readable channels and terminal requests. The bot stops offering GitHub keyword search after a Discord search. Exact issue and PR lookups only send the number.

## Release status

The bot edits one status embed per release run in Discord's `#release` channel. The embed shows a progress bar, public stage labels, and a timestamp. A published macOS release links to the public release notes. Android draft builds and iOS uploads or review submissions get their own completion labels.

- `RELEASE_CHANNEL_ID` defaults to `1577688638186065930`. Give the bot **View Channel**, **Read Message History**, **Send Messages**, and **Embed Links** in that channel.
- Set `RELEASE_CHANNEL_ID` to an empty string or `RELEASE_STATUS_ENABLED=false` to disable tracking.
- Set `GITHUB_TOKEN` to an optional token with read access to Actions for `ardia-browser/ardia`. Authenticated polling runs every minute when idle and every 20 seconds during a release. Anonymous idle polls wait at least five minutes and can wait longer because of rate-limit pacing or backoff; active polls dynamically budget across all workflow and job requests to stay within GitHub's 60 requests/hour unauthenticated quota.

Stages name jobs and steps in the release workflows. `src/releaseWorkflows.test.ts` works out from those workflows which jobs each kind of release starts, and fails when a stage waits for one that is gone or never runs. A promoted nightly skips building, signing and smoke tests because its dry run already did them, so a stage whose jobs were all skipped counts as done once the stage before it is. `fixtures/` holds the job lists of finished runs, with names, statuses and times only.

The tracker uses the release workflows' run names (marker plus optional validated public version) to recognize publishing, draft, and submission runs from the queue. Dry runs, unrelated dispatches, and historical completions without an existing status message are skipped on startup.

## OpenTelemetry analytics

Set `OTEL_EXPORTER_OTLP_ENDPOINT` (and optional `OTEL_EXPORTER_OTLP_HEADERS` or `ARDIA_INGEST_KEY`) to export:
- **Traces** (`/v1/traces`): `discord.mention.handle` request spans. Model inputs and outputs are excluded from telemetry.
- **Metrics** (`/v1/metrics`): `ardia.bot.requests.total`, `ardia.bot.request.duration_ms`, `ardia.bot.tokens.total`, `ardia.bot.tool_calls.total`, `ardia.bot.release_status.refreshes.total`, `ardia.bot.release_status.updates.total`.
- **Logs** (`/v1/logs`): structured `bot_question_answered` / `bot_question_failed` records compatible with `infra/telemetry/collector`.
