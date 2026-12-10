# Voice input

One click on the button listens to every audio channel. The next click
stops. The app keeps only text, never audio.

## Channels

- A channel is an input device (`input:<device uid>`) or everything that the
  Mac plays (`output:system`).
- Each channel has its own audio source and its own `asr-worker` process.
- Every 2 seconds the app reads the list of channels. A new device opens its
  channel. A removed device closes its channel. The others keep running.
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

## Tests

- `mise run check:test` uses fake audio and a fake engine.
- `mise run check:asr` runs the real model on speech from `say`. Run it
  when you change the engine, the model or the protocol.
