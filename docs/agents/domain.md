# Domain Docs

How the engineering skills should consume this repo's domain documentation when exploring the codebase.

## Before exploring, read these

- **`GLOSSARY.md`** at the repo root: the glossary.
- **The research note**, `docs/research/2026-12-01-self-hosting-t3-connect-thread.md`. It records the conversation the project came from. Its section 2a holds what the owner decided, section 2b what was proposed and never confirmed, and section 6 the questions still open. Its prices, limits and protocol details are as that conversation reported them and were not checked again.
- **ADRs** under `docs/adr/`, once the first one is written. An `accepted` one binds you; a `proposed` one is not binding yet.
- **Specs** under `docs/specs/`, once the first one is exported there.

If `GLOSSARY.md`, `docs/adr/` or `docs/specs/` doesn't exist, **proceed silently**. The `/domain-modeling` skill (reached via `/grill-with-docs` and `/improve-codebase-architecture`) creates the glossary and ADRs lazily when terms actually get resolved or a decision is made.

## ADRs

Write an ADR when a decision binds more than one part (the Rust crates, the npm packages, the CDK infrastructure) or changes a contract a spec states. Number them in order from `docs/adr/0001-<slug>.md`, one root, with front matter `status`, `date`, `supersedes`. An accepted ADR changes only by a new ADR that supersedes it. The new ADR names the old one in its `supersedes`, and the old one gains a `superseded-by` line and a note under its title that name the new one, with its argument left as it was written; one superseded whole also takes the status `superseded`, and binds nobody. `scripts/records.test.mjs` holds the pointers. A decision that touches one part stays in its pull request.

## Use the glossary's vocabulary

When your output names a domain concept (in an issue title, a refactor proposal, a hypothesis, a test name), use the term as defined in `GLOSSARY.md`. Until it exists, the research note's words (edge, box, session broker) are working names, not settled terms. Don't drift to synonyms the glossary explicitly avoids.

If the concept you need isn't in the glossary yet, that's a signal: either you're inventing language the project doesn't use (reconsider) or there's a real gap (note it for `/domain-modeling`).

## Flag decision conflicts

If your output contradicts an ADR, a spec or one of the owner's decisions in the research note, surface it explicitly rather than silently overriding:

> _Contradicts the owner's decision in the research note (SSM port forwarding is the transport), but worth reopening because…_
