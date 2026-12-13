# Your first tunnel

You’ll serve a file on a device and fetch it from your computer through a tunnel named `desk`. At the end you’ll delete the temporary deployment. You can run both ends on one machine.

| Where         | What you’ll do                                                                                             |
| ------------- | ---------------------------------------------------------------------------------------------------------- |
| Your computer | Deploy a broker, sign in and create a registration code. Later, connect to the device at `127.0.0.1:8081`. |
| Device        | Register `desk`, run the agent and serve `hello.txt` on `127.0.0.1:8080`.                                  |

Keep separate terminals open for the agent, the web server and `connect`. The signing key costs about $1 per month while the deployment exists. This tutorial starts one or two sessions at $0.05 each. See [What it costs](operate.md#what-it-costs).

## What you need

- An AWS account and a region in it where you may deploy with CDK, and AWS's command line, `aws`, signed in to that account.
- Node 22.18 or later, with `npm`, for the CDK app, which is written in TypeScript and run by Node as it is.
- On your own machine and on the device, Rust 1.99 or later by `rustup`, to install the program from crates.io, or the program's binary from the GitHub release in its place.
- A browser on your own machine, for signing in. The device needs no browser and no sign-in.
- `python3` on the device, for the web server, and `curl` on your own machine.

## How a registration works

![A person at the command line, signed in, asks the broker for a tunnel by its name. The broker checks that the person has no tunnel of that name, makes a one-use activation in AWS Systems Manager, and gives the person a registration code. The person carries the code to the device, where zae-tunnel create, with no sign-in, registers the device with Systems Manager as a managed node and keeps the tunnel's keys. The device's agent then reports the tunnel and its public key to the broker, and opens its channel with AWS's session service: the tunnel is online.](assets/diagrams/registration.svg#gh-light-mode-only)![A person at the command line, signed in, asks the broker for a tunnel by its name. The broker checks that the person has no tunnel of that name, makes a one-use activation in AWS Systems Manager, and gives the person a registration code. The person carries the code to the device, where zae-tunnel create, with no sign-in, registers the device with Systems Manager as a managed node and keeps the tunnel's keys. The device's agent then reports the tunnel and its public key to the broker, and opens its channel with AWS's session service: the tunnel is online.](assets/diagrams/registration-dark.svg#gh-dark-mode-only)

**Treat the registration code like a password.** It lets one device register this tunnel, expires after 10 minutes by default and works only once. You don’t need to copy AWS credentials or sign in on the device. Once registered, the agent connects out to AWS Session Manager.

## Before you start: the program

[Install the CLI](command-line.md#install) on your computer and the device. Check the installed version on each machine.

```sh
zae-tunnel --version
```

If Cargo says your Rust version is too old, run `rustup update`. If the build needs a C compiler, install one for your operating system. If your shell can’t find `zae-tunnel`, add the directory containing the binary to your `PATH`.

## 1. Deploy a broker

On your computer, create a directory for a small CDK app. The app uses the `Broker` construct to deploy the AWS resources you need.

```sh
mkdir ~/zae-tunnel-try
cd ~/zae-tunnel-try
npm init -y
npm pkg set type=module
npm install aws-cdk-lib constructs aws-cdk
echo '{ "app": "node app.ts" }' > cdk.json
```

Then install the construct in it. A release publishes the construct to the public npm registry, which asks for no token and no `.npmrc`:

```sh
npm install @zeroae/zae-tunnel-cdk
```

**Optional.** Only run the next command if you want to test a pre-release instead of the stable version.

```sh
npm install @zeroae/zae-tunnel-cdk@next
```

The construct holds the broker's Lambda, built, so the app builds nothing of zae-tunnel.

Write the app as `app.ts` in that folder, with your region in place of `us-east-1`:

```ts title="examples/cdk/try.ts"
import { Broker } from "@zeroae/zae-tunnel-cdk";
import { App, CfnOutput, Stack } from "aws-cdk-lib";

const app = new App();
const stack = new Stack(app, "zae-tunnel-try", {
  env: { region: "us-east-1" },
});
const broker = new Broker(stack, "try", { disposable: true });
new CfnOutput(stack, "BrokerUrl", { value: broker.url });
```

`try` is the deployment's id: it is in the name of everything the construct creates, `zae-tunnel-try`. [`disposable: true`](reference/construct.md#disposable) lets the last step delete all of it; a deployment you keep leaves it out, so that its tunnels and people outlive a stack deleted by mistake. Where your account lets you create an IAM role only with a name of a certain form, or only with a permissions boundary, add the three settings that [IAM names and the permissions boundary](operate.md#iam-names-and-the-permissions-boundary) gives.

Deploy it. An account and region need CDK's own stack, `CDKToolkit`, before their first CDK deploy. Ask whether it is there, with your region in place of `us-east-1`:

```sh
aws cloudformation describe-stacks --region us-east-1 --stack-name CDKToolkit --query "Stacks[0].StackStatus" --output text
```

If the stack doesn’t exist, run `npx cdk bootstrap`. If it already exists, leave it alone. Bootstrapping again can trigger an upgrade that [fails in accounts with IAM restrictions](https://github.com/zeroae/zae-tunnel/blob/main/docs/research/2026-12-07-cdk-bootstrap-in-an-account-that-limits-iam.md). Then deploy the broker.

```sh
npx cdk deploy zae-tunnel-try
```

`cdk deploy` lists the IAM changes and asks you to confirm them. When it is done, it prints the broker's URL, as here:

```text
Outputs:
zae-tunnel-try.BrokerUrl = https://abcde12345.execute-api.us-east-1.amazonaws.com
```

Save the `BrokerUrl` output. You’ll use its hostname when you sign in. In this example the hostname is `abcde12345.execute-api.us-east-1.amazonaws.com`.

**If it fails:**

- `cdk` says that the environment has not been bootstrapped: run `npx cdk bootstrap`, in the same account and region.
- `cdk bootstrap` was refused, and `CDKToolkit` is left as `UPDATE_ROLLBACK_FAILED`: finish its rollback, which leaves the resource it names as it was, with your region in place of `us-east-1`, as `aws cloudformation continue-update-rollback --region us-east-1 --stack-name CDKToolkit --resources-to-skip <the resource it names>`. The stack is then as it was before, and `cdk deploy` uses it.
- `cdk` cannot find credentials, or they have expired: sign in to AWS again, as you do for `aws`.
- CloudFormation refuses to create a role: your account limits IAM; set the names and the boundary as above.
- CloudFormation says that a resource named `zae-tunnel-try` exists: another deployment of the id `try` is in the account and region. Pick another id in `app.ts`.
- When the first deploy fails, delete the stack with `npx cdk destroy zae-tunnel-try` and deploy again.

## 2. Sign in

This tutorial uses the default Cognito user pool. For a permanent deployment, [compare sign-in options](sign-in.md) before creating your broker.

The default pool requires an invitation. Replace `you@example.com` with your email address. If you changed the region or deployment ID in `app.ts`, update the region and pool name below.

```sh
email=you@example.com
pool=$(aws cognito-idp list-user-pools --region us-east-1 --max-results 60 --query "UserPools[?Name=='zae-tunnel-try'].Id" --output text)
aws cognito-idp admin-create-user --region us-east-1 --user-pool-id "$pool" --username "$email" --user-attributes "Name=email,Value=$email" Name=email_verified,Value=true --desired-delivery-mediums EMAIL
```

Cognito emails you a temporary password. On your computer, replace the example hostname with yours and sign in.

```sh
zae-tunnel auth login abcde12345.execute-api.us-east-1.amazonaws.com
```

Enter your email address and temporary password in the browser, then choose a new password. If this is your first sign-in, the CLI makes this broker your **default broker**. Run `zae-tunnel auth whoami` to check. If another broker is already the default, run `zae-tunnel auth switch` with the new hostname before continuing.

**If it fails:**

- No email comes: look in your spam folder, or reset the person's password in the Cognito console, under the user pool `zae-tunnel-try`.
- The browser does not open: `auth login` prints the address it opens; open it in a browser on the same machine. A machine with no browser cannot sign in yet ([What is not there yet](reference/support.md#what-is-not-there-yet)).
- The sign-in page refuses the password: the email address is the one you gave `admin-create-user`, and the password is the one in Cognito's email, until you choose your own.

## 3. Make a tunnel and get its registration code

On your own machine, signed in:

```console
$ zae-tunnel create desk
Created abcde12345.execute-api.us-east-1.amazonaws.com/desk through its broker. On its device, run zae-tunnel create and paste this code within 10 minutes. It works once:
<the registration code>
```

The code is the last line, alone. Copy it.

**If it fails:**

- It says that you are signed in to no broker: sign in, as in step 2.
- `name taken`: you have a tunnel named `desk` at this broker already. Pick another name, and use it in the steps below.
- `invalid name`: a tunnel's name is up to 63 lower case letters and digits, with single hyphens between them.

## 4. Register it on a device

**On the device**, which needs no sign-in, register the tunnel with the code. `create` with no name asks for the code, and does not show it as you paste it:

```console
$ zae-tunnel create
Paste the registration code (it is not shown):
Registered abcde12345.execute-api.us-east-1.amazonaws.com/desk on this machine.
To bring it online: zae-tunnel agent run
```

The device is now a managed node of your AWS account, with the deployment's tag. Start its agent, in a terminal of its own on the device, and leave it running:

```console
$ zae-tunnel agent run
Running the tunnels and saved listeners of this machine. To stop: Ctrl+C
desk: online
```

The agent prints a line for each thing that happens to the tunnel, after its name. `zae-tunnel list`, on your own machine, says that `desk` is online.

**If it fails:**

- The code has expired or was used: run `zae-tunnel create desk` again on your own machine, as its message says, for another code. A code holds for 10 minutes and works once.
- The code is not read as one: paste the whole of the last line that `create desk` printed, and nothing else.
- The agent says `offline` with a reason: the device reaches AWS's Systems Manager and session service in the deployment's region, and the broker's URL, over HTTPS. Check its network, and any proxy or firewall on the way.
- The agent says that an agent runs already: one runs for this user already, as one that `zae-tunnel agent install` started. `zae-tunnel agent status` says what it serves; it serves `desk` too, so skip `agent run`.

## 5. Add a service

A **service** maps a name to a target the device can reach. On the device, open another terminal and start a web server that listens only on the loopback address.

```sh
mkdir ~/zae-tunnel-hello
cd ~/zae-tunnel-hello
echo 'Hello through the tunnel' > hello.txt
python3 -m http.server 8080 --bind 127.0.0.1
```

Then, **on the device**, give the tunnel a service named `web` that leads to it:

```console
$ zae-tunnel service add desk web 8080
Added web to abcde12345.execute-api.us-east-1.amazonaws.com/desk on this machine, to 127.0.0.1:8080.
```

It says too whether an agent runs to take the change up, which it does within seconds. `zae-tunnel show desk` lists the tunnel's services.

**If it fails:**

- It says that `desk` is not registered on this machine: run it on the device, where step 4 registered it. From another machine, the device decides what may be added, as [A device's services](command-line.md#a-devices-services) says.
- It says that the tunnel has a service `web` already: `zae-tunnel service set desk web 8080` changes its target.
- The web server says that the address is in use: something else holds port `8080`. Start the server at another port, and add the service with that port.

## 6. Connect from the command line

On your computer, forward local port `8081` to `web`. Leave this terminal open. Using different ports lets you run both ends on one machine.

```console
$ zae-tunnel connect desk web:8081
This port leads to the service web of abcde12345.execute-api.us-east-1.amazonaws.com/desk. Any program on this machine can use it. To stop: Ctrl+C
127.0.0.1:8081  web
```

Fetch the file through it, from another terminal:

```console
$ curl http://127.0.0.1:8081/hello.txt
Hello through the tunnel
```

The bytes arrived at the device: the web server's terminal logs the request, as `"GET /hello.txt HTTP/1.1" 200`, and the agent's terminal says `desk: a session is open`. The request went from `connect` to the device's agent through AWS's session service, encrypted between the two, so the session service cannot read or alter it; that promise does not hold against a compromised broker, which vouches for the keys of both ends ([What the encryption promises](architecture.md#what-the-encryption-promises)). The agent passed it on, in plain, to the web server on its loopback.

Any program on your machine can use the port while `connect` runs, whoever runs it, and reaches the web server as you. [Connect to services](command-line.md#connect-to-services) says more.

**If it fails:**

- `tunnel offline`: the agent on the device is not running, or does not reach AWS. Check its terminal, and step 4.
- `no such service`: the service is named as on the device; `zae-tunnel show desk` lists them.
- `port unavailable`: another program holds port `8081`. Name another, as `web:8082`, and fetch from that.
- `sign-in needed`: repeat [the sign-in step](#2-sign-in).
- `curl` gets no answer, or an empty one: the web server on the device is not running, or not at port `8080` of `127.0.0.1`.
- Any other error is named in [Reference: errors](reference/errors.md), with what to do.

## 7. Remove what you made

Stop `connect` with Ctrl+C. Then, **on the device**, delete the tunnel. There it tells the broker with the device's own key, which ends the tunnel's sessions, frees its name and deregisters the device's managed node in your account:

```sh
zae-tunnel delete desk
```

The agent says that `desk` is no longer registered on this machine. Stop it, and the web server, with Ctrl+C. Delete the tunnel before the deployment: once the stack is gone, the broker is too, and the device's managed node can only be removed by hand.

On your own machine, sign out, which revokes your sign-in and opens the broker's sign-out page in your browser:

```sh
zae-tunnel auth logout
```

Then delete the deployment, from the app's folder, and confirm when `cdk` asks:

```sh
cd ~/zae-tunnel-try
npx cdk destroy zae-tunnel-try
```

Since the deployment is disposable, its deletion takes everything the construct made: the user pool with you in it, the table, the API, the Lambda and its logs, the roles and the session document.

What may stay behind:

- **The signing key.** AWS waits 30 days before it deletes a KMS key, at no charge.
- **A managed node of a tunnel that was not deleted**, as when `delete` failed or the stack went first. It stays in Systems Manager's list of managed nodes, with the tag `zae-tunnel-deployment` and the value `try`. Find it, and deregister it, with your region in place of `us-east-1`:

  ```sh
  aws ssm describe-instance-information --region us-east-1 --filters Key=tag:zae-tunnel-deployment,Values=try --query "InstanceInformationList[].InstanceId" --output text
  aws ssm deregister-managed-instance --region us-east-1 --instance-id <the node's id>
  ```

- **CDK's own stack, `CDKToolkit`**, from `cdk bootstrap`, with its bucket, which holds the Lambda's package. Keep it where anything else in the account and region is deployed with CDK. To remove it, delete the stack in CloudFormation; the stack keeps its bucket, so empty and delete the bucket after.
- **On your machines**, the program and its configuration folder ([Reference: configuration](reference/config.md#the-configuration-folder)), the app's folder `~/zae-tunnel-try`, and the web server's folder `~/zae-tunnel-hello`. `cargo uninstall zae-tunnel` removes the program, where `cargo` installed it.

[Self-host and operate](operate.md) is the page for a deployment you keep, and [Use the command line](command-line.md) for the commands day to day.
