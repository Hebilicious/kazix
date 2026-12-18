#!/usr/bin/env bash
set -euo pipefail

: "${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is required}"
: "${VERSION:?VERSION is required}"

sha="${TARGET_SHA:-$(git rev-parse HEAD)}"
core_version="${VERSION%%+*}"

if [[ "$core_version" == *-* ]]; then
  echo "Skipping floating major tag for prerelease ${VERSION}"
  exit 0
fi

major="${core_version%%.*}"
if [ "$major" = "0" ] || [ "$major" = "1" ]; then
  floating_tag="v1"
  tag_pattern='^v[01]\.[0-9]+\.[0-9]+(\+.*)?$'
else
  floating_tag="v${major}"
  tag_pattern="^v${major}\.[0-9]+\.[0-9]+(\+.*)?$"
fi

existing_tags="$(gh api --paginate "repos/${GITHUB_REPOSITORY}/tags?per_page=100" --jq '.[].name')"
latest="$(
  {
    printf '%s\n' "$existing_tags"
    printf 'v%s\n' "$core_version"
  } | grep -E "$tag_pattern" | sed 's/+.*//' | sort -V | tail -n1
)"

if [ "$latest" != "v${core_version}" ]; then
  echo "Skipping ${floating_tag} update: newer release ${latest} exists than v${core_version}"
  exit 0
fi

err_file="$(mktemp)"
trap 'rm -f "$err_file"' EXIT

if gh api "repos/${GITHUB_REPOSITORY}/git/ref/tags/${floating_tag}" >/dev/null 2>"$err_file"; then
  gh api --method PATCH "repos/${GITHUB_REPOSITORY}/git/refs/tags/${floating_tag}" \
    -f sha="$sha" \
    -F force=true >/dev/null
elif grep -q 'HTTP 404' "$err_file"; then
  gh api --method POST "repos/${GITHUB_REPOSITORY}/git/refs" \
    -f ref="refs/tags/${floating_tag}" \
    -f sha="$sha" >/dev/null
else
  cat "$err_file" >&2
  exit 1
fi

echo "Updated ${floating_tag} -> ${sha}"
