#!/usr/bin/env bash
# Rebase one bosco PR onto its base, step by step, for a small local model.
# The script does every mechanical step; the model only resolves code conflicts.
# Instructions for the model: .claude/factory/local-rebase.md
#
#   rebase-pr.sh start <N>      worktree + rebase; stops at the first conflict
#   rebase-pr.sh continue <N>   after the model resolved the listed files
#   rebase-pr.sh finish <N>     regenerate, behaviour check, gate, push
#   rebase-pr.sh status <N>     merge state and CI checks, one shot
#   rebase-pr.sh abort <N>      drop the rebase and the worktree
#
# Exit codes: 0 ok, 1 usage or setup error, 2 conflicts to resolve,
# 3 build broken by the resolution, 4 behaviour drift, 5 gate failed,
# 6 someone else holds the PR or its head moved.
set -euo pipefail

# Generated or lock files: never hand-merged, taken from the base side and rebuilt.
AUTO_FILES='^(pnpm-lock\.yaml|Cargo\.lock|CHANGELOG\.md|apps/api/openapi\.json|baseline/.*)$'
BASELINE_PATHS=(apps/api/openapi.json baseline/)

die() { local code=$1; shift; echo "STOP: $*" >&2; exit "$code"; }

cmd=${1:-}
pr=${2:-}
[[ $cmd =~ ^(start|continue|finish|status|abort)$ && $pr =~ ^[0-9]+$ ]] \
  || die 1 "usage: rebase-pr.sh start|continue|finish|status|abort <PR number>"

repo=$(git rev-parse --show-toplevel)
state=$(git -C "$repo" rev-parse --path-format=absolute --git-common-dir)/rebase-pr/$pr

load_state() {
  [[ -f $state/env ]] || die 1 "no rebase in progress for #$pr; run: rebase-pr.sh start $pr"
  # shellcheck source=/dev/null
  source "$state/env"
  cd "$worktree"
}

# Lines a diff adds or removes, without headers: comparable across bases.
changed_lines() { grep -E '^[+-]' | grep -vE '^(\+\+\+|---) ' | sort || true; }

# During a rebase, --ours is the base side, --theirs the PR commit being replayed.
resolve_auto_files() {
  local file
  while IFS= read -r file; do
    [[ $file =~ $AUTO_FILES ]] || continue
    if git cat-file -e ":2:$file" 2>/dev/null; then
      git checkout --ours -- "$file"
      git add -- "$file"
    else
      git rm -q -- "$file"
    fi
    echo "auto: $file taken from the base side (rebuilt below or in finish)"
    case $file in
      pnpm-lock.yaml) pnpm install --lockfile-only >/dev/null && git add pnpm-lock.yaml ;;
      Cargo.lock) cargo metadata --format-version 1 >/dev/null && git add Cargo.lock ;;
    esac
  done < <(git diff --name-only --diff-filter=U)
}

print_conflicts() {
  local files file
  files=$(git diff --name-only --diff-filter=U)
  echo "CONFLICTS while replaying: $(git log -1 --format='%h %s' REBASE_HEAD)"
  echo "Resolve each file below, keeping the behaviour of BOTH sides, then run:"
  echo "  scripts/rebase-pr.sh continue $pr"
  for file in $files; do
    echo
    echo "== $worktree/$file"
    echo "   base commits that changed it since the PR branched:"
    git log --format='     %h %s' "$fork_point..origin/$base" -- "$file" | head -5
    echo "$file" >> "$state/hand-resolved"
  done
  exit 2
}

# Typecheck what the replayed commit touched, so every commit builds.
check_build() {
  local touched
  touched=$(git diff --cached --name-only HEAD)
  if grep -qE '\.(ts|tsx)$|package\.json$' <<<"$touched"; then
    pnpm typecheck >"$state/build.log" 2>&1 \
      || { tail -40 "$state/build.log"; die 3 "typecheck fails; fix the files above, then: rebase-pr.sh continue $pr"; }
  fi
  if grep -qE '\.rs$|Cargo\.toml$' <<<"$touched"; then
    SQLX_OFFLINE=true cargo check --workspace --all-targets >"$state/build.log" 2>&1 \
      || { tail -40 "$state/build.log"; die 3 "cargo check fails; fix the files above, then: rebase-pr.sh continue $pr"; }
  fi
}

rebasing() { [[ -d $(git rev-parse --git-path rebase-merge) ]]; }

# The rebase stopped: settle generated files, hand the rest to the model.
on_stop() {
  resolve_auto_files
  [[ -z $(git diff --name-only --diff-filter=U) ]] || print_conflicts
}

