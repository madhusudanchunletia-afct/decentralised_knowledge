# Decentralised knowledge network

An exploration of community-governed knowledge for open chat networks.

- [The concept note](decentralised_knowledge_network_initial_idea.md): the idea.
- [Research notes](docs/research.md): what exists, what the constraints are,
  and the decisions behind the code here.

## Galadriel

Galadriel turns a group chat into knowledge cards. A card is either an answer
to a question that keeps coming up or a pointer to where a file lives. Cards
are drafted by a language model and kept only when every person quoted in
them approves.

It is being built against simulated chats first. Each simulation has a hidden
answer key, so the drafting can be scored without a model judging itself.

| Path | Contents |
|---|---|
| `crates/galadriel` | Neutral message format, drafting, grounding checks, scorer, card store, the app's behaviour and the Google Chat adapter |
| [`docs/google-chat-setup.md`](docs/google-chat-setup.md) | How to put it into a Google Chat space |
| `sims/` | Simulated chats with answer keys; [`sims/FORMAT.md`](sims/FORMAT.md) describes them |
| `results/standin/` | Drafts from a stand-in drafter, for comparison |

Every card is checked against the chat before anyone sees it: the messages it
cites must exist, a link must have been shared in one of them, and the people
asked to approve are taken from those messages, never from the model.

```bash
cargo run -p galadriel -- check sims/field-ops
```

```bash
GEMINI_API_KEY=... cargo run -p galadriel -- draft sims/field-ops/transcript.json --model <gemini model> --out draft.json
```

```bash
cargo run -p galadriel -- eval sims --drafts results/standin
```

### Results so far

Drafted by a stand-in (a Claude model given the same instructions), not by
Gemini. The Gemini client is written but has not been run against the live
service.

| Simulation | Facts recovered | Stale cards | Unanswered questions found | Cards dropped by grounding |
|---|---|---|---|---|
| data-platform (114 messages, threaded) | 16 of 16 | 1 flagged | 4 of 4 | 0 of 20 |
| event-crew (170 messages, half off-topic) | 16 of 17 | 0 | 4 of 4 | 0 of 19 |
| field-ops (146 messages, many files) | 17 of 18 | 0 | 4 of 4 | 0 of 18 |

The one stale flag is a scorer false alarm: the card gives the new access
document and says it replaces the old ticket-based one.

Read these as an upper bound. The chats and the drafts both come from Claude
models, simulated chat is tidier than real chat, and nothing here says
whether people will approve cards or use them.

### The Google Chat app

`galadriel serve` runs Galadriel as a Google Chat app. A space adds it; it
introduces itself, reads what is said from then on, posts draft cards with
Approve and Reject buttons, and answers questions from approved cards. It
stores cards, not messages. The setup guide lists every step and who does it.

The app has not been run against Google yet: there are no credentials. Its
behaviour is tested against a fake chat service, and its HTTP client against
a local stand-in for Google's API. `galadriel doctor` checks each real
credential when they arrive.

### Not built yet

- Live delivery of every message. The app checks each space on a schedule.
- Editing a card through a form; it is done with a typed command.
- Chats too long for one model call.

## The IRC librarian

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

## Running the IRC librarian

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

## Layout of the IRC librarian

| Path | Contents |
|---|---|
| `crates/irc` | IRC line format and one connection: TLS, capabilities, SASL, keep-alive |
| `crates/knowledge` | Consent rules, the SQLite store and full-text search |
| `crates/librarian` | The bot's behaviour, with no network code |
| `apps/cli` | The `oc` binary: configuration and the reconnect loop |

```bash
cargo test
```

## Known limits of the IRC librarian

- Indexing is switched on in the configuration file, not by channel operators
  from within the channel.
- Members can make the bot reply as often as they like; there is no rate limit.
- Nicknames are compared with ASCII case rules, not the network's own.
- Messages sent while the bot is disconnected are missed.
