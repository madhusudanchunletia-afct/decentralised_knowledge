# A Decentralised Knowledge Network for the Internet

**Working concept note --- v0.1**\
**Status:** Early-stage idea; exploratory, not a settled product
specification.

## 1. The central idea

Reimagine the open, decentralised internet community model for a new
generation.

The starting point is Internet Relay Chat (IRC): a lightweight, open
communication protocol that helped people gather in topic-based
communities, exchange ideas, collaborate and build relationships outside
centralised social platforms.

The opportunity is not simply to put an AI chatbot inside IRC or give an
old chat client a modern interface. It is to make decentralised
communities genuinely accessible to ordinary people, while adding an
intelligence layer that helps communities preserve, organise and share
the knowledge they create.

**Core proposition:** People and communities remain at the centre. AI
agents help make their collective knowledge easier to discover,
understand and use.

## 2. The problem

The original community-driven internet had valuable characteristics:

-   Communities formed around shared interests rather than engagement
    algorithms.
-   People could participate directly, often pseudonymously.
-   Conversations and collaboration were not necessarily controlled by
    one social platform.
-   Communities could develop their own norms and identity.

But the experience often assumes technical knowledge and has practical
limitations:

-   Finding the right network or channel can be difficult.
-   Users encounter unfamiliar concepts such as servers, networks,
    channels and IRC commands.
-   Newcomers may struggle to understand a community's history, norms
    and ongoing discussions.
-   Useful knowledge becomes buried in long conversation histories.
-   Expertise and relevant contributors can be difficult to discover.
-   Knowledge may be lost when people leave or services disappear.

The goal is to reduce these barriers without sacrificing openness, user
agency or community autonomy.

## 3. Product vision

Create an approachable interface to a decentralised network of
communities, supported by community-governed knowledge agents.

A person should be able to discover a community, understand what it is
about, join a conversation and find useful knowledge without needing to
understand the underlying protocols.

The experience should feel simple. The infrastructure should remain open
and interoperable.

### Design principles

1.  **People first:** AI supports human communities; it does not replace
    them.
2.  **Decentralisation:** Avoid making one company, server or platform
    the unavoidable owner of the network.
3.  **Community control:** Each community decides what is collected,
    indexed, retained and shared.
4.  **Interoperability:** Build around open protocols and portable data
    rather than a proprietary communication silo.
5.  **Accessible by default:** Hide technical complexity without hiding
    meaningful choices.
6.  **Transparent AI:** Make it clear when an agent is speaking, what
    information it used and what actions it took.
7.  **Privacy by design:** Do not assume that public or accessible
    messages are automatically available for AI processing.

## 4. The intelligence layer: knowledge agents

Agents could help communities maintain and navigate their accumulated
knowledge. These are candidate roles, not a requirement that every
community deploy every agent.

### The Librarian

-   Organises discussions, documents and references.
-   Creates searchable indexes and topic collections.
-   Preserves links back to original messages and sources.
-   Helps members retrieve information from previous conversations.

### The Mentor

-   Helps newcomers understand a community's purpose, vocabulary and
    norms.
-   Points people towards useful discussions and learning resources.
-   Helps members find experienced contributors.

### The Connector

-   Finds related discussions and communities.
-   Helps people discover relevant expertise across independent
    communities.
-   Makes connections between ideas without assuming that communities
    must merge their data.

### The Researcher

-   Synthesises discussions and competing arguments.
-   Tracks references and distinguishes sourced claims from speculation.
-   Identifies unanswered questions, disagreements and changes in
    understanding.

### The Steward

-   Assists with moderation, spam detection and community
    administration.
-   Operates under rules set by the community.
-   Escalates uncertain or consequential decisions to human moderators.

Agents should be accountable to the communities they serve. They should
not silently become owners, gatekeepers or authoritative voices for
community knowledge.

## 5. A possible conceptual architecture

The system can be thought of as several cooperating layers:

### A. Experience layer

A simple web, desktop or mobile interface for: - Discovering communities
by topic. - Joining and participating in conversations. - Finding
people, discussions and resources. - Asking natural-language
questions. - Seeing when an AI agent is involved.

### B. Intelligence layer

