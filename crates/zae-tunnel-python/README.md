# zae-tunnel

zae-tunnel's client for Python, under `asyncio`: it reaches a local port on a device through a tunnel in your own AWS account. It is the Rust client, and does what that does: one session for each tunnel, paid for once, kept through a network that drops for a while, and a fresh one after a session that was lost. It **connects** to a service of a tunnel, which gives `asyncio`'s own `StreamReader` and `StreamWriter`, and it **listens** on a port of this machine that leads to a service.

## Install

A release publishes the package to PyPI. Install it with Python 3.10 or later:

```sh
pip install zae-tunnel
```

PyPI has a wheel for Linux on x86-64 and arm64, macOS on arm64 and Windows on x86-64. Elsewhere `pip` builds the package from its source distribution, which needs a Rust toolchain ([Reference: tested platforms](https://zeroae.github.io/zae-tunnel/reference/support/)). A pre-release, such as `1.1.0rc1`, is one that a plain install never takes. Install one with `--pre`, or by its version:

```sh
pip install --pre zae-tunnel
```

[Write a client](https://zeroae.github.io/zae-tunnel/client/#install) says how to build the package from a checkout for a change that no release has yet.

## An example

A `Client` takes the broker's URL and a function that gives a current access token, and is used under `async with`, which closes it, and its session, at the end. This, from the example `examples/python/example.py`, uses the sign-in that `zae-tunnel auth login` keeps:

```python title="examples/python/example.py"
async def main(broker: str, tunnel: str, service: str) -> int:
    sign_in = zae_tunnel.SignIn(broker)
    try:
        async with zae_tunnel.Client(broker, sign_in.access_token) as client:
            for line in await run(client, tunnel, service):
                print(line, flush=True)
    except (zae_tunnel.Error, RuntimeError) as error:
        print(error, file=sys.stderr)
        return 1
    return 0
```

and `run` connects to the service, and has bytes echoed through the stream:

```python title="examples/python/example.py"
reader, writer = await client.connect(tunnel, service)
if not await echoed(reader, writer):
    raise RuntimeError("what came back through the stream is not what was sent")
```

The writer says how the stream's session is encrypted: `writer.get_extra_info("encryption")` is a `zae_tunnel.Encryption`, whose `protocol` is the encryption protocol's name and whose `hybrid` says whether it has a hybrid key exchange. A client has no setting that requires one, so a program that needs it reads it before it writes anything.

## Read on

- [Write a client](https://zeroae.github.io/zae-tunnel/client/): signing in, connecting and listening, in Python beside the other clients.
- [Reference: errors](https://zeroae.github.io/zae-tunnel/reference/errors/): each error by its name, an exception of `zae_tunnel.errors`, what it means and what an app does about it, `CapReached` and `Busy` among them.
- [Your first tunnel](https://zeroae.github.io/zae-tunnel/try/): a deployment and a tunnel to reach, from nothing.

The docstrings of `zae_tunnel` say the rest.
