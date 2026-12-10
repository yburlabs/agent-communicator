---
name: voice-notes
description: Read the user's voice transcripts and write notes from them through the agent-communicator MCP server. Use when the user asks you to note, remember or file something that they said aloud, or to work from what they dictated.
---

# Voice notes

The `agent-communicator` MCP server gives you the user's speech as text.
It never holds audio.

## Read the transcripts

1. Call `transcripts_since` with your own `consumer` name, such as
   `claude-code`. Each name has its own cursor.
2. To wait for new speech, call `wait_for_transcripts`. It returns at once
   if turns are waiting, or after `timeout_seconds` (at most 55).
3. After you handle the turns, call `ack` with the last `seq` you handled.
   If you do not call `ack`, the next call returns the same turns.
4. To find older speech, call `search_transcripts`.

A turn has a `channel`. `input:<device>` is what the user said.
`output:system` is what the Mac played, such as the other side of a call.
`output:<bundle id>` is what one app played, such as `us.zoom.xos` for Zoom.

## Write a note

Call `write_note`. The server rejects a note that breaks this template and
tells you what to fix.

| Field | Rule |
| --- | --- |
| `category` | 1 to 40 lowercase letters or digits in words that hyphens join, such as `shopping` |
| `tags` | 0 to 5 labels in the same form as `category` |
| `title` | One line, 1 to 80 characters |
| `body` | 1 to 5 sentences, at most 800 characters |
| `from_seq`, `to_seq` | The first and last turn the note comes from. Both must exist. |

- Call `search_notes` first. If a note on the topic exists, call
  `update_note` instead of writing a duplicate.
- Call `list_categories`. Use an existing category when one fits.
- Write the note in the language of the turns.
- Keep what the user decided or asked for. Do not copy filler words.

## Change and link notes

- `update_note` takes the `id` of a note and every field of `write_note`.
  It replaces the content, and the same template check applies.
- `link_notes` takes `from_id`, `to_id` and an optional `relation` of one
  short line, such as `from` or `contradicts`. A repeat call changes the
  relation.

## Find notes

- `list_notes` returns the newest notes, for one category if you give it.
- `search_notes` searches title, body and tags. The last word matches by prefix.
- `read_note` returns one note by `id`, with its `links` in both
  directions. `out` is a link from the note. `in` is a link to it.