Community-authorised services for: - Summarisation and contextual
explanations. - Search across permitted conversation history. -
Knowledge extraction and organisation. - Relationship discovery between
topics and discussions. - Optional agent-to-agent collaboration.

### C. Knowledge layer

A community-controlled store containing selected knowledge artefacts,
such as: - Conversation references and summaries. - Documents and
external references. - Topics, concepts and relationships. - Provenance,
timestamps and links to source material. - Permissions, retention rules
and deletion state.

The knowledge layer should preserve provenance. An answer should, where
possible, point back to the discussion or source from which it was
derived.

### D. Communication and federation layer

Use open communication protocols and bridges so communities can operate
independently while remaining interoperable.

IRC is a natural starting point, but it should not be assumed to be the
only possible foundation. Matrix, XMPP and other open systems may be
relevant to investigate.

### E. Infrastructure and governance layer

Independent operators and communities should be able to make meaningful
choices about: - Hosting and administration. - Identity and
pseudonymity. - Data storage and portability. - Agent selection and
configuration. - Access control and moderation. - Federation and
cross-community sharing.

## 6. An illustrative user experience

A newcomer opens the application and searches for a subject they care
about.

1.  They see relevant communities, each with a plain-language
    description.
2.  They can inspect a community's purpose, activity and participation
    guidelines.
3.  They join without having to learn protocol commands or server
    configuration.
4.  A clearly identified guide explains the community's norms and points
    them to useful discussions.
5.  They ask a question and receive an answer grounded in permitted
    community knowledge, with links to original sources.
6.  They participate directly with other people. The agent remains an
    assistant, not a substitute for the community.

A more advanced experience could let a member discover related
conversations in other communities, subject to each community's sharing
policies.

## 7. What makes this different from a conventional AI chatbot?

The aim is not to create one central assistant that owns everyone's
conversations.

Instead: - Knowledge is produced by people in communities. - Communities
decide what their agents can access. - Agents help organise and retrieve
knowledge. - Sources and provenance remain visible. - Independent
communities retain control over their own data. - Cross-community
discovery happens through explicit, governed interoperability.

The long-term ambition is a network of communities whose knowledge can
be discovered and connected without requiring a single central platform
to own it.

## 8. A sensible first prototype

Avoid starting with a new protocol, a large multi-agent framework or a
complete social network.

Build a narrow proof of concept:

1.  Connect to an existing IRC network and channel with the required
    permissions.
2.  Provide a simple, modern interface for joining and participating.
3.  Build an opt-in knowledge agent for one test community.
4.  Store permitted messages or references with timestamps and source
    identifiers.
5.  Support natural-language search over that authorised history.
6.  Generate useful summaries with links back to source messages.
7.  Provide clear controls for consent, retention, export and deletion.
8.  Test whether members find the experience useful and whether it
    improves onboarding and knowledge retrieval.

### Initial success criteria

-   A non-technical person can join and participate without learning IRC
    commands.
-   A newcomer can understand a community's purpose and basic norms.
-   Members can retrieve relevant past discussions using ordinary
    language.
-   AI-generated answers are traceable to sources and communicate
    uncertainty.
-   Community administrators can understand and control what the agent
    processes.
-   The prototype does not require the community to surrender ownership
    of its communication infrastructure or knowledge.

## 9. Important risks and open questions

These questions should be treated as part of the design, not postponed
until after implementation.

### Privacy and consent

-   What counts as permission to index a conversation?
-   How should private messages, restricted channels and pseudonymous
    identities be handled?
-   Can members opt out or request deletion?
-   How are retention policies enforced across backups and derived
    knowledge?

### Accuracy and provenance

-   How will agents distinguish established knowledge, opinion and
    speculation?
-   How will summaries preserve disagreement and context?
-   How can a user inspect the evidence behind an answer?
-   How will stale or incorrect knowledge be corrected?

### Decentralisation and governance

-   What should be decentralised: communication, identity, storage,
    agent execution, governance, or all of these?
-   How can communities federate without surrendering control?
-   How are abuse, spam and malicious agents handled across network
    boundaries?
-   Who is accountable when an agent acts on behalf of a community?

