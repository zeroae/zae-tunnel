cargo-audit-*.txt: `cargo audit` 0.23.0 (scripts/ci/install-cargo-audit.sh), advisory database of 2026-12-15, run in each folder (last 40 lines of its output).
cargo-tree-*.txt: `cargo tree -e normal --prefix none | sort -u`, one line for each package of the tree.
Clean release builds, from `cargo clean`, `/usr/bin/time`, aarch64, 20 cores: baseline 19.69 s wall / 134.60 s user; edge-hyper 22.40 s / 145.15 s; edge-pingora 33.54 s / 272.31 s.
Binaries (strip = true): baseline 3,478,888 B; edge-hyper 5,314,960 B; edge-pingora 11,617,328 B.
