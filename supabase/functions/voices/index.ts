// Gives the app a temporary address of a voice file from the closed Hugging Face repository.
//
// The read token stays here, in the secret HF_VOICES_TOKEN. The app asks for a file by name, this function makes the
// first request with the token and passes on the signed CDN address Hugging Face answers with. That address opens one
// file and expires within the hour. The file itself goes from the CDN to the app and not through this function.
//
//   supabase secrets set HF_VOICES_TOKEN=...          (a fine-grained token that can only read this repository)
//   supabase functions deploy voices --no-verify-jwt  (the app has no account, so there is nobody to sign in)

const REPO = "https://huggingface.co/Vetrocml/qwen3-tts-1.7b-dialogue-adapters/resolve/main";

/** What the app downloads, see core-daemon/src/show.rs. Anything else in the repository stays closed. */
export const FILES = new Set([
  "base/Qwen3-TTS-12Hz-1.7B-Base-Q6_K.gguf",
  "adapters/en_talker_f16.gguf",
  "adapters/ru_female_talker_f16.gguf",
  "adapters/ru_male_2spk_talker_f16.gguf",
  "refs/ref_droider_lively_blend_65A_35B.wav",
  "refs/ref_female_lively_blend_50_50.wav",
]);

/** The app must never be sent to an address that is not Hugging Face's own storage. */
function signed(location: string | null): string | null {
  if (!location || !URL.canParse(location)) return null;
  const url = new URL(location);
  const ours = url.protocol === "https:" && /(^|\.)(hf\.co|huggingface\.co)$/.test(url.hostname);
  return ours && url.hostname !== "huggingface.co" ? url.href : null;
}

export async function handle(req: Request, token: string | undefined, ask: typeof fetch = fetch): Promise<Response> {
  const say = (status: number, text: string) => new Response(text, { status, headers: { "cache-control": "no-store" } });
  if (req.method !== "GET" && req.method !== "HEAD") return say(405, "GET only");
  const file = new URL(req.url).pathname.replace(/^(\/functions\/v1)?\/voices\//, "");
  if (!FILES.has(file)) return say(404, "No such voice file");
  if (!token) return say(503, "HF_VOICES_TOKEN is not set");
  const first = (url: string, method: string) =>
    ask(url, { method, redirect: "manual", headers: { authorization: `Bearer ${token}` } });
  const answer = await first(`${REPO}/${file}`, "HEAD");
  const location = answer.headers.get("location");
  const address = signed(location);
  if (answer.status === 302 && address) {
    return new Response(null, { status: 302, headers: { location: address, "cache-control": "no-store" } });
  }
  // A small file that is not in the big-file storage has no signed address: Hugging Face serves it itself, sometimes
  // from another path of the same site. Only the voice samples can be such, and they are short enough to pass through.
  if (file.startsWith("refs/") && (answer.status === 200 || (answer.status === 307 && location?.startsWith("/api/")))) {
    const body = await first(answer.status === 200 ? `${REPO}/${file}` : `https://huggingface.co${location}`, req.method);
    if (body.status === 200) {
      const headers = new Headers({ "cache-control": "no-store", "content-type": "application/octet-stream" });
      const length = body.headers.get("content-length");
      if (length && !body.headers.get("content-encoding")) headers.set("content-length", length);
      return new Response(body.body, { headers });
    }
  }
  console.error(`Hugging Face answered ${answer.status} for ${file}`);
  return say(502, "Hugging Face did not give an address");
}

if (import.meta.main) Deno.serve((req) => handle(req, Deno.env.get("HF_VOICES_TOKEN")));
