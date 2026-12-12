# Telegram and Discord: what the two providers promise

Date: 2026-12-12. Question: what do the Telegram Bot API and a Discord channel webhook accept and answer, so the two providers can be built and tested against stand-ins.

## Status: unverified `[unverified]`

These facts come from search result summaries of the providers' documentation. The official pages (core.telegram.org/bots/api, docs.discord.com on webhooks and rate limits) were not opened and read. The providers were built to these facts and their tests use stand-ins written from them, so a difference in the real services is not caught by CI. Before a release that is called stable, send one message through each real service and read the two pages.

## Telegram Bot API

- `sendMessage` takes `chat_id` and `text`; text is 1 to 4096 characters after entity parsing. Without `parse_mode` it is plain text, which is what the provider sends, so characters such as `*` and `_` need no escaping.
- `getMe` answers for a valid token without sending anything, so it is the health check.
- The address is `https://api.telegram.org/bot<token>/<method>`: the token is part of the path, so it is a secret that must never be logged or repeated in an error.
- A success has `ok: true` and a `result` with the numeric `message_id`. A failure has `ok: false`, `error_code` and `description`; a `429` carries `parameters.retry_after` in seconds.
- Limits to expect: about one message a second to one chat, and about thirty a second across chats. The delivery record and the retry backoff of the engine are what stay inside them.

## Discord channel webhook

- A webhook is `https://discord.com/api/webhooks/<id>/<token>`; anyone holding it can post, so it is the secret.
- `POST` with JSON `content` (up to 2000 characters), optional `username`, and `allowed_mentions`. With `allowed_mentions: { "parse": [] }` nothing in the text pings a role, a user or everyone.
- `?wait=true` makes the answer the created message, with its `id`; without it Discord answers `204` with no body, so the message could not be named.
- `GET` on the webhook returns its details without sending: the health check.
- A `429` carries `Retry-After` and a JSON `retry_after`. `401` and `404` mean the webhook is wrong or deleted.

## What was decided from this

- Plain text for both, no formatting, no previews, no pings.
- Fixed error texts. Neither provider's own words are repeated, since a description or a URL may hold the secret.
- At-least-once delivery. Neither service has an idempotency key, so a message whose answer was lost may be sent twice on retry.
- No `delivered` state: neither says when a person read the message.
