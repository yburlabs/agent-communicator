# Voice input

One click on the button listens to every audio channel. The next click
stops. The app keeps only text, never audio.

## Channels

- A channel is an input device (`input:<device uid>`) or an app that plays
  sound now (`output:<bundle id>`, such as `output:com.google.Chrome`).
  Old journal rows can have `output:system`, which was all sound together.
- An app channel is a Core Audio process tap on the processes of the app.
  The helper processes of a browser share the channel of the browser. The
  tap has no input device, so it never opens a microphone. The sound still
  plays. The app never taps its own process.
- The app never recognizes music. For a music app (the list is `MUSIC_APPS`
  in `dictation` core) it opens no source and no `asr-worker`. When the music
  stops, or the user stops listening, it writes one journal row with the
  engine `event:music`: the app in `channel`, the start and the end. A spell
  shorter than 30 seconds is not recorded.
- Each channel has its own audio source and its own `asr-worker` process.
- A turn ends at the end-of-turn event. It also ends at a commit once its
  final words span 25 seconds or 120 words, and after 2.5 seconds of audio
  with no event. The audio is the clock (`TurnAssembler::tick`).
- Every 2 seconds the app reads the list of channels. A new device or a
  new app that plays sound opens its channel. A removed device or an app that
  stops playing closes its channel. The others keep running.
- Each journal row has the `channel` column. Use it to tell the user from the
  other side of a call.

## Bluetooth headsets

- The app does not open the microphone of a Bluetooth device. Opening it
  makes macOS switch the headset to the call profile: mono sound, lower
  quality, own volume.
- The system output channel still hears what the headset plays.
- The menu item "Микрофон Bluetooth-наушников" turns Bluetooth microphones
  on. It is off by default. The file `bluetooth-input` in the data folder
  holds the choice.

## Files

- The journal is `transcripts.sqlite` in
  `~/Library/Application Support/<bundle id>/`. The dev app and the release
  app have different bundle ids, so they have different journals.
- The models are in `Contents/Resources/models/`. `mise run models:fetch`
  downloads them and checks their sha256 from `models.toml`.

## Try it

1. Run `mise run app:install`.
2. Click the button. Allow the microphone, and allow the system audio
   when macOS asks.
3. Speak, or play a video. Click the button again.
4. Show the last 10 turns with the commands below.

```sh
dir=~/Library/Application\ Support/com.yburlabs.agent-communicator.dev
sqlite3 -readonly "$dir"/transcripts.sqlite \
  "select seq, channel, text from utterances order by seq desc limit 10"
```

To ask for the permissions again, run
`tccutil reset Microphone com.yburlabs.agent-communicator.dev` and
`tccutil reset AudioCapture com.yburlabs.agent-communicator.dev`.

## Agents

The app is also an MCP server: `agent-communicator mcp` serves the journal
and the notes on stdin and stdout. The `voice-notes` skill tells agents how
to use the tools. The server reads the data folder of its own app.

To register the dev app in Claude Code, run this command:

```sh
app="$HOME/Applications/AgentCommunicator Dev.app/Contents/MacOS"
claude mcp add agent-communicator-dev -- "$app/agent-communicator" mcp
```

## Voice commands

The app runs exactly 2 commands, and nothing else. The module is
`voice-commands`.

- «Покажи погоду» («какая погода в Казани», "what's the weather in London"):
  the app opens Chrome on a fixed Google weather address, gets the forecast
  from Open-Meteo, and speaks one sentence in the language of the request.
  There is no approval bubble.
- «Стоп» («остановись», «хватит», «не делай этого», "stop"): the app cancels
  the running and waiting actions and silences the speaker. It reacts to
  partial words, so it needs about 1 second. A second stop within 2 s is ignored.
- A command comes only from an `input:*` channel. A video or a call never
  starts or stops anything. The app decides this, not a model.
- The place is the spoken one, else the city of the menu item «Город для
  погоды…» (file `weather-city`). With neither, the app opens Chrome with
  no place, so the browser shows its own local weather, and asks for a city.
  The app sends no location. No CoreLocation and no IP lookup.
