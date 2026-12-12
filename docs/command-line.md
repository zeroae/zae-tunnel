# Use the command line

`zae-tunnel` is one program for both ends of a tunnel: the owner's machine, where you make tunnels and connect to them, and the device, where a tunnel is registered and its agent runs. This page takes the commands in the order you need them. [Reference: commands](reference/cli.md) has every command and option in the words of the program's help, and [Reference: configuration](reference/config.md) says where the program keeps things on a machine.

## Install

With Rust 1.99 or later, install the program from crates.io, where each release publishes it:

```sh
cargo install zae-tunnel --locked
```

`--locked` builds it with the versions of its dependencies that the release was tested with. Cargo takes a pre-release only when it is named, as `cargo install zae-tunnel --locked --version 0.2.0-rc.1`.

Without Rust, take the program's binary from the GitHub release. A release puts one for each platform it is built for on its GitHub release at [github.com/zeroae/zae-tunnel/releases](https://github.com/zeroae/zae-tunnel/releases), which anyone can download from, in a browser or with GitHub's own `gh` signed in to any account. With `gh`:

```sh
gh release view --repo zeroae/zae-tunnel          # the newest release, and the files it has
gh release download v0.1.1 --repo zeroae/zae-tunnel --pattern 'zae-tunnel-0.1.1-x86_64-unknown-linux-gnu.tar.gz'
tar -xzf zae-tunnel-0.1.1-x86_64-unknown-linux-gnu.tar.gz
```

Each platform has an archive of its own, named by the release's version and the platform's Rust target. It holds a folder of the same name, with the program and its licence:

| Platform          | File                                                |
| ----------------- | --------------------------------------------------- |
| Linux on x86-64   | `zae-tunnel-X.Y.Z-x86_64-unknown-linux-gnu.tar.gz`  |
| Linux on arm64    | `zae-tunnel-X.Y.Z-aarch64-unknown-linux-gnu.tar.gz` |
| macOS on arm64    | `zae-tunnel-X.Y.Z-aarch64-apple-darwin.tar.gz`      |
| Windows on x86-64 | `zae-tunnel-X.Y.Z-x86_64-pc-windows-msvc.zip`       |

Put the program on your `PATH` as `zae-tunnel` (`zae-tunnel.exe` on Windows), and check it:

```sh
zae-tunnel --version
```

A change on `main` that no release has yet is built from a checkout, with the Rust toolchain that `rust-toolchain.toml` names, from the checkout's root:

```sh
cargo install --locked --path crates/zae-tunnel
```

The same program is installed at both ends. A device needs no AWS credentials and no sign-in; it needs to reach AWS's session service and its broker over HTTPS.

## Sign in to brokers

A broker is the part of a deployment that signs people in and grants sessions. It is named by its host, as `tunnel.example.com`, or by its URL, `https://tunnel.example.com`: the two name the same broker.

```sh
zae-tunnel auth login tunnel.example.com
```

`auth login` opens the broker's sign-in page in your browser, and prints the address it opens, so that a browser that does not open can be given it by hand. The sign-in is kept on this machine until you sign out.

