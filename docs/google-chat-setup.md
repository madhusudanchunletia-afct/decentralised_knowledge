# Putting Galadriel into Google Chat

Galadriel runs as a small program on a machine you control. Google Chat
sends it events through Cloud Pub/Sub, so it needs no public web address and
can run on a laptop for a pilot. It reads messages only in spaces it has been
added to, and only from the moment it was added.

This guide was written from Google's documentation without access to a
Workspace to try it on. Steps 1 to 4 follow Google's Pub/Sub quickstart.
Step 5 is the least certain: follow Google's own page for it. `galadriel
doctor` checks each credential in turn and reports Google's error text.

## Who does what

| Step | Who | Needs |
|---|---|---|
| 1 to 4, 6, 7 | You | A Google Cloud project you can create resources in |
| 5 | A Workspace administrator | Super admin rights |
| 8 | Any member of the space | Nothing |

## 1. Create the Cloud project

Create a Google Cloud project, or pick one, and enable two APIs in it:
**Google Chat API** and **Cloud Pub/Sub API**.

## 2. Create the Pub/Sub topic and subscription

1. Create a topic, for example `galadriel-events`.
2. On the topic, grant the role **Pub/Sub Publisher** to
   `chat-api-push@system.gserviceaccount.com`. This lets Google Chat publish
   events to it.
3. Create a **pull** subscription on the topic, for example
   `galadriel-events`. Its full name goes in `galadriel.toml` as
   `projects/<project>/subscriptions/<name>`.

## 3. Create the service account

1. Create a service account, for example `galadriel`.
2. Grant it **Pub/Sub Subscriber** on the subscription.
3. Create a JSON key for it and save it as `galadriel-key.json` next to the
   configuration. Treat it as a password. Some organisations block key
   creation; if yours does, ask the administrator how service accounts are
   meant to authenticate.

## 4. Configure the Chat app

In the Cloud console, open the Google Chat API's **Configuration** page.

1. Give the app a name (`Galadriel`), an avatar and a description.
2. Leave "Build this Chat app as a Workspace add-on" **unchecked**. Cloud
   Pub/Sub is only offered when it is.
3. Turn on joining spaces and group conversations.
4. Under **Connection settings** choose **Cloud Pub/Sub** and enter the topic
   as `projects/<project>/topics/galadriel-events`.
5. Under **Visibility**, make the app available to specific people: yourself
   and the pilot group.

At this point the app can be added to a space, receive mentions and button
presses, and send messages. It cannot yet read the conversation.

## 5. Get approval to read messages

Reading every message in a space uses the scope
`https://www.googleapis.com/auth/chat.app.messages.readonly`, which Google
marks as restricted and requiring one-time administrator approval. Google's
guide is "Set up app authorization for Chat" in Workspace Admin Help, and
"Authenticate as a Google Chat app" in the developer docs. In outline, the
developer prepares an OAuth client for the service account and a Marketplace
SDK configuration, and the administrator then grants the scope.

Raise this with your administrator early. It is the step most likely to take
time, and until it is done Galadriel can answer and take approvals but cannot
draft.

## 6. Configure Galadriel

```bash
cp galadriel.example.toml galadriel.toml
```

Edit `galadriel.toml`: the subscription name, the key file path and the
Gemini model name. Then put the Gemini key in the environment:

```bash
export GEMINI_API_KEY=...
```

## 7. Check, then run

```bash
cargo run --release -p galadriel -- doctor
```

Each line is one requirement. Fix the first one that says FAILED and run it
again.

```bash
cargo run --release -p galadriel -- serve
```

## 8. Add it to a space

In the space, add the app as you would add a person. It posts an
introduction saying what it reads and keeps. From then on:

| Say | What happens |
|---|---|
| `@Galadriel <question>` | Searches approved cards |
| `@Galadriel draft` | Drafts cards from recent messages now |
| `@Galadriel edit 12: <new answer>` | Rewords a draft that quotes you |
| `@Galadriel gaps` | Lists questions nobody answered |
| `@Galadriel optout` / `optin` | Excludes or includes your own messages |

Draft cards appear with **Approve** and **Reject** buttons. Only the people
quoted in a card can press them. Removing the app from the space stops all
reading; approved cards are kept.