### Technical foundations

-   Is IRC the best initial transport, or should the prototype support
    Matrix or XMPP as well?
-   Should knowledge stores be local to each community, replicated, or
    both?
-   What data and agent interfaces would make interoperability
    practical?
-   How can the system work without requiring every community to pay for
    expensive AI inference?

## 10. The larger research question

**Can we build a decentralised knowledge economy in which communities
collectively produce, curate and maintain knowledge, while AI agents
make that knowledge accessible and useful to everyone?**

This question connects distributed systems, information retrieval,
knowledge representation, multi-agent systems, privacy, online
governance and collective intelligence.

It is a larger ambition than modernising IRC. IRC can be an entry point
and a practical test environment, rather than the limit of the idea.

## 11. Working thesis

The internet does not need to become more centralised to become more
intelligent.

A new generation of tools could make open communities easier to join,
their knowledge easier to navigate and their collaboration more
effective---while leaving people and communities in control.

**Build the intelligence layer around the community, not the community
around the AI.**

------------------------------------------------------------------------

## Notes for future exploration

Keep this section open as the idea develops.

-   [ ] Map existing projects in AI-assisted IRC, federated messaging
    and decentralised knowledge systems.
-   [ ] Compare IRC, Matrix and XMPP as possible starting points.
-   [ ] Identify a small community willing to test an opt-in knowledge
    agent.
-   [ ] Define a minimum viable consent, retention and deletion model.
-   [ ] Prototype source-grounded semantic search over community
    discussions.
-   [ ] Test onboarding with people who have never used IRC.
-   [ ] Explore standards for agent identity, permissions and
    cross-community communication.
-   [ ] Define what decentralisation should mean in concrete technical
    and governance terms.

---

# 12. The usability insight: make the open internet accessible

## The observation

A practical experience with mIRC illustrates the opportunity. A person familiar with using mIRC to find and download books may regard the workflow as straightforward. Yet technically sophisticated friends—including people working at major technology companies—can find the same process confusing.

This is an important product signal. The barrier is not necessarily a lack of technical ability. It is that the interface exposes the underlying machinery of IRC and assumes users already understand its conventions.

A typical workflow can require someone to:
- Find the right IRC network.
- Locate the relevant channel.
- Understand channel conventions and rules.
- Identify the appropriate bot or service.
- Interpret unfamiliar commands and responses.
- Navigate the file-transfer process.

An experienced user has internalised these steps. A newcomer sees a collection of disconnected technical operations.

The product opportunity is to abstract that complexity without removing the openness and flexibility of the underlying system.

This example is a usability case study, not a commitment to facilitate copyright infringement. Any resource discovery or transfer functionality must respect copyright, licensing and community rules.

## Updated product thesis

**Make the capabilities of the open internet accessible without requiring people to understand its underlying protocols.**

A person should be able to discover a community, find a resource, ask a question or participate in a discussion through an intuitive interface. The system should translate those simple intentions into the appropriate protocol-level operations.

The user should not need to know whether the underlying service uses IRC commands, bots, channels, bridges or another open protocol.

## Three dimensions of the experience

### 1. Discoverability
Help people find communities organised around interests, relevant discussions and resources, knowledgeable contributors, and related communities across the wider network.

### 2. Usability
Make it straightforward to join and leave communities, participate in conversations, find and share permitted resources, understand community conventions, and interact with bots and services without learning their command syntax.

### 3. Knowledge
Make community-generated information searchable in natural language, organised by topic and context, connected to original sources, understandable to newcomers, and useful beyond the moment in which a message was posted.

Together, these dimensions are more ambitious than a modern IRC client. They describe an accessible interface to an open, decentralised community network.

## An illustrative experience

A newcomer opens the application and searches for a subject or resource.

1. The application presents relevant communities in plain language.
2. The newcomer can inspect a community's purpose, activity and rules.
3. They join without configuring servers or learning commands.
4. A clearly identified community guide explains how things work.
5. The person can ask a natural-language question about the community's resources or history.
6. If an existing IRC bot or service performs an operation, the interface can translate the user's intent into the appropriate interaction.
7. The person can participate directly with other members.

