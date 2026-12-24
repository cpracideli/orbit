# Vendored crates

Third-party crates that Orbit patches through `[patch.crates-io]` in the
workspace `Cargo.toml`. They are excluded from the workspace, so `cargo fmt`
and `cargo clippy` do not check them.

## iced_graphics 0.13.0

Copied from crates.io (checksum
`ba25a18cfa6d5cc160aca7e1b34f73ccdff21680fa8702168c09739767b6c66f`), MIT
license in `iced_graphics/LICENSE`.

In `src/damage.rs` (`group`), regions with a NaN or
infinite coordinate become the whole viewport, and the sort uses
`f32::total_cmp`. Without it, the software renderer (tiny-skia, used when there
is no GPU: remote desktop, virtual machines, some laptops) could panic with
"user-provided comparison function does not correctly implement a total
order" and close Orbit, for example when switching or opening tabs.

In the same function, regions that pile up on each other, or more than eight of
them, become a single one, so a scrolling terminal does not draw the same pixels
many times.

In the same file, `list` skips what is equal at the start and at the end of the
two lists. One more letter in the prompt of the terminal used to redraw
everything drawn after the text of the grid, such as the output cards.

In `src/text.rs`, `aligned` is new and `visible_bounds` uses it: text anchored at
its middle or right is moved to where it is drawn before it is cut to its clip.

In `src/text/paragraph.rs`, `Wrapping::None` works: iced 0.13 kept the value but
never handed it to the text engine, so labels meant to stay on one line were
broken in two, and words were cut letter by letter in narrow panels. A one-line
label that does not fit now ends in "…" (`shorten`).

`src/frame_stats.rs` is new and `src/text/cache.rs` records into it: how long
text shaping takes, for the `ORBIT_PERF` report.

## iced_wgpu 0.13.5

Copied from crates.io (checksum
`15708887133671d2bcc6c1d01d1f176f43a64d6cdc3b2bf893396c3ee498295f`), MIT
license in `iced_wgpu/LICENSE`.

Two changes in `src/window/compositor.rs`:

- On Windows, `with_backend` refuses a software adapter (WARP), so iced falls
  back to tiny-skia, about three times faster there. `ICED_BACKEND=wgpu` still
  forces WARP.
- It records the adapter and the time spent waiting for the previous frame in
  `iced_graphics::frame_stats`.

## iced_tiny_skia 0.13.0

Copied from crates.io (checksum
`c625d368284fcc43b0b36b176f76eff1abebe7959dd58bd8ce6897d641962a50`), MIT
license in `iced_tiny_skia/LICENSE`.

- `src/lib.rs` (`draw_geometry`): the clip bounds of a canvas are moved to window
  coordinates. Without it, shapes that needed clipping were cut against the
  window's corner and most icons disappeared.
- `src/layer.rs`, `src/engine.rs` and `src/primitive.rs`: when a canvas changes,
  only the shapes and texts that are different are drawn again. Each key typed in
  the terminal used to redraw the whole window.
- `src/engine.rs` (`draw_quad`) and `src/layer.rs` (`damage`): a shadow is cut to
  the region being redrawn and counts as part of its quad. Each small change over
  a panel with a shadow used to paint the whole shadow again, until the panel was
  black.
- `src/engine.rs` (`draw_primitive`): the bounds of a stroke include its width. A
  horizontal or vertical line has no area without it and was skipped, so icons
  such as "minus" were blank.
- `src/engine.rs` (`draw_quad`): a quad without width or height is skipped
  instead of stopping debug builds.
- `src/engine.rs` (`draw_text`): the bounds of a paragraph follow its alignment.
  Text inputs anchor their text at the middle, so its upper half disappeared when
  the redrawn region ended there, for example over the last line of a short file.
- `src/layer.rs` (`damage`, `canvas_text_bounds`): the text of a canvas that only
  moved is drawn again, and its bounds follow its alignment. The line numbers of
  the editor stayed where they were while the file scrolled.
- `src/text.rs` (`draw`): only the lines of an editor that show are drawn. The
  code editor holds the whole file inside a scrollable, and every line was drawn
  on each redraw.

## Removing them

iced 0.14 sorts the damage regions with `total_cmp` upstream. When Orbit moves
to it, check the other changes against the new version and remove these folders
and the patches.
