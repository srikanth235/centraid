#!/usr/bin/env bash
# THE VPS INSTALLER (#1020, D-1020-G1; #1080). The release's binaries, one
# data directory, no service unless you ask for one.
#
# Three rules, each carried from the v0 installer it replaces
# (`scripts/install-gateway.sh`):
#
#   1. `set -euo pipefail`. A pipeline that half-worked must not look installed.
#   2. It NEVER installs an OS service silently. `--with-service` PRINTS the
#      commands; only `--yes` runs them. A gateway that started because a
#      tarball was unpacked is a gateway nobody chose to run.
#   3. Nothing is trusted that was not verified: the tarball is checked against
#      SHA256SUMS, and the installed binary's own identity stamp is checked
#      against the release it claims to be from (#1020 Artifacts). A digest
#      mismatch is an abort, not a warning.
#
# Usage:
#   install.sh --version v1.2.3 [--prefix /usr/local] [--data-dir DIR]
#              [--with-service] [--yes]
#   install.sh --local ./centraid-x86_64-unknown-linux-gnu.tar.gz --sums ./SHA256SUMS …
#
# `--local` installs an artifact already on disk, so a smoke run exercises THIS
# script and not a second copy of its logic.
#
# THE GATEWAY IS `centraid-gateway` (#1080). It is installed beside `centraid`
# when the tarball carries it, and the service this script offers is the one
# `centraid-gateway install` writes: a systemd user unit, which on a box nobody
# logs in to needs `loginctl enable-linger` to keep running.

set -euo pipefail

REPO="${CENTRAID_REPO:-srikanth235/centraid}"
BASE_URL="${CENTRAID_RELEASE_BASE_URL:-https://github.com/${REPO}/releases/download}"

version=""
local_tarball=""
local_sums=""
prefix="/usr/local"
data_dir=""
with_service=0
assume_yes=0

die() {
  echo "install.sh: $*" >&2
  exit 1
}

say() { echo "install.sh: $*" >&2; }

show_command() {
  printf 'install.sh:  ' >&2
  printf ' %q' "$@" >&2
  printf '\n' >&2
}

sha256_of() {
  file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$file" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$file" | awk '{print $1}'
  else
    die "sha256sum or shasum is required to verify the release"
  fi
}

while [ $# -gt 0 ]; do
  case "$1" in
    --version) version="${2:-}"; shift 2 ;;
    --local) local_tarball="${2:-}"; shift 2 ;;
    --sums) local_sums="${2:-}"; shift 2 ;;
    --prefix) prefix="${2:-}"; shift 2 ;;
    --data-dir) data_dir="${2:-}"; shift 2 ;;
    --with-service) with_service=1; shift ;;
    --yes) assume_yes=1; shift ;;
    -h|--help) sed -n '1,30p' "$0"; exit 0 ;;
    *) die "unknown argument $1 (--help)" ;;
  esac
