---
name: voice-notes
description: Read the user's voice transcripts and keep or search their knowledge base of notes through the agent-communicator MCP server. Use when the user asks you to note, remember or file something that they said aloud, to find what they learned, heard or decided, or to work from what they dictated.
---

# Voice notes

The `agent-communicator` MCP server gives you the user's speech as text and
a knowledge base of notes made from it. It never holds audio. Every tool
returns structured content that follows its output schema.

## Read the transcripts

1. Call `transcripts_since` with your own `consumer` name, such as
   `claude-code`. Each name has its own cursor.
2. To wait for new speech, call `wait_for_transcripts`. It returns at once
   if turns are waiting, or after `timeout_seconds` (at most 55).
3. After you handle the turns, call `ack` with the last `seq` you handled.
   If you do not call `ack`, the next call returns the same turns.
4. To find older speech, call `search_transcripts`.

A turn has a `channel`. `input:<device>` is what the user said.
`output:<bundle id>` is what that app played, such as `us.zoom.xos` for a
Zoom call. A turn with the engine `event:music` is not speech: it says that
music played in that app.

## Ask the knowledge base

- `feed` returns the newest notes first, in pages. Pass `next` as `after`.
- `search_notes` searches title, summary, body, entities and tags. The last
  word matches by prefix.
- Both take the same filters: `kind`, `source_type`, `app` (bundle id),
  `entity`, `tag`, `since` and `until` (a day `YYYY-MM-DD`), `status` and
  `pinned`. Archived notes stay hidden unless `status` is `archived`.
- "What did I learn this week": call `feed` with `kind` `insight` and
  `since` set to the first day of the week.
- `read_note` returns one note with the notes that link to it and the turns
  that it comes from.
- `list_entities` returns the people, organizations, places, products and
  topics that notes name. `list_tags` returns the tags.

## Write and change notes

A note is JSON with a fixed schema. `write_note` and `update_note` publish it
as their input schema. The server rejects a note that breaks it and tells you
what to fix.

| Field | Rule |
| --- | --- |
| `kind` | `fact`, `idea`, `insight`, `decision`, `task`, `question`, `person`, `event`, `quote` or `resource` |
| `title` | One line, 1 to 80 characters |
| `summary` | One sentence, at most 200 characters |
| `body` | 1 to 5 sentences, at most 800 characters |
| `language` | A BCP-47 tag such as `en` or `ru` |
| `entities` | Up to 10 of `{type, name}`: `person`, `org`, `place`, `product` or `topic` |
| `tags` | Up to 5 labels: lowercase words that hyphens join |
| `when` | A date `YYYY-MM-DD` or a time `YYYY-MM-DDTHH:MM`, for a task or an event |
| `importance`, `confidence` | 1 to 3 (default 2) and 0 to 1 (default 0.7) |
| `from_seq`, `to_seq` | The first and last turn the note comes from. Both must exist. |

- The server fills the `source` (type, app, channel and times) from the
  turns. Do not write it.
- Search first. If a note on the topic exists, call `update_note` with its
  `id` and the `revision` that you read as `expected_revision`. Give only the
  fields that change. If the call fails with a newer revision, it shows the
  current note: merge and try again.
- If the user edited a note (`locked` is true), you cannot change its words.
  You can still change its tags, links, state and pin.
- `link_notes` joins two notes with a relation: `extends`, `supports`,
  `contradicts`, `about` or `duplicates`.
- `set_status` marks a task or a question `done` or `archived`. `pin` pins a
  note.
- Write the note in the language of the turns.
- Keep what the user decided or asked for. Do not copy filler words.
