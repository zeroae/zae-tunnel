# Results: the broker against aws-emulator 1.0.1020

Measured on 2026-12-02 (arm64 Linux, 20 cores, about 26 GB free). Throwaway: nothing here is product code. No real AWS was touched; every call went to the emulator's own account `000000000000` with test credentials. Each row's command is in `scripts/probe-all.sh` (output: `results/probe-all.txt`), `scripts/iam-probe.sh` (`results/iam-probe.txt`) or the Rust SDK probe (`src/bin/probe.rs`, `results/rust-probe.txt`); see `README.md`.

## Verdict

- **Mode: the installed program in server mode.** The embedded crate cannot be cut down to the services we need (below) and its cold build passed the 12 GB `target/` limit at 379 s without finishing.
- **Pin `aws-emulator` 1.0.1020** (tag `v1.0.1020`, commit `7898aa9cd63821ecb0bd6e42995b23e094e72f50`, released 2026-12-02), installed from the signed `.deb` without sudo (`scripts/install-emulator.sh`; the key fingerprint `98BCF336…F624` matched zae-zcm's).
- **Testable offline, with these limits:**
  - **DynamoDB and KMS:** fully, including a signature that verifies outside the emulator.
  - **Cognito:** an access token with our custom scope, that is a JWT and verifies against the emulator's served JWKS, can be had only from a confidential client with `client_credentials`. A user's authorization-code flow with PKCE cannot be run (`/oauth2/authorize` is not served).
  - **API Gateway HTTP API:** the JWT authorizer is enforced (401 with no or a bad token, 403 for a missing scope, audience and issuer checked), and a Lambda runs behind it, but **only a Python or Node function**; `provided.al2023` (Rust) is refused.
  - **Systems Manager:** `CreateActivation`, `DescribeActivations`, a `Port` session document, `StartSession`, `ResumeSession`, `TerminateSession` and `DescribeSessions` all answer. **But nothing can register with an activation**, and **nothing answers at the stream address**. `StartSession` works only for an `i-…` node derived from an EC2 instance (`RunInstances` with an instance profile), never for an `mi-…` node.
  - **So the broker's control logic (table, grants, token checks, authorizer, activation and session bookkeeping) is testable offline. The tunnel itself (agent registration, the session's data channel) is not.**
