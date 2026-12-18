"""Vast onstart supervisor. Only the instance-scoped key is available here."""
import base64, hashlib, hmac, http.client, http.server, json, os, ssl
import subprocess, tempfile, threading, time, urllib.request

env = os.environ
deadline = int(env["VETRO_END"])
token = "Bearer " + env["VETRO_TOKEN"]
started = time.time()
idle = 0
active = 0
process = None
lock = threading.Lock()
closing = threading.Event()


def destroy():
    closing.set()
    if env.get("VETRO_PROVIDER") == "runpod":
        # PID 1 exiting triggers the Pod's terminateOnExit policy.
        os._exit(0)
    url = "https://console.vast.ai/api/v0/instances/" + env["CONTAINER_ID"] + "/"
    while True:
        try:
            if process and process.poll() is None:
                process.kill()
            req = urllib.request.Request(url, method="DELETE", headers={
                "Authorization": "Bearer " + env["CONTAINER_API_KEY"]})
            urllib.request.urlopen(req, timeout=10).close()
        except Exception:
            pass
        time.sleep(15)


def expired(now):
    return (now >= deadline or (not idle and now - started >= 900)
            or (idle and not active and now - idle >= 180)
            or (process and process.poll() is not None))


def watchdog():
    while True:
        with lock:
            if expired(time.time()):
                closing.set()
                break
        time.sleep(0.5)
    destroy()


class Gateway(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def do_POST(self):
        global active, idle, deadline
        if not hmac.compare_digest(self.headers.get("Authorization", ""), token):
            return self.send_error(403)
        size = int(self.headers.get("Content-Length", "0"))
        if not 0 <= size <= 8 * 1024 * 1024:
            return self.send_error(413)
        body = self.rfile.read(size)
        with lock:
            if closing.is_set() or time.time() >= deadline:
                return self.send_error(410)
            if self.path == "/extend":
                new = json.loads(body)["end"]
                if new != deadline + 3600:
                    return self.send_error(409)
                deadline = new
                self.send_response(200)
                self.send_header("Content-Length", "0")
                return self.end_headers()
            if self.path == "/ready":
                self.send_response(200)
                self.send_header("Content-Length", "0")
                return self.end_headers()
            if self.path != "/v1/chat/completions":
                return self.send_error(404)
            active += 1
        conn = http.client.HTTPConnection("127.0.0.1", 8181, timeout=600)
        try:
            conn.request("POST", self.path, body, {"Content-Type": "application/json"})
            result = conn.getresponse()
            self.send_response(result.status)
            self.send_header("Content-Type", result.getheader("Content-Type", "application/json"))
            self.send_header("Transfer-Encoding", "chunked")
            self.end_headers()
            while data := result.read1(65536):
                self.wfile.write(b"%x\r\n" % len(data) + data + b"\r\n")
            self.wfile.write(b"0\r\n\r\n")
        finally:
            conn.close()
            with lock:
                active -= 1
                idle = time.time()

    def setup(self):
        self.request.settimeout(30)
        self.request = self.server.context.wrap_socket(self.request, server_side=True)
        super().setup()


def serve():
    global process, idle
    if env.get("VETRO_PROVIDER") != "runpod" and not (env.get("CONTAINER_API_KEY") and env.get("CONTAINER_ID")):
        raise RuntimeError("Missing instance identity")
    threading.Thread(target=watchdog, daemon=True).start()
    with tempfile.TemporaryDirectory() as wd:
        pem = os.path.join(wd, "tls.pem")
        model = os.path.join(wd, "model.gguf")
        with open(pem, "wb") as f:
            f.write(base64.b64decode(env.pop("VETRO_PEM")))
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(pem)
        os.unlink(pem)
        digest = hashlib.sha256()
        with urllib.request.urlopen(env["VETRO_URL"], timeout=90) as response, open(model, "wb") as f:
            while block := response.read(1024 * 1024):
                digest.update(block)
                f.write(block)
        if digest.hexdigest() != env["VETRO_SHA"]:
            raise RuntimeError("Model digest mismatch")
        process = subprocess.Popen(["/app/llama-server", "-m", model, "--host", "127.0.0.1",
                                    "--port", "8181", "-ngl", "999", "-c", "8192", "--no-webui"],
                                   env={k: v for k, v in env.items()
                                        if not k.startswith(("CONTAINER_", "VETRO_", "LLAMA_ARG_", "RUNPOD_"))},
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        while process.poll() is None:
            try:
                urllib.request.urlopen("http://127.0.0.1:8181/health", timeout=3).close()
                break
            except OSError:
                time.sleep(2)
        if process.poll() is not None:
            return
        server = http.server.ThreadingHTTPServer(("0.0.0.0", 8443), Gateway)
        server.context = context
        idle = time.time()
        server.serve_forever()


if __name__ == "__main__":
    try:
        serve()
    finally:
        destroy()
