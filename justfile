export SDKROOT := if os() == "macos" { if env("SDKROOT", "") != "" { env("SDKROOT") } else { shell('p="$(xcrun --show-sdk-path 2>/dev/null || true)"; d="${p%/*}/MacOSX.sdk"; [ -n "$p" ] && [ -d "$d" ] && printf "%s" "$d" || printf "%s" "$p"') } } else { env("SDKROOT", "") }
export PATH := "/opt/homebrew/opt/rustup/bin:" + env_var("HOME") + "/.cargo/bin:/opt/homebrew/bin:" + env_var("PATH")

default:
    @just --list

# Run backend and web dev servers with hivemind
dev:
    hivemind Procfile.dev

# Seed the Coflect reference example smart docs
seed-coflect *args:
    cargo run -p coflect-example --bin coflect-seed -- {{args}}

# Run lockfile guard, formatting, lint, and frontend typecheck
check:
    cargo metadata --locked --format-version 1 >/dev/null
    pnpm --dir web install --frozen-lockfile --lockfile-only
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    pnpm --dir web run typecheck

# Run Rust workspace tests
test:
    cargo test --workspace

# Build release backend and production frontend
build:
    cargo build --release
    pnpm --dir web run build

# Tag vX.Y.Z on a clean main branch and push the tag
release version:
    #!/usr/bin/env bash
    set -euo pipefail
    if [[ ! "{{version}}" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
      echo "error: version must match vX.Y.Z (got '{{version}}')" >&2
      exit 1
    fi
    if [ -n "$(git status --porcelain)" ]; then
      echo "error: working tree is dirty; commit or stash changes first" >&2
      exit 1
    fi
    branch="$(git rev-parse --abbrev-ref HEAD)"
    if [ "$branch" != "main" ]; then
      echo "error: release must run on main (current branch: $branch)" >&2
      exit 1
    fi
    git fetch origin
    local_sha="$(git rev-parse refs/heads/main)"
    remote_sha="$(git rev-parse refs/remotes/origin/main)"
    if [ "$local_sha" != "$remote_sha" ]; then
      echo "error: local main ($local_sha) does not match origin/main ($remote_sha)" >&2
      exit 1
    fi
    if git rev-parse -q --verify "refs/tags/{{version}}" >/dev/null; then
      echo "error: tag '{{version}}' already exists" >&2
      exit 1
    fi
    git tag -a "{{version}}" -m "Release {{version}}"
    git push origin "{{version}}"

# Deploy a git ref to the test environment
deploy-test ref="main":
    #!/usr/bin/env bash
    set -euo pipefail
    if [ ! -f deploy/ansible/inventory.yml ]; then
      echo "error: deploy/ansible/inventory.yml not found (copy deploy/ansible/inventory.example.yml)" >&2
      exit 1
    fi
    ansible-playbook -i deploy/ansible/inventory.yml deploy/ansible/deploy.yml --limit test -e "niblet_env=test" -e "niblet_ref={{ref}}"

# Deploy an explicit release tag to production
deploy-prod tag:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ -z "{{tag}}" ]; then
      echo "error: explicit tag is required (e.g. just deploy-prod v0.1.0)" >&2
      exit 1
    fi
    if ! git rev-parse -q --verify "refs/tags/{{tag}}" >/dev/null; then
      echo "error: git tag '{{tag}}' not found" >&2
      exit 1
    fi
    if [ ! -f deploy/ansible/inventory.yml ]; then
      echo "error: deploy/ansible/inventory.yml not found (copy deploy/ansible/inventory.example.yml)" >&2
      exit 1
    fi
    ansible-playbook -i deploy/ansible/inventory.yml deploy/ansible/deploy.yml --limit prod -e "niblet_env=prod" -e "niblet_ref={{tag}}"
