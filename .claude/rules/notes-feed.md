# Notes feed

The notes feed is a Liquid Glass panel next to the button. The module is
`notes-feed`: the rules are in its core crate and the panel is in
`notes-feed-adapters`.

- Hover on the button shows the satellite: a glass orb, a third of the
  button. It shows no number: its tooltip has the count for today and the
  newest title. It parks on the side with more free screen space.
- The orb circles the button while the pointer is on the button. Off the
  button, and always under Reduce Motion, it rests where it is. One Core
  Animation keyframe animation moves it, so the app's thread stays idle.
- The orb is a small copy of the button at rest: the same clear glass and
  tint, and the button's own figure as the same white line with its
  shadow. The figure drifts and turns slowly against the clock.
  `button_look::moon` makes it from the look, and the app passes it to the
  feed as `MoonFigure`.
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
  The `moon-*` files show the satellite beside it in
  each state of the app's work, with frames of each motion.

## Activity signals

The satellite shows that the app works, with motion and no text. The voice
input and the note taker tell a `Happening` to the `ActivitySink` port of
`notes-feed-contract`. The rules are `Activity` in `notes-feed` core.

- While the user listens, or a batch is in flight, the satellite shows by
  itself, parked. It does not orbit, so a spark can reach it.
- A partial ripples off the edge of the button: at most 10 a second. A
  committed turn sends one spark from the button to the orb.
- While the agent works, the figure gains petals or loops and drifts
  faster. A written note blooms, and its line takes the color of the
  note's kind for a moment. A batch with nothing to keep grays the line for
  a moment.
- A failure or a limit pause shows a dim amber dot until a batch ends well.
- The figure drifts and turns with Core Animation at 12 or 24
  frames a second. The app runs no timer for it.
- Under Reduce Motion the figure stays still: no ripple, no flight and no
  drift. A spark is a short tint of the line.
- The dev app logs each happening and its cues as `activity` lines in
  `voice.log`.
