# A service is published at its device, and narrowed from anywhere

Status: Proposed

Nothing on a device is public unless a person at it allowed it. The owner decided on 2026-12-15 how they allow it: they **publish** a **service**, to its tunnel's **owner** or to all, and the owner may take that back from another machine but never give more ([How does a person at the device make a service public, and open it to anyone?](https://github.com/zeroae/zae-tunnel/issues/462)).

## Decision

1. **One setting says who a service is published to:** `--publish off|self|all`, on `service add` and `service set`.
   - `off`: it is private and has no visitors. This is what a service is until somebody says otherwise.
   - `self`: the tunnel's owner gets in, once signed in. "Self" is the owner, whoever types the command at the device.
   - `all`: anyone gets in, with no sign-in.
2. **The value names an audience,** so that others can join these three, such as a team as `@name`. None is built now. An agent or a broker that does not know a value takes it as `off`.
3. **The device alone widens it.** From another machine the owner may go from `all` to `self`, and from either to `off`. Anything wider is refused there, `service add` with `self` or `all` too, with the command to run at the device. The device refuses it as well, whoever hands it on.
4. **Narrowed from elsewhere, it holds at the broker at once.** The broker starts nothing more for a visitor who may no longer get in, and the device changes its own list when it next asks.
5. **Narrowed, it ends the visits that it no longer lets in,** WebSockets among them: the agent closes them, as it ends plain sessions when plain access is turned off.
6. **A published service's target changes at the device alone,** as that of a service with plain access does. From elsewhere the owner turns it off first. At the device the setting stays, and the command says that the service is published.
7. **`all` is warned of, and nothing is asked.** The device prints that no sign-in stands in front, that the app's own login is all there is, and the command that turns it off.
8. **The command at the device gives the address.** Where an agent runs, it waits about 10 seconds at most for the broker's answer, and prints the `https://` address, or why there is none. Where none runs, or no answer comes, the setting is kept, and `show` gives the address later.
9. **A removed service is published no more,** and one added again under its name starts at `off`. An agent that cannot read the device's list publishes nothing until it can.

## Considered options

- **Two settings, public and open to anyone.** Rejected: "open, and not public" would have to be refused or explained.
- **A command of its own, `publish` and `unpublish`.** Rejected: a service's settings would be in two places.
- **`--public off|owner|anyone`.** Turned down by the owner for `--publish` with an audience, which leaves room for a team.
- **Nothing from elsewhere, as with plain access.** Rejected: an owner who finds out away from home that something is exposed could only remove the tunnel, which ends its public names for good.
- **A new target from elsewhere, taken.** Rejected: another app would be on the internet with nobody at the device agreeing to it.
- **Visits that are open run to their end.** Rejected: a WebSocket stays open for hours, and a stranger at a terminal with it.
- **A typed yes for `all`, or an end to it after a day.** Rejected: no other command here asks, and a page or a webhook would stop by surprise. The word `all` is the deliberate step.

## Consequences

- Whoever signs in as the owner elsewhere can take a service off the internet, and can put none on it.
- A visit that is open when the owner narrows from elsewhere lasts until the device hears of it: up to about 20 seconds, which is how often an agent asks its broker.
- The device reports who each service is published to, so the broker knows it, where it never learns of plain access from a report.
- Plain access is a setting apart. A service can have both, and `service add` still takes no plain access.
- zae-tunnel cannot tell whether an app has a login of its own. An app without one that is published to `all` is anyone's, and the warning is all that says so.
