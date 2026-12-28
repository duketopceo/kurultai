#!/usr/bin/env bash
# Sync listed repos into $KURULTAI_REPOS_DIR/<owner>/<repo>/,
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

  Sync listed repos under \$REPOS_ROOT/<owner>/<repo>, then
  docker exec \$CONTAINER kurultai index --full

Env:
  KURULTAI_REPOS_DIR    checkout root, default $REPOS_ROOT
  KURULTAI_REPOS_ORG    default $ORG
  KURULTAI_REPOS_LIST   file with one owner/repo per line (# comments allowed;
                        a bare name means \$KURULTAI_REPOS_ORG/<name>),
                        default $REPOS_LIST. The list is also written to the
                        config as the index allowlist. Without it only
                        kurultai syncs and every checkout is indexed.
  KURULTAI_PERSONAL_CONTAINER  default $CONTAINER
EOF
  exit 0
fi

mkdir -p "$REPOS_ROOT"

REPOS=()
ALLOWLIST=""
if [[ -e "$REPOS_LIST" ]]; then
  if [[ ! -f "$REPOS_LIST" || ! -r "$REPOS_LIST" ]]; then
    echo "ERROR: cannot read repo list $REPOS_LIST" >&2
    exit 1
  fi
  while IFS= read -r line || [[ -n "$line" ]]; do
    line="${line%%#*}"
    line="${line//[[:space:]]/}"
    [[ -z "$line" ]] && continue
    [[ "$line" == */* ]] || line="$ORG/$line"
    if [[ ! "$line" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ || "/$line/" == */./* || "/$line/" == */../* ]]; then
      echo "ERROR: repo list $REPOS_LIST: '$line' is not owner/repo" >&2
      exit 1
    fi
    REPOS+=("$line")
    ALLOWLIST="${ALLOWLIST:+$ALLOWLIST,}$line"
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
  REPOS=("$ORG/kurultai")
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
    url="https://github.com/${repo}.git"
    dir="$REPOS_ROOT/$repo"
    if [[ -d "$dir/.git" ]]; then
      echo "==> pull $repo"
      git -C "$dir" fetch --depth=1 origin
      # Prefer main, fall back to master
      branch=$(git -C "$dir" remote show origin 2>/dev/null | awk '/HEAD branch/ {print $NF}')
      branch=${branch:-main}
      git -C "$dir" reset --hard "origin/${branch}" || git -C "$dir" reset --hard origin/main || true
    else
      echo "==> clone $repo"
      mkdir -p "$(dirname "$dir")"
      git clone --depth=1 "$url" "$dir" || {
        echo "WARN: skip $repo (clone failed — private? set deploy key)" >&2
        continue
      }
    fi
  done
fi

if [[ "$pull_only" -eq 1 ]]; then
  echo "pull-only done under $REPOS_ROOT"
  exit 0
fi

# A full reindex drops whatever the allowlist omits, so an owner with no entry
# at all is more likely a forgotten line than an intended removal.
if [[ -n "$ALLOWLIST" ]]; then
  listed_owners=",$(printf '%s' "$ALLOWLIST" | tr ',' '\n' | cut -d/ -f1 | tr '[:upper:]' '[:lower:]' | tr '\n' ','),"
  missing=()
  for owner_dir in "$REPOS_ROOT"/*/; do
    owner_dir="${owner_dir%/}"
    [[ -d "$owner_dir" && ! -L "$owner_dir" ]] || continue
    owner="$(basename "$owner_dir" | tr '[:upper:]' '[:lower:]')"
    [[ "$listed_owners" == *",$owner,"* ]] || missing+=("$(basename "$owner_dir")")
  done
  if [[ ${#missing[@]} -gt 0 ]]; then
    echo "WARN: owner directories under $REPOS_ROOT with no entry in $REPOS_LIST: ${missing[*]}" >&2
    echo "ERROR: aborting before reindex; list their repos as owner/repo or remove the directories" >&2
    exit 1
  fi
fi

# A listed repo with no checkout (clone failed) would be dropped by the reindex.
if [[ -n "$ALLOWLIST" ]]; then
  absent=()
  for repo in "${REPOS[@]}"; do
    dir="$REPOS_ROOT/$repo"
    [[ -d "$dir" && ! -L "$dir" ]] || absent+=("$repo")
  done
  if [[ ${#absent[@]} -gt 0 ]]; then
    echo "ERROR: no checkout under $REPOS_ROOT for listed repos: ${absent[*]}" >&2
    echo "ERROR: aborting before reindex; fix the clone or remove them from $REPOS_LIST" >&2
    exit 1
  fi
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
repos_changed="$(docker exec -u 0 "$CONTAINER" bash -c '
ALLOWLIST="$1"
CFG=/data/.config/kurultai/config.toml
touch "$CFG"
reconcile_line="$(awk "/^\[/ { r = /^\[sources\.repos\]/ } r && /^[ \t]*reconcile[ \t]*=/" "$CFG")"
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
EOF
if [[ -n "$ALLOWLIST" ]]; then
  printf "repos = \"%s\"\n" "$ALLOWLIST" >> "$CFG.new"
fi
if [[ -n "$reconcile_line" ]]; then
  printf "%s\n" "$reconcile_line" >> "$CFG.new"
fi
cat >> "$CFG.new" <<EOF

[sources.pond]
enabled = false
kind = "pond"
EOF
repos_line() { awk "/^\[/ { r = /^\[sources\.repos\]/ } r && /^repos[ \t]*=/" "$1"; }
[[ "$(repos_line "$CFG")" == "$(repos_line "$CFG.new")" ]] || echo changed
mv "$CFG.new" "$CFG"
chown -R 1000:1000 /data/.config/kurultai' bash "$ALLOWLIST")"

# The daemon read its config at startup, and its own syncs must use the new
# allowlist; the `index` below is a separate process that reads it fresh.
if [[ -n "$repos_changed" ]]; then
  echo "==> repos allowlist changed; restarting $CONTAINER"
  docker restart "$CONTAINER" >/dev/null
fi

echo "==> kurultai index --full (personal)"
docker exec "$CONTAINER" kurultai index --full

echo "done: synced ${#REPOS[@]} repos, reindexed $CONTAINER"