For example, instead of learning a bot's command syntax, a user might ask: "How do I find legally available introductory books on measure theory in this community?" The interface can explain the community's process, locate permitted resources and show relevant source messages.

## The abstraction principle

The interface should expose user intentions, not protocol mechanics.

| User intention | Underlying complexity hidden by the interface |
|---|---|
| Find a community | Network discovery, channel lists and metadata |
| Join a community | Server connection and channel commands |
| Ask a service for help | Bot discovery, command syntax and response parsing |
| Find an earlier discussion | Message history, indexing and retrieval |
| Find a resource | Community-specific conventions and permitted resource indexes |
| Understand a conversation | Context retrieval, summarisation and translation |

This abstraction must not become a new walled garden. Users and communities should retain meaningful control, and advanced users should be able to inspect or directly use the underlying protocol where they choose.

## The first product wedge

Use the mIRC experience as an initial usability test:

**Can someone who has never used IRC discover a relevant community, join it and complete a useful task without learning IRC commands?**

This is a concrete, testable starting point. It does not require building a new protocol or a complete decentralised knowledge economy.

---

# 13. Rust as the implementation foundation

## Why Rust?

Rust is a strong candidate for the core infrastructure because the project involves networking, concurrency, long-running services, data integrity and distributed systems.

The guiding principle is:

**Build decentralised communication and knowledge infrastructure in Rust, with AI as one of its capabilities.**

The communication system should remain functional when an AI provider is unavailable. AI should be an optional intelligence layer, not a dependency for basic messaging.

## Proposed technology stack

These are initial candidates, not final technology decisions.

| Area | Candidate | Intended use |
|---|---|---|
| Language | Rust | Core application and services |
| Async runtime | Tokio | Concurrent networking and background tasks |
| HTTP and WebSocket API | Axum | Client API and real-time updates |
| Relational storage | PostgreSQL | Users, communities, permissions and events |
| Database access | SQLx | Asynchronous, typed SQL access |
| Serialization | Serde | Message and event formats |
| Observability | Tracing | Logs, diagnostics and distributed tracing |
| P2P networking | rust-libp2p | Future peer-to-peer communication |
| AI integration | Provider-independent interfaces | Hosted and local model integration |

Start with existing IRC infrastructure. Do not introduce peer-to-peer networking until the product and knowledge architecture have been validated.

## Proposed Rust workspace

Use a Cargo workspace with modular crates. Initially, these should compile into a small number of deployable applications rather than becoming a collection of microservices.

```text
open-community/
│
├── Cargo.toml
│
├── apps/
│   ├── server/
│   ├── desktop/
│   └── cli/
│
├── crates/
│   ├── domain/
│   ├── identity/
│   ├── community/
│   ├── messaging/
│   ├── irc-transport/
│   ├── federation/
│   ├── knowledge/
│   ├── search/
│   ├── agents/
│   ├── storage/
│   └── api/
│
├── migrations/
├── tests/
└── docs/
    ├── architecture.md
    ├── protocol.md
    └── decisions/
```

### Candidate crate responsibilities

- `domain`: Core types, invariants and business rules.
- `identity`: User identities, authentication and permissions.
- `community`: Communities, channels, memberships and governance.
- `messaging`: Message lifecycle and event handling.
- `irc-transport`: IRC connectivity and protocol adaptation.
- `federation`: Communication between independent installations.
- `knowledge`: Knowledge extraction, provenance and organisation.
- `search`: Keyword and semantic retrieval.
- `agents`: Agent orchestration, tools and permissions.
- `storage`: Persistence interfaces and database implementations.
- `api`: Application interfaces for clients and integrations.

Keep boundaries explicit, but avoid premature abstraction. A modular monolith is a better starting point than distributed microservices.

## Event-driven architecture

Design the system around well-defined events.

Possible events include:

```text
CommunityCreated
MemberJoined
MessagePosted
MessageEdited
MessageDeleted
DocumentShared
KnowledgeExtracted
AgentResponseGenerated
MemberLeft
```

The messaging system produces events. Other components consume events according to their permissions and responsibilities.

