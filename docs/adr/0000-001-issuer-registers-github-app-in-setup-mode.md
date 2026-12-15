# The issuer registers a new GitHub App in setup mode on its first deploy, and the operator handles neither of its credentials

Status: Accepted

Date: 2026-12-13

Supersedes: Of ADR-0002-002 decision 16 where it has the App's key supplied by the operator or the setup script, and of decision 22 where it has the operator of a new App type its client secret and download its key

Superseded by: ADR-0000-002, in decisions 3 and 4 for the webhook secret

> [ADR-0000-002](0000-002-issuer-verifies-signed-github-pings.md) amends decisions 3 and 4 for the webhook secret. The original record follows.

ADR-0002-002's decision 22 has a setup script walk an operator through what only they can do, and counts among it typing the App's client secret into its parameter and downloading the App's private key, which the script imports and deletes. In the live acceptance run of #384 the operator did both. The proof the issuer was built from (#352) had needed neither: a local helper exchanged GitHub's one-time registration code and put both credentials in AWS. #418 asks for that again, for new Apps.

A helper on the operator's machine that serves a return address on loopback was built first, and the owner turned it down on 2026-12-13 for one at the issuer, which the staged deployment has made before the App anyway. A second Lambda with a table of its own, to keep the issuer's role free of setup grants, was proposed, and the owner chose the issuer's own Lambda and table.

## Decision

1. **A new App is registered at the issuer, from a manifest.** The first deploy may give the issuer `gitHubAppSetup`: the organisation and, if not the default, the parameter's name. The issuer then serves GitHub's "Registering a GitHub App from a manifest" under `/setup/github`, apart from the App's callback, `/github/callback`. The operator approves the App at GitHub and installs it, and copies, types and downloads no credential. The manifest names the App `zae-tunnel-<organization>`, cut to the 34 characters GitHub takes a name to (its "Registering a GitHub App"), and gives a webhook address with the webhook off, since GitHub requires the address wherever the manifest says anything of the webhook.

2. **The operator authorises each use of it.** The setup script writes a one-time link into the issuer's table, with the operator's AWS credentials, and opens it. The link works once, within an hour, which is what GitHub gives the whole manifest flow, and ties the flow to one browser by a cookie; GitHub's return carries a `state` that is taken once, from that browser.

3. **The issuer receives the two credentials and keeps neither.** It exchanges the code once, checks what GitHub says it made, puts the client secret into the parameter, never over one that is there, and imports the private key into the KMS key that the first deploy made empty for it, and checks that KMS signs as that key. Neither is logged or shown. The App's ids are recorded before AWS is written to, and where an App may exist from before, another is registered only when the operator asks. A browser shown the form again is told that GitHub may have made the App from it, and one whose return failed is told why and offered no form. While the two writes run, the record says so, and the setup script takes nothing from it. A credential that did not reach AWS is made again on the App's page, as for an App that exists, since GitHub gives each once. Where KMS took the key and did not then sign with it, the installation checks it: GitHub answers only to a JWT the App's key signed.

4. **The next deploy takes it away.** The deploy that gives the issuer its App gives it no setup, whether or not `gitHubAppSetup` is left in the code: the setup paths answer 404 and exchange no code, and the issuer's role loses its grants to import into the key and to put the parameter. The issuer's URL, Lambda and table stay. The App's key leaves the stack and is kept.

5. **GitHub does not say what callback it stored.** No answer of its REST API gives an App's callback URLs, so it cannot be read back. The issuer checks the App's owner, permissions, events and homepage, and the callback is the one in the manifest it sent.

The rest of ADR-0002-002's decisions 16 and 22 stands: the deployment comes up in stages, an App that exists already is set up as decision 22 has it, its secret typed and its downloaded key imported into a key the setup script makes, and the key and the parameter are where decision 16 has them. Decision 17, on rotating the key, is unchanged.

## Consequences

- During setup the issuer's role may import into the App's key and put its parameter, with `kms:Encrypt` for that parameter's value alone, asked through Systems Manager, beside what it always may. Systems Manager's guide says the write of a standard `SecureString` needs that action, and no page of AWS's shows that the policy of its own key gives it without one. The setup's code stays in the program that signs people in. It is served only while the issuer has no App, which is when it signs nobody in.
- The first deploy, with `gitHubAppSetup`, makes the App's key, which bills from then on. An operator with an App already gives no `gitHubAppSetup`.
- The browser is the only thing the operator needs: nothing listens on their machine.
- The flow rests on GitHub's documentation and a stand-in for it, and the role's grants on AWS's documentation and the construct's test. None was run at GitHub or AWS.
