# Voice input

One click on the button listens to every audio channel. The next click
stops. The app keeps only text, never audio.

## Channels

- A channel is an input device (`input:<device uid>`) or an app that plays
  sound now (`output:<bundle id>`, such as `output:com.google.Chrome`).
- An app channel is a Core Audio process tap on the processes of the app.
  The helper processes of a browser share its channel. The tap has no input
  device, so it never opens a microphone. The sound still plays. The app
  never taps itself.
- The app never recognizes music. For a music app (the list is `MUSIC_APPS`
  in `dictation` core) it opens no source and no `asr-worker`. When the music
  stops, or the user stops listening, it writes one journal row with the
  engine `event:music`: the app, the start and the end. A spell under 30 s
  is not recorded.
- Each channel has its own audio source and `asr-worker` process. A turn ends
  at the end-of-turn event, at a commit once its words span 25 s or 120
  words, and after 2.5 s of audio with no event (`TurnAssembler::tick`).
- Core Audio tells when a device comes or goes, or an app starts or stops
  its output (`AudioChanges`). Then, and every 10 s, the app reads the list:
  a new device or app opens its channel, a gone one closes.
- The scan skips the aggregate of our own tap (uid prefix
  `com.yburlabs.agent-communicator.tap`) and hidden devices: they hear nothing.
- Only a microphone closes for silence: a paused video is no failure.
- On speakers the microphone hears the video, so a microphone turn that
  repeats an app turn (3+ content words, 70% found, same audio time ±1 s)
  is dropped. A turn waits until each app engine has passed it, 15 s at most.
- Each journal row has the `channel` column: it tells the user from the call.

## Bluetooth headsets

- The app does not open the microphone of a Bluetooth device. Opening it
  makes macOS switch the headset to the call profile: mono sound, lower
  quality, own volume. An app channel still hears what the headset plays.
- The item "Микрофон Bluetooth-наушников" turns them on (default off). The
  file `bluetooth-input` holds it.

## Files

- The journal is `transcripts.sqlite` in
  `~/Library/Application Support/<bundle id>/`, one for each app.
- Bundled models: `Contents/Resources/models/`. The recognizer is an
  `asr` entry (`asr.rs`), tinyasr by default. The menu «Модель распознавания»
  sets `asr-model`, and `Voice::restart` reopens the channels.

## Try it

1. Run `mise run app:install`, click the button, allow microphone and audio.
2. Speak, or play a video. Click again. Show the last 10 turns:

```sh
dir=~/Library/Application\ Support/com.yburlabs.agent-communicator.dev
sqlite3 -readonly "$dir"/transcripts.sqlite \
  "select seq, channel, text from utterances order by seq desc limit 10"
```

To ask again, run `tccutil reset Microphone` or `AudioCapture`.

## Agents

The app is also an MCP server: `agent-communicator mcp` serves the journal
and the notes. The `voice-notes` skill tells agents how to use the tools.
To register the dev app in Claude Code, run:

```sh
app="$HOME/Applications/AgentCommunicator Dev.app/Contents/MacOS"
claude mcp add agent-communicator-dev -- "$app/agent-communicator" mcp
```

## Voice commands

The app runs 2 commands, off until «Голосовые команды» is on (`voice-commands`).

- «Покажи погоду» («какая погода в Казани», "what's the weather in London"):
  the app opens Chrome on a fixed Google weather address, gets the forecast
  from Open-Meteo, and speaks one sentence in the request's language.
- «Стоп» («остановись», «хватит», «не делай этого», "stop"): the app cancels
  the running and waiting actions and silences the speaker. It reacts to
  partial words in about 1 s. A second stop within 2 s is ignored.
- A command comes only from an `input:*` channel. A video or a call never
  starts or stops anything. The app decides this, not a model.
- The place is the spoken one, else the city of the menu item «Город для
  погоды…» (file `weather-city`). With neither, the app opens Chrome with
  no place, so the browser shows its own local weather, and asks for a city.
  There is no CoreLocation and no IP lookup.
- Detection is local (`detect.rs`): at most 12 words, with a weather word and
  a cue word, or at most 3 words. The weather waits for the final turn.
  A forecast word needs a cue. A past word («была», "was") rejects.
  A stop holds only a stop phrase and fillers («ну всё, хватит»).
  No line of `tests/it/corpus.txt` may start a command: add each false accept.
- The list of actions is the constant `ACTIONS` in the core crate, and a test
  fails when it changes. A new action needs a review of what it can reach.
  The browser adapter opens only `https://` addresses.
- Each command is a row in `command_audit` of the journal file. A weather
  request is also a note of kind `task`: `done` if the app spoke, else `archived`.
- After the forecast, the app can walk the page (`screen.rs`). The model
  only clicks. The app scrolls, because the model scrolled 0 of 5 times.
  A point outside the window that the app opened is refused. A run has 30
  actions and 2 minutes at most. `stop` ends it. Each action is an audit row.
- The requests use `/usr/bin/curl` with fixed arguments, and a stop kills it.
  The speaker is `Speaker` from `speech-out-contract`.

## Connect to Claude

