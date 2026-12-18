"""One short-lived SearXNG query. No listening socket, cookies or history."""
import signal
signal.alarm(20)
import json, os, secrets, sys
from urllib.parse import urlsplit
from datetime import datetime, timezone
q = sys.stdin.read().strip()
assert 0 < len(q) <= 500
os.environ.update(SEARXNG_SETTINGS_PATH="/tmp/settings.yml", SEARXNG_DATA_PATH="/tmp")
with open("/tmp/settings.yml", "w") as f:
    f.write("""use_default_settings:
  engines:
    keep_only: [brave, duckduckgo]
server:
  secret_key: %s
  limiter: false
  public_instance: false
search:
  formats: [json, html]
outgoing:
  request_timeout: 7.0
""" % secrets.token_hex())
from searx.webapp import app
with app.test_client(use_cookies=False) as client:
    data = client.post("/search", data={"q": q, "format": "json", "language":"auto",
                       "engines":"brave,duckduckgo"})
    if data.status_code != 200 or not data.is_json:
        raise SystemExit("Поиск недоступен")
    body = data.get_json()
    rows = []
    for r in body.get("results", []):
        u = r.get("url", "")
        # Some Brave results are relative click URLs normalized by SearXNG as http:///go/...
        if r.get("engine")=="brave" and u.startswith("http:///go/v1/"):
            u = "https://search.brave.com" + u[len("http://"):]
        try:
            parsed = urlsplit(u)
        except ValueError:
            continue
        if parsed.scheme not in ("http","https") or not parsed.hostname or parsed.username or len(u)>2000:
            continue
        rows.append(f'{len(rows)+1}. {r["title"][:200]}\n{u}\n{(r.get("content") or "")[:500]}')
        if len(rows) == 6:
            break
    source = "SearXNG"
    if not rows and body.get("unresponsive_engines"):
        # Do not replay blocked requests or try to solve a CAPTCHA.
        import urllib.request, urllib.parse, re, html
        lang = "ru" if re.search("[а-яА-ЯёЁ]",q) else "en"
        origin = "https://" + lang + ".wikipedia.org"
        endpoint = origin + "/w/rest.php/v1/search/page?q=" + urllib.parse.quote(q,safe="") + "&limit=5"
        request = urllib.request.Request(endpoint,headers={"User-Agent":"VetroAI/1.0 (Desktop research; Python urllib)"})
        with urllib.request.urlopen(request,timeout=6) as response:
            pages=json.load(response)["pages"]
        source = "Википедия · основной поиск недоступен"
        for page in pages:
            link=origin+"/wiki/"+urllib.parse.quote(page["key"])
            snippet=html.unescape(re.sub("<[^>]+>", "", page.get("excerpt") or ""))[:500]
            rows.append(f'{len(rows)+1}. {page["title"]}\n{link}\n{snippet}')
    result = source + " · " + datetime.now(timezone.utc).strftime("%Y-%m-%d UTC") + "\n\n" + ("\n\n".join(rows) or "Ничего не найдено")
    print("VETRO_RESULT " + json.dumps({"text":result}), flush=True)