done
[ -n "$prefix" ] || die "--prefix needs a directory"
if [[ "$prefix" != /* ]]; then prefix="$PWD/$prefix"; fi

# THE TRIPLE IS THE ARTIFACT NAME. The same rule v0's native matrix follows —
# `centraid-tunnel-native.${platform}-${arch}.node`, where the name IS the key
# (census §G5). An unrecognised host fails here rather than downloading
# something that will not exec.
case "$(uname -s)" in
  Linux) os="unknown-linux-gnu" ;;
  Darwin) os="apple-darwin" ;;
  *) die "$(uname -s) is not a supported host." ;;
esac
case "$(uname -m)" in
  x86_64|amd64) arch="x86_64" ;;
  aarch64|arm64) arch="aarch64" ;;
  *) die "$(uname -m) is not a supported architecture." ;;
esac
triple="${arch}-${os}"
say "host triple ${triple}"

work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT

tarball="centraid-${triple}.tar.gz"

if [ -n "$local_tarball" ]; then
  [ -f "$local_tarball" ] || die "no tarball at ${local_tarball}"
  cp -- "$local_tarball" "${work}/${tarball}"
  if [ -n "$local_sums" ]; then
    [ -f "$local_sums" ] || die "no SHA256SUMS at ${local_sums}"
    cp -- "$local_sums" "${work}/SHA256SUMS"
  else
    die "--local needs --sums: an unverified tarball is the thing this script exists to refuse"
  fi
else
  [ -n "$version" ] || die "pass --version vX.Y.Z or --local <tarball>"
  command -v curl >/dev/null 2>&1 || die "curl is required"
  say "downloading ${tarball} from ${BASE_URL}/${version}"
  curl --proto '=https' --tlsv1.2 -sSfL "${BASE_URL}/${version}/${tarball}" -o "${work}/${tarball}"
  curl --proto '=https' --tlsv1.2 -sSfL "${BASE_URL}/${version}/SHA256SUMS" -o "${work}/SHA256SUMS"
fi

# VERIFY, THEN UNPACK. In that order: unpacking first and checking afterwards
# has already written whatever the archive contained.
say "verifying ${tarball} against SHA256SUMS"
(
  cd "$work"
  # Select this triple's entry explicitly; `--ignore-missing` is not portable
  # across the Linux and macOS checksum tools.
  expected="$(awk -v name="$tarball" '$2 == name || $2 == "*" name { print $1; exit }' SHA256SUMS)"
  [ -n "$expected" ] \
    || { echo "install.sh: SHA256SUMS has no line for ${tarball}" >&2; exit 1; }
  [[ "$expected" =~ ^[0-9a-fA-F]{64}$ ]] \
    || { echo "install.sh: SHA256SUMS has an invalid digest for ${tarball}" >&2; exit 1; }
  actual="$(sha256_of "$tarball")"
  [ "$expected" = "$actual" ] \
    || { echo "install.sh: SHA256SUMS digest does not match ${tarball}" >&2; exit 1; }
)
say "checksum ok"

tar -xzf "${work}/${tarball}" -C "$work"
[ -f "${work}/centraid" ] || die "${tarball} does not contain a \`centraid\` binary at its root"

# THE IDENTITY STAMP (#1020 Artifacts, D-1020-G2). The binary reports the git
# sha and the artifact digest it was built from; the release publishes the same
# digest in `centraid-<triple>.identity.json`. Checking them here is what makes
# "the shell refuses a stale artifact" true on the install path as well as at
# `open`. Missing identity data is a refusal: continuing with an unchecked
# artifact would contradict the purpose of this stamp.
identity_expected=""
if [ -n "$local_tarball" ]; then
  candidate="${local_tarball%.tar.gz}.identity.json"
  if [ -f "$candidate" ]; then
    identity_expected="$candidate"
  else
    identity_expected="${work}/centraid-${triple}.identity.json"
    [ -f "$identity_expected" ] \
      || die "no identity JSON beside the local archive or inside it"
  fi
else
  curl --proto '=https' --tlsv1.2 -sSfL \
    "${BASE_URL}/${version}/centraid-${triple}.identity.json" \
    -o "${work}/identity.json" \
    || die "could not download the release identity JSON"
  identity_expected="${work}/identity.json"
fi

if [ -n "$identity_expected" ]; then
  reported="$("${work}/centraid" --version --json)"
  # One field at a time, by hand, because this script runs on a freshly
  # unpacked host where `jq` may not exist — and pulling in a JSON parser to
  # read three scalars would make the verification depend on something the
  # verification has not verified. `schemaVersion` is a NUMBER and the other two
  # are strings, so the extractor accepts both shapes; a quoted-only pattern
  # read `schemaVersion` as empty and this check died on its own artifact.
  field_of() {
    printf '%s' "$2" \
      | sed -n "s/.*\"$1\"[[:space:]]*:[[:space:]]*\"\([^\"]*\)\".*/\1/p" \
      | head -1
  }
  number_of() {
    printf '%s' "$2" \
      | sed -n "s/.*\"$1\"[[:space:]]*:[[:space:]]*\([0-9][0-9]*\).*/\1/p" \
      | head -1
  }
  expected_json="$(<"$identity_expected")"
  for field in gitSha digest schemaVersion; do
    want="$(field_of "$field" "$expected_json")"
    got="$(field_of "$field" "$reported")"
    if [ -z "$want" ] && [ -z "$got" ]; then
      want="$(number_of "$field" "$expected_json")"
      got="$(number_of "$field" "$reported")"
    fi
    [ -n "$want" ] || die "the release identity file states no ${field}"
    if [ "$want" != "$got" ]; then
      die "IDENTITY MISMATCH on ${field}: the release says '${want}', the binary says '${got}'. This artifact is not the one this release published — refusing to install it."
    fi
  done
  say "identity ok (gitSha, digest, schemaVersion all match the release)"
fi

install -d -- "${prefix}/bin"
install -m 0755 -- "${work}/centraid" "${prefix}/bin/centraid"
installed_version="$("${prefix}/bin/centraid" --version)"
say "installed ${prefix}/bin/centraid — ${installed_version}"

# THE GATEWAY, when this release's tarball carries it. Covered by the same
# SHA256SUMS line as the tarball it came out of.
gateway=""
if [ -f "${work}/centraid-gateway" ]; then
  install -m 0755 -- "${work}/centraid-gateway" "${prefix}/bin/centraid-gateway"
  gateway="${prefix}/bin/centraid-gateway"
  say "installed ${gateway}"
fi

install_symbols() {
  local name src dest path special
  case "$os" in
    unknown-linux-gnu) name="$1.dwp" ;;
    apple-darwin) name="$1.dSYM" ;;
  esac
  src="$work/$name"
  dest="$prefix/lib/debug/$name"
  if [ ! -e "$src" ] && [ ! -L "$src" ]; then return 0; fi
  for path in "$src" "$prefix/lib" "$prefix/lib/debug" "$dest"; do
    [ ! -L "$path" ] || die "refusing a symlink in the debug symbol path: $path"
  done
  if [ "$os" = apple-darwin ]; then
    [ -d "$src" ] || die "expected a debug symbol bundle at $src"
    install -d -- "$dest"
    # A recursive copy must not follow links inside a previous installation.
    special="$(find "$src" "$dest" ! -type d ! -type f -print | sed -n '1p')"
    [ -z "$special" ] || die "unexpected entry in debug symbol bundle: $special"
    cp -RP -- "$src/." "$dest/"
  else
    [ -f "$src" ] || die "expected a debug symbol file at $src"
    [ ! -e "$dest" ] || [ -f "$dest" ] || die "expected a file at $dest"
    install -d -- "$prefix/lib/debug"
    install -m 0644 -- "$src" "$dest"
  fi
  say "installed $dest"
}
install_symbols centraid
if [ -n "$gateway" ]; then install_symbols centraid-gateway; fi

