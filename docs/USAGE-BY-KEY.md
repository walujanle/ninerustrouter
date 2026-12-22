# Usage and Limits by API Key

Two dashboard routes report usage per API key, and `/api/keys` sets limits. All of them need what the dashboard needs: a session cookie,
or the local CLI token in the `x-9r-cli-token` header. If you turned dashboard login off, local
requests need neither.

## All keys

```sh
base=http://localhost:20129
curl -b cookies.txt "$base/api/usage/keys?period=7d"
```

```json
{
  "period": "7d",
  "keys": [
    {
      "keyId": "2ef7370e-a246-45db-b7a3-6eb797b23e92",
      "keyName": "Team",
      "requests": 12,
      "promptTokens": 1200,
      "completionTokens": 300,
      "cost": 0.013,
      "lastUsed": "2026-10-15T09:24:30.000Z"
    }
  ]
}
```

There is one row per configured key, across all models and providers. Disabled keys are included. A
key without requests in the period has zero totals and a null `lastUsed`. Cost is an estimate in USD.

The report reads the request history. Deleted keys and requests without a key are left out.

## One key

Use the `keyId` from the list. Never put the secret key in a URL.

```sh
id=2ef7370e-a246-45db-b7a3-6eb797b23e92
curl -b cookies.txt "$base/api/usage/keys?period=30d&keyId=$id"
curl -b cookies.txt "$base/api/usage/stats?period=30d&keyId=$id"
```

The first call returns the same shape with one row. The second returns the dashboard's totals and
breakdowns for that key only. Active requests and the error indicator stay empty, because they
cannot be attributed to a key.

## Parameters

`period` is `today`, `24h`, `7d` (default), `30d`, `60d` or `all`. `24h` is a rolling window. The
others count calendar days in the server's time zone, today included.

An unknown period, an empty `keyId` or a repeated one answers 400. A `keyId` that does not exist
answers 404.

## Limits and expiry

A key can carry a note, one usage limit and an expiry date. Set them on the Endpoint page, or with
`POST /api/keys` (new key) and `PUT /api/keys/{id}` (existing key):

```json
{
  "name": "Team",
  "note": "CI jobs",
  "limit": { "type": "usd", "value": 25, "reset": "monthly" },
  "expiresAt": "2027-01-31T17:00:00.000Z"
}
```

| Field | Values |
|---|---|
| `limit.type` | `usd` or `tokens` |
| `limit.reset` | `never`, `daily`, `weekly` (from Monday) or `monthly`, in the server's time zone |
| `limit`, `expiresAt` | `null` removes it; leaving it out keeps the current value |

`GET /api/keys` returns `limitStatus` with the usage counted so far.

The gateway checks a key before each request. An expired key gets 401 `key_expired`. A key over its
limit gets 429 `quota_exceeded`. Requests already running are not counted until they finish, so the
total can end slightly above the limit. Cost limits use the estimated price, so a model without a
price costs nothing against them. Search and web fetch record no usage and never count.
