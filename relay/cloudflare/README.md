# Vetro Mind media relay (Cloudflare)

Fallback path for phone photos and files when the host cannot reach the phone over the LAN.
Text chat does not use it. Files live for at most ten minutes and are deleted after the first
complete download. The free plan limits a request body to 100 MB, so the phone shrinks photos
to roughly 10–20 MB before uploading.

## Easiest: from the app

Settings → Access keys → **Connect Cloudflare** (also offered on the start screen when you pick
"This PC"). Enter two things:

1. **Account ID** – dash.cloudflare.com → Workers & Pages → the ID in the right column.
2. **API token** – My Profile → API Tokens → Create Token → template **Edit Cloudflare Workers**,
   scoped to your account.

The host uploads `worker.js` with a SQLite-backed Durable Object (the only kind the free plan
allows), generates the relay secret itself, switches on the `workers.dev` address and stores the
URL and secret. Cloudflare offers no third-party OAuth for Workers, which is why a token is needed;
it is used only for this upload and, if you tick the box, kept in the host keychain so the app can
update or remove the Worker later. Phones never see the relay secret, only five-minute signed
upload tickets.

## By hand

```
npx wrangler deploy
npx wrangler secret put RELAY_TOKEN
```

then enable the relay in Vetro Mind, paste the Worker URL and save the same secret as
`relay_auth_token`. A "Deploy to Cloudflare" button works too:
`https://deploy.workers.cloudflare.com/?url=https://github.com/Phnem/VetroMind/tree/main/relay/cloudflare`

## Remote access to the host itself (not the relay)

Cloudflare Tunnel (`cloudflared`) can expose the host's HTTP port. The host treats any request
carrying `cf-connecting-ip`, `x-forwarded-for` or similar headers as non-local, so a tunnel on
127.0.0.1 never skips the paired-device token.