if [ -z "$data_dir" ]; then
  data_dir="${XDG_DATA_HOME:-${HOME}/.local/share}/centraid-gateway"
fi
say "data directory ${data_dir} (back it up: it is the gateway's identity and every sealed object)"

if [ -z "$gateway" ]; then
  say ""
  say "THIS TARBALL CARRIES NO centraid-gateway BINARY, so no gateway was installed."
  [ "$with_service" -eq 0 ] || die "--with-service needs centraid-gateway in the release tarball"
  exit 0
fi

if [ "$with_service" -eq 0 ]; then
  say ""
  say "NO SERVICE was installed. That is the default."
  say "To run the gateway now:"
  show_command "$gateway" serve "--data-dir=$data_dir"
  say "To install a unit:        install.sh … --with-service"
  exit 0
fi

service_cmd=("$gateway" install "--data-dir=$data_dir")
enable_cmd="systemctl --user enable --now dev.centraid.gateway"

if [ "$assume_yes" -eq 0 ]; then
  say ""
  say "--with-service without --yes: the unit was NOT written and nothing was enabled."
  say "Read the unit first:"
  show_command "${service_cmd[@]}" --dry-run
  say "Then, if you agree with it:"
  show_command "${service_cmd[@]}"
  say "  ${enable_cmd}"
  say "  loginctl enable-linger \"\$USER\"   # on a box nobody logs in to"
  exit 0
fi

say "writing the unit (--yes)"
"${service_cmd[@]}"
say ""
say "The unit is written and the service is NOT enabled. Enabling is yours:"
say "  ${enable_cmd}"
say "  loginctl enable-linger \"\$USER\"   # on a box nobody logs in to"
