# How managed login refuses a wrong password, measured

What Cognito's managed login page answers when a sign-in's password is not the user's, for ticket #272: a run of the examples sets its test user's password just before each sign-in, and tries again with a fresh one when the page refuses it because another run of the same system set its own in between (`withFreshPassword` in `scripts/examples/sign-in.mjs`). The run tells that refusal from any other by what this note records. Measured AWS behaviour goes in `docs/research/2026-12-04-aws-session-behaviour.md`, or in a dated note beside it; this one is about Cognito, not sessions.

## The post answers 400, and the page's data names the form's error

The sign-in form's post (`codeOnPage` in `scripts/examples/sign-in.mjs`) with a wrong password answers `400`, `text/html; charset=utf-8`, with the sign-in page again. In the page's data, the route's action holds the form's error: `"actionData":{"routes/login":{"formError":"Invalid input: Incorrect username or password.","errors":{},"defaultValues":{}}}`. The page shows the same words in its error alert.

A user that does not exist draws the same answer: `400`, a page of the same length, and the same `formError`.

The words alone are no sign of the refusal. Every page carries, among the words of each error it may show, `"invalidUserNameOrPassword":"Incorrect username or password."`, the refusal's among them; so does a page that refuses for any other reason.

**Measured.** On 2026-12-09 from 19:00Z to 19:06Z, against the test deployment, `zae-tunnel-test` in `us-east-1`, with managed login's newer version, by a script of the session's that started `zae-tunnel auth login` (commit ffcba62 of #281) against the deployment's broker and posted the form as `codeOnPage` does. Three sign-in addresses: two posts of a wrong password for the user `examples@example.invalid` at one address, both refused alike, which also shows that a second load of the same address gives a fresh form; one wrong password for that user at another; one for `nobody-here@example.invalid`, a user the pool does not hold, at a third. The run read no page but these, signed nobody in and changed nothing.

**Beyond AWS's documentation.** The developer guide's [managed login](https://docs.aws.amazon.com/cognito/latest/developerguide/cognito-user-pools-managed-login.html) pages describe the page to a person and say nothing of its status codes or the data it carries.

**Relied on by** `WRONG_PASSWORD` in `scripts/examples/sign-in.mjs`, which matches the `formError` on a 400, and by the stand-in for managed login, `managedLogin` in `scripts/examples.test.mjs`, which refuses in the same shape. A page that words it otherwise makes the refusal one that is not tried again, as every refusal was before #272.

## After a refusal, the right password at the same address signs in

A sign-in that the page refused can be tried again at the same authorization address, the one `zae-tunnel auth login` printed: the address loaded again, with none of the first attempt's cookies, gives a fresh form, and a post of the user's password there answers with the redirect to the command line's loopback address and a code, which signs the command line in. The refusal leaves nothing on the address that stops the next attempt.

**Measured.** On 2026-12-09 from 20:29:35Z to 20:29:38Z, against the test deployment, by a script of the session's with the owner's leave for its one write, from commit 62e28d8 of #281: it set the password of `examples@example.invalid` once (`freshPassword`, `admin-set-user-password`), started `zae-tunnel auth login`, and signed in at its address through `withFreshPassword` and `signInOnPage`, the run's own path, whose first password was a wrong one. The page refused it as a wrong password, the sign-in was tried again with the user's password at the same address 2 seconds after the set, and the command line printed `Signed in to`; the script then signed out.

The address measured is the command line's. The browser example's page hands `codeOnPage` an authorization request of the same form, to the same pool's `/oauth2/authorize`, with a state and a PKCE challenge of its own: a retry at it is not measured, and one it refuses is no wrong password, so the run fails at once, as before #272.

**Relied on by** `withFreshPassword` in `scripts/examples/sign-in.mjs`, whose every attempt starts again from the address it was given.

## A password takes effect at once

A post of a password made the moment `admin-set-user-password` returned signs in: the set takes effect before the next request, with no wait. `codeOnPage` sets the password once the form is loaded and posts it straight after (`withFreshPassword`).

**Measured.** On 2026-12-09 from 20:41:14Z to 20:41:22Z, against the test deployment, by a script of the session's with the owner's leave for its three writes, from commit 834a3e9 of #281: three times, a fresh `zae-tunnel auth login`, and `signInOnPage` at its address with a setter that set the password of `examples@example.invalid` (`freshPassword`), with no retry. Each post went out as the set returned, its answer came 438 to 509 ms later, each was the redirect with a code, and each command line printed `Signed in to`; the script signed each out.

**Relied on by** `codeOnPage` in `scripts/examples/sign-in.mjs`, which posts with no wait after its setter returns.

## Not measured

- What the page answers once the user's sign-ins have failed often enough for Cognito to lock it for a while: the page carries the words `passwordAttemptsExceeded` for it, and the run does not try again on it.
