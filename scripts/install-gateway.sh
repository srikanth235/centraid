#!/usr/bin/env bash
# Centraid gateway installer entrypoint (#1020, #1214).
# Delegates to deploy/vps/install.sh (binary release tarball + SHA256SUMS + identity check).
set -euo pipefail

SCRIPT_PATH="${BASH_SOURCE[0]:-}"
if [[ -n "$SCRIPT_PATH" && -f "$SCRIPT_PATH" ]]; then
  SCRIPT_DIR="$(cd "$(dirname "$SCRIPT_PATH")" && pwd)"
  VPS_INSTALL="${SCRIPT_DIR}/../deploy/vps/install.sh"
  if [[ -f "$VPS_INSTALL" ]]; then
    exec bash "$VPS_INSTALL" "$@"
  fi
fi

REPO="${CENTRAID_REPO:-srikanth235/centraid}"
REF="${CENTRAID_REF:-}"
command -v curl >/dev/null 2>&1 || { echo "error: curl required" >&2; exit 1; }
if [[ ! "$REF" =~ ^[[:xdigit:]]{40}$ ]]; then
  echo "error: remote bootstrap requires CENTRAID_REF to be an immutable 40-character commit SHA; for a checkout, run scripts/install-gateway.sh directly" >&2
  exit 2
fi

REMOTE_SCRIPT="$(mktemp)"
trap 'rm -f -- "$REMOTE_SCRIPT"' EXIT
URL="https://raw.githubusercontent.com/${REPO}/${REF}/deploy/vps/install.sh"
if ! curl --proto '=https' --tlsv1.2 -fsSL "$URL" -o "$REMOTE_SCRIPT"; then
  echo "error: could not download the installer pinned at ${REF}" >&2
  exit 1
fi
bash "$REMOTE_SCRIPT" "$@"
