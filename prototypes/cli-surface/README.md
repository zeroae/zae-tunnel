# PROTOTYPE: three shapes of the `zae-tunnel` command line

Throwaway code that answers one question: what should a person type? It never reaches
`main`. Each shape is a `clap` stub that parses, prints its help, and prints what a command
would do against a fake configuration: two brokers, `work` (the default) and `home`, and a
box with three tunnels, two of them named `desk`. Nothing is kept between two runs.

    ./try a --help              # one command of shape a, b, c or d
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
layer higher: `list`, `create`, `delete`, `connect desk web db:5432`, beside `auth login|logout|whoami|list|switch` (which
holds what `broker` did) and `box …`.