You can be signed in to several brokers at once, as one at work and one at home. The first broker you sign in to on a machine is the **default broker**, and so is one you sign in to while there is no default. `auth switch` makes another the default, and `auth whoami` lists every broker of the machine, who is signed in to each, and which is the default. It renews each sign-in to say whether it still works, and asks nothing. The name it shows is the first of `preferred_username`, `username` and `email` that the access token holds, and the token's `sub` where it holds none, so what you see depends on what the broker's issuer puts in its tokens ([Choose who signs in](sign-in.md#the-name-auth-whoami-shows)).

```sh
zae-tunnel auth login home.example.net    # a second broker; the first stays the default
zae-tunnel auth whoami
zae-tunnel auth switch home.example.net   # now the default
```

`auth login` with no broker signs in again to the default broker. `auth logout` signs out of the default broker, `auth logout home.example.net` out of that one, and `auth logout --all` out of every one. It revokes the sign-in where the issuer has an endpoint for that, and, where the broker lists addresses for a sign-out to come back to, opens the issuer's sign-out page in your browser, so that the next sign-in there asks for your password again; sign-ins on other machines and in other browsers hold. At the construct's own pool it does both. At an issuer outside the deployment it leaves the browser's sign-in standing, and where that issuer cannot revoke, the refresh token too ([Choose who signs in](sign-in.md#what-signing-out-ends)). What it leaves as it is, it says once, and the sign-out is complete. Signing out of the default broker leaves no default: while you are signed in to another, `auth login` and `auth logout` with no broker fail and name the brokers left, until `auth switch` or your next sign-in sets one.

A program of your own, in a language that has no sign-in of zae-tunnel's, gets an access token from the command line: `auth token` prints one for the default broker, and `auth token home.example.net` for that one, with a newline and nothing else on its standard output. It renews the sign-in at each call, since nothing keeps an access token on the machine. A program holds the token in memory and calls again before it expires. With `--json` it prints one JSON document in place of the token and its newline: the token as `access_token`, and the whole seconds it has left as `expires_in`, which the issuer said when it gave the token, or else the token's own `exp` says, and `0` where neither did. Where there is no sign-in to give one, it prints nothing on its standard output, with `--json` as without, says `sign-in needed` on its standard error and fails.

```sh
TOKEN=$(zae-tunnel auth token)
zae-tunnel auth token --json   # access_token and expires_in, as one JSON document
```

## A tunnel's full name

A tunnel is named `[BROKER/]TUNNEL`. Its **full name** is its broker's host and its name, as `tunnel.example.com/desk`. A bare name, as `desk`, is the default broker's: with `tunnel.example.com` the default, `zae-tunnel show desk` and `zae-tunnel show tunnel.example.com/desk` are the same command. Type the full name for a tunnel of any other broker.

On a machine that nobody is signed in on, as a device often is, a bare name is the one tunnel of that name registered there. Where a bare name is not one tunnel, the error gives the full names to choose from.

Where two tunnels of one full name are registered on one machine, as two people's, or one deleted elsewhere beside a new one of its name, each is named with the start of its id after it, as `tunnel.example.com/desk@3f2a91c0`. `list` and the error for the name alone give each in that form.

A tunnel's name is up to 63 lower case letters and digits, with single hyphens between them, and so is a service's.

## Make a tunnel

An owner makes a tunnel at a broker, and a device registers it with a one-use **registration code**. There are two ways, by where you are.

**With a code**, when you make the tunnel on one machine and register it on another. On your own machine, signed in:

```sh
zae-tunnel create tunnel.example.com/desk
```

It prints the code alone on its standard output, and on its standard error the tunnel's full name and how long the code holds. The code is a secret while it holds: carry it to the device as you would a password. On the device, which needs no sign-in:

```sh
zae-tunnel create
```

`create` with no name asks for the code, and does not show it as it is pasted. Where its standard input is no terminal, its first line is the code, as in `zae-tunnel create < code.txt`. It takes the code as no argument, since a process's arguments are shown to every other user of the machine. The code names the tunnel and its broker, so the device chooses neither.

**With `--here`**, when you are signed in on the device itself:

```sh
zae-tunnel create tunnel.example.com/desk --here
```

It makes the tunnel and registers it on this machine in the same run, and the code is never shown. Where registering fails after the tunnel was made, it says so and gives the `delete` that removes it.

Either way, the tunnel is served once the agent of the device runs: see [The agent of a machine](#the-agent-of-a-machine). `zae-tunnel list` lists your tunnels at every broker you are signed in to, and those registered on this machine, and says whether each device is online; `zae-tunnel show desk` gives one tunnel in full.

## Remove a tunnel

`delete` removes a tunnel from either end, and says which it did.

```sh
zae-tunnel delete tunnel.example.com/desk
```

**On the device it is registered on**, it tells the tunnel's broker with the device's own key, which needs no sign-in, and then removes the tunnel's keys from the machine. The agent that runs there stops serving it within seconds. Where the broker does not answer, the tunnel is kept, and a second run, or `delete` on another machine where you are signed in, finishes.

**Anywhere else**, it asks the tunnel's broker, as you. The tunnel's sessions end at once, its device can serve it no more and stops, and its name is free. A tunnel whose code no device has used is removed with its code.

Either way the broker ends the tunnel's sessions and frees its name.

## A device's services

A **service** is what a tunnel leads to: a name, and a target on the device's side, which is a port of the device, as `8080`, or a host and a port, as `localhost:3000`, `192.168.1.10:22` or `[::1]:8080`. A tunnel has at most 64. The device's own list of a tunnel's services is the one the tunnel is served by.

### On the device

On the device the tunnel is registered on, the `service` commands change the tunnel at once, with no sign-in:

```sh
zae-tunnel service add desk web 8080        # a new service
zae-tunnel service set desk web 3000        # another target for it
zae-tunnel service remove desk web
zae-tunnel show desk                        # its services, and each one's plain access
```

Each says that it changed the tunnel on this machine, by its full name, and whether an agent runs there to take the change up within seconds. `add` refuses a name that the tunnel has, and `set` one that it has not.

### What a device allows

From another machine an owner can add a service only to a target that someone at the device allowed. The list of those targets is empty until a person at the device allows one, and is changed on the device alone:

```sh
zae-tunnel service allow desk 22            # the owner may add a service to port 22 from elsewhere
zae-tunnel service disallow desk 22         # and no longer
```

`disallow` also removes the services that were added from elsewhere and lead to that target, and the agent stops serving them at its next look. A service that was set on the device stays. `zae-tunnel show desk` on the device gives the list.

### From elsewhere

On any other machine, the same commands ask the tunnel's broker for the change, as you, and **the device decides**. It adds a service only to a target that it allows, changes one only to such a target, and changes or removes only a service that was added from elsewhere: what was set on the device is the device's alone to change or remove. Each command waits up to 30 seconds for the device's answer, and gives one of three.

The device took it:

```console
$ zae-tunnel service add tunnel.example.com/desk ssh 22
Asked tunnel.example.com to add ssh to tunnel.example.com/desk, to 127.0.0.1:22, and its device took it.
```

The device refused it, and why, with what to run at the device where there is something to run. The command fails:

```console
$ zae-tunnel service add tunnel.example.com/desk db 5432
Asked tunnel.example.com to add db to tunnel.example.com/desk, to 127.0.0.1:5432, and its device refused it: 127.0.0.1:5432 is not a target that the device allows to be added from elsewhere
To allow it, at the device: zae-tunnel service allow tunnel.example.com/desk 127.0.0.1:5432
```

The device has not answered, as while it is offline. The change is kept, and the device takes it up when it is next online:

```console
$ zae-tunnel service set tunnel.example.com/desk app 3000
Asked tunnel.example.com to change app of tunnel.example.com/desk to 127.0.0.1:3000. Its device has not answered: it takes it up when it is next online, and zae-tunnel show tunnel.example.com/desk says what it answered.
```

`zae-tunnel show` gives each change you asked from elsewhere, the earliest first, with what the device answered: taken, refused and why, or not answered yet.

A device may refuse a change for these reasons, each in its own words after "its device refused it:":

| The device refuses                      | When                                                                                                                                                                       | What to do                                                                      |
| --------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------- |
| A target that it does not allow         | `add` or `set` to a target that nobody at the device allowed                                                                                                               | At the device, `zae-tunnel service allow`, as the answer says                   |
| A name that the tunnel has              | `add` of a service the tunnel has already: set on the device, or added from elsewhere to another target (the same name to the same target, added from elsewhere, is taken) | `set` it, or pick another name                                                  |
| A service that the tunnel has not       | `set` or `remove` of a name the tunnel has no service of                                                                                                                   | For `set`, `add` it, as the answer says                                         |
| A service that was set on the device    | `set` or `remove` of a service that someone at the device set                                                                                                              | At the device, `zae-tunnel service set` or `service remove`, as the answer says |
| A change of a service with plain access | `set` to another target of a service that the device turned plain access on for                                                                                            | At the device                                                                   |
| A tunnel that is full                   | `add` to a tunnel that has 64 services                                                                                                                                     | Remove one first                                                                |

Plain access is never set from elsewhere: `--plain-access` on another machine is refused before the broker is asked, and the error gives the command to run at the device.

## Connect to services

`connect` opens a port of this machine for each service named, or for every service of the tunnel, all in one session, until it is stopped:

```console
$ zae-tunnel connect desk web ssh:2222
127.0.0.1:40123  web
127.0.0.1:2222  ssh
```

It prints a line for each port, the address and then its service. Each port is at `127.0.0.1`, and the system picks it unless it is named, as `ssh:2222`. Point a program at the port: `ssh -p 2222 127.0.0.1`, or `http://127.0.0.1:40123/` in a browser. A service that the tunnel has not fails before anything listens, and the error names those it has.

**Any program on this machine can use a listener's port, whoever runs it, and reaches the app on the tunnel's device as you.** On a machine you share, open a listener only where everyone who can run a program there may reach the app. `--address` listens at another address for all of them; at any but a loopback address, whoever reaches this machine over the network can use the ports too.

The session starts at the first connection to any of the ports, and is kept until the command is stopped, through a network that drops for a while or a machine that sleeps. As it starts, a line on the standard error says which encryption protocol it uses, with `(hybrid)` after one that has a hybrid key exchange:

```text
A session to tunnel.example.com/desk started, encrypted with Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256 (hybrid)
```

A session without `(hybrid)` has X25519 alone against someone who records it today and breaks X25519 later. What ends a connection is printed on the standard error, by its error's name ([Reference: errors](reference/errors.md)). `--rate-cap BYTES` is the most bytes a second that it sends to the device, over all of the ports together.

## Saved listeners and `disconnect`

With `--save`, `connect` saves a listener for each service in place of opening it, and returns. The agent of this machine opens the saved listeners whenever it runs, so they come back after a restart. Each service is named with a port of its own:

```sh
zae-tunnel connect desk web:8080 ssh:2222 --save
zae-tunnel disconnect desk ssh               # forget the listener of ssh
zae-tunnel disconnect desk                   # forget every one of desk's
```

The agent opens a saved listener within seconds of its saving, as whoever is signed in to the tunnel's broker on this machine; `connect --save` says so when no agent runs. A saved listener holds no session while nobody uses it: its session starts at its first connection, and ends after 30 minutes with no stream, while its port stays open for the next. `--address` and `--rate-cap` are saved with it, and a service saved again has its listener moved. What was said of a listener's port above holds for a saved one: any program on this machine can use it.

Where the broker has no working sign-in on this machine, as after `auth logout`, the agent keeps the listener's port closed, and the agent and `agent status` say "sign-in needed" for it, with the command that signs in again. It opens at the agent's first look after the sign-in, with no restart.

`disconnect` forgets the saved listeners of the services named, or every one of the tunnel's, and the agent closes their ports within seconds. `list` marks each service with a saved listener here, and `show` gives the listener's address.

## The agent of a machine

One agent serves both ends of a machine: the tunnels registered on it, and its saved listeners.

```sh
zae-tunnel agent run          # in the foreground, until stopped
zae-tunnel agent install      # now, and whenever you log in
zae-tunnel agent status
zae-tunnel agent uninstall
```

`agent run` runs every tunnel registered on this machine, and each that is registered meanwhile, and opens each saved listener. With nothing to serve, it waits. It prints a line for what happens to each tunnel and listener.

`agent install` starts the agent now and whenever you log in, by the system's own mechanism for one person, with no administrator: a unit of your systemd manager on Linux, a LaunchAgent on macOS, a value of your Run key on Windows. It says what it set and where the agent's log is. It starts the program from where it is now: after you move the program, or put another release in its place, run `agent uninstall`, and `agent install` again. [Reference: configuration](reference/config.md#what-the-agent-installs) has what it sets on each system.

`agent status` says whether the agent runs and whether it is installed, the most it sends, each tunnel registered here by its full name with its services, and each saved listener with whether it listens. Of an agent that runs, these are what it serves as it found them at its last look; of none, they are what this machine's files say, which an agent serves when it runs. It asks the agent nothing.

The agent sends as fast as it can unless a person at the device sets a rate cap: the most bytes a second that it sends in each session, over all of the session's connections together. The agent that runs takes it up within seconds, in its open sessions too.

```sh
zae-tunnel agent set --rate-cap 1000000
zae-tunnel agent set --rate-cap off
```

## The hybrid key exchange

A person at a tunnel's device can require the **hybrid key exchange** of every session to it with the tunnel layer, at the device alone:

```sh
zae-tunnel set desk --encryption hybrid
zae-tunnel set desk --encryption any
```

**With `hybrid`, what the tunnel carries stays private even from someone who records a session today and can break today's encryption years from now, as a quantum computer may; it does not hide who reached which service, and it changes nothing of who is let in.** Each session's keys then come from X25519 and ML-KEM-768 together, in the encryption protocol `Noise_IKhfs_25519+MLKEM768_ChaChaPoly_SHA256`, and hold while either does.

`any` is what a tunnel has until you set it: a session between a client and an agent of this release gets the hybrid key exchange then too, and a client older than 0.2.0 gets the first encryption protocol, `Noise_IK_25519_ChaChaPoly_SHA256`. `hybrid` refuses that client. The device keeps the setting in a file of its own beside the tunnel's services, and the agent that runs there takes a change up within seconds: for `hybrid` it tells the broker that the tunnel accepts the second encryption protocol alone, the agent accepts no other, and the tunnel's sessions without the hybrid key exchange end. The broker is told nothing else of it and enforces nothing, so a broker that someone else controls cannot lower it.

A client older than 0.2.0 has no hybrid key exchange, and can no longer reach a tunnel set to `hybrid`: the broker refuses it before a session starts, with `protocol_unsupported`. `--encryption any` lets it in again while you update it. A client of this release says which encryption protocol each session uses, as [Connect to services](#connect-to-services) shows. The command says so, with the tunnel's full name and whether an agent runs on the machine. On a machine where the tunnel is not registered it changes nothing, and gives the command to run at the device.

An agent older than 0.2.0 has the first encryption protocol alone, and takes no notice of the setting: a tunnel it serves takes a session of the first protocol whatever is set, until an agent of this release runs in its place. `set` says so where such an agent runs. A `zae-tunnel` older than 0.2.0 that changes the tunnel's services, on a device that went back to one for a while, leaves the setting as it was, and an agent of this release serves by it again.

**A plain session has no encryption, whatever the tunnel requires.** It has no tunnel layer, so what it carries to a service with [plain access](#plain-access) has no encryption, hybrid or other, on a tunnel set to `hybrid` too. `set --encryption hybrid` says so, where a service of the tunnel has plain access, and gives the command that turns it off.

`zae-tunnel show desk` on the device and `zae-tunnel agent status` give each tunnel's setting. A list of services that cannot be read, or a setting that cannot, as after an edit by hand, is not written over: the agent says so, with the file's name, and serves as the last list and setting it could read said. The command that would change either says so too, and changes nothing. An agent that has read none yet serves nothing and requires the hybrid key exchange.

## Plain access

A **plain session** is one with no tunnel layer, as AWS's own client opens it, with `aws ssm start-session`. It exists so that a service can be reached with AWS's own tools alone, where zae-tunnel's client cannot run or is not wanted, and so that zae-tunnel's session layer can be tested against AWS's own client and agent ([ADR 0001](https://github.com/zeroae/zae-tunnel/blob/main/docs/adr/0001-a-device-runs-an-agent-of-our-own-with-a-tunnel-layer-inside-aws-s-session-protocol.md)). A device closes every plain session unless a person at it turns plain access on for a service, at the device alone:

```sh
zae-tunnel service set desk web --plain-access on
zae-tunnel service set desk web --plain-access off
```

**Plain access skips the encryption and the grant.** While it is on for a service, AWS can read and alter what a plain session carries to it, and whoever your AWS account lets start a session to this machine reaches its target, with no grant from the broker. Turn it on only where everyone your AWS account lets start a session to this machine may reach that target, and what it carries may be read by AWS.

It is off until you turn it on, and off again for a service that is removed. Nothing else turns it on: the broker has no way to, and no change from elsewhere sets it. The broker learns of it only from your device's answer to a change from elsewhere: the device refuses another target for a service that has plain access, as [From elsewhere](#from-elsewhere) lists, and the broker keeps that answer, which names the service, for `zae-tunnel show` to give. Turned off, it ends the plain sessions that it let in. A session that the deployment's own session document starts leads to the one service with plain access; where several have it, a session names one by its target, as in AWS's documents `AWS-StartPortForwardingSession` and `AWS-StartPortForwardingSessionToRemoteHost`.
