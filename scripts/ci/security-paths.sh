#!/usr/bin/env bash
# Which paths are a security control. Before zae:review, a session pipes a diff's
# changed paths into `controls`; the change touches security, and so goes to council,
# when anything is printed, or when the script fails:
#
#   git -c core.quotePath=false diff --name-only --no-renames <base>...<head> \
#     | scripts/ci/security-paths.sh controls
#
#   scripts/ci/security-paths.sh list       the controls, in order
#   scripts/ci/security-paths.sh controls   paths on stdin, the controls they touch on stdout:
#                                           each once, in list order; nothing when none is
#                                           touched. No path at all, or a path git quoted,
#                                           fails, since neither can be judged.
#   scripts/ci/security-paths.sh dead       paths on stdin (all the tracked ones), the table's
#                                           lines that match none of them that is a control's
#                                           code, as "control glob"
#
# The table names the code and configuration that DECIDE or ENFORCE. A path under a
# line counts unless it is a document (*.md) or a test: a file under a tests/ or test/
# folder, or one named test_*.py or *.test.*. A path may be in several controls, and
# every line that matches counts. A glob is matched against the whole path by bash's
# [[ == ]], where * also crosses "/". A shape this header does not name counts, since a
# wrong yes costs one review and a wrong no an unreviewed control.
#
# Git quotes a name that holds a double quote, a backslash or a control character even
# with core.quotePath=false, and such a line would match no glob. A carriage return at a
# line's end is dropped.
#
# Cargo.lock is not in the table, though it pins the crypto crates' versions: nearly every
# change of a dependency changes it, and Security would run on each.
#
# scripts/security-paths.test.mjs fails on a line that matches no tracked file, so a
# renamed file cannot leave the table unseen; a NEW file of a control still needs its
# line added by hand, and a row in that test.
set -euo pipefail
usage="usage: security-paths.sh list | controls | dead"

CONTROLS=(access-decisions grants sign-in plain-access node-credentials iam)

# Access decisions: who may register, start, resume, end or remove, and whose a tunnel is;
# who may ask a device to add, change or remove a service from elsewhere (the broker's
# asked.rs), what the device takes of it (the agent's asked.rs), and the targets it allows
# for it, whose disallowing removes the services from elsewhere that lead there (the
# agent's services.rs).
# Grants: the broker mints them (sessions.rs) with keys in KMS. The agent's core checks
# each grant, checks that the client holds the grant's key, and checks the service each
# stream names against the grants it holds. The agent fetches the keys it trusts from its
# broker (remote.rs). The manifests choose the signatures' and the encryption's suites.
# What a device requires of a tunnel's encryption (ADR-0003-001, decision 9): the command that
# sets it, the list that keeps it, what it means, the look that takes it up, and the
# server that tells each session's core.
# Sign-in: the client's and the page's, and the broker's check of a token's audience, the
# issuer it takes from its settings (main.rs), and how it names an owner at an issuer
# outside the deployment and keeps who that is (owners.rs). The
# command line's name module chooses whose sign-in a tunnel's name goes to, by the
# addresses that brokers say are theirs; a sign-in, and the agent of a device, keep one
# only where the document at that address lists the broker back (the native crate's
# confirm.rs). The issuer that signs the tokens a broker takes: its whole crate, and the
# root manifest, which pins the version of oauth-as it is built on (spec #360, decision
# 65). The command line's checks of a token's audience and issuer are in the client's
# sign_in/token.rs, and of the discovery document's one issuer in sign_in/discovery.rs;
# sign_in/wire.rs lets rmcp, whose version the root manifest pins, send only the requests
# a sign-in makes (decisions 46 to 49 and 65). The page's checks of a token's audience and
# issuer and of the discovery document's one issuer are in its sign-in.ts; the MCP SDK's
# operations that it calls for the rest are chosen in mcp-oauth.ts, bundled by
# bundle-sdk.mjs, and pinned to one version of the SDK in the package's manifest
# (decisions 46 and 65). The issuer's construct (issuer.ts) decides who is admitted to which
# broker and which clients the issuer takes; it and the broker's share how their roles are
# named and bounded and which pages' origins they take (shared.ts). A new GitHub App is
# registered at the issuer, which puts its client secret into its parameter and its private
# key into a KMS key (the crate's setup.rs); the App's wizard starts that, and does the same
# for an App that exists (github-app-wizard.sh).
# Plain access: what a person at the device turns on, what lets a plain session in, and
# the reading of whether a session that may be plain speaks the tunnel layer.
# Node credentials: the keys that prove to AWS that the device is a tunnel's node, how
# they sign, where they are kept and removed, and what a recording leaves out of them;
# and the files and folders that only their user can read, which hold them and the
# command line's refresh token (the native crate's files.rs).
# IAM: the constructs' roles and policies, our account's (all of infra/), and every
# workflow, since a workflow holds the token GitHub gives it and may assume a role; and
# what the release's crates.io job runs with the token crates.io gives it (ADR-0001-010); and
# the KMS key that the GitHub App's wizard makes, with KMS's default policy.
TABLE='
access-decisions  crates/zae-tunnel-broker/src/lib.rs
access-decisions  crates/zae-tunnel-broker/src/caller.rs
access-decisions  crates/zae-tunnel-broker/src/owners.rs
access-decisions  crates/zae-tunnel-broker/src/sessions.rs
access-decisions  crates/zae-tunnel-broker/src/tunnels.rs
access-decisions  crates/zae-tunnel-broker/src/reports.rs
access-decisions  crates/zae-tunnel-types/src/record.rs
access-decisions  crates/zae-tunnel-broker/src/asked.rs
access-decisions  crates/zae-tunnel-types/src/asked.rs
access-decisions  crates/zae-tunnel-agent/src/asked.rs
access-decisions  crates/zae-tunnel-agent/src/services.rs