# The model resolved the listed files: check, stage, replay until the next stop.
step() {
  local file unresolved before
  while rebasing; do
    unresolved=()
    for file in $(git diff --name-only --diff-filter=U); do
      if [[ -f $file ]] && grep -qE '^(<<<<<<<|>>>>>>>)( |$)' "$file"; then
        unresolved+=("$file")
      else
        git add -A -- "$file"
      fi
    done
    if (( ${#unresolved[@]} )); then
      echo "Conflict markers still in: ${unresolved[*]}"
      print_conflicts
    fi
    check_build
    before=$(git rev-parse HEAD REBASE_HEAD)
    if git diff --cached --quiet HEAD; then
      echo "skip: $(git log -1 --format='%h %s' REBASE_HEAD) is empty after resolution (already in base)"
      git rebase --skip >"$state/git.log" 2>&1 || on_stop
    else
      GIT_EDITOR=true git rebase --continue >"$state/git.log" 2>&1 || on_stop
    fi
    if rebasing && [[ $(git rev-parse HEAD REBASE_HEAD) == "$before" ]]; then
      cat "$state/git.log"
      die 1 "git rebase made no progress; report this to a human"
    fi
  done
  echo "REBASE DONE. Next: scripts/rebase-pr.sh finish $pr"
}

case $cmd in
start)
  [[ ! -f $state/env ]] || die 1 "#$pr already in progress; continue, finish or abort it"
  read -r head base fork head_oid < <(gh pr view "$pr" \
    --json headRefName,baseRefName,isCrossRepository,headRefOid \
    -q '[.headRefName, .baseRefName, (.isCrossRepository|tostring), .headRefOid] | @tsv')
  [[ $fork == false ]] || die 1 "#$pr comes from a fork: out of scope"
  git -C "$repo" worktree list --porcelain | grep -qxF "branch refs/heads/$head" \
    && die 6 "branch $head is checked out in another worktree: someone may hold #$pr"
  git -C "$repo" fetch -q origin || git -C "$repo" fetch -q origin
  [[ $(git -C "$repo" rev-parse "origin/$head") == "$head_oid" ]] \
    || die 6 "origin/$head does not match the PR head; fetch again or ask"
  stamp=$(date +%Y%m%d%H%M%S)
  worktree=$(dirname "$repo")/bosco-rebase-$pr-$stamp
  git -C "$repo" worktree add -q "$worktree" -b "rebase-$pr-$stamp" "origin/$head"
  mkdir -p "$state"
  : > "$state/hand-resolved"
  fork_point=$(git -C "$repo" merge-base "origin/$base" "origin/$head")
  printf 'worktree=%q\nhead=%q\nbase=%q\nhead_oid=%q\nfork_point=%q\n' \
    "$worktree" "$head" "$base" "$head_oid" "$fork_point" > "$state/env"
  # What the PR meant to change in the behaviour baseline.
  git -C "$repo" diff "origin/$base...origin/$head" -- "${BASELINE_PATHS[@]}" \
    | changed_lines > "$state/intended"
  cd "$worktree"
  [[ -f $repo/.env ]] && cp "$repo/.env" .env || cp .env.example .env
  echo "setup: pnpm install in $worktree"
  pnpm install --frozen-lockfile >/dev/null 2>&1 || pnpm install >/dev/null
  echo "rebasing #$pr ($head) onto origin/$base"
  git rebase -q "origin/$base" >/dev/null 2>&1 || on_stop
  step
  ;;
continue)
  load_state
  step
  ;;
finish)
  load_state
  [[ ! -d $(git rev-parse --git-path rebase-merge) ]] || die 1 "rebase not done; run continue"
  echo "regenerating openapi.json and baseline/ (needs Docker and Postgres)"
  pnpm baseline:update >"$state/baseline.log" 2>&1 \
    || { tail -40 "$state/baseline.log"; die 5 "baseline:update failed"; }
  if [[ -n $(git status --porcelain -- "${BASELINE_PATHS[@]}") ]]; then
    git add -- "${BASELINE_PATHS[@]}"
    git commit -q -m "chore: regenerate openapi and behaviour baseline after rebase"
  fi
  git diff "origin/$base" HEAD -- "${BASELINE_PATHS[@]}" | changed_lines > "$state/actual"
  if ! diff -u "$state/intended" "$state/actual" > "$state/drift"; then
    cat "$state/drift"
    die 4 "behaviour changed compared with the PR's intent (- lost, + new). Do not push; report this to a human."
  fi
  echo "behaviour: same baseline changes as before the rebase"
  gate=(
    "pnpm install --frozen-lockfile" "pnpm lint" "pnpm format:check" "pnpm typecheck"
    "pnpm test" "pnpm openapi:check" "pnpm i18n:check" "pnpm test:integration" "pnpm test:e2e"
  )
  if git diff --name-only "origin/$base" HEAD | grep -qE '\.rs$|Cargo\.|^\.sqlx/'; then
    gate+=("cargo clippy --locked --workspace --all-targets -- -D warnings"
      "cargo test --locked --workspace" "cargo deny check")
  fi
  for check in "${gate[@]}"; do
    echo "gate: $check"
    $check >"$state/gate.log" 2>&1 || { tail -40 "$state/gate.log"; die 5 "gate failed: $check"; }
  done
  git fetch -q origin || git fetch -q origin
  [[ $(git rev-parse "origin/$head") == "$head_oid" ]] \
    || die 6 "origin/$head moved since start: someone else pushed. Do not push; report."
  git push -q --force-with-lease="$head:$head_oid" origin "HEAD:$head"
  echo "PUSHED #$pr: $(git rev-parse --short HEAD)"
  if [[ -s $state/hand-resolved ]]; then
    echo "Hand-resolved files (a reviewer must check them before merge):"
    sort -u "$state/hand-resolved" | sed 's/^/  /'
  fi
  echo "Next: scripts/rebase-pr.sh status $pr until every check has finished"
  ;;
status)
  load_state
  gh pr view "$pr" --json mergeStateStatus -q '"merge state: " + .mergeStateStatus'
  gh pr checks "$pr" || true
  ;;
abort)
  load_state
  git rebase --abort 2>/dev/null || true
  cd "$repo"
  git worktree remove --force "$worktree"
  git branch -D -q "$(basename "$worktree" | sed 's/^bosco-//')"
  rm -rf "$state"
  echo "aborted #$pr; worktree removed, PR untouched"
  ;;
esac
