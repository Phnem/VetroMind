// Vetro Mind relay: Cloudflare Worker + Durable Objects.
//
// 1. Media hand-off (MediaObject): see below.
// 2. Remote-access tunnel (TunnelRoom): the host keeps one standing WebSocket (/agent); a phone opens /s/<sid>, the
//    host answers with /h/<sid>, and the room pipes the two sockets together byte for byte. Everything that crosses
//    is AES-GCM ciphertext made with a key that only the pairing QR carries, so this code never sees plaintext and
//    does no JSON parsing or crypto on the hot path (the free plan allows 10 ms of CPU per request).
//
// Media hand-off: Cloudflare Worker + Durable Object.
// A phone uploads a file with POST /media, the host downloads it with GET /m/<id>, and the object
// deletes itself after the first complete download or after 10 minutes, whichever comes first.
// Free plan request bodies are limited to 100 MB; the phone shrinks large photos to 10-20 MB first.

const MAX_BYTES = 100 * 1024 * 1024;
const CHUNK = 96 * 1024; // below the 128 KiB value limit of Durable Object storage
const TTL_MS = 10 * 60 * 1000;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

const json = (value, status = 200) =>
  new Response(JSON.stringify(value), { status, headers: { "content-type": "application/json" } });

function equal(a, b) {
  if (a.length !== b.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return diff === 0;
}

// Full access: the shared secret itself (used for deleting).
function authorized(request, env) {
  const wanted = env.RELAY_TOKEN || "";
  return !!wanted && equal(request.headers.get("x-vetro-auth") || "", wanted);
}

// Upload access: a short-lived ticket minted by the host, "<expiry unix s>.<hex HMAC-SHA256>" over
// "upload|<expiry>|<max bytes>". Paired phones never learn the shared secret.
async function ticketValid(request, env) {
  const wanted = env.RELAY_TOKEN || "";
  const [exp, sig] = (request.headers.get("x-vetro-ticket") || "").split(".");
  const now = Math.floor(Date.now() / 1000);
  if (!wanted || !/^\d{1,12}$/.test(exp || "") || !/^[0-9a-f]{64}$/.test(sig || "")) return false;
  if (Number(exp) < now || Number(exp) > now + 600) return false;
  const key = await crypto.subtle.importKey("raw", new TextEncoder().encode(wanted),
    { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  const mac = await crypto.subtle.sign("HMAC", key, new TextEncoder().encode(`upload|${exp}|${MAX_BYTES}`));
  const hex = [...new Uint8Array(mac)].map((b) => b.toString(16).padStart(2, "0")).join("");
  return equal(hex, sig);
}

const ROUTE = /^[0-9a-f]{32}$/;
const TUNNEL_PATH = /^\/(agent|s|h)(?:\/([0-9a-f]{24}))?$/;

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.pathname === "/health") return json({ ok: true, relay: "vetro-tunnel", version: 2 });
    const tunnel = url.pathname.match(TUNNEL_PATH);
    if (tunnel) {
      if (request.headers.get("upgrade") !== "websocket") return json({ error: "websocket required" }, 426);
      const [, kind, sid] = tunnel;
      const route = url.searchParams.get("rt") || "";
      if (!ROUTE.test(route) || (kind === "agent") === !!sid) return json({ error: "bad request" }, 400);
      // Only the host knows the shared secret; a phone proves itself later, by completing the encrypted handshake.
      if (kind !== "s" && !authorized(request, env)) return json({ error: "unauthorized" }, 401);
      return env.TUNNEL.get(env.TUNNEL.idFromName(route)).fetch(request);
    }
    if (request.method === "POST" && url.pathname === "/media") {
      if (!authorized(request, env) && !(await ticketValid(request, env))) return json({ error: "unauthorized" }, 401);
      const length = Number(request.headers.get("content-length") || 0);
      if (!length) return json({ error: "length required" }, 411);
      if (length > MAX_BYTES) return json({ error: "file larger than 100 MB" }, 413);
      const id = crypto.randomUUID();
      const stub = env.MEDIA.get(env.MEDIA.idFromName(id));
      const stored = await stub.fetch("https://do/put", {
        method: "PUT",
        headers: {
          "x-name": request.headers.get("x-name") || "file",
          "x-mime": request.headers.get("x-mime") || "application/octet-stream",
          "content-length": String(length),
        },
        body: request.body,
      });
      if (!stored.ok) return new Response(stored.body, { status: stored.status });
      return json({ id, url: `${url.origin}/m/${id}`, expires_in_s: TTL_MS / 1000 });
    }
    const match = url.pathname.match(/^\/m\/([0-9a-f-]{36})$/);
    if (match && UUID.test(match[1]) && (request.method === "GET" || request.method === "DELETE")) {
      // Download links are unguessable UUIDs; deleting still needs the shared secret.
      if (request.method === "DELETE" && !authorized(request, env)) return json({ error: "unauthorized" }, 401);
      const stub = env.MEDIA.get(env.MEDIA.idFromName(match[1]));
      return stub.fetch("https://do/" + request.method.toLowerCase(), { method: request.method });
    }
    return json({ error: "not found" }, 404);
  },
};

