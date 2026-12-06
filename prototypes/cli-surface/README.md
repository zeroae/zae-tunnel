# PROTOTYPE: three shapes of the `zae-tunnel` command line

Throwaway code that answers one question: what should a person type? It never reaches
`main`. Each shape is a `clap` stub that parses, prints its help, and prints what a command
would do against a fake configuration: two brokers, `work` (the default) and `home`, and a
box with three tunnels, two of them named `desk`. Nothing is kept between two runs.

    ./try a --help              # one command of shape a to g
    ./try c connect web.desk db.desk:5432
    ZAE_TUNNEL_BROKER=home ./try b tunnel list
    ./session b                 # a sample session of a shape

| | A, flat | B, nouns | C, hybrid |
|---|---|---|---|
| Sign in | `login`, `logout`, `status` | `auth login\|logout\|status` | `login`, `logout`, `whoami` |
| Default broker | `use home` | `broker use home` | `broker use home` |
| Tunnels | `list`, `new`, `delete` | `tunnel list\|create\|delete` | `tunnel list\|new\|delete` |
| Connect | `connect desk/web 5432:desk/db` | `tunnel connect desk web db:5432` | `connect web.desk db.desk:5432` |
| On the box | `register`, `run`, `unregister`, `map …`, `service …` | `box register\|run\|list\|unregister`, `box mapping …`, `box service …` | `box register\|run\|unregister`, `box mapping …`, `box service …` |

The same in all three: `--broker <name|URL>`, `ZAE_TUNNEL_BROKER`, a stored default,
`--json`, `--plain-access on|off` as a flag, and `TUNNEL@BROKER` on a box where two tunnels
share a name.

Shape D (after the owner tried the three, 2026-12-05) is B with the tunnel's commands a
layer higher (`list`, `create`, `delete`, `connect`), `broker` folded into `auth`
(`login|logout|whoami|switch`), and a tunnel named `[BROKER/]TUNNEL` everywhere, as
`gh` names a repository `[HOST/]OWNER/REPO`. A broker is its host, or the name given at
login. It has no `--broker`: the name carries the broker, and a bare name is the default
broker's. On a box, which has no default, a bare name works where it is the only one.

`box` is one level in D: `box register|unregister|list|run`, `box map|unmap|allow`,
`box install|uninstall`. `map` at the top adds a mapping from elsewhere, through the broker
(ADR 0002, decision 10), and `box allow` keeps the list of targets that may be so mapped.

D also keeps connections: `connect desk db:5432 --keep` saves one, `disconnect` forgets it,
and `run`, `install` and `uninstall` are at the top, for one agent of the machine that runs
both its kept connections and its box's tunnels.

Later still, D has one `map` and one `unmap`, at the top: at once on the box the tunnel is
registered on, through the broker from anywhere else. `box` keeps `register`, `unregister`,
`list` and `allow`.

And `delete` took `box unregister` in, by the same rule as `map`; `create --here` makes a
tunnel and registers it on this machine at once. `box` keeps `register`, `list` and `allow`.

And `create` took `box register` in: not signed in (try `FAKE_SIGNED_OUT=1 ./try d create`),
or with `--code`, it asks for a registration code. `box` keeps `list` and `allow`.

Last, `box` is gone from D: `list` marks the tunnels registered here and shows their
mappings, and `allow` is beside `map`. Only `auth` is a group.

And `auth` is gone too: `login`, `logout`, `whoami` and `switch` are at the top. D is flat,
with four groups in its help.

After a pass over all of D (2026-12-05): a bare name follows one rule (the default broker's,
or, with nobody signed in, the one of that name registered here); `create` decides by its
arguments (a name makes a tunnel, no name asks for a code); `list` is one short table and
`show TUNNEL` says the rest; `connect --save` saves listeners and returns; `disallow` undoes
`allow`.

The owner said yes to all of it on 2026-12-05, and to a broker having no name but its host:
D as it stands is what was decided.

Shape E is D under four command groups, to compare: `tunnel`, `mapping`, `auth`, `agent`.
Each command does what it does in D; `map` and `unmap` are `mapping add` and `mapping remove`.

D and E have no `ZAE_TUNNEL_BROKER`: a full name says the broker, and `switch` the default.

D and E say "service" where the glossary says "mapping", to try the word: `expose` and
`unexpose` in D, the `service` group in E. Shapes A to C still say "mapping".

Shape F is D with `run`, `install` and `uninstall` under `agent`, and nothing else grouped.

Shape G has the tunnel's own commands at the top (`list`, `show`, `create`, `delete`,
`connect`, `disconnect`) and the rest under `service`, `auth` and `agent`.

**G is what the owner chose, on 2026-12-05.** It also has `service set` (a change; `service add`
is for a new one), `agent status` and `agent set --rate-cap`. The record is ADR 0006.

## Shape G after the review of ADR 0006

`./session g` also shows what the review of ADR 0006 decided: a change or removal from elsewhere
only of a service that was added from elsewhere (`service set laptop api …` against `… ssh …`),
`connect TUNNEL --save` refused with no port, and the state with no default broker
(`FAKE_NO_DEFAULT=1 ./try g auth whoami`): a bare name and a command with no broker fail and name
the brokers left, until `auth switch` or the next sign-in. Shape G's hints spell commands its own
way (`service add`, `auth login`, `agent run`). Not shown: a broker of several addresses.
