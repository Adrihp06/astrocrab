#!/usr/bin/env bash
# Runs the check and keeps one GitHub issue open per quarantined source.
# It closes the issue when the source is read well again. Needs gh (signed in) and jq.
#   RALMAG_ISSUES_REPO=owner/name scripts/daily-check.sh
set -euo pipefail
repo=${RALMAG_ISSUES_REPO:?set it to owner/name}
bin=${RALMAG_BIN:-$HOME/.cargo/bin/ralmag}
label=source-health

code=0
result=$("$bin" check --rotate "${RALMAG_ROTATE:-100}" --json) || code=$?
open=$(gh issue list --repo "$repo" --state open --label "$label" --limit 200 --json number,title)
number() { jq -r --arg t "$1" 'map(select(.title == $t)) | .[0].number // empty' <<<"$open"; }
report() { # title, body
    [[ -n $(number "$1") ]] || gh issue create --repo "$repo" --label "$label" --title "$1" --body "$2"
}

crashed="The daily check could not run"
if ! jq -e '.sources | length > 0' <<<"$result" >/dev/null 2>&1; then
    report "$crashed" "\`ralmag check\` ended with code $code and no readable result."
    exit 1
fi
n=$(number "$crashed")
[[ -z $n ]] || gh issue close "$n" --repo "$repo" --comment "It runs again."

while IFS=$'\t' read -r id result_ quarantined detail; do
    title="Source not readable: $id"
    n=$(number "$title")
    if [[ $quarantined == true ]]; then
        # The detail is text from a third-party server: it stays inside a code block, without mentions.
        detail=$(tr -d '`@' <<<"$detail" | cut -c1-500)
        report "$title" "$(printf 'The daily check set `%s` aside: its silence no longer counts as "not found".\n\n```\n%s\n```\n\nIf the format changed, fix `sources/%s.toml`. This issue closes itself when the source is read well again.' "$id" "$detail" "$id")"
    elif [[ $result_ == ok && -n $n ]]; then
        gh issue close "$n" --repo "$repo" --comment "The source is read well again."
    fi
done < <(jq -r '.sources[] | [.source, .result, .quarantined, (.detail // "")] | @tsv' <<<"$result")

jq -r '"\(.sources | map(select(.result == "ok")) | length)/\(.sources | length) sources ok"' <<<"$result"
[[ $code == 0 || $code == 3 || $code == 4 ]]
