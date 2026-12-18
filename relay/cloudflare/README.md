# Vetro Mind media relay

Fallback path for phone photos and files when the host cannot reach the phone over the LAN.

```
npx wrangler deploy
npx wrangler secret put RELAY_TOKEN
```

Then, in Vetro Mind on the host: enable the cloud relay in Settings, paste the Worker URL,
and save the same secret as `relay_auth_token`. Files live for at most ten minutes and are Phones receive only a five-minute signed upload ticket from the host (`x-vetro-ticket`), never this secret.
deleted after the first complete download. The free plan limits a request body to 100 MB,
so the phone shrinks photos to roughly 10–20 MB before uploading.
