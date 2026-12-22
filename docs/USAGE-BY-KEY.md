# Usage by API Key

Two dashboard routes report usage per API key. Both need what the dashboard needs: a session cookie,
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
