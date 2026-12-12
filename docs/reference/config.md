# Reference: configuration

Where `zae-tunnel` keeps things on a machine, and the environment variables that change where. [Use the command line](../command-line.md) says what each command does with them, and [Reference: commands](cli.md) has every command.

## The configuration folder

Everything that `zae-tunnel` keeps is in one folder of the user's own, in files that only that user can read, apart from what `agent install` sets ([What the agent installs](#what-the-agent-installs)):

| System  | The configuration folder                                                          |
| ------- | --------------------------------------------------------------------------------- |
| Linux   | `~/.config/zae-tunnel`, or `zae-tunnel` under `XDG_CONFIG_HOME` where that is set |
| macOS   | `~/Library/Application Support/zae-tunnel`                                        |
| Windows | `zae-tunnel` in the local profile folder, `%LOCALAPPDATA%\zae-tunnel`             |

[`ZAE_TUNNEL_CONFIG_DIR`](#zae_tunnel_config_dir) names another folder in its place. Each person on a machine has a folder of their own, so a tunnel that one person registers is served by that person's agent alone.

`zae-tunnel` makes the folder, and each folder in it, its user's alone, wherever the folder is. On Linux and macOS it has mode `0700`. On Windows it has permissions of its own, all access for its user, the system and the administrators, and none of what the folder it is in gives. What is made or written in it takes those; a file that was given permissions of its own by hand keeps them until `zae-tunnel` writes it again. A folder that another user owns is refused, since its owner may always let others read it. A machine's administrators can read it on Windows, as root can on Linux and macOS.

Nothing in it reads, asks for or stores the AWS credentials of a person: a person holds a sign-in to a broker, and a device holds the keys of its tunnels.

| What                             | What it holds                                                                                                                                                                                                                           | Who writes it                                    |
| -------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------ |
| `brokers.json`                   | The brokers that somebody signed in to on this machine, and which is the default broker                                                                                                                                                 | `auth login`, `auth logout`, `auth switch`       |
| `sign-in/`                       | A file for each broker signed in to, with the sign-in's refresh token. They are zae-tunnel's own, and not for a program to read: a program asks `zae-tunnel auth token` ([Use the command line](../command-line.md#sign-in-to-brokers)) | `auth login`, `auth logout`                      |
| `tunnels/`                       | A folder for each tunnel registered on this machine, named by the tunnel's id                                                                                                                                                           | `create`, `delete`, the agent                    |
| `tunnels/<id>/registration.json` | The tunnel's registration: its full name, its broker, the key that proves to AWS that this machine is the tunnel's, and the private half of its encryption key                                                                          | `create`; the agent, as AWS asks for another key |
| `tunnels/<id>/addresses.json`    | The addresses of the tunnel's broker, which it tells the device                                                                                                                                                                         | `create`, the agent                              |
| `tunnels/<id>/services.json`     | The tunnel's services and their targets, which have plain access, and the targets that its owner may add a service to from elsewhere                                                                                                    | The `service` commands on the device, the agent  |
| `tunnels/<id>/encryption.json`   | What the tunnel requires of its sessions' encryption, as `{"encryption": "hybrid"}`; with none, `any`                                                                                                                                   | `set --encryption`                               |
| `tunnels/<id>/services.lock`     | Held by whoever reads or writes `services.json` or `encryption.json` meanwhile                                                                                                                                                          |                                                  |
| `listeners.json`                 | The saved listeners of this machine: each one's tunnel, service, address and port, and its rate cap                                                                                                                                     | `connect --save`, `disconnect`                   |
| `listeners.lock`                 | Held by whoever reads or writes `listeners.json` meanwhile                                                                                                                                                                              |                                                  |
| `agent.json`                     | What the agent sends: its rate cap, as `{"rate_cap": 1000000}`                                                                                                                                                                          | `agent set --rate-cap`                           |
| `agent.lock`                     | Held by the agent while it runs, so that one agent alone runs with the folder                                                                                                                                                           | `agent run`                                      |
| `agent-status.json`              | What the agent that runs serves, as it found it at its last look, which `agent status` reads                                                                                                                                            | `agent run`                                      |

`registration.json` is a secret: whoever has a copy of it can serve the tunnel. A copied key is not detected, though a copy may stop working once the agent changes the key at AWS's asking, and a device that AWS starts refusing with `InvalidSignatureException` may be one whose key a copy changed first ([A copied key](../architecture.md#a-copied-key)). The remedy is to register the tunnel again: `zae-tunnel delete` on the device, then `zae-tunnel create` there with a new code.

A list that cannot be read, or an `encryption.json` that cannot, as after an edit by hand, is not written over: the command that would change it says so and changes nothing, and the agent says so and serves the last one it could read.

## What the agent installs

`zae-tunnel agent install` starts the agent whenever its person logs in, by the system's own mechanism for one person, and says what it set and where the agent's log is. `zae-tunnel agent uninstall` removes all of it.

| System  | What it sets                                                                                                 |
| ------- | ------------------------------------------------------------------------------------------------------------ |
| Linux   | A unit of the person's systemd manager, `zae-tunnel-agent.service`, and lingering where the system allows it |
| macOS   | A LaunchAgent of the person's, `com.zeroae.zae-tunnel-agent`                                                 |
| Windows | A value of the person's Run key, `zae-tunnel`                                                                |

Where the agent's log is, and what else is kept beside it:

| System  | The agent's log, and what is kept beside it                                                                                                                                                                                                                         |
| ------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Linux   | The user's journal: `journalctl --user --unit zae-tunnel-agent.service`                                                                                                                                                                                             |
| macOS   | `~/Library/Logs/zae-tunnel/agent.log`                                                                                                                                                                                                                               |
| Windows | `%LOCALAPPDATA%\zae-tunnel\agent\agent.log`, beside `folder`, which names the configuration folder the agent runs with, and `running`, which the agent holds while it runs. This folder is the same whatever `ZAE_TUNNEL_CONFIG_DIR` says: a person has one Run key |

What is installed starts the program from where it was when `install` ran, with the configuration folder that was in use then, `ZAE_TUNNEL_CONFIG_DIR` included.

## Environment variables

These are the environment variables of the program's top help (`zae-tunnel --help`).

### `ZAE_TUNNEL_CONFIG_DIR`

The folder that sign-ins and tunnels are kept in, in place of the user's own configuration folder. An empty value is as none. Two folders on one machine are two machines to `zae-tunnel`: each has its own sign-ins, tunnels, saved listeners and agent, as in `ZAE_TUNNEL_CONFIG_DIR=/srv/desk zae-tunnel agent run`. The folder is made its user's alone, on Windows too, as [the configuration folder](#the-configuration-folder) says.

### `ZAE_TUNNEL_BROWSER`

The program run with the address to open, in place of the default browser, as `auth login` and `auth logout` open one. It is given the address as its one argument. On a machine where no browser opens, `auth login` prints the address too, to be opened by hand.
