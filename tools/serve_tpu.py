"""Run on your single-host TPU VM inside a vLLM TPU environment."""
import argparse
import base64
import ipaddress
import json
import os
import re
import ssl
import subprocess
import tempfile
import urllib.request
from pathlib import Path


def metadata(field):
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    request = urllib.request.Request(
        "http://metadata.google.internal/computeMetadata/v1/" + field,
        headers={"Metadata-Flavor": "Google"},
    )
    with opener.open(request, timeout=5) as response:
        if response.headers.get("Metadata-Flavor") != "Google":
            raise ValueError("Missing Google metadata header")
        return response.read(512).decode().strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("node", help="Cloud TPU node name")
    parser.add_argument("model", help="Hugging Face model ID with a chat template")
    parser.add_argument("--tp", type=int, default=1, choices=(1, 2, 4, 8))
    args = parser.parse_args()
    if not re.fullmatch("[a-z0-9-]{1,63}", args.node) or not re.fullmatch(
        r"[A-Za-z0-9_][A-Za-z0-9_.-]*/[A-Za-z0-9_][A-Za-z0-9_.-]*", args.model
    ) or args.model.lower().endswith(".gguf"):
        parser.error("Expected a node name and org/model for vLLM TPU")
    from vllm.platforms import current_platform
    if not current_platform.is_tpu():
        raise SystemExit("vLLM has no active TPU platform")
    profile = {
        "node": args.node,
        "project": metadata("project/project-id"),
        "zone": metadata("instance/zone").split("/")[-1],
        "ip": str(ipaddress.IPv4Address(metadata("instance/network-interfaces/0/ip"))),
        "model": args.model,
    }
    if os.environ.get("VLLM_API_KEY"):
        raise SystemExit("Use a dedicated private VM without an existing VLLM_API_KEY")
    with tempfile.TemporaryDirectory(prefix="vetro-tpu-") as temp:
        key, cert = Path(temp, "key.pem"), Path(temp, "cert.pem")
        subprocess.run([
            "openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1",
            "-nodes", "-days", "2", "-keyout", key, "-out", cert,
            "-subj", "/CN=tpu.vetro.internal", "-addext", "subjectAltName=DNS:tpu.vetro.internal",
            "-addext", "basicConstraints=critical,CA:FALSE",
        ], check=True)
        profile["cert"] = base64.b64encode(ssl.PEM_cert_to_DER_cert(cert.read_text())).decode()
        print("Vetro TPU", base64.b64encode(json.dumps(profile).encode()).decode(), sep="\n", flush=True)
        subprocess.run([
            "vllm", "serve", args.model, "--host", "127.0.0.1", "--port", "18443",
            "--max-model-len", "8192", "--tensor-parallel-size", str(args.tp),
            "--ssl-certfile", cert, "--ssl-keyfile", key,
        ], check=True)


if __name__ == "__main__":
    main()
