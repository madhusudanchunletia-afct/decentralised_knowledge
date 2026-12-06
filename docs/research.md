# Research notes

December 2026. This works through the open questions in
[the concept note](../decentralised_knowledge_network_initial_idea.md) and
records what the findings mean for the first build.

Two primary sources, libera.chat and ircv3.net, could not be fetched from the
environment this was written in. Claims about them come from search-result
summaries and are marked "unverified" where the exact wording matters. Check
them before relying on them.

## 1. Consent is the first design constraint

The concept note asks "what counts as permission to index a conversation?"
The largest free-software IRC network has been answering that question in
public, and its answer is stricter than the note assumes.

- Libera.Chat's network policy already asks anyone scraping channel content or
  published logs to get permission from staff or channel owners first.
- Its 2024 LLM etiquette put model training under that same logging policy.
- A motion at the May 2026 general meeting proposed that processing channel
  content with LLMs needs permission from the channel's active operators
  *before* collection, with no exemption for local-only processing, and that
  LLM-generated content be marked as such. Unverified: whether it passed as
  written. The July 2026 minutes defer the LLM policy to January 2027.

Other open networks have converged on similar mechanics:

| System | Mechanism | Worth copying |
|---|---|---|
| Mastodon (4.2+) | Per-account `indexable` flag for full-text search | Off by default; applies only to posts made after opting in; federates as a flag other servers are expected to honour |
| Bluesky proposal 0008, "User Intents for Data Reuse" | One record with tri-state preferences for generative AI, bridging, bulk datasets, archiving | Separates kinds of reuse instead of one "public" switch. Status in 2026 not confirmed |
| IETF `aipref` working group | Standard vocabulary for AI-use preferences (vocabulary draft 08, September 2026) | A shared vocabulary to adopt later. Its charter excludes enforcement |
| IRC loggers | `[off]` prefix keeps a message out of the log | A per-message control that already exists as a convention |

What this means for the build:

1. Channel-level permission comes from operators and is off by default.
2. Each member can opt out and delete their history without asking anyone.
3. Keyword search and AI processing are separate permissions. The first
   prototype does keyword search only, so it never needs the second.
4. The bot says what it is and what it stores, to the channel and to each
   newcomer.
5. Signals are honoured, not enforced. No protocol can stop a hostile
   scraper. The aim is a tool that well-meaning communities can trust.

## 2. Existing projects

| Project | What it does | Gap |
|---|---|---|
| Linen (AGPL) | Syncs Slack and Discord threads to a public, search-engine-friendly site | Proprietary sources; centralised hosting; no member consent controls |
| Answer Overflow | Indexes Discord threads for search engines, adds AI answers | Discord only |
| Beever Atlas | Turns Slack, Discord, Teams and Mattermost chat into a knowledge graph and wiki | No IRC or Matrix. The closest match to the note's knowledge layer |
| Rocket.Chat query bot, Nextcloud Talk summary bot | Retrieval and summaries inside one platform | Tied to that platform |
| AIRCBot, agentirc, Synchronet `chat_llm_irc` | LLM chat bots on IRC | Conversational; little or no retrieval over channel history; no consent model |

No project found combines an open protocol, retrieval over a community's own
history, and consent controls. That combination is the note's idea, and it
looks unoccupied.

## 3. IRC, Matrix or XMPP

| | IRC | Matrix | XMPP |
|---|---|---|---|
| Server-side history | Draft `chathistory`; few networks | Built in | MAM extension, widely deployed |
| Stable message ids | `message-ids`, where IRCv3 is supported | Yes | Yes |
| Deletion signal | Draft `message-redaction` (Ergo, IRCCloud, Goguma, Limnoria, Matrix2051) | Redactions built in | Retraction extensions |
| Bot identification | Bot mode and `bot` tag (from memory, not re-checked) | No standard flag | No standard flag |
| Newcomer experience | Poor, which is the note's point | Best; Element is usable by non-technical people | Fragmented clients |
| Running cost | Tiny | Heavy; lighter servers lag on features | Light |
| Bridges | Via Matrix | Many, including IRC | Few |

Start with IRC as the note proposes. It is the simplest protocol to implement
well, it is where the usability problem is sharpest, and its communities are
the ones actively setting LLM rules. Add Matrix second: it has grown through
2026 as people leave Discord, and it supplies history and redaction natively.
Nothing in the store is IRC-specific beyond the network name, so a second
transport is an adapter, not a redesign.

