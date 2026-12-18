"""Chromium + Browser Use Actor. No network interface except container loopback.
All page reads must pass the host's GET-only origin gate over stdio.
"""
import signal
signal.alarm(60)
import asyncio, base64, json, os, subprocess, sys, time, urllib.request
from browser_use import BrowserSession
from playwright.async_api import async_playwright

def emit(tag, value):
    print(tag + " " + json.dumps(value), flush=True)

async def audit():
    cfg = json.loads(sys.stdin.readline())
    proc = subprocess.Popen(["/usr/bin/chromium", "--no-sandbox", "--headless", "--disable-gpu",
        "--disable-background-networking", "--disable-extensions", "--disable-sync", "--disable-dev-shm-usage",
        "--user-data-dir=/tmp/profile", "--remote-debugging-port=9222", "--no-first-run", "about:blank"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    endpoint = "http://127.0.0.1:9222"
    for _ in range(80):
        try:
            urllib.request.urlopen(endpoint + "/json/version",timeout=1).close()
            break
        except OSError:
            await asyncio.sleep(.1)
    session = BrowserSession(cdp_url=endpoint, is_local=False, keep_alive=True)
    await session.start()
    actor = await session.get_current_page()
    assert actor is not None
    async with async_playwright() as pw:
        browser = await pw.chromium.connect_over_cdp(endpoint)
        ctx = browser.contexts[0]
        page = ctx.pages[0]
        denied = 0
        async def intercept(route):
            nonlocal denied
            req = route.request
            if req.method == "GET" and req.resource_type in ("document","script","stylesheet","image","font"):
                emit("VETRO_GET", {"url":req.url,"type":req.resource_type})
                answer = json.loads(sys.stdin.readline())
                if answer.get("data") is not None:
                    return await route.fulfill(status=200, content_type=answer["mime"],
                        body=base64.b64decode(answer["data"]))
            denied += 1
            await route.abort()
        await ctx.route("**/*", intercept)
        page.set_default_timeout(4000)
        shots, rows = {}, []
        for width in (360, 1440):
            await page.set_viewport_size({"width":width,"height":820})
            await page.goto(cfg["url"],wait_until="domcontentloaded",timeout=16000)
            await page.wait_for_timeout(400)
            steps = []
            for selector in cfg["clicks"]:
                # No replay of an issued click. Only refresh a missing selector.
                for attempt in range(3):
                    elements = await actor.get_elements_by_css_selector(selector)
                    if elements:
                        break
                    await page.wait_for_timeout(350)
                if len(elements)!=1:
                    steps.append(f"{selector} · найдено {len(elements)}, клик пропущен")
                    break
                if await page.locator(selector).evaluate("el => !!el.closest('form') || el.matches('input[type=file],a[download]')"):
                    steps.append("Действие с формой или загрузкой отклонено")
                    break
                await elements[0].click()
                steps.append(f"{selector} · клик" + (f", поиск повторён {attempt} р." if attempt else ""))
                await page.wait_for_timeout(450)
            report = await page.evaluate("""() => {
              const all=[...document.querySelectorAll('body *')].slice(0,4000);
              const label=e=>(e.tagName.toLowerCase()+(e.id?'#'+e.id:'')+' '+(e.innerText||'').slice(0,45));
              const outside=all.filter(e=>{const r=e.getBoundingClientRect();return r.width && (r.left< -1||r.right>innerWidth+1)});
              const small=all.filter(e=>{const r=e.getBoundingClientRect();return e.matches('button,a[href],input') && r.width && (r.width<44||r.height<44)});
              return [document.title, Math.max(0,document.documentElement.scrollWidth-innerWidth),outside.slice(0,5).map(label),small.length,document.body.innerText.slice(0,450),
                 all.filter(e=>e.id && e.matches('a,button,[role=button]') && e.offsetWidth && !e.closest('form'))
                    .slice(0,10).map(e=>'#'+CSS.escape(e.id)+' '+(e.innerText||'').slice(0,35))]
            }""")
            title, extra, offenders, small, text, controls = report
            rows.append(f"{width} px · {title}\n" + "\n".join(steps) +
                f"\nГоризонтальный выход {extra} px · малых целей {small}\n" + "\n".join(offenders) + "\n" + text +
                ("\nДоступные элементы\n" + "\n".join(controls) if controls else ""))
            data = await page.screenshot(type="jpeg",quality=74,animations="disabled",timeout=5000)
            shots[f"layout-{width}.jpg"] = base64.b64encode(data).decode()
        emit("VETRO_RESULT",{"text":"\n\n".join(rows)+f"\nЗаблокировано запросов: {denied}", "files":shots})
        # The one-shot container owns Chromium. Do not reconnect CDP on teardown.
        os._exit(0)

asyncio.run(audit())
