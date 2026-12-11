# Notes feed

The notes feed is a Liquid Glass panel next to the button. The module is
`notes-feed`: the rules are in its core crate and the panel is in
`notes-feed-adapters`.

- Hover on the button shows the satellite: a glass orb, a third of the
  button. It shows no number: its tooltip has the count for today and the
  newest title. It parks on the side with more free screen space.
- The orb circles the button while the pointer is on the button, and while
  it shows by itself. Off the button during a hover it rests where it is, so
  the pointer can catch it. Under Reduce Motion it always rests. One Core
  Animation keyframe animation moves it, so the app's thread stays idle.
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
  app's work, with frames of each motion: `satellite-pulse-*` for a pulse on
  its way and `satellite-land-*` for its landing.

## Activity signals

The satellite shows that the app works, with motion and no text. The voice
input and the note taker tell a `Happening` to the `ActivitySink` port of
`notes-feed-contract`. The rules are `Activity` in `notes-feed` core.

The satellite speaks in pulses. A pulse is a short line of light that
leaves the edge of the button's figure, flows along an arc to the orb and
turns from the first to the last color of the button's lit gradient. It
lands in the orb: a ring opens from the mark to the edge, and the glass
glows for a moment.

- The beat: while the satellite shows, a pulse leaves the button at the
  tempo of the button's loop (`beat_seconds`), and the tint breathes with
  it, at its strongest as the pulse lands. A loop over 2.4 s gives 2 or 3
  beats in each cycle. The tint's gradient sways slowly over 8 beats.
- While the user listens, or a batch is in flight, the satellite shows by
  itself and circles the button.
- A partial sends a faint pulse that fades on the way: at most 10 a second.
  A committed turn sends a bright pulse that lands.
- While the agent works the beat is twice as fast, at most one beat in
  0.8 s. A written note blooms: a ring and a glow in the color of the
  note's kind open behind the white mark. A batch with nothing to keep
  grays the mark for a moment.
- A failure or a limit pause shows a dim amber dot and dims the mark until
  a batch ends well.
- The pulses ride an arm layer that turns about the button's middle, in
  the same transaction as the orbit, so a pulse always reaches the orb.
  Each beat is one set of repeating keyframe animations at 30 frames a
  second, added at once so the parts stay in step. The app runs no timer.
- The curves of every motion are in `notes-feed` core (`travel`,
  `landing`, `breath`, `murmur`, `bloom` and `settle`).
- Under Reduce Motion the satellite stays still: no orbit, no beat and no
  pulse. The tint stays at the button's alpha, and a turn, a bloom or a
  settle is a short tint of the mark.
- The dev app logs each happening and its cues as `activity` lines in
  `voice.log`.
