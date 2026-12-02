# prototype/aws-emulator

Throwaway measurement for issue #48: how much of the broker can be tested against `aws/aws-emulator` 1.0.1020, and what the embedded crate costs. The answer is in [RESULTS.md](RESULTS.md). Nothing here is product code.

Needs: `aws` CLI v2, `curl`, `python3` with `PyJWT` and `cryptography`, `cargo`, `gpg`, `dpkg-deb`. No sudo; no AWS account or profile (`env.sh` unsets `AWS_PROFILE`, sets a private `HOME`, the emulator's CA and test credentials).

| Result | Command |
|---|---|
| Install 1.0.1020 into `tools/emu` (GPG-verified) | `scripts/install-emulator.sh` |
| Start it (free port, telemetry off, auth off, private HOME) | `scripts/start-emulator.sh` ; stop: `kill "$(cat run/emu.pid)"` |
| DynamoDB, KMS (+ outside verification), Systems Manager, Cognito, API Gateway v2, Lambda rows | `scripts/probe-all.sh \| tee results/probe-all.txt` (calls `scripts/verify_kms.py`, `scripts/verify_cognito.py`) |
| IAM, tag-condition, throttling rows | `scripts/iam-probe.sh` (after `probe-all.sh`) |
| DynamoDB and KMS through the AWS SDK for Rust, and `StartSession` on an `mi-` target | `cargo build --bin probe` (without `env.sh`: it changes `HOME`), then `( source ./env.sh; target/debug/probe )` |
| Embedded-mode build attempt | `results/Cargo.embedded-attempt.toml` (the manifest: git dependency on tag `v1.0.1020`, optional feature), `cp` the emulator's own `Cargo.lock` next to it, `cargo build --features embedded --bin embedded_smoke`; `results/embedded_smoke.rs.txt` is the smoke program; `results/embedded_build_attempt2.log` is the build log up to the stop at 379 s and 14 GB |
| Upstream gap list | `git clone --depth 1 --branch v1.0.1020 --filter=blob:none https://github.com/aws/aws-emulator`, then read `issues/things-that-do-not-work/`; `results/gaps-selected.txt` is the title list I picked |

`out/`, `run/`, `tools/`, `target/` and `src-cache/` are not committed (tokens and downloads).