For testing, run a private Ergo server. It implements the draft specs that
matter here and avoids pointing an experiment at a public network.

## 4. Agent identity and interoperability

- A2A reached 1.0 in April 2026 under the Linux Foundation, with signed Agent
  Cards for verifiable identity.
- MCP moved to the Agentic AI Foundation in December 2025.
- Delegation across a chain of agents is still unsolved in both.

This matters for the Connector role and for Phase 5, not now. When one
community's agent first needs to ask another's, describe it with an A2A Agent
Card and expose the store as MCP tools before inventing anything.

## 5. Decisions taken in the first build

| Decision | Reason |
|---|---|
| SQLite, not PostgreSQL | One file per community is easy to host, back up, export and delete. FTS5 gives ranked search with no extra service. The note's PostgreSQL choice suits a multi-community server, which does not exist yet |
| Four crates, not eleven | `irc`, `knowledge`, `librarian` and the `oc` binary are the boundaries that exist today. Split further when a second transport or agent arrives |
| No AI at all | The note requires the system to work without AI. Keyword search with sources already answers "can members retrieve past discussions?", and it keeps the first test community clear of LLM policy questions |
| Search answers only in the channel searched | A private reply would show channel history to someone who may not be a member |
| Account and nickname are separate identities | A nickname is not proof of identity. Without this, anyone could delete or suppress another person's history by borrowing their nick |
| Deletion is enforced in the schema | The search index is maintained by triggers and uses secure delete, so removed messages cannot linger in derived data |

## 6. What to do next

Roughly in order of value:

1. Find a test community, with operator agreement, on a private Ergo server.
   The note's success criteria need real people.
2. Let operators switch indexing on and off from the channel. Today it is a
   line in the configuration file, which means trusting whoever runs the bot.
3. Backfill with `chathistory` after a disconnect, where the network offers it.
4. Build the Phase 2 interface: a web client over the same store, so someone
   can find and read a discussion without an IRC client.
5. Add semantic search behind a separate, per-channel permission, using a
   local embedding model so content still stays on the machine.
6. Add the Mentor: a newcomer summary of a channel's purpose and norms,
   written by operators first and generated only if the community asks.
7. Add a Matrix transport.

## Sources

- [Libera.Chat network policies](https://libera.chat/policies)
- [Libera.Chat: Establishing an etiquette for LLM use](https://libera.chat/news/llm-etiquette)
- [Libera.Chat general meeting minutes, May 2026](https://libera.chat/minutes/2026-05-29-public)
- [Libera.Chat general meeting minutes, July 2026](https://libera.chat/minutes/2026-07-31-public)
- [IRCv3 message-redaction](https://ircv3.net/specs/extensions/message-redaction)
- [IRCv3 chathistory](https://ircv3.net/specs/extensions/chathistory)
- [IRCv3 message-ids](https://ircv3.net/specs/extensions/message-ids)
- [fedi.tips: opting into full-text search on Mastodon](https://fedi.tips/how-do-i-opt-into-or-out-of-full-text-search-on-mastodon/)
- [TechCrunch: Bluesky users debate plans around user data and AI training](https://techcrunch.com/2025/03/15/bluesky-users-debate-plans-around-user-data-and-ai-training/)
- [IETF AI Preferences working group](https://datatracker.ietf.org/wg/aipref/about/)
- [draft-ietf-aipref-vocab-08](https://www.ietf.org/archive/id/draft-ietf-aipref-vocab-08.txt)
- [Linen](https://www.github.com/Linen-dev/linen.dev)
- [Beever Atlas](https://mcpservers.org/servers/beever-ai/beever-atlas)
- [Nextcloud Talk summary bot](https://docs.nextcloud.com/server/stable/admin_manual/ai/app_summary_bot.html)
- [selfhosting.sh: Matrix vs XMPP](https://selfhosting.sh/compare/matrix-vs-xmpp/)
- [LWN on Matrix, February 2026](https://lwn.net/Articles/1058319/)
- [Linux Foundation: A2A at one year](https://www.linuxfoundation.org/press/a2a-protocol-surpasses-150-organizations-lands-in-major-cloud-platforms-and-sees-enterprise-production-use-in-first-year)
- [O'Reilly Radar: The interfaces are arriving](https://www.oreilly.com/radar/the-interfaces-are-arriving/)
