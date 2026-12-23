#!/usr/bin/env bash
# Sync org checkouts into $KURULTAI_REPOS_DIR/<org>/
# then reindex the personal Kurultai instance (Brain Repos section).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
ENV_FILE="${KURULTAI_ENV_FILE:-$ROOT/.env}"
REPOS_DIR="${KURULTAI_REPOS_DIR:-${KURULTAI_REPOS_ROOT:-}}"
if [[ -z "$REPOS_DIR" && -f "$ENV_FILE" ]]; then
  REPOS_DIR="$(sed -n 's/^KURULTAI_REPOS_DIR=//p' "$ENV_FILE" | tail -n 1 | tr -d "\"'")"
fi
REPOS_ROOT="${REPOS_DIR:-$HOME/kurultai-repos}"
ORG="${KURULTAI_REPOS_ORG:-duketopceo}"
CONTAINER="${KURULTAI_PERSONAL_CONTAINER:-kurultai-personal}"
REPOS_LIST="${KURULTAI_REPOS_LIST:-$HOME/kurultai-repos.list}"

if [[ "${1:-}" == "--help" ]]; then
  cat <<EOF
Usage: $(basename "$0") [--pull-only|--index-only]

  Sync \$ORG repos under \$REPOS_ROOT/\$ORG/<repo>, then
  docker exec \$CONTAINER kurultai index --full

Env:
  KURULTAI_REPOS_DIR    checkout root, default $REPOS_ROOT
  KURULTAI_REPOS_ORG    default $ORG
  KURULTAI_REPOS_LIST   file with one repo name per line (# comments allowed),
                        default $REPOS_LIST; without it only kurultai syncs
  KURULTAI_PERSONAL_CONTAINER  default $CONTAINER
EOF
  exit 0
fi

mkdir -p "$REPOS_ROOT/$ORG"
cd "$REPOS_ROOT/$ORG"

REPOS=()
if [[ -e "$REPOS_LIST" ]]; then
  if [[ ! -f "$REPOS_LIST" || ! -r "$REPOS_LIST" ]]; then
    echo "ERROR: cannot read repo list $REPOS_LIST" >&2
    exit 1
  fi
  while IFS= read -r line || [[ -n "$line" ]]; do
    line="${line%%#*}"
    line="${line//[[:space:]]/}"
    [[ -n "$line" ]] && REPOS+=("$line")
  done < "$REPOS_LIST"
  if [[ ${#REPOS[@]} -eq 0 ]]; then
    echo "ERROR: repo list $REPOS_LIST names no repos" >&2
    exit 1
  fi
else
  if [[ -n "${KURULTAI_REPOS_LIST:-}" ]]; then
    echo "ERROR: KURULTAI_REPOS_LIST=$KURULTAI_REPOS_LIST is not a file; it must name a file with one repo per line" >&2
    exit 1
  fi
  echo "WARN: no repo list at $REPOS_LIST; syncing kurultai only" >&2
  REPOS=(kurultai)
fi

pull_only=0
index_only=0
case "${1:-}" in
  --pull-only) pull_only=1 ;;
  --index-only) index_only=1 ;;
  "") ;;
  *) echo "unknown arg: $1" >&2; exit 2 ;;
esac

if [[ "$index_only" -eq 0 ]]; then
  for repo in "${REPOS[@]}"; do
    url="https://github.com/${ORG}/${repo}.git"
    if [[ -d "$repo/.git" ]]; then
      echo "==> pull $ORG/$repo"
      git -C "$repo" fetch --depth=1 origin
      # Prefer main, fall back to master
      branch=$(git -C "$repo" remote show origin 2>/dev/null | awk '/HEAD branch/ {print $NF}')
      branch=${branch:-main}
      git -C "$repo" reset --hard "origin/${branch}" || git -C "$repo" reset --hard origin/main || true
    else
      echo "==> clone $ORG/$repo"
      git clone --depth=1 "$url" "$repo" || {
        echo "WARN: skip $repo (clone failed — private? set deploy key)" >&2
        continue
      }
    fi
  done
fi

if [[ "$pull_only" -eq 1 ]]; then
  echo "pull-only done under $REPOS_ROOT/$ORG"
  exit 0
fi

if ! docker ps --format '{{.Names}}' | grep -qx "$CONTAINER"; then
  echo "ERROR: container $CONTAINER not running" >&2
  exit 1
fi

echo "==> ensure config sources.repos → /data/repos"
# Merge, do not overwrite: strip only the managed [sources.repos]/[sources.pond]
# sections (and any previous copy of our managed block) from the live config,
# then append fresh ones. Other sections ([embed], [runtime], ...) are
# preserved — overwriting them once dropped embed config and crash-looped the
# daemon on embed_dim mismatch.
docker exec -u 0 "$CONTAINER" mkdir -p /data/.config/kurultai
docker exec -u 0 "$CONTAINER" bash -c '
CFG=/data/.config/kurultai/config.toml
touch "$CFG"
awk "
  /^# Managed by sync-and-reindex-repos\.sh/ { next }
  /^\[sources\.(repos|pond)\]/ { skip=1; next }
  /^\[/ { skip=0 }
  !skip { print }
" "$CFG" > "$CFG.new"
cat >> "$CFG.new" <<EOF

# Managed by sync-and-reindex-repos.sh — Brain Repos lattice from org checkouts.
[sources.repos]
enabled = true
kind = "github"
# Paths under here are <org>/<repo>/... → lattice <org>/<repo>
root_path = "/data/repos"

[sources.pond]
enabled = false
kind = "pond"
EOF
mv "$CFG.new" "$CFG"
chown -R 1000:1000 /data/.config/kurultai'

echo "==> kurultai index --full (personal)"
docker exec "$CONTAINER" kurultai index --full

echo "done: synced ${#REPOS[@]} repos, reindexed $CONTAINER"
