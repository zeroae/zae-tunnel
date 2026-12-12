# Reference: commands

<!-- A test renders this page from the program's commands: crates/zae-tunnel/src/reference.rs. -->

Every command of `zae-tunnel` and each of its options, in the words of the program's own help, in the order of its top help. Each command takes `--help` too, which prints what its part of this page says. This page is rendered from the program's commands, so a change to it is a change to their help: [Develop and release](../develop.md#the-command-reference) says how to write it again.

Reaches a local port on a device through a tunnel in your own AWS account

```text
Usage: zae-tunnel <COMMAND>
```

## Tunnels

### `zae-tunnel list`

List your tunnels at every broker, and those registered on this machine

```text
Usage: zae-tunnel list [OPTIONS] [BROKER]
```

Arguments:

- `[BROKER]`: The broker's host or URL, for its tunnels alone

Options:

- `--json`: Print them as one JSON document

### `zae-tunnel show`

Show one tunnel in full: its services and their targets

```text
Usage: zae-tunnel show [OPTIONS] <TUNNEL>
```

Arguments:

- `<TUNNEL>`: The tunnel, as [BROKER/]TUNNEL

Options:

- `--json`: Print it as one JSON document

### `zae-tunnel set`

Set what a tunnel of this machine requires of its sessions: the hybrid key exchange

With --encryption hybrid, what the tunnel carries stays private even from someone who records a session today and can break today's encryption years from now, as a quantum computer may; it does not hide who reached which service, and it changes nothing of who is let in. A client older than 0.2.0 can no longer reach the tunnel, and its sessions without the hybrid key exchange end. --encryption any, which a tunnel has until you set it, takes either. It is set on the tunnel's device alone, and the agent that runs there takes it up within seconds. A plain session, to a service with plain access, has no encryption whatever the tunnel requires.

```text
Usage: zae-tunnel set --encryption <hybrid|any> <TUNNEL>
```

Arguments:

- `<TUNNEL>`: The tunnel, as [BROKER/]TUNNEL

Options:

- `--encryption <hybrid|any>`: What its sessions' encryption has to be: hybrid, the hybrid key exchange alone, or any [possible values: hybrid, any]

### `zae-tunnel create`

Make a tunnel, and register it on a device with a one-use code, or here at once

With a name, it makes the tunnel at its broker, as you, and prints its code. With --here too, it registers the tunnel on this machine in the same run, and the code is never shown. With no name, it asks for a code and registers its tunnel on this machine, which needs no sign-in. The code is not shown as it is pasted. Where the standard input is no terminal, its first line is the code.

```text
Usage: zae-tunnel create [OPTIONS] [TUNNEL]
```

Arguments:

- `[TUNNEL]`: The tunnel to make, as [BROKER/]TUNNEL: its name is up to 63 lower case letters and digits, with single hyphens between them. None registers one here

Options:

- `--here`: Register it on this machine too, in the same run, with a code that nobody sees

### `zae-tunnel delete`

Remove a tunnel: on its device, or through its broker anywhere else

On the device it is registered on, it tells the tunnel's broker with the device's own key, which needs no sign-in, and removes the tunnel's keys. Anywhere else it asks the tunnel's broker, as you. Either way the broker ends the tunnel's sessions and frees its name.

```text
Usage: zae-tunnel delete <TUNNEL>
```

Arguments:

- `<TUNNEL>`: The tunnel, as [BROKER/]TUNNEL

### `zae-tunnel connect`

Open ports of this machine that lead to a tunnel's services, or save them

It opens a port for each service named, or for every service of the tunnel, all in one session, until stopped, and prints where each is with its service. Each is at a port that the system picks, or at the one named with it. As the session starts, it prints its encryption protocol, with (hybrid) after one that has a hybrid key exchange. Any program on this machine can use the ports, whoever runs it, and reaches the app on the tunnel's device as you. With --save it saves them in place of opening them, and the agent of this machine opens them whenever it runs.

```text
Usage: zae-tunnel connect [OPTIONS] <TUNNEL> [SERVICE[:PORT]]...
```

Arguments:

- `<TUNNEL>`: The tunnel, as [BROKER/]TUNNEL
- `[SERVICE[:PORT]]...`: A service, at a port that the system picks, or at its own as SERVICE:PORT. None is every service of the tunnel

Options:

- `--address <ADDRESS>`: The address to listen at. At any but a loopback address, whoever reaches this machine over the network can use the ports too [default: 127.0.0.1]
- `--rate-cap <BYTES>`: The most bytes a second to send to the tunnel's device, over all connections together
- `--save`: Save the listeners, each named as SERVICE:PORT, for the agent of this machine to open whenever it runs, and return

### `zae-tunnel disconnect`

Forget the saved listeners of a tunnel's services, and close their ports

The agent of this machine closes their ports within seconds.

```text
Usage: zae-tunnel disconnect <TUNNEL> [SERVICE]...
```

Arguments:

- `<TUNNEL>`: The tunnel, as [BROKER/]TUNNEL
- `[SERVICE]...`: A service whose saved listener to forget. None is every one of the tunnel's

## Command groups

### `zae-tunnel service`

Decide what the tunnels of this machine lead to

```text
Usage: zae-tunnel service <COMMAND>
```

#### `zae-tunnel service add`

Add a service to a tunnel: at once on the machine it is registered on, or through its broker from elsewhere

From elsewhere, the tunnel's device decides: it adds a service only to a target that someone at it allowed with `zae-tunnel service allow`, and of a name that the tunnel has not. Plain access is turned on with `zae-tunnel service set`, at the device alone.

```text
Usage: zae-tunnel service add <TUNNEL> <NAME> <TARGET>
```

Arguments:

- `<TUNNEL>`: The tunnel, as [BROKER/]TUNNEL
- `<NAME>`: The service's name: up to 63 lower case letters and digits, with single hyphens between them
- `<TARGET>`: Where it leads: a port of this machine, or a host and a port, as in 8080, localhost:3000, 192.168.1.10:22 or [::1]:8080

#### `zae-tunnel service set`

Change a service of a tunnel: at once on the machine it is registered on, or through its broker from elsewhere

On this machine it changes the service's target, its plain access, or both. From elsewhere, the tunnel's device decides: it changes only a service that was added from elsewhere, to a target that someone at it allowed with `zae-tunnel service allow`, and plain access is set at the device alone.

Plain access skips the encryption and the grant. A plain session is what AWS's own client opens, as with `aws ssm start-session`. While plain access to a service is on, AWS can read and alter what such a session carries to it, and whoever your AWS account lets start a session to this machine reaches its target. It is off until you turn it on here, and off again for a service that is removed. Nothing else turns it on.

A session that the deployment's own session document starts leads to the one service with plain access. Where several have it, a session names one by its target: `portNumber`, and `host` where that is not this machine, as in AWS's documents AWS-StartPortForwardingSession and AWS-StartPortForwardingSessionToRemoteHost.

```text
Usage: zae-tunnel service set [OPTIONS] <TUNNEL> <NAME> [TARGET]
```

Arguments:

- `<TUNNEL>`: The tunnel, as [BROKER/]TUNNEL
- `<NAME>`: The service's name: up to 63 lower case letters and digits, with single hyphens between them
- `[TARGET]`: Where it leads: a port of this machine, or a host and a port, as in 8080, localhost:3000, 192.168.1.10:22 or [::1]:8080

Options:

- `--plain-access <on|off>`: Turn plain access to it on or off, which skips the encryption and the grant [possible values: on, off]

#### `zae-tunnel service remove`

Remove a service from a tunnel: at once on the machine it is registered on, or through its broker from elsewhere

From elsewhere, the tunnel's device decides: it removes only a service that was added from elsewhere. What was set on the device is removed there alone.

```text
Usage: zae-tunnel service remove <TUNNEL> <NAME>
```

Arguments:

- `<TUNNEL>`: The tunnel, as [BROKER/]TUNNEL
- `<NAME>`: The service's name: up to 63 lower case letters and digits, with single hyphens between them

#### `zae-tunnel service allow`

Let the owner of a tunnel of this machine add a service to a target from elsewhere

The owner, signed in on another machine, may then add a service of this target to the tunnel through its broker. Nothing else can be added from elsewhere: there is no target to add to until one is allowed here.

```text
Usage: zae-tunnel service allow <TUNNEL> <TARGET>
```

Arguments:

- `<TUNNEL>`: The tunnel, as [BROKER/]TUNNEL
- `<TARGET>`: Where it leads: a port of this machine, or a host and a port, as in 8080, localhost:3000, 192.168.1.10:22 or [::1]:8080

#### `zae-tunnel service disallow`

Let the owner of a tunnel of this machine add no service to a target from elsewhere

The services that were added from elsewhere and lead to it are removed, and the agent stops serving them at its next look. One that was set on this machine stays.

```text
Usage: zae-tunnel service disallow <TUNNEL> <TARGET>
```

Arguments:

- `<TUNNEL>`: The tunnel, as [BROKER/]TUNNEL
- `<TARGET>`: Where it leads: a port of this machine, or a host and a port, as in 8080, localhost:3000, 192.168.1.10:22 or [::1]:8080

### `zae-tunnel auth`

Sign in to brokers and out of them, choose the default, and give a program a token

```text
Usage: zae-tunnel auth <COMMAND>
```

#### `zae-tunnel auth login`

Sign in to a broker through your browser

The first broker you sign in to on this machine becomes the default broker, and so does one you sign in to while there is no default.

```text
Usage: zae-tunnel auth login [BROKER]
```

Arguments:

- `[BROKER]`: The broker's host, as in tunnel.example.com, or its URL. Without it: the default broker, again

#### `zae-tunnel auth logout`

Sign out of a broker on this machine, and revoke the sign-in

It revokes the sign-in where the issuer has an endpoint for that. Where the broker lists addresses for a sign-out to come back to, it also opens the issuer's sign-out page in your browser, so that the next sign-in there asks for your password again. What it leaves as it is, it says once. Sign-ins on other machines and in other browsers hold.

```text
Usage: zae-tunnel auth logout [OPTIONS] [BROKER]
```

Arguments:

- `[BROKER]`: The broker's host or URL. Without it: the default broker

Options:

- `--all`: Sign out of every broker

#### `zae-tunnel auth whoami`

List the brokers of this machine, who is signed in to each, and the default

It renews each sign-in, to say whether it still works, and asks nothing.

```text
Usage: zae-tunnel auth whoami [OPTIONS]
```

Options:

- `--json`: Print them as one JSON document

#### `zae-tunnel auth switch`

Make a broker that you are signed in to the default

```text
Usage: zae-tunnel auth switch <BROKER>
```

Arguments:

- `<BROKER>`: The broker's host or URL

#### `zae-tunnel auth token`

Print an access token to a broker, for a program to send it

It renews the sign-in at each call, and prints the token and a newline and nothing else, or with --json one JSON document that also says the seconds the token has left. A program holds the token in memory, and asks again before it expires.

```text
Usage: zae-tunnel auth token [OPTIONS] [BROKER]
```

Arguments:

- `[BROKER]`: The broker's host or URL. Without it: the default broker

Options:

- `--json`: Print one JSON document: the token as access_token, and the seconds it has left as expires_in

### `zae-tunnel agent`

The agent of this machine, which runs its tunnels and saved listeners

```text
Usage: zae-tunnel agent <COMMAND>
```

#### `zae-tunnel agent run`

Run the tunnels that are registered on this machine, and its saved listeners, until stopped

With nothing to serve, it waits, and runs each tunnel that is registered meanwhile, and opens each listener that is saved. A saved listener's session starts at its first connection and ends after 30 minutes with no stream. One whose sign-in no longer holds waits, closed, for `zae-tunnel auth login`.

```text
Usage: zae-tunnel agent run
```

#### `zae-tunnel agent install`

Start the agent now, and whenever you log in

It starts this program from where it is now. After you move it, or put another release in its place, uninstall and install again.

```text
Usage: zae-tunnel agent install
```

#### `zae-tunnel agent uninstall`

Stop the agent that `install` started, and remove all that it set

```text
Usage: zae-tunnel agent uninstall
```

#### `zae-tunnel agent status`

Say whether the agent runs, whether it is installed, and what it serves

```text
Usage: zae-tunnel agent status
```

#### `zae-tunnel agent set`

Set what the agent of this machine sends

The agent that runs takes it up within seconds, in its open sessions too.

```text
Usage: zae-tunnel agent set --rate-cap <BYTES|off>
```

Options:

- `--rate-cap <BYTES|off>`: The most bytes a second that the agent sends in each session, over all of the session's connections together, or off for no limit

## Options

- `-h, --help`: Print help
- `-V, --version`: Print version

## Names

A tunnel is named [BROKER/]TUNNEL, as in tunnel.example.com/desk. A broker is named by its host, as in tunnel.example.com, or by its URL. The first broker you sign in to on a machine is the default broker, until `auth switch` chooses another, and `auth login` and `auth logout` with no broker named are for it.

A bare name, as desk, is the default broker's. On a machine that nobody is signed in on, it is the one tunnel of that name registered there. Where that is not one tunnel, the error gives the full names to choose from.

Where two tunnels of one full name are registered on a machine, as two people's, or one deleted elsewhere beside a new one of its name, each is named with the start of its id after it, as in tunnel.example.com/desk@3f2a91c0: the fewest characters that tell the two apart, and at least 8. `list` and the error for the name alone give each in that form.

## Environment

- `ZAE_TUNNEL_CONFIG_DIR`: The folder that sign-ins and tunnels are kept in, in place of the user's own configuration folder
- `ZAE_TUNNEL_BROWSER`: The program run with the address to open, in place of the default browser
