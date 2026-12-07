---

status: accepted
date: 2026-12-05
supersedes: none
---

# The command line names a tunnel by its broker's host, acts where the tunnel is registered, and one agent serves both ends

The wayfinder map of epic E1 settled the protocol, the broker, the agent and the libraries, and never designed what a person types. The command line on `main` at `d5870c6` took the broker's URL as an argument of seven commands, kept no default, had twelve commands in one list for two audiences, three ways to remove, and a `connect` that opened one mapping a process. The owner wanted to be signed in to several deployments at once, as `gh` is to several hosts and the AWS CLI to several accounts.

The owner decided what follows on 2026-12-05, after trying seven shapes as stubs. The stubs are on the branch `prototype/cli-surface`, under `prototypes/cli-surface/`, as commit `44f328ea979f` left them; shape G is the one chosen. This ADR uses the glossary's words as it leaves them: a **service** is what was a mapping.

## Decision

1. **A bare verb acts on a tunnel, and anything else names what it acts on.** The program is named for the tunnel, so its commands are at the top, and the rest are in three groups. There are no other spellings: the commands of `d5870c6` are gone with no aliases, since nothing was released.

   ```
   zae-tunnel list [BROKER] | show | create [NAME] [--here] | delete
   zae-tunnel connect [BROKER/]TUNNEL [SERVICE[:PORT]]... [--save]
   zae-tunnel disconnect [BROKER/]TUNNEL [SERVICE]...
   zae-tunnel service add | set | remove | allow | disallow
   zae-tunnel auth    login [BROKER] | logout [BROKER] | whoami | switch <BROKER>
   zae-tunnel agent   run | install | uninstall | status | set
   ```

