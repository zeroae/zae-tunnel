# zae-tunnel

zae-tunnel's client for Python, under `asyncio`: it reaches a local port on a device through a tunnel in your own AWS account. It is the Rust client, and does what that does: one session for each tunnel, paid for once, kept through a network that drops for a while, and a fresh one after a session that was lost.

```python
import asyncio, zae_tunnel

BROKER = "https://tunnel.example.com"

async def main():
    sign_in = zae_tunnel.SignIn(BROKER)  # as `zae-tunnel auth login` left it
    async with zae_tunnel.Client(BROKER, sign_in.access_token) as client:
        reader, writer = await client.connect("home", "echo")
        writer.write(b"hello")
        print(await reader.readexactly(5))

asyncio.run(main())
```

A `Client` takes the broker's URL and a function that returns a current access token. It **connects** to a service of a tunnel, which gives `asyncio`'s own `StreamReader` and `StreamWriter` to the app on the device, and it **listens** on a port of this machine that leads to a service, for software that knows nothing of any tunnel. It lists its person's tunnels and their services. The docstrings of `zae_tunnel` say the rest.

The package is built for this machine with `scripts/build-python.sh <folder>`, into a folder that goes on Python's path; `examples/python/` is a program that uses it.

## Errors

Each error is an exception of `zae_tunnel.errors`, whose class is the Rust client's name for it, as `SessionLost`, and whose `name` is the name it has in words in every client, as `"session lost"`. Each holds its `reason`, in words for a person, and none holds a token.

Two of the broker's refusals to start a session are for a limit, and an app tells them apart. Neither started a session, so neither is paid for.

- **`CapReached`** (`"cap reached"`): the person, or the deployment, has had as much as the deployment's owner allows: as many live sessions as a person may have at once, or as many starts as a person or the whole deployment may make in a day. The reason says which. `retry_after` is how many seconds to wait before asking again, as the broker said it; until then, asking gets the same answer, unless the cap is on live sessions and one of the person's sessions ended meanwhile. An app waits that long, or tells its person, who can end a session elsewhere when the cap is on live sessions. It is a limit that the deployment's owner set and can raise.
- **`Busy`** (`"busy"`): AWS starts no more sessions in the account for now: its published quota allows only a few to start each second in an account and region, whoever asks. It is not the deployment's cap, and it passes in seconds. An app asks again: the client waits before its next start to the tunnel, a second at first and longer each time up to a minute, so asking again at once does not loop.

`BrokerUnreachable` (`"broker unreachable"`) is neither: the broker could not be asked, or answered something else.

```python
try:
    reader, writer = await client.connect("home", "echo")
except zae_tunnel.CapReached as error:
    print(f"{error.reason}: try again in {error.retry_after:.0f} s")
except zae_tunnel.Busy:
    reader, writer = await client.connect("home", "echo")  # the client waits first
```
