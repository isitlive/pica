#!/usr/bin/env bash
# Fast pre-push local shift-left gate: static architecture/hygiene guards +
# targeted high-signal core/UI safety tests.
set -euo pipefail
cd "$(dirname "$0")/.."

# libtest exits successfully even when a stale filter matches zero tests.
run_required_test() {
  local package="$1" name="$2" output
  output="$(cargo test --locked -p "$package" --lib "$name" -- --exact --color never)" || {
    printf '%s\n' "$output"
    return 1
  }
  printf '%s\n' "$output"
  if [[ "$output" != *"test result: ok. 1 passed;"* ]]; then
    echo "ERROR: expected one passing test for $package $name" >&2
    return 1
  fi
}

cargo fmt --all -- --check
python3 -I scripts/check-repo-guards.py
python3 -I scripts/check-workspace-dependencies.py
python3 -I scripts/check_skill_version.py
python3 -I scripts/check_docs_parity.py
run_required_test pica-ui self_test::tests::self_test_succeeds_from_1mib_windows_sized_caller_stack
run_required_test pica-ui window::shortcuts::tests::overlay_routing_handles_quick_open_and_escape
run_required_test pica-ui ui_layers::ui_layers_keys::tests::site_visibility_outranks_parent_publish_and_export_modals
run_required_test pica-workbench write_gate::tests::write_gate_blocks_non_doc_read_only_and_overlay
