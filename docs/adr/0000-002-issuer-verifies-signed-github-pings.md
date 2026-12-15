# The issuer verifies signed GitHub pings

Status: Accepted

Date: 2026-12-13

Supersedes: ADR-0000-001 decisions 3 and 4 for storage and use of the webhook secret

In [#423](https://github.com/zeroae/zae-tunnel/issues/423#issuecomment-7679773918) GitHub sent a ping to the address in the App manifest despite the request for inactive delivery. The issuer returned 404. Both the setup redirect and the sign-in callback worked. The owner chose to verify signed pings on 13 December 2026.

## Decision

1. Keep the manifest's inactive webhook and empty event list. At registration, store the [generated webhook secret](https://docs.github.com/en/apps/sharing-github-apps/registering-a-github-app-from-a-manifest) in its own standard SecureString. Append `-webhook` to the client secret parameter name. Check both names before registration and overwrite neither. The registration record contains only a success flag for this write. A missing webhook secret leaves sign-in independent.
2. The issuer Lambda handles `POST /github/webhook` during setup and, when configured, afterwards. The wizard carries the parameter name forward after a confirmed write. The configured role can read that parameter and cannot write either secret. Apps without this setting keep their existing permissions.
3. Acknowledge only a `ping` with a valid [HMAC-SHA256 signature](https://docs.github.com/en/webhooks/using-webhooks/validating-webhook-deliveries) over the exact body bytes. GitHub signs the body and leaves the event header unsigned. Acknowledgement has no side effects. Replaying the same valid ping is harmless. No webhook can change admission, sessions or credentials.

## Consequences

There is no new Lambda, table or KMS key. A well-formed ping triggers a parameter read. The initial ping can precede the manifest exchange. If it fails, the operator can redeliver it once the secret is stored. The issuer does not acknowledge unsigned requests or attempt automatic redelivery. The previous 404 was observed live. Verification of a signed redelivery and the new IAM grants has so far used local tests only.
