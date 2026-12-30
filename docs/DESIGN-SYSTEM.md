# Design system

How the desktop interface is put together: where each decision lives and what to reach for when you add a screen. The goal is a dense, quiet window where the content is the brightest thing and one color says what is active.

## Where things live

| File (`apps/orbit/src/`) | What it decides |
| :--- | :--- |
| `theme/tokens.rs` | Tokens: colors resolved from the TOML theme, type scale, spacing, radii, fixed dimensions, motion times, elevation |
| `theme.rs` | Widget styles built from the tokens. A screen uses these and never writes a color |
| `motion.rs` | The four movements: dialog coming in, hover fill, sliding selection, home picture |
| `ui.rs` | Shared pieces: key caps, dialogs, quick lists, list rows, section labels, empty states |
| `settings_ui.rs` | Settings pages: groups, cards and option rows |
| `horizon.rs` | The planet behind the home screen, painted from the theme colors |

## Color

Neutrals carry the layout and one accent carries meaning. The default theme, **Orbit Obsidian**, never uses pure black.

| Layer | Obsidian | Used for |
| :--- | :--- | :--- |
| Chrome | `#0a0b0e` | Top bar, rail, status strip |
| Well | `#0d0e12` | Text fields, tracks, code: sunken |
| Sidebar | `#0e0f13` | Side column of dialogs |
| Canvas | `#111217` | Terminal, editor, pages |
| Raised | `#191b21` | Dialogs, menus, cards that stand out |
| Raised, hovered | `#1f2128` | Controls under the pointer |
| Hairline | `#1e2026`, `#23252c`, `#333640` | Dividers, card edges, control edges |

| Ink | Obsidian | Used for |
| :--- | :--- | :--- |
| Primary | `#f2f3f6` | Titles, content, the active item |
| Secondary | `#b4b7c1` | Inactive items, section names |
| Muted | `#868a96` | Metadata, hints, counts |

The three inks read as 100%, 65% and 40% of emphasis while keeping at least 4.5:1 on every surface (see [CONTRAST-AA.md](CONTRAST-AA.md)).

| Role | Obsidian | Meaning |
| :--- | :--- | :--- |
| Accent | `#7390ff` | Focus, current selection, primary action |
| Success | `#42cb8e` | Finished, added |
| Warning | `#efb655` | Waits for you |
| Danger | `#fb6470` | Failed, removed, destructive |

Every theme, built-in or yours, goes through the same tokens. [THEMES.md](THEMES.md) has the file format.

## Depth

`Elevation` has four steps: `Well`, `Card`, `Raised` and `Overlay`. Each step is a slightly lighter fill with a 1 px hairline. Only `Overlay` casts a shadow. Build a surface with `surface(&tokens, Elevation::…, radius)`.

## Type

Inter for the interface, JetBrains Mono for code. Sizes come from `type_scale` and nowhere else: 10, 11, 12, 13, 14, 15, 18, 22 and 28 px. Prefer ink and weight over size to show hierarchy: a title is semibold in primary ink, a description is regular in muted ink.

Digits are tabular in the whole interface, so times, costs and counts line up and do not shift while they change. iced 0.13 has no OpenType features, so the embedded Inter maps the digits to their tabular glyphs. `scripts/build-ui-fonts.py` rebuilds the files.

## Space and corners

Spacing sits on a 4 px grid: `space::XS` 4, `SM` 8, `MD` 12, `LG` 16, `XL` 24, `XXL` 32, `HUGE` 48, with `XXS` 2 for what sits inside a control. Corners follow the radius of the theme: `radius_sm()`, `radius_control()`, `radius_lg()` and `radius_overlay()`.

## Motion

| Token | Time | What moves |
| :--- | :--- | :--- |
| `HOVER` | 120 ms | Fill under the pointer |
| `GLIDE` | 160 ms | The selection, from one item to the next |
| `REVEAL` | 180 ms | A dialog: the veil fades and the card settles 10 px |
| `UNVEIL` | 900 ms | The home picture, once |

Motion changes fills and floating layers, never the layout. A widget asks for frames only while something moves, so an idle window draws nothing. *Settings > Appearance > Reduce motion* puts everything in its final place at once.

## Keyboard first

- `ui::keys("Ctrl+K", tokens)` draws one cap per key. `ui::hints(tr("Enter: Abrir"), tokens)` turns a catalog hint into a cap and its action.
- A list that answers to the arrows shows its selection with the accent fill, and what `Enter` does.
- The pane with the keyboard has an accent line under its header.
- Secondary controls (close, unlink, reveal) appear on hover, and always on the current item. Their space is reserved, so nothing shifts.

## Recipes

- **Dialog**: `ui::dialog(card, top, tokens)` over `ui::backdrop(close)`. Set the card with `theme::palette_card`.
- **Quick list** (field, results, keys): `ui::command_field` and `ui::command_card`.
- **Side list row**: `ui::list_row(content, active, message, tokens)`, under `ui::section(label, trailing, tokens)`.
- **Empty screen**: `ui::empty_state(icon, title, body, actions, tokens)`. Say what the screen is for and offer the next step.
- **Settings**: `settings_ui::group(title, rows, tokens)` for options, `settings_ui::panel` for a card with its own arrangement.

## Performance rules

- Style functions run for every widget at every draw. They only read tokens, which are `Copy`, and `tokens_from_theme` answers with a pointer comparison.
- Heavy drawing happens once and is kept: the home picture is painted outside the interface thread and reused until the theme or the window changes.
- No allocation in `draw` of a widget in `motion.rs`.
