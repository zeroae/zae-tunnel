#!/usr/bin/env bash
# PROTOTYPE. snow's own tests over the patched copy: as published, with hfs, with its Kyber1024
# (needs a C compiler), and with the test vectors.
set -euo pipefail
cd "$(dirname "$0")/crates/snow"
for features in "" hfs hfs,use-pqcrypto-kyber1024 vector-tests,hfs,use-pqcrypto-kyber1024; do
  echo "\$ cargo test${features:+ --features $features}   (in crates/snow)"
  cargo test --features "$features" 2>&1 | grep -E 'Running|Doc-tests|^running|test result|^error|^warning: unused|hfs|vectors_' 
  echo
done