grants            crates/zae-tunnel-grant/*
grants            crates/zae-tunnel-broker/src/grant_keys.rs
grants            crates/zae-tunnel-broker/src/sessions.rs
grants            crates/zae-tunnel-broker/Cargo.toml
grants            crates/zae-tunnel-core/src/tunnel.rs
grants            crates/zae-tunnel-core/src/tunnel/agent.rs
grants            crates/zae-tunnel-core/src/tunnel/noise.rs
grants            crates/zae-tunnel-core/src/tunnel/reserved.rs
grants            crates/zae-tunnel-core/src/tunnel/streams.rs
grants            crates/zae-tunnel-core/Cargo.toml
grants            crates/zae-tunnel-agent/src/remote.rs
grants            crates/zae-tunnel/src/encryption.rs
grants            crates/zae-tunnel-agent/src/services.rs
grants            crates/zae-tunnel-agent/src/encryption.rs
grants            crates/zae-tunnel-agent/src/agent.rs
grants            crates/zae-tunnel-agent/src/server.rs

sign-in           crates/zae-tunnel-client/src/sign_in/*
sign-in           crates/zae-tunnel-client/src/sign_in/discovery.rs
sign-in           crates/zae-tunnel-client/src/sign_in/token.rs
sign-in           crates/zae-tunnel-client/src/sign_in/wire.rs
sign-in           packages/zae-tunnel/src/sign-in.ts
sign-in           packages/zae-tunnel/src/mcp-oauth.ts
sign-in           packages/zae-tunnel/bundle-sdk.mjs
sign-in           packages/zae-tunnel/package.json
sign-in           crates/zae-tunnel-broker/src/lib.rs
sign-in           crates/zae-tunnel-broker/src/caller.rs
sign-in           crates/zae-tunnel-broker/src/owners.rs
sign-in           crates/zae-tunnel-broker/src/main.rs
sign-in           packages/zae-tunnel-cdk/src/broker.ts
sign-in           packages/zae-tunnel-cdk/src/issuer.ts
sign-in           packages/zae-tunnel-cdk/src/shared.ts
sign-in           crates/zae-tunnel/src/name.rs
sign-in           crates/zae-tunnel-native/src/confirm.rs
sign-in           crates/zae-tunnel-issuer/*
sign-in           Cargo.toml
sign-in           scripts/github-app-wizard.sh

plain-access      crates/zae-tunnel-agent/src/services.rs
plain-access      crates/zae-tunnel-agent/src/asked.rs
plain-access      crates/zae-tunnel-agent/src/plain.rs
plain-access      crates/zae-tunnel-agent/src/server.rs
plain-access      crates/zae-tunnel/src/service.rs
plain-access      crates/zae-tunnel-core/src/arrival.rs
plain-access      crates/zae-tunnel-native/src/plain.rs

node-credentials  crates/zae-tunnel-agent/src/key.rs
node-credentials  crates/zae-tunnel-agent/src/sign.rs
node-credentials  crates/zae-tunnel-agent/src/node.rs
node-credentials  crates/zae-tunnel-agent/src/register.rs
node-credentials  crates/zae-tunnel-agent/src/unregister.rs
node-credentials  crates/zae-tunnel-agent/src/tunnels.rs
node-credentials  crates/zae-tunnel-agent/src/remote.rs
node-credentials  crates/zae-tunnel-agent/src/recording.rs
node-credentials  crates/zae-tunnel-agent/Cargo.toml
node-credentials  crates/zae-tunnel-native/src/files.rs

iam               packages/zae-tunnel-cdk/src/broker.ts
iam               packages/zae-tunnel-cdk/src/issuer.ts
iam               packages/zae-tunnel-cdk/src/shared.ts
iam               infra/*
iam               .github/workflows/*
iam               scripts/ci/publish-crates.sh
iam               scripts/github-app-wizard.sh
'

NAMES=() GLOBS=()
while read -r name glob rest; do
  [ -n "$name" ] || continue
  case " ${CONTROLS[*]} " in
    *" $name "*) ;;
    *) echo "security-paths.sh: '$name' is not one of: ${CONTROLS[*]}" >&2; exit 1 ;;
  esac
  [ -n "$glob" ] && [ -z "$rest" ] || { echo "security-paths.sh: not a 'control glob' line: $name $glob $rest" >&2; exit 1; }
  NAMES+=("$name") GLOBS+=("$glob")
done <<<"$TABLE"

is_control_material() {  # a path that is neither a document nor a test
  case "$1" in *.md | tests/* | */tests/* | test/* | */test/*) return 1 ;; esac
  case "${1##*/}" in test_*.py | *.test.*) return 1 ;; esac
  return 0
}

