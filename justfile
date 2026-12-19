_sdk := "/Library/Developer/CommandLineTools/SDKs/MacOSX26.sdk"
export SDKROOT := if os() == "macos" { if path_exists(_sdk) == "true" { _sdk } else { env_var_or_default("SDKROOT", "") } } else { env_var_or_default("SDKROOT", "") }
export PATH := "/opt/homebrew/opt/rustup/bin:" + env_var("HOME") + "/.cargo/bin:/opt/homebrew/bin:" + env_var("PATH")

default:
    @just --list

# Run backend and web dev servers with hivemind
dev:
    hivemind Procfile.dev

# Run lockfile guard, formatting, lint, and frontend typecheck
check:
    cargo metadata --locked --format-version 1 >/dev/null
    pnpm --dir web install --frozen-lockfile --lockfile-only
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    pnpm --dir web run typecheck

# Run Rust and frontend tests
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
