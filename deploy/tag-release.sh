#!/usr/bin/env bash
# Tags the workspace's version on the commit main's checks passed for, and
# starts release.yml on the tag (ci.yml, `tag`). Does nothing when the version
# has its tag already, unless its release never started. Needs gh, with GH_TOKEN,
# REPO (OWNER/NAME) and SHA, in a checkout of SHA with the tags.
set -euo pipefail

version=$(sed -n 's/^version = "\([0-9]*\.[0-9]*\.[0-9]*\)"$/\1/p' Cargo.toml | head -n 1)
if [ -z "$version" ]; then
  echo "::error::Cargo.toml has no version X.Y.Z"
  exit 1
fi
tag="v$version"

if git rev-parse --quiet --verify "refs/tags/$tag" >/dev/null; then
  if [ "$(git rev-parse "$tag^{commit}")" != "$SHA" ]; then
    echo "$tag is an earlier commit's: no new version here."
    exit 0
  fi
  runs=$(gh run list --repo "$REPO" --workflow release.yml --branch "$tag" --limit 1 --json databaseId --jq length)
  if [ "$runs" != 0 ]; then
    echo "$tag is here and its release has started already."
    exit 0
  fi
else
  newest=$(git tag --list 'v[0-9]*' | sed 's/^v//' | sort --version-sort | tail -n 1)
  if [ -n "$newest" ] && [ "$(printf '%s\n%s\n' "$newest" "$version" | sort --version-sort | tail -n 1)" != "$version" ]; then
    echo "::error::the version $version is below the newest release, $newest"
    exit 1
  fi
  object=$(gh api "repos/$REPO/git/tags" -f tag="$tag" -f message="openm2 $version" -f object="$SHA" -f type=commit --jq .sha)
  gh api "repos/$REPO/git/refs" -f ref="refs/tags/$tag" -f sha="$object" --silent
  echo "Tagged $SHA as $tag."
fi

gh workflow run release.yml --repo "$REPO" --ref "$tag"
echo "Started the release of $tag." | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