For example:
- Search indexes authorised new messages.
- Knowledge services identify useful information.
- Community services update membership state.
- Summarisation services maintain topic summaries.
- Agents retrieve relevant context when a member asks a question.

Original messages and their provenance should remain distinguishable from derived artefacts such as summaries, embeddings and agent responses.

Event-driven design should not be confused with a requirement to implement a complex event-sourcing platform immediately. Start with clear event contracts and durable storage; add sophisticated replay and replication only when justified.

## Rust development principles

1. Keep the core domain independent of network and AI providers.
2. Define interfaces at genuine architectural boundaries.
3. Use asynchronous execution where I/O concurrency requires it.
4. Keep protocol adapters separate from community and knowledge logic.
5. Make permissions explicit in data-access and agent interfaces.
6. Test protocol behaviour and failure handling.
7. Keep the system useful without AI services.
8. Prefer a modular monolith before considering microservices.

---

# 14. An incremental engineering roadmap

## Phase 1 — A working IRC client and transport

- Connect to an existing IRC server.
- Join and leave channels.
- Send and receive messages.
- Handle disconnections and reconnects.
- Parse and model protocol events.
- Expose a basic application interface.

**Milestone:** A working Rust IRC client with reliable message handling and no AI dependency.

## Phase 2 — An accessible community interface

- Community discovery.
- Plain-language onboarding.
- Channel history and search.
- Profiles and membership.
- Simple interaction with existing bots and services.
- Hide protocol commands from ordinary users while preserving advanced access.

**Milestone:** A person unfamiliar with IRC can join and participate.

## Phase 3 — A community knowledge engine

- Persist authorised conversation history.
- Implement keyword and semantic search.
- Extract topics and entities.
- Generate source-grounded summaries.
- Preserve links to original messages and references.
- Provide retention, export and deletion controls.

**Milestone:** Members can ask questions about a community's accumulated knowledge and inspect the supporting sources.

## Phase 4 — Knowledge agents

- Introduce the Librarian and Mentor first.
- Add Researcher and Connector capabilities.
- Establish tool permissions and agent identity.
- Make agent activity visible and auditable.
- Explore cross-community discovery with explicit sharing controls.

**Milestone:** Agents help members navigate knowledge without replacing human participation.

## Phase 5 — Federation and decentralisation

- Independent community instances.
- Interoperability between instances.
- Portable identity and data export.
- Peer-to-peer discovery where useful.
- Governed knowledge exchange.
- Independent operation and hosting.

**Milestone:** Communities can operate independently and collaborate without surrendering control to a central platform.

## What not to build first

- A new messaging protocol.
- A large autonomous multi-agent framework.
- Blockchain or token economics without a demonstrated need.
- Microservices for every component.
- Unrestricted agents that can read or act on all community data.
- A centralised knowledge store that quietly becomes the owner of every community's history.

---

# 15. Updated initial validation questions

The project should be evaluated against real user experience rather than the number of features implemented.

### Usability
- Can a person with no IRC experience find and join a relevant community?
- Can they complete a useful task without learning protocol commands?
- Can they understand what the application is doing on their behalf?

### Knowledge
- Can members retrieve relevant past discussions in natural language?
- Are AI-generated answers traceable to original messages?
- Can the system preserve disagreement, context and uncertainty?

### Community autonomy
- Can a community choose what its agents can access?
- Can it export its data and move to another implementation?
- Can it operate if the AI provider or application operator disappears?

### Technical reliability
- Does messaging continue when AI services are unavailable?
- Can the system recover from network failures?
- Are message ordering, identity and permissions handled consistently?
- Can independent components evolve without breaking the core?

---

# 16. Refined working thesis

The experience of using mIRC reveals a broader problem: powerful capabilities of the open internet often remain inaccessible because their interfaces expose technical complexity to ordinary users.

The opportunity is to preserve the openness of decentralised communication while making discovery, participation and knowledge retrieval intuitive.

Rust provides a potential foundation for building reliable, modular networking and knowledge infrastructure. Open protocols provide interoperability. Community-governed knowledge agents provide an intelligence layer.

The goal is not to replace the open internet with another platform.

**The goal is to make the open internet usable again—and make its collective knowledge accessible without taking ownership away from the people who create it.**