- Detection is local (`detect.rs`): at most 12 words, with a weather word and
  a cue word, or at most 3 words. The weather waits for the final turn.
  A forecast word needs a cue, and a past word («была», "was") rejects.
  A stop holds only a stop phrase and filler words («ну всё, хватит»).
  `tests/it/corpus.txt` of the core crate holds ordinary speech. No line of
  it may start a command: add a line when a real false accept appears.
- The list of actions is the constant `ACTIONS` in the core crate, and a test
  fails when it changes. A new action needs a review of what it can reach.
  The browser adapter opens only `https://` addresses.
- Each command is a row in the table `command_audit` of the journal file. A
  weather request is also a note of kind `task`: `done` if the app spoke,
  else `archived`.
- The requests use `/usr/bin/curl` with fixed arguments, and a stop kills it.
  The speaker is `Speaker` from `speech-out-contract`.

## Connect to Claude

The right-click item «Подключить к Claude…» has 3 choices. Each one asks the
user first. The app never edits `claude_desktop_config.json` or any other
config of another app. The module is `connector`.

- Claude Desktop: the app writes an MCP Bundle (`.mcpb`, manifest 0.3) to
  `connector/` in the data folder and opens it with Claude Desktop. Claude
  Desktop shows its own install dialog. The bundle holds `manifest.json` and
  the shim `server/run`, a shell script that runs the app binary with `mcp`.
  The app writes the shim at the time of the click, so the path is current.
- Claude Code: the app asks `claude mcp get <name>`. It adds the server with
  `claude mcp add --scope user --transport stdio <name> -- <binary> mcp`. If
  the name exists for another program, it removes that entry first.
- «Скопировать инструкцию»: a text with the JSON block
  `{"command": "<binary>", "args": ["mcp"]}` and the `claude mcp add` line.
- The release app is `agent-communicator` and the dev app is
  `agent-communicator-dev`, so they never replace each other.
- To check a bundle offline, run `npx -y @anthropic-ai/mcpb validate
  manifest.json` on an unpacked copy. Run it from a scratch folder, not the repo.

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
- The app starts a new run after 10 batches, 20 000 tokens of context or
  30 minutes. After a crash it waits 2 s, then longer. A rate limit pauses it.
- A `rate_limit_event` with the status `rejected` pauses the run until
  `resetsAt`, for 6 hours at most. A turn whose whole answer is a limit
  notice also pauses it (`refusal` in `note-taker` core). «Prompt is too
  long» starts a new run. None of these moves the cursor. A turn that ends
  without `report_batch` moves no cursor either.
- A test pins the whole argv of `claude` with a stub script.
- A new agent note with the kind and the title of a note from the last day
  updates that note instead (`duplicate.rs` in `voice-notes` core).
- Tests use stub scripts. Never run the real `claude` in a test.

## Stalls and the dev log

- The engine sends the end of a sentence 0.24 s into the pause and the last
  words 0.24 s later. `TurnAssembler` closes the turn with those words. If
  they never come, `settle` closes it from the live text after 0.8 s of audio.
- The controller reopens a channel if the device stopped its stream
  (`AudioSource::failed`, set by the cpal error callback) or gave no audio for
  3 s. It tries a failed open again after 10 s, but never after a denied
  permission. A slow recognizer does not count as silence.
- The dev app writes `voice.log` in its data folder (128 KiB, then
  `voice.log.1`): channels opening and closing, sick channels, slow recognizer
  pushes, events, turns, the spoken text and each stop. Times are
  milliseconds since the epoch: `date -r <seconds>`.
- To test with no microphone, make the folder `dev-audio` in the data folder
  of the dev app and restart it. The app then listens to one fake channel,
  `input:dev-mic`, and plays each `.wav` file (16 kHz mono) that you copy in.
  The file `dev-no-browser` makes the weather command log the address
  instead of opening Chrome. Remove both, and restart, to use the real mic.

## Tests

- `mise run check:test` uses fake audio and a fake engine.
- `mise run check:asr` runs the real model on speech from `say`. Run it
  when you change the engine, the model or the protocol.
