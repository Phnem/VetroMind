// deno test supabase/functions/voices
import { FILES, handle } from "./index.ts";

const file = [...FILES][1];
const call = (path: string, location: string | null, status = 302, token: string | undefined = "secret", method = "GET") => {
  const seen: { url: string; auth: string | null }[] = [];
  const ask = ((url: string, init: RequestInit) => {
    seen.push({ url, auth: new Headers(init.headers).get("authorization") });
    return Promise.resolve(new Response(null, { status, headers: location ? { location } : {} }));
  }) as typeof fetch;
  return handle(new Request(`https://x.supabase.co${path}`, { method }), token, ask).then((r) => ({ r, seen }));
};
const same = (a: unknown, b: unknown) => {
  if (a !== b) throw new Error(`${a} instead of ${b}`);
};

Deno.test("a known file gets the signed address and not the token", async () => {
  for (const base of ["/functions/v1/voices/", "/voices/"]) {
    const { r, seen } = await call(base + file, "https://cas-bridge.xethub.hf.co/a?Signature=1");
    same(r.status, 302);
    same(r.headers.get("location"), "https://cas-bridge.xethub.hf.co/a?Signature=1");
    same(seen[0].auth, "Bearer secret");
    same([...r.headers].flat().join().includes("secret"), false);
  }
});

Deno.test("anything outside the list never reaches Hugging Face", async () => {
  for (const path of ["README.md", "refs/ref_en_S1_male.wav", "../../other", "", `${file}/..`, `${file}%2f..%2fx`]) {
    const { r, seen } = await call(`/functions/v1/voices/${path}`, "https://cdn.hf.co/a");
    same(r.status, 404);
    same(seen.length, 0);
  }
  same((await call(`/voices/${file}`, "https://cdn.hf.co/a", 302, "secret", "POST")).r.status, 405);
});

Deno.test("no address, a strange address or no token is an error", async () => {
  for (const to of [null, "https://evil.example/a", "https://evilhf.co/a", "http://cdn.hf.co/a", "https://huggingface.co/login"]) {
    same((await call(`/voices/${file}`, to)).r.status, 502);
  }
  same((await call(`/voices/${file}`, null, 401)).r.status, 502);
  same((await handle(new Request(`https://x/voices/${file}`), undefined)).status, 503);
});

Deno.test("a small voice sample without a signed address is passed through", async () => {
  const small = [...FILES].find((f) => f.startsWith("refs/"))!;
  const seen: string[] = [];
  const ask = ((url: string, init: RequestInit) => {
    seen.push(url);
    return Promise.resolve(
      init.method === "HEAD" ? new Response(null, { status: 307, headers: { location: "/api/resolve-cache/a" } }) : new Response("RIFF"),
    );
  }) as typeof fetch;
  const r = await handle(new Request(`https://x/voices/${small}`), "secret", ask);
  same(await r.text(), "RIFF");
  same(seen[1], "https://huggingface.co/api/resolve-cache/a");
  same((await call(`/voices/${small}`, "//evil.example/api/", 307)).r.status, 502);
  same((await call(`/voices/${file}`, "/api/resolve-cache/a", 307)).r.status, 502);
});
