# How can a box run AWS's SSM agent without giving the AWS account root on it?

Research for issue #6 (slug `ssm-agent-without-root`). Researched 2026-12-01. Nothing here was run: no agent was built or installed, no AWS resource was created, no node was registered. Every claim is read from a source or marked as untested.

Labels used below: **documented** (AWS docs say it), **source-only** (the agent source shows it, AWS docs are silent), **practice** (a named third party shows it working), **untested** (an inference nobody has run).

## Short answer

- **Unprivileged agent.** The agent source has no "must be root" check at start-up and has code for a non-root run (shell sessions run as the agent's own user; a config switch skips the chown-to-root of its workspace). AWS's user guide still says the agent runs as root, and AWS told users in 2020 that non-root was "planned" (source-only; nobody is shown running it). The `Port` plugin dials `localhost` and needs no root by itself (source-only). A non-root run **bounds** what `SendCommand` and shell sessions can do to the agent's own user; it does not stop them.
- **Rootless container with host networking.** No AWS doc, no agent source and no third-party report mentions it (untested). The source gives no reason it would fail, but several paths (`/var/lib/amazon/ssm`, `/etc/amazon/ssm`, the home directory) must be writable by the container user.
- **IAM confinement.** A custom Session document with `sessionType: Port` and a literal `portNumber` is documented, and `StartSession` can be limited to that document's ARN (documented). Two points are **not** confirmed: whether the port stays fixed when the caller passes `--parameters`, and whether a caller who names no document still gets the default shell. AWS's user guide says the shell document must be in the policy; one practitioner post says it is allowed unless `ssm:SessionDocumentAccessCheck` is set (conflict, needs a test).
- **`ssm:SessionDocumentAccessCheck`.** A Boolean condition key on `ssm:StartSession`. AWS's reference says it "verifies that a user has permission to access either the default Session Manager configuration document or the custom configuration document specified in a request" (documented). The exact semantics come from a secondary post that quotes AWS (see 2.3).
- **Who can still get a shell.** Anyone allowed `ssm:SendCommand`, `ssm:CreateAssociation`, `ssm:StartAutomationExecution`, `ssm:StartSession` with any other shell document, or who can edit or replace the Port document or the policy, including every account administrator (documented for SendCommand and StartSession; the rest follows from the action list). Confinement by IAM is only as strong as the policy set on **every** principal in the account, so use a dedicated account.
- **Registration.** A hybrid activation gives a code and id (default 1 registration, at most 1000; expires in 24 h by default, at most 30 days), and the activation's tags are copied to each node that registers (documented). The box then holds a private key and a registration file, and fetches short-lived role credentials with that key. The key rotates only if `KeyAutoRotateDays` is set (default off) or the service asks (source-only).
- **Least role for `Port` only.** Documented: trust `ssm.amazonaws.com` (with `aws:SourceAccount`/`aws:SourceArn`), plus `AmazonSSMManagedInstanceCore`. The `ssmmessages:*Channel` actions are the Session Manager core; a smaller set is a guess (untested).
- **Self-registration.** An administrator-free path exists on paper: `ssm:CreateActivation` accepts `aws:RequestTag/*` and `iam:PassRole` can be pinned to one role (documented as condition keys). Nobody is shown doing it, and `RegistrationLimit` and expiry have no IAM condition key, so the call belongs behind a small API that fixes them (untested).

**Options that really confine the account to `Port` sessions:** none on their own. Only the combination below does, and each part is untested together: (1) a dedicated account with no `SendCommand`-type permission for any principal outside break-glass; (2) a custom `Port` document pinned by IAM plus `SessionDocumentAccessCheck`; (3) an unprivileged agent user, so a failure of (1) or (2) yields a shell as that user, not root.

---

## 1. Running the agent unprivileged

Source checked: `github.com/aws/amazon-ssm-agent`, shallow clone, commit `2f0fe3497d95ca586b61e973448eca116cd12987` (dated 2026-11-09), `VERSION` file `3.3.0.0`, read 2026-12-01. Paths below are in that tree.

### 1.1 What AWS documents

- On Linux and macOS the agent "runs as the root user", and for non-EC2 machines it reads credentials from `/root/.aws/credentials`. Source: <https://docs.aws.amazon.com/systems-manager/latest/userguide/ssm-agent-technical-details.html>, read 2026-12-01. **Documented.**
- Anyone allowed to send commands to the agent "has root". The page says to restrict `SendCommand` and `StartSession` by tag. Source: <https://docs.aws.amazon.com/systems-manager/latest/userguide/ssm-agent-restrict-root-level-commands.html>, read 2026-12-01. **Documented.**
- I found no AWS page that describes a non-root install or a rootless container. The hybrid install page uses `sudo`/root throughout (<https://docs.aws.amazon.com/systems-manager/latest/userguide/hybrid-multicloud-ssm-agent-install-linux.html>, read 2026-12-01).

### 1.2 What the source shows

- **No root check at start.** Searching the Go tree for `Geteuid`/`Getuid` outside tests and vendored code finds only: `agent/session/shell/shell_unix.go:122,134,152`, `core/executor/executor_unix.go:95` (matches child processes owned by the same user), `agent/managedInstances/user/user_unix.go:45` (looks up the current user in `/etc/passwd`) and `agent/plugins/downloadcontent/.../githandler.go:38`. None of them aborts start-up. **Source-only.**
- **Shell sessions with a non-root agent.** If the agent is not root, `shell_unix.go:149-152` starts the shell as the agent's own user and skips the `ssm-user` creation and sudoers file (`agent/session/utility/utility_unix.go:174`). With "Run As" turned on and a non-root agent the session fails with "the agent must run as root to use RunAs" (`shell_unix.go:122-124`). So a non-root agent can only give a shell that is *as unprivileged as the agent*. **Source-only.**
- **Config switch for non-root workspaces.** `agent/fileutil/harden_unix.go:50-63` chmods agent files and then chowns them to root unless `Agent.EnforceWorkspaceRootOwnership` is false. The field's comment is "set to false for non-root container execution" (`agent/appconfig/contracts.go:86-87`), the `README.md:246` entry says "Change only if you are making corresponding custom runtime environment setup such as in containers", and `RELEASENOTES.md` lists it as added in 3.3.4177.0 ("to support disable hardening of agent workspace"). Default is `true` (`agent/appconfig/appconfig.go:141`). This is the closest thing to AWS support for a non-root run. **Source-only.**
- **A trap in that switch.** On restart the agent reloads pending documents only if the state file is owned by UID 0 and not group/other-writable (`agent/fileutil/fileutil_unix.go:116-139`, used at `agent/framework/docmanager/docmanager.go:151-160`). Under a non-root user those files fail the check and are moved to a "corrupt" folder. The effect is on recovery of in-flight documents after a restart; whether it touches Port sessions is unknown (untested).
- **`ContainerMode` is not the answer.** `Agent.ContainerMode` skips the start-up module, health check, and custom certs, but when the identity order is the default it forces the **ECS** identity (`common/identity/identity/identity_selector.go:59-75`), so it does not fit a hybrid node unless the identity order is overridden. **Source-only.**
- **Paths the agent writes.** `/var/lib/amazon/ssm/` (constant `AgentData`, `agent/appconfig/constants_unix.go:32`; vault, registration file, session files), `/etc/amazon/ssm/` (config), `/var/log/amazon/ssm/` (logs) and the credentials file at `~/.aws/credentials` of the agent's user, which `AWS_SHARED_CREDENTIALS_FILE` overrides (`agent/managedInstances/sharedCredentials/shared_Credentials.go:37-49`). `AgentData` is a Go variable set at build time, not a config key, so a rootless container needs these as writable mounts. **Source-only.**
- **Fingerprint.** The node's fingerprint hashes `/etc/machine-id`, `dmidecode` output (needs root), hostname, IP, MAC and `/dev/disk/by-uuid`; errors are ignored (`agent/managedInstances/fingerprint/hardwareInfo_unix.go:36-84`). Registering as one user and running as another could change the hash. Register and run as the same user (untested).
- **The `Port` plugin needs no root.** It opens the target with `net.Dial("tcp", "localhost:<port>")` (`agent/session/plugins/port/port.go:108-112`); the multiplexed mode adds a local unix-socket listener (`port_mux.go:176-178`). Nothing in the plugin checks the user. The agent runs session plugins in a separate `ssm-session-worker` process (`agent/appconfig/constants_unix.go:129-130`) that inherits the agent's user. **Source-only.**
- **What the document restricts.** A `Port` session carries its host and port through `portParameters.Host` / `PortNumber`; with an empty host it dials `localhost` (same function). A session with a `Host` set dials any address the box can reach, so confining by document matters (see 2.1).

### 1.3 What others report

- Issue #322, "Run ssm-agent on OS as non privilege user", opened 2020-11-12: AWS's reply was "We currently do not have any workaround for this. We have this feature planned in our near term road map"; another user suggested the `RunAs` feature instead. State: closed. <https://github.com/aws/amazon-ssm-agent/issues/322>, read 2026-12-01. **Documented by AWS staff on the issue, not in the user guide.**
- Issue #654, "Sharing credentials in hybrid install", closed 2026-01-23: the author writes that "all of the documentation for SSM threatens a bad time if you install SSM as non-root"; an AWS maintainer replies on 2026-09-16 that "We do have major release in the future that would potentially alleviate this problem." <https://github.com/aws/amazon-ssm-agent/issues/654>, read 2026-12-01.
- A search of the repository's issues for "rootless" returned nothing; "non-root" returned the two above and unrelated ones. I found **no report of anyone running the agent as a non-root user or in a rootless container.** (GitHub issue search, 2026-12-01.)

### 1.4 Rootless container with host networking

No source in AWS docs or the agent covers this. The agent only needs: outbound HTTPS to the SSM endpoints, the writable paths in 1.2, and `127.0.0.1` of the host. A container started with host networking shares the host's network namespace, so `localhost` inside it is the host's loopback; I did not check Podman or Docker documentation in this pass, so treat that as background knowledge, **untested** for this agent. Open points: the `systemd`-less start (the agent is a plain binary, `packaging/linux/amazon-ssm-agent.service` shows only `ExecStart=/usr/bin/amazon-ssm-agent`), the machine-id seen from inside the container, and `EnforceWorkspaceRootOwnership=false`.

---

## 2. Confining the account with IAM

### 2.1 A custom `Port` document

- The Session document schema allows `sessionType: Port`; for these, "the properties object contains the port number where traffic should be redirected to". The example uses `properties.portNumber: anyPortNumber` and a `parameters` block. Source: <https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager-schema.html>, read 2026-12-01. **Documented** for the shape; nothing there shows a literal port, shows a fixed host, or says whether caller-supplied `--parameters` can override `portNumber`. **Untested.**
- The built-in `AWS-StartPortForwardingSession` takes `portNumber` (default 80) and `localPortNumber` from the caller. Source: <https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager-working-with-sessions-start.html>, read 2026-12-01. **Documented.** The `AWS-StartPortForwardingSessionToRemoteHost` variant dials a host the caller names (same page), so the policy must not allow it.
- The user guide's restrict-by-command mechanism is the same: a custom document plus an IAM policy that names it, but for `InteractiveCommands` ("only supported for sessions started from the AWS CLI"). Source: <https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager-restrict-command-access.html>, read 2026-12-01.

### 2.2 Allowing `StartSession` only with that document

- IAM lets you put a node ARN and a document ARN in one `Resource` list. AWS's examples use `arn:aws:ssm:us-east-1:111122223333:document/SSM-SessionManagerRunShell` next to the node ARNs, and tag conditions with `ssm:resourceTag/<key>`. Source: <https://docs.aws.amazon.com/systems-manager/latest/userguide/getting-started-restrict-access-examples.html>, read 2026-12-01. **Documented.**
- `ssm:StartSession` accepts resource types `document`, `instance`, `managed-instance` and `task`; ARNs are `arn:${Partition}:ssm:${Region}:${Account}:managed-instance/${InstanceId}` and `arn:${Partition}:ssm:${Region}:${Account}:document/${DocumentName}`. The condition keys on it are `aws:ResourceTag/${TagKey}`, `ssm:resourceTag/${TagKey}`, `ssm:SessionDocumentAccessCheck`, `ssm:DocumentType`, `ssm:DocumentCategories`, `ssm:AccessRequestId`. Source: <https://docs.aws.amazon.com/service-authorization/latest/reference/list_awssystemsmanager.html>, read 2026-12-01. **Documented.**
- Resuming and ending sessions: AWS's recommended pattern is `ssm:resourceTag/aws:ssmmessages:session-id = ${aws:userid}` on `ssm:TerminateSession`, `ssm:ResumeSession`, `ssmmessages:OpenDataChannel` (getting-started-restrict-access-examples page above). **Documented.**

### 2.3 What `ssm:SessionDocumentAccessCheck` does

- Definition (Bool): "Filters access by verifying that a user has permission to access either the default Session Manager configuration document or the custom configuration document specified in a request". Source: service authorization reference above (condition keys table), read 2026-12-01. **Documented.**
- I did not find the AWS user guide section "Enforce a session document permission check for the AWS CLI" in any page I fetched (the restrict-access examples, quickstart, specify-session-document and default-session-document pages, 2026-12-01; none contain the key). The behavior below is from a practitioner's post that quotes it: use `"Condition": {"BoolIfExists": {"ssm:SessionDocumentAccessCheck": "true"}}`; "if the key is true and you specify a document name in the Resource, you must provide the specified document name when starting a session; if you provide a different document name the request fails". The post claims that without it, a principal who may start a session to a node can start the default shell by naming no document, with no document permission. Source: <https://ramimac.me/ssm-iam> (Rami McCarthy), read 2026-12-01; **secondary, not AWS**. The post also cites advisory GHSA-q4pp-j36h-3gqg as caused by this pattern (not opened).
- **Conflict with AWS's own page:** "To start a default shell session, you must specify the default session document in the IAM policy" (<https://docs.aws.amazon.com/systems-manager/latest/userguide/getting-started-default-session-document.html>, read 2026-12-01). That sentence says the shell is *not* implicit; the post says it is, unless the key is set. Needs a test on a real account.
- **When no document is named:** the CLI uses `SSM-SessionManagerRunShell` (<https://docs.aws.amazon.com/systems-manager/latest/userguide/getting-started-specify-session-document.html>, read 2026-12-01). That document holds the account's Session Manager preferences (log targets, KMS key, Run As) and gives the interactive shell. **Documented.**

A policy that is **untested** but follows from the above: Allow `ssm:StartSession` on the node ARNs (filtered by `ssm:resourceTag`) and on the single Port document, with `BoolIfExists ssm:SessionDocumentAccessCheck = true`; add an explicit Deny on `ssm:StartSession` with `NotResource` set to those same ARNs so any other document (including `SSM-SessionManagerRunShell`, `AWS-StartSSHSession`, `AWS-StartInteractiveCommand`, `AWS-StartPortForwardingSessionToRemoteHost`) is refused. An explicit Deny holds even if the key semantics turn out differently.

### 2.4 Who can still get a shell or run commands

All from the Systems Manager action list (<https://docs.aws.amazon.com/service-authorization/latest/reference/list_awssystemsmanager.html>, 2026-12-01) and the AWS root-level-commands page above:

- `ssm:SendCommand` (Run Command): runs a document on the node as the agent's user. The AWS page says holders have root, because the agent is root. **Documented.**
- `ssm:CreateAssociation` (State Manager), `ssm:StartAutomationExecution`, `ssm:StartChangeRequestExecution`: each can run documents against nodes. The list names the actions; that they run commands on a hybrid node is my reading, **untested**.
- `ssm:StartSession` with any shell-type document (default shell, `AWS-StartSSHSession`, `AWS-StartInteractiveCommand`, `AWS-StartNonInteractiveCommand`) unless blocked as in 2.3. **Documented** (document types).
- Principals who can change what the policy means: `ssm:CreateDocument`, `ssm:UpdateDocument`, `ssm:ModifyDocumentPermission` (replace the Port document with a shell), anyone who can edit IAM, and every account administrator (SAR list; inference).
- Session Manager preferences ("Run As"): only change *which* OS user a shell runs as, and fail when the agent is not root. Run As cannot be the root user: "Session Manager does not support using an operating system's root user account" (<https://docs.aws.amazon.com/systems-manager/latest/userguide/session-preferences-run-as.html>, read 2026-12-01). It gives no protection against the agent's own user.
- The node's host management role: for **EC2** nodes the Default Host Management Configuration supplies credentials; its text covers EC2 instances only (technical-details page above). I found no statement that it applies to `mi-` nodes (hybrid nodes use the activation's `IamRole`). That role limits what the *node* may do in AWS, not what the *account* may do to the node.

---

## 3. Registration of a box outside EC2

### 3.1 Hybrid activation

- `CreateActivation` returns an `ActivationCode` (a password) and `ActivationId` (a user name). `IamRole` is required and cannot be a service-linked role. `RegistrationLimit` default 1, valid 1–1000. `ExpirationDate`: up to 30 days ahead; "if you don't provide an expiration date, the activation code expires in 24 hours". `Tags`: "tags assigned to the activation are automatically applied to the on-premises servers or VMs"; you cannot add or remove tags on an existing activation; after registration, nodes (ids prefixed `mi-`) can be tagged with `AddTagsToResource`. Source: <https://docs.aws.amazon.com/systems-manager/latest/APIReference/API_CreateActivation.html>, read 2026-12-01. **Documented.**
- An expired activation does not affect nodes already registered; nodes stay until `DeregisterManagedInstance`. Source: <https://docs.aws.amazon.com/systems-manager/latest/userguide/sysman-managed-instance-activation.html>, read 2026-12-01. **Documented.**
- Install and register: `ssm-setup-cli -register -activation-code ... -activation-id ... -region ...` (or `amazon-ssm-agent -register -code -id -region` for the snap). Source: hybrid install page, 2026-12-01.

### 3.2 What the box holds afterwards

From `agent/agent_parser.go:150-200` and neighbours (**source-only**):

1. The agent generates an RSA key pair and a hardware fingerprint, and calls `RegisterManagedInstance(code, id, publicKey, keyType, fingerprint)` through an anonymous client (no AWS credentials).
2. The private key goes into a file vault under `/var/lib/amazon/ssm/Vault/Store` (`agent/managedInstances/vault/fsvault/fsvault.go:30-32`), hardened by `Harden` (chmod; chown to root unless `EnforceWorkspaceRootOwnership=false`).
3. A registration file at `/var/lib/amazon/ssm/registration` (mode 0600) holds only `ManagedInstanceID` and `Region`. I saw no place where the activation code is stored after the call.
4. The agent then calls `RequestManagedInstanceRoleToken(fingerprint)` to get short-lived credentials for the activation's IAM role (`agent/ssm/authtokenrequest/authtokenrequest_client.go:51-61`). The credentials are written to the shared credentials file (`ShareCreds` default true, `agent/appconfig/appconfig.go:94`), by default `~/.aws/credentials` of the agent user. The user guide says the same for root (technical-details page).

### 3.3 Rotation

- Credentials: refreshed by the agent; without shared creds the SDK refreshes at half the token's lifetime (`common/identity/credentialproviders/onpremprovider/role_provider.go:150-165`). **Source-only.**
- The private key: rotates when the service says so (`UpdateKeyPair` in the token response) or after `Profile.KeyAutoRotateDays` days; the default is `0`, which turns rotation off (`agent/appconfig/constants.go:165`; `agent/managedInstances/registration/instance_info.go:118-146`). The user guide documents the setting for agent 3.0.1031.0 or later: copy `amazon-ssm-agent.json.template` to `amazon-ssm-agent.json` and set `Profile.KeyAutoRotateDays` (hybrid install page). **Documented.**
- A long-lived private key on disk is what makes the node's identity; losing it means the box can be impersonated until `DeregisterManagedInstance`. A non-root agent user should own it with mode 0600.

### 3.4 The IAM service role and the least it needs for `Port` only

- Documented trust policy: principal `ssm.amazonaws.com`, action `sts:AssumeRole`, with `aws:SourceAccount` and `aws:SourceArn` (`arn:aws:ssm:<region>:<account>:*`) conditions; permissions policy `AmazonSSMManagedInstanceCore`. Source: <https://docs.aws.amazon.com/systems-manager/latest/userguide/hybrid-multicloud-service-role.html>, read 2026-12-01.
- `AmazonSSMManagedInstanceCore` (v2, created 2019-03-15) allows: `ssm:` DescribeAssociation, GetDeployablePatchSnapshotForInstance, GetDocument, DescribeDocument, GetManifest, GetParameter(s), ListAssociations, ListInstanceAssociations, PutInventory, PutComplianceItems, PutConfigurePackageResult, UpdateAssociationStatus, UpdateInstanceAssociationStatus, UpdateInstanceInformation; `ssmmessages:` CreateControlChannel, CreateDataChannel, OpenControlChannel, OpenDataChannel; `ec2messages:` AcknowledgeMessage, DeleteMessage, FailMessage, GetEndpoint, GetMessages, SendReply. Source: <https://docs.aws.amazon.com/aws-managed-policy/latest/reference/AmazonSSMManagedInstanceCore.html>, read 2026-12-01.
- The "add Session Manager permissions to an existing role" page lists only the four `ssmmessages` actions (plus optional `s3:GetEncryptionConfiguration` and `kms:Decrypt`) and says the role "already includes other Systems Manager `ssm` permissions"; removing `ssmmessages:OpenControlChannel` drops the agent's connection within an hour. Source: <https://docs.aws.amazon.com/systems-manager/latest/userguide/getting-started-add-permissions-to-existing-profile.html>, read 2026-12-01. **Documented.**
- **Candidate minimum (untested):** the four `ssmmessages` actions plus `ssm:UpdateInstanceInformation`. Dropping the `ec2messages` group might stop Run Command being delivered over the older channel, but the agent also has a Message Gateway interactor that handles `agent_job` messages, i.e. Run Command-style jobs, over `ssmmessages` (`agent/messageservice/interactor/mgsinteractor/`, `utils/utils.go:50-76`). So trimming the node role is **not** a confirmed way to block Run Command and should not be counted on. Which calls the agent needs to stay registered is unknown without a test.

### 3.5 Tagging a node

- At registration: tags on the activation are copied to the node (CreateActivation page). **Documented.**
- After registration: `ssm:AddTagsToResource` on the `mi-` id; the node's own role is not needed. The SAR lists `aws:RequestTag/${TagKey}`, `aws:ResourceTag/${TagKey}` and `aws:TagKeys` for it. **Documented.**
- `ssm:resourceTag/<key>` in a `StartSession` policy is the documented way to match a node's tag (examples page, 2026-12-01).

### 3.6 Can a signed-in user self-register without an administrator?

- Registration needs only the code and id, with no AWS credentials on the box (source above). Making the code needs IAM credentials with `ssm:CreateActivation` and `iam:PassRole` (condition `iam:PassedToService = ssm.amazonaws.com`); `CreateActivation` accepts `aws:RequestTag/${TagKey}` and `aws:TagKeys` (SAR, 2026-12-01). So an identity-pool role could be allowed to create activations only with `aws:RequestTag/owner = ${aws:PrincipalTag/sub}`, only passing one pre-made role. **Documented as keys; nobody shown doing it; untested.**
- **Gaps.** IAM has no condition key for `RegistrationLimit` or `ExpirationDate`, so a user could ask for 1000 registrations for 30 days. Anyone holding the activation code can register boxes that carry the owner's tag. A small API (Lambda) that calls `CreateActivation` with limit 1 and a short expiry, and tags with the caller's id, closes that; the user then needs no administrator, but the API needs `ssm:CreateActivation`, `iam:PassRole` and `ssm:AddTagsToResource`. **Untested.**
- Costs and tiers: the thread notes a $0.05 session fee on non-EC2 nodes; I did not verify advanced-tier pricing in this pass.

---

## 4. Unknown, needs a test on a real box

1. Does the agent (this commit or a released build) start, register, and serve a `Port` session as a non-root user with `EnforceWorkspaceRootOwnership=false`? Which writes fail, and what happens to the root-owned state check after a restart?
2. Does the same work in a rootless Podman or Docker container with host networking (loopback of the host reachable, writable data paths mounted)?
3. With a custom `Port` document that has a literal `portNumber`, can the caller override the port or add a `host` through `--parameters`?
4. Does `StartSession` with no `--document-name` succeed with only the Port document in the policy: (a) without `SessionDocumentAccessCheck`, (b) with it, (c) with the extra Deny? (AWS's page and the secondary post disagree.)
5. Can the principal still reach a shell through `AWS-StartSSHSession`, `AWS-StartInteractiveCommand`, `AWS-StartPortForwardingSessionToRemoteHost`, State Manager or Automation under the proposed policy?
6. Smallest node role that keeps the agent registered and able to open `Port` sessions; does removing `ec2messages:*` stop Run Command?
7. Does `RegisterManagedInstance` fingerprint matching survive a change of user or container?
8. A self-service activation API: can an identity-pool role create activations under `aws:RequestTag` and `iam:PassRole` limits, and what stops one user from tagging a node with another's id?
9. Release path: what the "major release" AWS mentioned in issue #654 changes (2026-09-16) for non-root agents.

Related, left to ticket #7: replacing the agent altogether.