export class MediaObject {
  constructor(state) {
    this.state = state;
  }

  async fetch(request) {
    const path = new URL(request.url).pathname;
    if (request.method === "PUT") return this.put(request);
    if (request.method === "GET") return this.get();
    if (request.method === "DELETE") {
      await this.wipe();
      return json({ deleted: true });
    }
    return json({ error: "bad request" }, 400);
  }

  async put(request) {
    await this.wipe();
    const reader = request.body.getReader();
    let buffer = new Uint8Array(CHUNK);
    let filled = 0;
    let index = 0;
    let total = 0;
    let pending = {};
    const flush = async () => {
      if (Object.keys(pending).length) await this.state.storage.put(pending);
      pending = {};
    };
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      total += value.length;
      if (total > MAX_BYTES) {
        await this.wipe();
        return json({ error: "file larger than 100 MB" }, 413);
      }
      let offset = 0;
      while (offset < value.length) {
        const take = Math.min(CHUNK - filled, value.length - offset);
        buffer.set(value.subarray(offset, offset + take), filled);
        filled += take;
        offset += take;
        if (filled === CHUNK) {
          pending["c" + index++] = buffer;
          buffer = new Uint8Array(CHUNK);
          filled = 0;
          if (Object.keys(pending).length >= 64) await flush();
        }
      }
    }
    if (filled) pending["c" + index++] = buffer.slice(0, filled);
    await flush();
    await this.state.storage.put({
      meta: {
        name: request.headers.get("x-name") || "file",
        mime: request.headers.get("x-mime") || "application/octet-stream",
        chunks: index,
        size: total,
      },
    });
    await this.state.storage.setAlarm(Date.now() + TTL_MS);
    return json({ size: total });
  }

  async get() {
    const meta = await this.state.storage.get("meta");
    if (!meta) return json({ error: "expired" }, 404);
    const storage = this.state.storage;
    const wipe = () => this.wipe();
    let next = 0;
    const body = new ReadableStream({
      async pull(controller) {
        if (next >= meta.chunks) {
          controller.close();
          await wipe(); // first complete download consumes the file
          return;
        }
        const keys = [];
        for (let i = next; i < Math.min(next + 16, meta.chunks); i++) keys.push("c" + i);
        const parts = await storage.get(keys);
        for (const key of keys) controller.enqueue(parts.get(key));
        next += keys.length;
      },
    });
    return new Response(body, {
      headers: {
        "content-type": meta.mime,
        "content-length": String(meta.size),
        "x-vetro-name": encodeURIComponent(meta.name),
        "cache-control": "no-store",
      },
    });
  }

  async alarm() {
    await this.wipe();
  }

  async wipe() {
    await this.state.storage.deleteAll();
    await this.state.storage.deleteAlarm();
  }
}

// One room per host (named by a hash of its key). Hibernatable sockets keep the object out of memory while idle.
export class TunnelRoom {
  constructor(state) {
    this.state = state;
    this.state.setWebSocketAutoResponse(new WebSocketRequestResponsePair("ping", "pong"));
  }

  async fetch(request) {
    const [, kind, sid] = new URL(request.url).pathname.match(TUNNEL_PATH);
    const peers = (tag) => this.state.getWebSockets(tag);
    if (kind === "s" && !peers("agent").length) return json({ error: "host offline" }, 503);
    if (kind === "h" && !peers("c:" + sid).length) return json({ error: "no such stream" }, 404);

    const { 0: client, 1: server } = new WebSocketPair();
    if (kind === "agent") {
      for (const old of peers("agent")) {
        try { old.close(1000, "replaced"); } catch { /* already closed */ }
      }
      this.state.acceptWebSocket(server, ["agent"]);
    } else if (kind === "s") {
      this.state.acceptWebSocket(server, ["c:" + sid]);
      peers("agent")[0].send(JSON.stringify({ t: "open", sid }));
    } else {
      this.state.acceptWebSocket(server, ["h:" + sid]);
      for (const phone of peers("c:" + sid)) phone.send("ready");
    }
    return new Response(null, { status: 101, webSocket: client });
  }

  partner(ws) {
    const tag = this.state.getTags(ws).find((t) => t.startsWith("c:") || t.startsWith("h:"));
    if (!tag) return [];
    return this.state.getWebSockets((tag[0] === "c" ? "h:" : "c:") + tag.slice(2));
  }

  async webSocketMessage(ws, message) {
    for (const peer of this.partner(ws)) peer.send(message);
  }

  async webSocketClose(ws, code) {
    const safe = code === 1005 || code === 1006 || code === 1015 ? 1000 : code;
    for (const peer of this.partner(ws)) {
      try { peer.close(safe, "peer closed"); } catch { /* already closed */ }
    }
    try { ws.close(safe, "closed"); } catch { /* already closed */ }
  }

  async webSocketError(ws) {
    await this.webSocketClose(ws, 1011);
  }
}
