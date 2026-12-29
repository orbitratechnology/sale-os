# Design

How Sale OS looks and moves, and why. It is written for the person at the till: they do the same
thing two hundred times a day, often standing, often while talking. Everything here serves three
questions they ask without reading: *what is on the bill, what does it come to, what do I press?*

The values live in code, so this file says what they are for:

| What | Where |
|---|---|
| Colours, light and dark | `apps/pos/theme.json` |
| Tones, tints, shadows, pace, sizes of controls | `apps/pos/src/ui/tokens.rs` |
| Movements | `apps/pos/src/ui/motion.rs` |
| Components | `apps/pos/src/ui/`; look at them with `cargo run -p pos-app -- --gallery` |

Screens never write a colour or a bare text; `apps/pos/tests/style.rs` checks it.
`apps/pos/tests/colour.rs` checks that words can be read on what they stand on, and that the tints
stay apart, also for colour-blind people.

## Colour

Most of a screen is quiet: white surfaces on a slightly cool page. Colour is spent on four jobs,
and each job keeps its colours to itself.

| Job | Colour | Never for |
|---|---|---|
| "This is the thing to press, this one is chosen" | Blue (`primary`, `selected`, `ring`) | Decoration |
| Money comes in: Pay, New sale, the change due, "done" | Green (`pay`, `positive`) | Other buttons |
| Something needs a look, or went wrong | Amber (`warning`), red (`destructive`) | Decoration |
| "This kind of thing" | Eight tints: slate, blue, teal, green, amber, clay, rose, violet | Any state |

- One filled button per view: the thing most people came to do.
- A state is always a sign, a word and a colour together (`ui::state`, `Column::state`), so it
  reads without colour. A plain state ("OK") has none of them.
- A tint has a soft background and an ink. They only appear together, as an icon on its square.

## Icons and pictures

- All icons are [Lucide](https://lucide.dev), one weight. In `icons.rs` they have the name of what
  they show.
- An icon stands beside a word, not in its place. The few buttons without a word (close, back,
  hide the sidebar) are the ones every program has, and have a name for screen readers and a tip.
- One thing has one icon everywhere: Products in the sidebar, on its page and in the commands.
- Every product has a picture. The first of these that says something wins:
  1. its photo,
  2. the icon and colour chosen for it,
  3. those chosen for its category, or the category above,
  4. a word in its name, then in its category's name, in English, Sinhala or Tamil,
  5. a general icon for goods or a service.
- The picture has a fixed place and size (28 in tables, 40 on the bill, 56 on tiles), so names line
  up whether there is a photo or not. Screen readers skip it: the name is beside it.
- Photos stay on the till that took them and are in its backups, those in the cloud too. Icons and
  colours go to the other tills. The web back office shows the product's own icon or the one its name gives; it does not
  follow a category's.

## Space and alignment

- Steps of 4: 4 between an icon and its word, 8 inside a group, 12 between controls, 16 between
  groups, 24 between sections.
- Pages, panels and dialogs start 20 from their edge; a card has 16 inside.
- Every page is `ui::page`: icon and title on the left, the actions on the right with the main one
  last, then a row to search and filter, then the content. Text starts on the same line in all.
- Words align left; amounts and quantities align right, in figures of one width.
- A form is no wider than 720, so a label and its field stay together.
- Controls are 32 high with a mouse, 44 on iOS and 48 on Android; rows are 36 and 52.

## Depth

A page is flat. Lists, tables and settings are parted by a line or a change of background. A
shadow says "this lies on top":

| | Used for |
|---|---|
| Resting | A product tile, a chosen switch: something to press that lies on the page |
| Floating | Menus, search results, notices, the note at a chart's point |
| Dialog | Dialogs, over a dimmed page |

## Motion

It points at what changed, after it changed. Nothing waits for it: the next scan or key counts
while something still moves. Only position, size, opacity and colour move, and with "reduce motion"
set in the system nothing does.

| Movement | When | How long |
|---|---|---|
| A button gives way | It is pressed | 120 ms |
| Colours ease | The pointer comes or goes, another item is chosen | 120–180 ms |
| A menu grows from 97% out of its button | It opens | 120 ms |
| A dialog fades in | It opens | The system's |
| A line slides up into place, on a tint | It came onto the bill | 240 ms |
| The total pulses once | It changed; the new figure is there at once | 240 ms |
| The change slides up | The sale is paid | 240 ms |
| The search field shakes its head | The code or name is not known | 240 ms |
| A notice slides in | Something was done, or failed | 180 ms |

Do not add one without a row here, and a reason why the eye should go there.

## The till

- The bill is on the right, the total under it and Pay in the corner, always. While paying, the
  payment takes the place of the bill and the bill that of the items; after paying, *New sale* is
  where Pay was.
- Items stand on the left, on the shop's quick items. A shop that only scans hides them with
  `Shift+F2`, and the till remembers.
- One press adds an item. A number on its tile says how many are on the bill.
- Every step has a key ([docs/keyboard.md](docs/keyboard.md)), written on its button. A key never
  changes its meaning.
- The cash buttons offer the exact amount and what people hand over for it, the next single note
  among them.
- A notice covers neither Pay, the lock nor the scan row.

## Before a screen is done

- [ ] What the person came for is the first thing they see, and one press away.
- [ ] It works with the keyboard alone, the focus can be seen, and a scan is heard after every press.
- [ ] Light and dark; 1366×768, a narrow window, a tablet, a phone.
- [ ] English, Sinhala and Tamil: words wrap and are not cut where they matter.
- [ ] Empty, loading and failed each say what to do next.
- [ ] Nothing is said by colour alone.
