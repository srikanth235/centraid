#!/usr/bin/env bash
# Run `./gradlew <args>` from mobile/, retrying only when a download did not arrive: a log line that
# says so (a failed Maven or plugin-portal GET, a status 4xx or 5xx, a timeout, a reset connection,
# a missing Gradle plugin, Robolectric's artifact fetcher failing) AND no test failure or compile
# error anywhere in the log. A real failure fails on the first attempt; failing tests are never
# re-run until they pass. Three attempts, 20 s then 40 s apart. `--refresh-dependencies` is not
# used: it re-downloads what is already cached and adds load to the repository that failed.
set -euo pipefail

attempts=3
transient='Could not (GET|HEAD|download|resolve) |AssertionError at MavenArtifactFetcher|Plugin \[id: .*\] was not found|Received status code [45][0-9][0-9]|(Read|Connect) timed out|Connection reset|UnknownHostException|SSLHandshakeException|Premature end of Content-Length'
real_failure='tests completed, [0-9]+ failed|^e: file://|There were failing tests'
log="$(mktemp)"
trap 'rm -f -- "$log"' EXIT

for ((attempt = 1; attempt <= attempts; attempt++)); do
  if ./gradlew "$@" 2>&1 | tee -- "$log"; then
    exit 0
  else
    status=("${PIPESTATUS[@]}")
  fi
  if [ "${status[1]}" -ne 0 ]; then
    echo "::error::could not capture the Gradle log" >&2
    exit "${status[1]}"
  fi
  # A failing test or a compile error is never retried, whatever else the log says: the retry is for a
  # download that did not arrive, and never re-runs failing tests until they pass.
  if [ "$attempt" -lt "$attempts" ] && grep -Eq "$transient" "$log" && ! grep -Eq "$real_failure" "$log"; then
    wait=$((attempt * 20))
    echo "::warning::gradlew failed on a download (attempt ${attempt} of ${attempts}); retrying in ${wait}s"
    sleep "$wait"
    continue
  fi
  exit "${status[0]}"
done
