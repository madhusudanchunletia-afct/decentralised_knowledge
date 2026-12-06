# Decentralised knowledge network

An exploration of community-governed knowledge for open chat networks.

- [The concept note](decentralised_knowledge_network_initial_idea.md): the idea.
- [Research notes](docs/research.md): what exists, what the constraints are,
  and the decisions behind the code here.

## What is built

`oc` is a first slice of the note's Phases 1 and 3: an IRC bot, the Librarian,
that gives a channel searchable history under rules its community controls.
It uses no AI. Every answer is a list of original messages.

- Nothing is stored unless a channel is switched on in the configuration.
- The bot announces itself to the channel and tells each newcomer once.
- Any member can say `optout`, `optin`, `forget` or `privacy` to the bot.
- A message starting with `[off]` is never stored. Private messages never are.
- Messages redacted on the network are deleted. Retention limits are enforced.
- History lives in one SQLite file and can be exported as JSON Lines.

In a channel it looks like this:

```text
<bob>       librarian: search measure analysis
<librarian> bob: Best matches in #books for "measure analysis":
<librarian>   [2026-12-06 20:46] * alice recommends Axler's Measure, Integration & Real Analysis (open access)
```

## Running it

Index a channel only with the agreement of its operators. Some networks
require this; see the research notes.

```bash
cp oc.example.toml oc.toml
```

```bash
cargo run --release -- run
```

Other commands, all reading the same `oc.toml`:

| Command | Purpose |
|---|---|
| `oc search <words> [--channel '#x'] [--context 2]` | Search stored history |
| `oc stats` | Show what is stored |
| `oc export [--channel '#x']` | Write messages as JSON Lines |
| `oc forget --account <name>` or `--nick <nick>` | Delete one person's messages |
| `oc purge-channel '#x'` | Delete a channel's messages |

## Layout

| Path | Contents |
|---|---|
| `crates/irc` | IRC line format and one connection: TLS, capabilities, SASL, keep-alive |
| `crates/knowledge` | Consent rules, the SQLite store and full-text search |
| `crates/librarian` | The bot's behaviour, with no network code |
| `apps/cli` | The `oc` binary: configuration and the reconnect loop |

```bash
cargo test
```

## Known limits

- Indexing is switched on in the configuration file, not by channel operators
  from within the channel.
- Members can make the bot reply as often as they like; there is no rate limit.
- Nicknames are compared with ASCII case rules, not the network's own.
- Messages sent while the bot is disconnected are missed.