2. **A tunnel is named `[BROKER/]TUNNEL`, and a broker is its host.** `tunnel.example.com/desk` is a tunnel's full name, as `gh` names a repository `[HOST/]OWNER/REPO`. A broker has no name on a machine but a host of its own. No flag and no environment variable chooses a broker: the name carries it. A broker may have several addresses (ADR 0005). It is named by the host that a person signed in through, or that a device registered through, and it tells its other addresses to a client that signs in and to a device that registers, and again whenever a device's agent talks to it, so that a tunnel is known for the same one under any of them, on a device with no sign-in too. The URL that ADR 0005 has a client send as `resource` is `https://` and the host as the person gave it.

   _2026-12-07, the owner (#178):_ two tunnels of one full name registered on one device, as two owners' at one broker or one whose record outlived it beside a new one of its name, are each named `BROKER/TUNNEL@ID`: its full name, `@`, and the shortest start of its id that tells it from the other, of at least 8 characters, as in `tunnel.example.com/desk@3f2a91c0`. The error for the name alone gives each in that form. `@` is in no tunnel's name, so the form is no other tunnel's, and the full name stays the usual form.

3. **A bare name is the default broker's.** The first sign-in on a machine makes its broker the default, and `auth switch` changes it. On a machine that nobody is signed in on, a bare name is the one tunnel of that name registered there. This is the one rule, for every command. A bare name that the default broker does not have fails, and the error gives the full name of a tunnel of that name registered on the machine. Signing out of the default broker leaves no default while a person is signed in to others: a bare name then fails, and so does `auth login` or `auth logout` with no broker named, and the error names the brokers left. `list` with no broker named needs no default: it lists the tunnels of every broker that the person is signed in to, and those registered on the machine. A bare name's error also gives, as before, the full name of a tunnel of that name registered on the machine. `auth switch` chooses one of them, and a sign-in to a broker while there is no default makes that broker the default.

4. **A command acts where the tunnel is registered.** `delete`, `service add`, `service set` and `service remove` change a tunnel at once, with no sign-in, on the device it is registered on, and ask its broker, as the person signed in, anywhere else. Each says which it did. A command that removes says the full name of what it removes. `delete` on the device does what `unregister` did: with the device's own key it tells the tunnel's broker, which ends the tunnel's sessions and frees its name, and then it removes the tunnel's keys; where AWS no longer knows the tunnel's node, the broker cannot be told and only the keys are removed.

5. **`create` makes and registers; `delete` removes from either end.** `create NAME` makes a tunnel and prints its registration code. `create NAME --here` makes it and registers it on this machine, with no code to carry. `create` with no name asks for a code and registers its tunnel, signed in or not. A device still chooses no broker and needs no sign-in: the code names both.

6. **A service is added, set and removed; the device says what may be added from elsewhere.** `service add` is for a new service and `service set` for a change. Plain access is `--plain-access on|off`, on the tunnel's device alone. `service allow` and `service disallow`, on the device alone, keep the list of targets that the owner may add from elsewhere (ADR 0002, decision 10). The owner may change or remove from elsewhere a service that was added from elsewhere, and no other; a change from elsewhere gives it another target of that list, and never changes plain access. This changes ADR 0002's decision 10: where it says "The owner may add a mapping remotely, through the broker, only for targets the box has opted in to locally", read that the owner may also change or remove remotely a service that was added so, within the same list. The rest of that decision stands: what was set on the device is the device's alone to change or remove.

7. **`connect` opens listeners, and a machine can save them.** `connect TUNNEL` opens a listener for each service named, or for every service, in one session (ADR 0004), until stopped. With `--save` it saves them and returns: each service is then named with a port of its own, as `SERVICE:PORT`, and `connect TUNNEL --save` with no service named is refused. `disconnect` forgets the saved listeners of the services named, or all of the tunnel's. A saved listener's session ends when it has carried nothing for a while, by default.

8. **One agent of a machine serves both ends.** `agent run` runs the tunnels registered on the machine and its saved listeners, and `agent install` does that at every start of the user's session. `agent status` says whether it runs, what it is set to and what it serves. `agent set --rate-cap` sets what the agent sends, in place of a file edited by hand; `connect --rate-cap` stays for what a client sends, and is saved with a saved listener.

9. **Sign-in is spelled as other tools spell it.** The commands are `auth login` and `auth logout`. `auth whoami` lists every broker of the machine and who is signed in to each.

## Considered options

- **A profile, as the AWS CLI has, or a context, as `kubectl` has.** Rejected: an entry here would hold a broker and a person's sign-in to it and nothing else, so either is a noun with nothing of its own.
- **A broker named on this machine, with `--broker` and `ZAE_TUNNEL_BROKER`, as `git` names a remote.** Chosen first, and replaced by the full name. A short name exists only where someone signed in, so a device, which has no sign-in, would show another name for the same tunnel. The flag and the variable were each a second default that the command did not show.
- **Every command at the top, in groups in the help alone** (shape D). Rejected for sixteen commands in one list, and for `install` and `switch` that say nothing of what they act on.
- **Every command in a group** (shape E). Rejected: `zae-tunnel tunnel list` says the tunnel twice.
- **`box register`, `box unregister` and `box mapping …`, apart from the owner's commands.** Rejected: the person had to know which of two commands of one meaning to type. One command that says where it acted is less to know.
- **`connect` with no agent, and a unit of the person's own for what should last.** Rejected: such a unit cannot say that a sign-in ran out, nor end a session that carries nothing.
- **Two agents, one for a device and one for a client.** Rejected: a machine that is both would install, explain and check two.

How `gh`, the AWS CLI, `kubectl`, `git`, `tailscale`, `cloudflared` and `ngrok` do this was read from their own documentation on 2026-12-05: `gh` keeps hosts under `auth` and has no host flag for most commands (<https://cli.github.com/manual/gh_help_environment>, <https://cli.github.com/manual/gh_auth_switch>); the AWS CLI's precedence is flag, variable, file (<https://docs.aws.amazon.com/cli/latest/userguide/cli-chap-configure.html>); `kubectl` keeps a current context (<https://kubernetes.io/docs/concepts/configuration/organize-cluster-access-kubeconfig/>); `git` takes a remote's name or its URL (<https://git-scm.com/docs/git-fetch>); `tailscale` has `login`, `logout` and `switch` (<https://tailscale.com/kb/1225/fast-user-switching>); neither `cloudflared` nor `ngrok` documents more than one account at once.

## Consequences

- The glossary says **service** from this ADR on. The specs, the earlier ADRs, the tunnel layer's names and the code say "mapping" until the session that also reconsiders "box" changes them all at once. Until then "service" has a second meaning in the code, the installed agent: the command `zae-tunnel service install`, the module `crates/zae-tunnel/src/service/` and `zae_tunnel_agent::Service`. They become the agent's (`agent install`) in the same change.
- **Agent** is no longer a device's alone: a machine that only connects runs one too. **Device** is a machine that tunnels are registered on.
- A deployment with no custom domain is named by a long host of AWS's. Its tunnels are typed in full wherever it is not the default broker. The construct's custom domain names are the remedy.
- On a machine that someone is signed in on, a tunnel registered there that is not the default broker's needs its full name.
- A saved listener stops when its person's sign-in runs out, and the agent says "sign-in needed" for it. A device's tunnels do not stop so, since a device holds a key of its own. How long a sign-in lasts is a setting of a deployment.
- Spec #51 changes with this: decision 48 (`connect` opens several listeners, and saves them), decision 53 (a saved listener's session ends when idle, by default), decision 58 (the command line changes and removes remotely, too) and decision 59 (the agent's rate cap is still in the device's configuration, and `agent set --rate-cap` writes it; a client's is saved with a saved listener). A second spec in epic E1 carries this ADR; saved listeners with the agent's second end, the remote commands of a service, and `create --here` are tickets of their own, and the README (#93) waits only on the tickets that change what a person types today.
- The broker gains one thing: it tells its addresses to a client that signs in, and to a device that registers and whenever its agent talks to it after, so that a tunnel registered through one is known under another, an address added later too.
- The groups in the top help are written by hand, since `clap` has no headings for commands. A test keeps them the same as the commands.
- Nothing chooses a broker for one shell alone. `ZAE_TUNNEL_CONFIG_DIR` gives a shell sign-ins and a default of its own.
