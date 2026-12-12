# Notes feed

The notes feed is a Liquid Glass panel next to the button. The module is
`notes-feed`: the rules are in its core crate and the panel is in
`notes-feed-adapters`.

- Hover on the button shows the satellite: a glass orb, a third of the
  button. It shows no number: its tooltip has the count for today and the
  newest title. It parks on the side with more free screen space, a third
  of a button side away from the glass, so a pulse still flies free.
- The orb circles the button while the pointer is on the button, and while
  it shows by itself. Off the button during a hover it rests where it is, so
  the pointer can catch it. Under Reduce Motion it always rests. One Core
  Animation keyframe animation moves it, so the app's thread stays idle.
- The orb never leaves the visible screen. Where its circle would cross an
  edge, it swings on the part that stays on the screen and turns back
  softly at each end (`Orbit::free_arc` and `bounce` in core). The arm of
  the pulses swings with it.
- The button's glass and the orb are not perfect circles: their edge
  wobbles slightly and slowly, with 3 low harmonics on the radius
  (`edge_frames` in `button-look` core). The edge only dips inward. Both
  use the same frames and start their loop on the same beat of the clock,
  so they move as one family. The orb dips twice as deep, since it is a
  third of the size. A mask with one keyframe animation at 15 frames a
  second moves each. Under Reduce Motion the edge holds its first frame.
- The orb is the first of a family of satellites: the button's clear glass
  with the button's colors at rest as its tint, and a still mark in the
  button's white line with its shadow. Each satellite has its own mark
  (`Mark` in core). The feed's mark is 3 lines of a list (`FEED_MARK`). The
  mark never moves or changes its shape.
- `button_look::satellite` takes the colors, the line and the loop tempo
  from the look, and the app passes them to the feed as `SatelliteLook`.
- The satellite and the full panel follow the button. The button tells each
  move, at each step of a drag, and each change of screen. The orb parks
  again on the side with more free space there.
- The satellite window lets clicks through, except while the pointer is on
  the orb. Event monitors find the pointer on the orb. They run only while
  the satellite or the full panel shows.
- Hover on the orb for 0.2 s, or a click on it, grows the full panel out of
  the orb. The satellite hides 0.4 s after the pointer leaves both the
  button and the orb.
- The full panel is small, like a notification group: 340 × 440 pt, at
  least 300 × 280 pt. It has no title bar, so no traffic lights.
- The panel grows in 0.2 s and never blocks the app's thread. It lays out
  its content at full size first, and it builds 10 rows before it shows and
  the rest in batches after. It builds the cards again only when the notes,
  the filter, the note taker or the day changed. Measure the open time
  before and after a change to this path.
- The full panel hides 0.4 s after the pointer leaves it and a 16 pt
  margin. The button beside it counts as on it, and a pressed mouse button,
  as in a resize, keeps it. A panel that the menu item «Лента заметок» or
  the shortcut ⌃⌥N opened waits until the pointer has been on it once.
- The dash in the corner, Escape and a click outside the panel collapse it.
  The dash and the magnifier have a 28 pt hit target, a heavy glyph on a
  soft circle that grows stronger under the pointer, and the hand cursor.
- The search shows only when it is needed: the magnifier, ⌘F or any typed
  text opens it in place of the heading. Escape closes it, then the panel.
- The feed shows the newest notes first, in day groups. Search uses the
  full-text index. The chips filter by kind, by source and by pin.
- A card starts folded: the title, the source line, the play button and the
  chevron. Expanded, it shows the summary, the body, the entities, the tags,
  the links, «Источник» and the actions.
- The play button reads the title and the body aloud through the `Speaker`
  trait of `speech-out-contract`. Only one note plays at a time. Without a
  speaker the button hides. Under Reduce Motion the progress ring stays
  hidden.
- The panel reads the revision of the store each second, only while it
  shows. A hidden panel runs no timer.
- Liquid Glass does not draw offscreen. To draw the panel to a file, run
  `cargo run -p app -- --snapshot <dir>`: it uses a solid fill, and a gray
  disc with the button's figure stands in for the button, at its real size.
  The `satellite-*` files show the satellite beside it in each state of the
  app's work, with frames of each motion. `satellite-cycle-01` to `-12` are
  one pulse of the beat, from the shed to the landing. The stand-in's
  figure throbs as the button's does.

## Activity signals

The satellite shows that the app works, with motion and no text. The voice
input and the note taker tell a `Happening` to the `ActivitySink` port of
`notes-feed-contract`. The rules are `Activity` in `notes-feed` core.

The satellite speaks in pulses that the button's figure sheds. No path
stays on screen: only the packet moves.

1. The figure throbs: it swells and its line grows bolder. A fine point
   of light grows on the figure's line, on the side of the orb.
2. The packet runs out to the edge of the glass and flashes a hairline
   ring there as it crosses it.
3. It flies free on a soft arc like a comet, swells and dims twice, with
   a long soft tail of 14 grains that taper and fade. It turns from the
   first to the last color of the button's lit gradient.
4. It shrinks into the orb: a ring opens from the mark to the edge, and
   the glass glows for a moment.

- The beat: while the satellite shows, the figure sheds a pulse at the
  tempo of the button's loop (`beat_seconds`), and the tint breathes with
  it, at its strongest as the pulse lands. A loop over 2.4 s gives 2 or 3
  beats in each cycle. The tint's gradient sways slowly over 8 beats.
- The kinds are `Emit` in core: the size, the brightness and the throb of
  each.
- The figure is the button's. The satellite asks the button for each
  throb with a `Shed` (`notes-feed-contract`), and the app passes it to
  the button as a `Throb` (`button-look-contract`). Both start their
  animations at the same time on the clock of Core Animation, so they
  play in step. The satellite's window is one level above the button, so
  the packet shows over the glass.
- While the user listens, or a batch is in flight, the satellite shows by
  itself and circles the button.
- A partial sheds a small pulse with a light throb: at most 10 a second.
  It only makes the glass glow a little. A committed turn sheds one big
  pulse with a strong throb.
- While the agent works the beat is twice as fast, at most one beat in
  0.8 s. A written note sheds a pulse in the color of the note's kind. It
  blooms: a ring and a glow of that color open behind the white mark. A
  batch with nothing to keep grays the mark for a moment.
- A failure or a limit pause shows a dim amber dot and dims the mark until
  a batch ends well.
- The packets ride an arm layer that turns about the button's middle, in
  the same transaction as the orbit, so a packet always reaches the orb.
  Each beat is one set of repeating keyframe animations at 30 frames a
  second, added at once so the parts stay in step. The app runs no timer.
- Each grain is a small fixed disc whose position and fill are the
  keyframes, so the render server builds no path while it flies. The art
  keeps the keyframes of each kind of pulse until the aim, the size or the
  look changes, so a pulse builds nothing on the main thread. The mark's
  shadow has its own path, so it needs no offscreen pass.
- To profile the motions, run a test copy with
  `AGENT_COMMUNICATOR_GHOST=0.01`: its windows have that alpha, so the
  render server draws them and the user does not see them. The remote
  command `signal` tells it a happening with no audio (`remote.rs`).
  Record with `xctrace` for a fixed time, then check that it has stopped.
- The curves of every motion are in `notes-feed` core (`throb`, `packet`,
  `tail`, `edge_flash`, `landing`, `breath`, `bloom` and `settle`).
- Under Reduce Motion the satellite stays still: no orbit, no beat, no
  packet and no throb. The tint stays at the button's alpha, and a turn, a
  bloom or a settle is a short tint of the mark.
- The dev app logs each happening and its cues as `activity` lines in
  `voice.log`.
