#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
endpoint="$(docker context inspect --format '{{.Endpoints.docker.Host}}')"
[[ "$endpoint" == unix://* ]] || { echo "Select a local Docker context." >&2; exit 1; }
[[ "$(docker --host "$endpoint" info --format '{{.OSType}}')" == linux ]]
docker --host "$endpoint" pull python@sha256:44cf1793efa7c7a476bb0f2cff81443f4a072c90c1cb127e2924933daa3e8c64
docker --host "$endpoint" pull searxng/searxng@sha256:dd79ab04f65f3a68b5fcf5530b6fb51958b2e1e965c9e771318571e600fcd5f2
docker --host "$endpoint" build --tag vetro-mind-browser:0.12.2 - < app-kmp/composeApp/src/desktopMain/resources/tools/Dockerfile