- **IAM:** the emulator enforces it for DynamoDB and KMS at 1.0.1020 (zae-zcm's note, "does not enforce IAM", is from 1.0.338). It does **not** for Systems Manager.

## Embedded mode: cost

| What | Finding |
|---|---|
| Services selectable? | **No.** `aws-emulator-embedded` has no cargo features; it depends on `aws-emulator-router`, which depends on all **455** `service-*` crates unconditionally (`core/router/Cargo.toml`). The Lambda service pulls in a Python interpreter (RustPython). |
| Attempt 1 | Failed in 3 m 57 s at dependency resolution: a git dependency ignores the emulator's `Cargo.lock`, so cargo picked `malachite 0.15` (needs rustc 1.100; this machine has 1.99.0). Copying the emulator's own `Cargo.lock` fixed it (it pins `malachite 0.12`). |
| Attempt 2 (debug profile, `cargo build`, git dependency at the tag) | **Stopped by me at 379 s wall with `target/` at 14 GB** (limit 12 GB; wall limit was 30 min). 1,488 crates had started compiling, among them 456 service crates; the router, embedded and probe crates had not finished, so **the embedded crate never ran** and I cannot give a full cold-build time. Free disk as `df -h /home` reported it stayed at 26 GB throughout (the filesystem does not seem to count `target/` the way `du` does), so the 10 GB free-disk limit was never the trigger; `du -sh target` was. `target/` was deleted. |
| Why it matters | A PR job would build roughly 14 GB or more of artifacts, before the broker's own crates, or restore them from a cache. The program is a 216 MB download (331 MB unpacked) and starts in about a second. |
| Rust SDK against the program | Works. `cargo build` of the probe (DynamoDB, KMS, Systems Manager SDKs): 39 s cold, `target/` 521 MB. The SDK ignores `AWS_CA_BUNDLE`; it needs `SSL_CERT_FILE` set to the run's CA (`env.sh` does). |

## Every call

Legend: **works** = as AWS documents; **differs** = works, with a difference to plan for; **missing** = not served. Inferred and not run: marked *(inferred)*. Tool: AWS CLI v2 unless noted (Rust SDK where marked).

| Area | Call | Result | Evidence |
|---|---|---|---|
| DynamoDB | `CreateTable` pk+sk, on-demand | works (asynchronous: `CREATING`, wait for `ACTIVE`) | `"CREATING"`; `aws dynamodb wait table-exists` returns. `DescribeTable` showed no `OnDemandThroughput` (zae-zcm saw -1 at 1.0.338) *(one read, in the first interactive run)* |
| DynamoDB | conditional `PutItem` `attribute_not_exists` | works | 1st ok; 2nd `ConditionalCheckFailedException: The conditional request failed` (CLI and Rust SDK) |
| DynamoDB | `TransactWriteItems` (Put with condition, Put, Update `if_not_exists`) | works | ok; with a failing condition: `TransactionCanceledException`, reasons `[None, ConditionalCheckFailed]`, nothing written |
| DynamoDB | `Query` `begins_with` | works | `[2, ["MAP#a","MAP#b"]]` |
| DynamoDB | TTL: `UpdateTimeToLive`, `DescribeTimeToLive` | works, no expiry | spec accepted, status `ENABLING`; an item with `ttl=1` (1970) was still returned afterwards. Real DynamoDB also deletes lazily (up to days), so tests must filter on `ttl` themselves *(the lack of any sweeper is an inference from one read)* |
| KMS | `CreateKey` `ECC_NIST_P256`, alias, `GetPublicKey` | works | `["ECC_NIST_P256","SIGN_VERIFY",["ECDSA_SHA_256"]]`; DER SubjectPublicKeyInfo |
| KMS | `Sign` `MessageType=DIGEST` `ECDSA_SHA_256` | works | DER signature (JWS needs raw r‖s: convert). Rust SDK probe too |
| KMS | verify outside the emulator | works | ES256 JWT verified by PyJWT and `cryptography`; Rust: RustCrypto `p256` `verify_prehash` ok; a tampered token is rejected |
| Cognito | `CreateUserPool`, `CreateResourceServer` (scope `connect`), `CreateUserPoolDomain`, `AdminCreateUser`, `AdminSetUserPassword` | works | scope `zt/connect` listed; user `FORCE_CHANGE_PASSWORD` then permanent |
| Cognito | `CreateUserPoolClient` public, `code` flow, scopes `zt/connect openid`, callback URL | works (accepted) | client id returned |
| Cognito | `AdminInitiateAuth` / `InitiateAuth` `USER_PASSWORD_AUTH` | works | RS256 JWT access, id, refresh tokens. Access token `scope` is `aws.cognito.signin.user.admin` only, **no custom scope**, `client_id` claim, no `aud` (as real Cognito) |
| Cognito | hosted `/oauth2/authorize` with PKCE (path-style `/<domain>/oauth2/authorize`, and by `Host: <domain>.auth.<region>.amazoncognito.com`) | **missing** | HTTP 404 `UnknownService` both ways. The emulator's source serves only `token`, `userInfo`, `revoke` |
| Cognito | `/<domain>/oauth2/token` `authorization_code` | **missing** | `{"error":"invalid_grant"}` for any code: no code can be minted |
| Cognito | `/<domain>/oauth2/token` `client_credentials` (confidential client, scope `zt/connect`) | works | `scope: zt/connect`, `token_use: access`, RS256 JWT; the test's only route to a custom-scope token |
| Cognito | `/<pool>/.well-known/jwks.json`, `openid-configuration` | works, differs in address | both served (200). URLs use the emulator's address, issuer `https://127.0.0.1:<port>/<pool id>`, endpoints `…/<domain>/oauth2/…` (path-style, not `*.amazoncognito.com`). Both token kinds verify against the served JWKS (PyJWT) |
| API Gateway v2 | `CreateApi` HTTP, JWT authorizer, `ANY /{proxy+}` route with scope, `$default` stage | works | invoke URL `https://127.0.0.1:<port>/_aws/execute-api/<api id>` |
| API Gateway v2 | no token / garbage token on a JWT route | works | 401 `{"message":"Unauthorized"}` |
| API Gateway v2 | valid token with the route's scope | works | 200; Lambda event carries `requestContext.authorizer.jwt.claims` and `.scopes: ["zt/connect"]` |
| API Gateway v2 | wrong audience, wrong issuer | works | 401. For access tokens the audience is matched against the `client_id` claim, as AWS does |
| API Gateway v2 | scope the token lacks | works | 403 `Forbidden` |
| API Gateway v2 | Lambda resource policy | works (enforced) | without `lambda add-permission` for `apigateway.amazonaws.com`: 500 `Internal Server Error`; with it: 200 |
| Lambda | Python 3.12 function, `Invoke` | works | 200, handler's JSON. (Upstream issues say the Python runtime has no boto3 *(inferred, not run)*) |
| Lambda | `provided.al2023` function (Rust) | **missing** | `CreateFunction` succeeds; `Invoke`: `InvalidRuntimeException: The runtime provided.al2023 is not supported by this emulator, which runs the Python and node runtimes.` `cargo-lambda` is not installed here, so no Rust function was built |
| Lambda | how a test reaches the Rust handler instead | *(inferred, not run)* | call the handler function in-process with a hand-built API Gateway v2 event (with `requestContext.authorizer.jwt` claims copied from the real event shape above), its AWS SDK clients pointed at the emulator. The authorizer behaviour is then tested separately with a Python stand-in function, as here |
| Systems Manager | `CreateActivation` limit 1, expiry, tags, IAM role | works | `ActivationId` + code; `DescribeActivations`: `RegistrationLimit 1`, `RegistrationsCount 0`, `ExpirationDate`, `Expired false`, tags, `IamRole`. A nonexistent role: `ValidationException … Nonexistent role or missing ssm service principal in trust policy` (the role needs an `ssm.amazonaws.com` trust, as AWS) |
| Systems Manager | `CreateDocument` type `Session`, `sessionType` `Port` | works | status `Creating`, then `Active` |
| Systems Manager | `RegisterManagedInstance`, `RequestManagedInstanceRoleToken`, `UpdateInstanceInformation` (JSON 1.1) | **missing** | HTTP 501 `NotImplemented: operation … is not implemented in this emulator`. Source: managed nodes are written only by `settle_registrations`, which derives them from EC2 instances; nothing reads an activation. `RegistrationsCount` stays 0 |
| Systems Manager | what makes a managed node | EC2 only | `RunInstances` with an instance profile whose role trusts `ec2.amazonaws.com` and allows `ssm:UpdateInstanceInformation` (and a security group that allows 443 out) → `DescribeInstanceInformation` shows `Online`, `ResourceType EC2Instance`, id `i-…`. An `mi-…` target: `StartSession` → `TargetNotConnected: mi-… is not connected.` |
| Systems Manager | `StartSession` on that `i-…` node with our `Port` document | works, differs | `SessionId emulator-<uuid>`, `TokenValue` (a random secret, not our grant), `StreamUrl wss://127.0.0.1:<port>/v1/data-channel/<id>?stream=input`. Unknown document → `InvalidDocument`. **Parameters are not validated**: `portNumber=99999`, which the document's `allowedPattern` forbids, is accepted, and a Command document is accepted (upstream issue `20261127T125407Z`) |
| Systems Manager | WebSocket upgrade at the `StreamUrl` | **missing** | HTTP 404 `UnknownService: could not resolve a target service from the request` (upstream issue `20261117T140330Z`, HIGH, names exactly this) |
| Systems Manager | `ResumeSession` | works | fresh `TokenValue` and the same `StreamUrl` |
| Systems Manager | `TerminateSession`, `DescribeSessions` | works | terminate → 200; again → `ValidationException: Session is not in a valid state` (as AWS); `Resume` on it, same; `DescribeSessions` `Active` lists it, `History` shows `Status Terminated` with `EndDate` |
| Not enforced | IAM, explicit and implicit deny (role sessions `zt-deny`, `zt-nothing`) | **differs by service** | DynamoDB `DescribeTable` and KMS `Sign`: `AccessDeniedException … with an explicit deny in an identity-based policy`. Systems Manager `CreateActivation` and `StartSession`: allowed under both roles |
| Not enforced | tag condition (`ssm:resourceTag/zt:tunnel`) | **not enforced for SSM** | role allowed `StartSession` only when the target's tag equalled `other`; the target had no tag; `StartSession` succeeded |
| Not enforced | throttling | **not enforced** | 300 back-to-back `DescribeTable` calls: all 200 |
| Mode | SigV4 verification | not tested | run with `--auth off`; zae-zcm reports STS verifies SigV4 with auth on |

## Gaps the project lists that touch us

`issues/things-that-do-not-work/` at the tag holds **3,671** entries (one per root cause, many covering several services). The file names matching our services: DynamoDB 157, KMS 52, Cognito 90, API Gateway v2 89, Lambda 459, Systems Manager 173 (names often list several services, so they overlap). `results/gaps-selected.txt` lists the titles I picked as touching what we use. The ones that matter:

- **SSM session data channel unreachable**: `20261117T140330Z-ec2-ssm-the-session-manager-data-channel-is.md` (HIGH). Matches the 404 above.
- **`StartSession` accepts a Command document and an undeclared parameter**: `20261127T125407Z-ssm-startsession-accepts-a-command-document-and-a.md`.
- **`provided.*`, Java, Ruby, .NET runtimes not run**: `20261113T060617Z-lambda-invoke-refuses-every-managed-runtime-family-other-than.md`; `20261109T172143Z-lambda-a-handler-on-a-compiled-native-runtime-is-never-run.md`.
- **Lambda Python runtime has no AWS SDK (boto3)**: e.g. `20261105T112044Z-dynamodb-lambda-s3-the-lambda-python-runtime-provides.md`.
- **Cognito**: JWKS not served (`20261024T114943Z-cognito-idp-lambda-the-pool-s-jwks-document.md`; **the JWKS was served at 1.0.1020, so the entry is stale or was fixed**), Lambda triggers not invoked (`20261023T114649Z-cognito-idp-cognito-user-pool-lambda-triggers-are-not-invoked.md`), hosted-UI domain announced on the `amazoncognito.com` name (an `apigateway__cognito-identity__cognito-idp` entry).
- **HTTP API JWT authorizer never answers** (`20261029T070719Z-apigatewayv2-cognito-idp-lambda-an-http-api-route.md`, `20261025T084658Z-apigatewayv2-cognito-idp-lambda-all-three-jwt-authorizer--r2.md`, `20261029T182116Z…-2f3eea.md`): these were harness-time reports; **my run answered**, so they are stale or specific to a deployed-stage setup. Re-check on the pinned version in CI.
- **KMS `TagResource` answers `NotImplemented`**: `20261022T081518Z-kms-implement-kms-tagresource-…md`. We do not call it.
- Many CloudFormation/IAM-boundary entries; we do not deploy through CloudFormation in these tests.

## Not done

- **Embedded mode never ran** (build stopped at budget); its SDK client wiring is as read from the README, not run. Whether it needs 64 MB of stack is from the crate's own test comment.
- Not run: the emulator with authentication **on** (SigV4 checks, credentials file); IAM `Allow`-only or condition-key paths other than the three probes above; DynamoDB streams, GSIs, `TransactGetItems`, item-size limits; KMS RSA keys, `Verify`, `ScheduleKeyDeletion`; API Gateway custom domains, REQUEST authorizers; a real Rust Lambda (no `cargo-lambda`); node.js Lambda; whether Lambda's Python can import our JWT libraries.
- Not tried: a Cognito **pre-token-generation Lambda trigger** to add the custom scope to a user's token (upstream says triggers are not invoked); a refresh-token grant carrying a scope.
- DynamoDB TTL: I did not wait to see whether anything ever deletes an expired item.
- The "it reports `Online` for any EC2 instance" path was probed once, with one role and one AMI id the emulator listed.
- Upstream gap entries were selected by title/file name only; I read three in full.
