#!/usr/bin/env bash
# Fast pre-push local shift-left gate: static architecture/hygiene guards +
# targeted high-signal core/UI safety tests.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fmt --all -- --check
python3 -I scripts/check-file-budget.py
python3 -I scripts/check-architecture-purity.py
python3 -I scripts/check-workspace-dependencies.py
python3 -I scripts/check-plugin-contract.py --check
python3 -I scripts/check-ui-invariants.py
python3 -I scripts/check_skill_version.py
python3 -I scripts/check_docs_parity.py
cargo test --locked -p pica-ui --lib self_test_succeeds_from_1mib_windows_sized_caller_stack
cargo test --locked -p pica-ui --lib overlay_routing_handles_quick_open_palette_cross_switches_and_escape
cargo test --locked -p pica-ui --lib site_visibility_outranks_parent_publish_and_export_modals
cargo test --locked -p pica-workbench --lib write_gate_blocks_non_doc_read_only_and_overlay
