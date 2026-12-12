# Live audio test

`mise run live:audio` tests the real capture path on this Mac. CI has no
audio, so `check` does not run it.

## When to run it

- Run it before you open or update a pull request that changes capture,
  taps, channels, turns or the echo guard.
- Paste its `PASS` lines in the "How I checked it" section of the pull
  request. A pull request with such a change merges only with them.
- If it fails, fix the cause. Do not change a check to make it pass.

## What it does

The task builds the dev bundle, then runs `agent-communicator live-audio`
from it (`apps/app/src/live_audio.rs`). The test takes about 45 s.

1. Capture: a test copy listens to every channel. `afplay` plays speech
   from `say`, 10 s of silence and more speech, at volume 0.05.
   - The player has one channel, `output:pid:<pid>`, from open to close.
   - The channel opens within 1.5 s of the start of the sound, and the
     speech has no silent head, so the first words are heard.
   - No channel opens the aggregate of our own tap.
   - The turns hold at least 70 % of the words of each part.
   - Stop closes every channel.
2. Echo: a test copy with the fake microphone and the silent speaker speaks
   a text. Speech on the fake microphone during it is dropped as echo. The
   same speech after it is a turn.

## How it stays away from the user

- Each test copy is the dev bundle started by `open` with its own data
  folder in a new temporary folder (`test_copy.rs`). It shows no window and
  does not take the shortcut.
- macOS counts the copy as the dev app, so it uses the microphone and audio
  grants of the dev app and shows no permission prompt. The task fails at
  once if the bundle is signed ad hoc, which has no grants.
- A test copy, and only a test copy, taps a process with no bundle id, such
  as `afplay`. The user's copies never hear what the test plays.
- The copy takes commands from files in the folder that
  `AGENT_COMMUNICATOR_REMOTE` names (`remote.rs`): `listen`, `stop`, `say`
  and `signal`, which tells the satellite a happening with no audio.
- A passed run deletes its folder. A failed run keeps it and prints its path.

## What it does not cover

- A tap that gets no frames while the app stays in the list, as Chrome
  does on a paused video. `afplay` sends silent frames while it lives.
- A change that Core Audio does not report: the slow poll (10 s) finds it.
