# zae-tunnel

A self-hosted tunnel that runs in your own AWS account: a public `https://<name>.<domain>/` reaches `127.0.0.1:<port>` on a box behind NAT, WebSockets included, carried over SSM Session Manager port forwarding. Nothing is built yet. The plan is a Cargo workspace (`crates/`), a pnpm workspace for the npm packages (`packages/`) and AWS CDK for the infrastructure. `docs/research/2026-12-01-self-hosting-t3-connect-thread.md` records the conversation the project came from: the owner's decisions, the proposals nobody confirmed and the open questions.

## Agent skills

### Plugins

Work here follows the foresight process. The `foresight` plugin is installed once per machine, from the foresight repository, and is not vendored here. `superpowers` and `mattpocock-skills` stay off in this project, because foresight carries copies of their skills.

### Issue tracker

GitHub Issues and milestones (`zeroae/zae-tunnel`, via `gh`): an epic is a milestone, a spec an issue of type Feature, its tickets sub-issues. See `docs/agents/issue-tracker.md`.

### Triage labels

The five triage states, as `triage:` labels (`triage:needs-triage`, `triage:needs-info`, `triage:ready-for-agent`, `triage:ready-for-human`, `triage:wontfix`). The category is the issue type. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: `GLOSSARY.md` at the repo root, created lazily. Decisions that bind more than one part are ADRs in `docs/adr/`. See `docs/agents/domain.md`.
