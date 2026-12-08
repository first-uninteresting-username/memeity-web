# memeity for agents

A task-oriented guide to driving memeity through its HTTP API. The full reference is the
OpenAPI 3.1 spec at `/api/openapi.json` (rendered at `/api/docs`, committed as
[`openapi.json`](openapi.json)). Everything the web UI can do is available here.

## Conventions

- Base path: `/api/v1`. JSON in and out, except uploads (multipart) and images.
- Errors are RFC 9457 problem details (`application/problem+json`):
  `{"type": "about:blank", "title": "Unauthorized", "status": 401, "detail": "…"}`.
  Read `detail`: it says what to do next.
- Timestamps are Unix seconds.

## Authenticate

Pick one:

```sh
# 1. HTTP Basic with the instance password (username is ignored)
curl -u :PASSWORD https://memes.example.com/api/v1/info

# 2. A long-lived API token (best for agents): create it once…
curl -u :PASSWORD -X POST https://memes.example.com/api/v1/auth/tokens \
  -H 'content-type: application/json' -d '{"name": "my agent"}'
# → {"id": "tok_…", "name": "my agent", "token": "memeity_…", …}   (token shown only once)
# …then send it on every request:
curl -H 'authorization: Bearer memeity_…' https://memes.example.com/api/v1/info

# 3. A session (what the browser uses; also set as an HttpOnly cookie)
curl -X POST https://memes.example.com/api/v1/auth/login \
  -H 'content-type: application/json' -d '{"password": "PASSWORD"}'
```

Only these work without credentials: `GET /health`, `GET /api/v1/auth/session`,
`POST /api/v1/auth/login`, `POST /api/v1/auth/setup` (only until a password is set),
and the spec and docs.

After 5 failed password attempts in a minute, password checks return `429` with
`Retry-After`; wait that many seconds. Tokens are not affected.

Revoke a token with `DELETE /api/v1/auth/tokens/{id}`. List them with `GET /api/v1/auth/tokens`.

## Coming with later milestones

Finding memes, captioning, SVG layers, rendering and templates (PLAN.md §8) will be documented
here as their endpoints land.
