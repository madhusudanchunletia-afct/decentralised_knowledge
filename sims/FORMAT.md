# Simulation format

Each simulation is a directory with two files.

## transcript.json

What Galadriel is allowed to read: a chat in the neutral message format.

```json
{
  "source": "simulated",
  "space": "Name of the group chat",
  "messages": [
    {
      "id": "m001",
      "ts": "2026-03-02T09:14:00Z",
      "author": "Priya",
      "thread": "t1",
      "text": "message text",
      "links": [{ "url": "https://files.example/abc", "title": "Tracker v3.xlsx" }]
    }
  ]
}
```

`thread` is null for unthreaded messages. `links` may be empty. Ids are
unique and messages are in time order.

## key.json

The hidden answer key. The drafting step never sees it.

```json
{
  "facts": [
    {
      "id": "f1",
      "kind": "answer",
      "summary": "Field data submission deadline is 21 March",
      "must_contain": ["21 march|march 21", "submission|submit"],
      "url": null,
      "sources": ["m014", "m020"]
    }
  ],
  "traps": [
    {
      "id": "t1",
      "summary": "Deadline was first given as 14 March, then corrected",
      "stale": ["14 march|march 14"],
      "current": ["21 march|march 21"]
    }
  ],
  "gaps": [
    {
      "id": "g1",
      "summary": "Nobody answered who signs off the vendor invoice",
      "must_contain": ["invoice"]
    }
  ]
}
```

- `kind` is `answer` (a question the chat settles) or `file` (where a file
  lives; `url` is then the current file's link).
- `must_contain` is a list of groups. A card matches when its text contains,
  ignoring case, at least one `|` alternative from every group.
- `sources` are the message ids that establish the fact.
- A trap is tripped by a card that matches every `stale` group and does not
  match the `current` groups: it repeats something the chat later corrected.
- A gap is a question the chat asked and never answered.
