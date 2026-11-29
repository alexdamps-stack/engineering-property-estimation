#!/usr/bin/env bash
# Run Cargo tests with temporary Linux build output.
set -euo pipefail

# The WSL command can start a non-login shell without rustup on PATH.
if ! command -v cargo >/dev/null 2>&1 && [ -f "$HOME/.cargo/env" ]; then
  # shellcheck disable=SC1091
  . "$HOME/.cargo/env"
fi

mkdir -p -- "$HOME/.cache"
test_target=$(mktemp -d -- "$HOME/.cache/thermo-test.XXXXXXXXXX")

cleanup() {
  local status=$?
  if rm -rf -- "$test_target"; then
    if [[ -n ${WSL_DISTRO_NAME:-} ]]; then
      local trim=(fstrim -v /)
      if (( EUID != 0 )); then
        trim=(sudo -n "${trim[@]}")
      fi
      if ! "${trim[@]}" 2>/dev/null; then
        printf 'Test artifacts removed. WSL trim was unavailable. To retry, run sudo fstrim -v / in Ubuntu.\n' >&2
      fi
    fi
  else
    printf 'Could not remove Cargo test artifacts at %s\n' "$test_target" >&2
    if (( status == 0 )); then
      status=1
    fi
  fi
  exit "$status"
}

trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

export CARGO_TARGET_DIR="$test_target"
export CARGO_BUILD_BUILD_DIR="$test_target"
export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-0}"
export CARGO_PROFILE_TEST_DEBUG="${CARGO_PROFILE_TEST_DEBUG:-0}"

cargo test --locked --target-dir "$test_target" "$@"