control_material() {  # stdin's paths that are a control's material, or a failure
  local p
  while IFS= read -r p || [ -n "$p" ]; do
    p=${p%$'\r'}
    case "$p" in
      '') continue ;;
      '"'*) echo "security-paths.sh: a path git quoted, which this script cannot read: $p" >&2; return 1 ;;
    esac
    if is_control_material "$p"; then printf '%s\n' "$p"; fi
  done
}

matching_lines() {  # stdin's paths, as the index in the table of each line one matches
  local p i
  while IFS= read -r p; do
    for i in "${!GLOBS[@]}"; do
      # shellcheck disable=SC2053  # the right side is a glob on purpose
      if [[ $p == ${GLOBS[$i]} ]]; then printf '%s\n' "$i"; fi
    done
  done
}

[ $# -eq 1 ] || { echo "$usage" >&2; exit 2; }
case "$1" in
  list) printf '%s\n' "${CONTROLS[@]}" ;;
  controls)
    input=$(cat)
    [ -n "${input//[$'\r\n']/}" ] || { echo "security-paths.sh: no paths on stdin" >&2; exit 1; }
    material=$(control_material <<<"$input")
    touched=" "
    while read -r i; do touched+="${NAMES[$i]} "; done < <(matching_lines <<<"$material")
    for name in "${CONTROLS[@]}"; do
      case "$touched" in *" $name "*) printf '%s\n' "$name" ;; esac
    done
    ;;
  dead)
    material=$(control_material)
    reached=" $(matching_lines <<<"$material" | tr '\n' ' ')"
    for i in "${!GLOBS[@]}"; do
      case "$reached" in *" $i "*) ;; *) printf '%s %s\n' "${NAMES[$i]}" "${GLOBS[$i]}" ;; esac
    done
    ;;
  *) echo "$usage" >&2; exit 2 ;;
esac