The right-click item «Подключить к Claude…» has 3 choices. Each one asks the
user first. The app never edits `claude_desktop_config.json` or any other
config of another app. The module is `connector`.

- Claude Desktop: the app writes an MCP Bundle (`.mcpb`, manifest 0.3) to
  `connector/` in the data folder and opens it. Claude Desktop shows its own
  install dialog. The bundle holds `manifest.json` and the shim `server/run`
  (runs the app binary with `mcp`), which the app writes at each click.
- Claude Code: the app asks `claude mcp get <name>`. It adds the server with
  `claude mcp add --scope user --transport stdio <name> -- <binary> mcp`. If
  the name exists for another program, it removes that entry first.
- «Скопировать инструкцию»: a text with the JSON block
  `{"command": "<binary>", "args": ["mcp"]}` and the `claude mcp add` line.
- The server names are `agent-communicator` (release) and
  `agent-communicator-dev`, so they never replace each other.
- Check a bundle: `npx -y @anthropic-ai/mcpb validate manifest.json`.

## Note taker

The notes form a knowledge base of JSON notes with a fixed schema. The
schema is `NOTE_SCHEMA` in `voice-notes-contract`, and the MCP tools publish it
as their output schema. A note has a `kind` (fact, idea, insight, decision,
task, question, person, event, quote or resource), a summary, entities, tags,
links with a relation, a status, a pin and a revision.

- The note taker picks the kind and writes the words. The server fills
  `source` (type, app, channel and times) from the turns. The table of app
  names is `APPS` in the `voice-notes` core crate: add an app there when the
  user plays sound from it.
- Before it writes, the note taker searches, and it updates a note on the same
  topic. It joins related notes with `link_notes`.
- A user edit sets `locked`. An agent cannot change the words of a locked
  note, only its tags, links, state and pin.
- The store keeps one JSON document for each note in `note_docs`, with
  index tables and full-text search. To change the model, change the types in
  `voice-notes-adapters` and `agent-gateway-adapters` (`wire.rs`) together,
  then run `UPDATE_NOTE_SCHEMA=1 cargo test -p voice-notes-adapters schema`.
  A test fails if the two copies or the published schema differ.
- The old tables of versions 1 and 2 stay in the file as `notes_legacy` and
  `links_legacy`.

The app can run the user's own Claude Code as a note taker. It uses the
login of the user and never handles a login or a token.

- The right-click item "Заметки Claude" turns it on. The first time, an
  alert asks for consent. Claude never starts without it. The file
  `note-taker/switch.json` in the data folder holds the switch and the consent.
- The prompt file (`--append-system-prompt-file`) comes after the default
  system prompt of Claude Code. The stable text comes first and the consumer
  name last, so the cached prefix stays the same.
- The app starts one long `claude -p` run with the model `haiku`. It sends
  one message for each batch of new turns, and the agent ends the batch with
  the tool `report_batch`. The app checks the report, then moves the cursor
  `note-taker`. If the server refused every note write, the cursor stays.
  The dev app logs the stream in `note-taker/stream.log`.
- The agent can call only our MCP tools. It has no built-in tool. The app
  starts our server as `agent-communicator mcp --note-taker`, which offers
  no `ack` and no `wait_for_transcripts` and adds `report_batch`. The
  working folder `note-taker/empty` is empty, so no project file loads.
- The app starts a new run after 10 batches, 20 000 tokens or 30 minutes.
  After a crash it waits 2 s, then longer.
- A `rate_limit_event` with the status `rejected` pauses the run until
  `resetsAt`, for 6 hours at most. A turn whose whole answer is a limit
  notice also pauses it (`refusal` in `note-taker` core). «Prompt is too
  long» starts a new run. None of these moves the cursor. A turn that ends
  without `report_batch` moves no cursor either.
- Tests use stub scripts, and one pins the whole argv of `claude`. Never run
  the real `claude` in a test.
- A new agent note with the kind and the title of a note from the last day
  updates that note instead (`duplicate.rs` in `voice-notes` core).

## Stalls and the dev log

- The engine sends a sentence end 0.24 s before the last words.
  `TurnAssembler` closes the turn with those words, or `settle` does after 0.8 s.
- The controller reopens a channel when the device stopped its stream
  (`AudioSource::failed`), or after 3 s with no audio. A failed open waits
  10 s, and a denied permission is not tried again. A slow recognizer is not silence.
- The microphone hears our own voice. `EchoSpeaker` tells `Echo` when speech
  plays. A turn of an `input:*` channel that overlaps it, plus 0.3 s, is
  dropped: no row, no note, no command. Its words still go to the commands as
  partials, so «стоп» works. A headset gets the same guard.
- The dev app writes `voice.log` (rotates at 128 KiB). Times are milliseconds
  since the epoch: `date -r <seconds>`.
- Never test in the user's dev app or its data folder. Run a test copy
  (`test_copy.rs`, `live-audio.md`): it plays each 16 kHz mono `.wav` moved
  into `AGENT_COMMUNICATOR_DEV_AUDIO` as `input:dev-mic`.

## Tests

- `mise run check:test` uses fake audio and a fake engine.
- `mise run check:asr` runs the real model on speech from `say`.
- `mise run live:audio` tests the real capture path (`live-audio.md`).
