#!/usr/bin/env bash
# Runs the official litmus 0.18 WebDAV compliance suite against a target URL using the
# pinned Docker image built from docker/litmus/Dockerfile.
#
# Usage:
#   docker/litmus/run-litmus.sh <url> <username> <password>
#   TESTS="basic copymove props locks" docker/litmus/run-litmus.sh <url> <username> <password>
set -euo pipefail

if [[ $# -lt 3 ]]; then
  echo "Usage: $0 <url> <username> <password>" >&2
  exit 2
fi

URL="$1"
USERNAME="$2"
PASSWORD="$3"
IMAGE="${LITMUS_IMAGE:-fvoci-litmus:0.18}"
SUITES="${TESTS:-basic copymove props locks http}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

if command -v flock >/dev/null 2>&1; then
  (
    flock 9
    if ! docker image inspect "${IMAGE}" >/dev/null 2>&1; then
      docker build -t "${IMAGE}" "${SCRIPT_DIR}"
    fi
  ) 9>/tmp/fvoci-litmus-build.lock
elif ! docker image inspect "${IMAGE}" >/dev/null 2>&1; then
  docker build -t "${IMAGE}" "${SCRIPT_DIR}"
fi

CONTAINER_NAME="fvoci-litmus-$$-${RANDOM}"
trap 'docker rm -f "${CONTAINER_NAME}" >/dev/null 2>&1 || true' EXIT INT TERM

DOCKER_ARGS=(--rm --name "${CONTAINER_NAME}")
if [[ "$(uname -s)" == "Darwin" ]] || docker info --format '{{.OperatingSystem}}' 2>/dev/null | grep -qi 'docker desktop'; then
  URL="${URL/http:\/\/127.0.0.1:/http:\/\/host.docker.internal:}"
  URL="${URL/http:\/\/localhost:/http:\/\/host.docker.internal:}"
  DOCKER_ARGS+=(--add-host=host.docker.internal:host-gateway)
else
  DOCKER_ARGS+=(--network=host)
fi

docker run "${DOCKER_ARGS[@]}" \
  -e "TESTS=${SUITES}" \
  "${IMAGE}" --keep-going --no-colour "${URL}" "${USERNAME}" "${PASSWORD}"
