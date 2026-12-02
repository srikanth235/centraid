#!/usr/bin/env bash
# Run `./gradlew <args>` from mobile/, retrying only when the failure is a download that did not
# arrive (a Maven or plugin-portal fetch, Robolectric's android-all jars): a real compile or test
# failure fails on the first attempt. Three attempts, 20 s then 40 s apart. `--refresh-dependencies`
# is not used: it re-downloads what is already cached and adds load to the repository that failed.
set -uo pipefail

attempts=3
transient='MavenArtifactFetcher|Could not (GET|HEAD|resolve|download)|Received status code|Read timed out|Connect timed out|Connection reset|Remote host terminated|Premature end of Content-Length|Plugin \[id: .*was not found|nativeruntime-dist-compat|android-all|SSLHandshakeException|UnknownHostException|HTTP error|IOException: Server returned HTTP response code'
log="$(mktemp)"
trap 'rm -f "$log"' EXIT

for attempt in $(seq 1 "$attempts"); do
  ./gradlew "$@" 2>&1 | tee "$log"
  status="${PIPESTATUS[0]}"
  [ "$status" -eq 0 ] && exit 0
  if [ "$attempt" -lt "$attempts" ] && grep -Eq "$transient" "$log"; then
    wait=$((attempt * 20))
    echo "::warning::gradlew failed on a download (attempt ${attempt} of ${attempts}); retrying in ${wait}s"
    sleep "$wait"
    continue
  fi
  exit "$status"
done
