# Copyright (c) Preck.Dev
set -x
cargo clippy --locked -p preck-shell --all-targets -- -D warnings || exit 1
cargo test --locked -q -p preck-shell --lib || exit 1
cargo test --locked -q -p servo --test move_webview -- --exact test_a_page_moves_to_another_rendering_context_without_loading_again || exit 1
python3 etc/mutants-603.py 2>&1 | tee "$JOB_RESULTS/mutants.log"
