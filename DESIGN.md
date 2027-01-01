# Design

How Sale OS looks and moves, and why. It is written for the person at the till: they do the same
thing two hundred times a day, often standing, often with a finger, often while talking.
Everything here serves three questions they ask without reading: *what is on the bill, what does it
come to, what do I press?*

In one line: **big product pictures on soft colours, white cards on a light grey page, one bold
action in the shop's own colour, and a bill that reads from an arm's length.**

The values live in code, so this file says what they are for:

| What | Where |
|---|---|
| Colours, light and dark | `apps/pos/theme.json` |
| Tones, tints, shadows, pace, sizes of controls | `apps/pos/src/ui/tokens.rs` |
| Movements | `apps/pos/src/ui/motion.rs` |
| Components | `apps/pos/src/ui/`; look at them with `cargo run -p pos-app -- --gallery` |
| The shop's own colour | `apps/pos/src/brand.rs` |
| What suits each kind of shop | `apps/pos/src/till/shop.rs` |
| What each field may hold | `apps/pos/src/ui/holds.rs` |
| Logos of other companies | `apps/pos/src/ui/brands.rs`, `apps/pos/assets/brands/README.md` |
| Checkout layouts | `apps/pos/src/till/checkout/layout.rs` |

Screens never write a colour or a bare text; `apps/pos/tests/style.rs` checks it.
`apps/pos/tests/colour.rs` checks that words can be read on what they stand on, and that the tints
stay apart, also for colour-blind people.

## Surfaces

- The page is light grey. What belongs together lies on it as a **white card** without a border and
  without a shadow: the contrast to the page is enough.
- Inside a card, parts are set apart by a soft grey **inset**, a dashed line or space. Never a card in
  a card.
- Corners: 24 for the bill and dialogs, 20 for cards, 14 for insets and pictures, 12 for buttons
  and fields, round for pills and steppers. What lies inside something round has a smaller corner,
  by about the space between them.

| Lift | Used for |
|---|---|
| None | Everything that lies on the page |
| Resting | The chosen part of a switch |
| Floating | Menus, search results, notices, the note at a chart's point |
| Dialog | Dialogs, over a dimmed page |

## Colour

Colour is spent on four jobs, and each keeps its colours to itself.

| Job | Colour | Never for |
|---|---|---|
| "Press this", "this one is chosen" | The shop's colour, blue until it picks one (`primary`, `selected`, `ring`) | Decoration |
| Money is in: paid, the change due, "ready", savings | Green (`positive`) | Buttons |
| Something needs a look, or went wrong | Amber (`warning`), red (`destructive`) | Decoration |
| "This kind of thing" | Eight tints: slate, blue, teal, green, amber, clay, rose, violet | Any state |

- One filled button per view: the thing most people came to do. At the till that is *Pay*.
- A state is always a sign, a word and a colour together (`ui::state`, `ui::badge`), so it reads
  without colour.
- The shop's colour comes from its owner: one of ten, its logo's, or one they mix. `brand.rs` makes the
  rest from it and moves it only as far as white words on it, and it on the page, can be read (4.5 and
  3 to 1). Green, amber, red and the tints never follow it: what they say must not depend on the shop.
- A tint has a soft background and an ink. Pictures stand on the soft background; the ink is for
  icons and letters on it.

## Type

Figtree, with Noto Sans Sinhala and Noto Sans Tamil. Sizes 12, 14, 16, 18, 20, 24 and 30; the total of
a sale is 40 or larger. Weights: regular for words, semibold for names, bold for amounts and titles.
Figures have one width, so a changing total does not shake.

## Pictures

- Every product has a picture. The first of these that says something wins:
  1. its photo,
  2. the picture and colour chosen for it,
  3. those chosen for its category, or the category above,
  4. a word in its name, then in its category's name, in English, Sinhala or Tamil,
  5. a general picture for goods or a service.
- The 169 pictures are Microsoft's Fluent emoji in 3D (MIT). They stand on their tint, about two
  thirds of its height. A photo fills the same place, so a shop can add photos one by one.
- Icons for actions are [Lucide](https://lucide.dev), one weight, with the name of what they show in
  `icons.rs`. An icon stands beside a word, not in its place; the few buttons without a word (close,
  back, plus and minus) have a name for screen readers and a tip.
- One thing has one icon everywhere.
- Photos stay on the till that took them and are in its backups, those in the cloud too. Pictures and
  colours go to the other tills. The web back office shows the product's own picture or the one its
  name gives; it does not follow a category's.

## Touch and reach

A till is a desktop with a mouse, a desktop with a touch screen, or a tablet. The same screens serve
all three:

| | Mouse | Finger |
|---|---|---|
| Button, field | 40 | 48 (44 on iOS) |
| Search, category, *Pay* and other main controls | 48 and more | 52 and more |
| Plus and minus | 36 | 44 |
| Row of a list | 48 | 56 |

- Phones and tablets have finger sizes. A computer gets them the first time its screen is touched, or
  by *Settings → This device → Large touch targets*.
- What is pressed all day is near the hands: the bill with *Pay* in the bottom corner, at the side
  the shop chooses; items next to it. What is seldom pressed is at the top or behind three dots.
- Between two things to press there are at least 8.
- The way around is a rail at the left: ten places, always in the same order, each with its name. A
  phone has tabs at the bottom. The web back office is built the same way.

## Space

- Steps of 4: 4 between an icon and its word, 8 inside a group, 12 between cards, 16 between groups
  and inside a card, 24 between sections and at a page's edge.
- Every page is `ui::page`: title on the left, the actions on the right with the main one last, then
  a row to search and filter, then the content.
- Words align left; amounts and quantities align right.
- A form is no wider than 720, so a label and its field stay together.
- Windows: 1366×768 is the small laptop everything has to fit; 1024×768 and 1280×800 are tablets;
  under 760 it is a phone. Wide windows get more columns, not larger ones.

## The till

- The bill is a card of its own, with the total under it and *Pay* at its foot, always in the same
  place. While paying, the payment takes the place of the bill and the bill that of the items; after
  paying, *New sale* is where *Pay* was.
- One press on an item adds it. How many are on the bill shows on the item itself, where the plus was;
  the minus that takes one back is in the opposite corner, so a second press never undoes the first.
- A line on the bill has its picture, and plus and minus at all times.
- Every step has a key ([docs/keyboard.md](docs/keyboard.md)), written on its button; `F1` shows them all.
  A key has one meaning on the bill, and at most one other while money is taken.
- What made a line cheaper stands under its name in green, with the amount: "3 for 500.00 · −25.00".
  What changes the whole sale, such as wholesale prices, is an amber word beside "This sale": it is easy
  to forget, and every price depends on it.
- The rows over the total are only those there are, in the order they are worked out: subtotal,
  discounts, service charge, SSCL, tax. Where cash is rounded, what it comes to is under the total.
- A QR code for a payment is dark on white in both themes. What finishes the sale is right under it, and
  says to wait for the money.
- The cash buttons offer the exact amount and what people hand over for it.
- A notice covers neither *Pay* nor the search field.

### Kinds of shop

A kitchen, a pharmacy and a boutique are not served the same screen. The kind of shop, asked at first
setup, brings a profile (`till/shop.rs`):

| Part | Example |
|---|---|
| The layout of the checkout | A restaurant has its categories always in sight; a supermarket has none, and the bill has the room |
| What an item says | A dish its price; a shirt its sizes, "S · M · L"; a screw its number and how many there are |
| What is at hand over the bill | Returns in a clothes shop, splitting in a restaurant, wholesale prices for hardware |
| The quick items over the bill, where everything else is scanned | Bananas and bread have no barcode |
| First categories and usual sizes | Offered at setup and in the product editor, never forced |
| The colour it starts with, and a few settings | A meal is not counted in stock |

Everything in it can be changed afterwards, and nothing else in the app asks what kind of shop it is.

### Layouts

The items have five layouts. The kind of shop chooses one; every device can choose its own in
*Settings → Checkout*, or from the button beside the search field.

| Layout | For | An item shows |
|---|---|---|
| Gallery | Restaurants, fashion: people choose by sight | A large picture over its name and price |
| Tiles | Bakeries, cafés, fruit: many small things | A smaller picture, name and price in the middle |
| Compact | Pharmacies, beauty: names matter more | A small picture beside name and price |
| List | Hardware, electronics: codes and stock matter | A row: picture, name, code, stock, price |
| Scan | Supermarkets: nobody picks by sight | The quick items in one row over the bill; what was just added is shown large |

Also adjustable: the size of the items (small, medium, large), categories on top or at the side, and
the bill on the right or on the left. `Shift+F2` hides and shows the items in every layout.

## The customer's screen

It is read from two metres, by someone who does not know the app, so there are few things and they are
large. It uses the whole screen in every state:

| State | What it shows |
|---|---|
| Nobody is served | The shop's logo, its greeting, the time, and items passing by with their prices, or the shop's own pictures |
| Being served | Left: the newest item, as large as fits. Right: every line with its picture, savings, the total |
| Paying | The total, and what it is in cash where that differs. By QR: the code, as large as fits, with its amount |
| Paid | Thank you, and the change in green |

The logo stands on white, which is what logos are drawn for, and the waiting screen is in the shop's
colour. The owner sees it small in *Settings → Branding* while changing it.

It never shows anything that is only for the shop: no cost, no stock, no names of staff.

## Motion

It points at what changed, after it changed. Nothing waits for it: the next scan or key counts while
something still moves. Only position, size, opacity and colour move, and with "reduce motion" set in
the system nothing does: things are there at once, and the customer's screen changes its items without
sliding.

| Movement | When | How long |
|---|---|---|
| A button gives way (97%) | It is pressed | 120 ms |
| Colours ease | The pointer comes or goes, another item is chosen | 120–180 ms |
| A menu grows from 97% out of its button | It opens | 120 ms |
| A dialog fades in | It opens | The system's |
| A line slides up into place, on a tint | It came onto the bill | 240 ms |
| The total pulses once | It changed; the new figure is there at once | 240 ms |
| The change slides up | The sale is paid | 240 ms |
| The search field shakes its head | The code or name is not known | 240 ms |
| A notice slides in | Something was done, or failed | 180 ms |
| The newest item grows into place | Customer's screen: it was added | 360 ms |
| The items pass by | Customer's screen, nobody is served: every 5 s | 360 ms |

Do not add one without a row here, and a reason why the eye should go there.

## Words

Written for someone who has a queue in front of them.

- A message says what happened and what to do now, in that order, in words a new cashier knows. No code,
  no number of ours, nothing a system or a library said. What support needs is in a report the owner
  saves (*Settings → About*).
- If something inside stops, its part of the screen says so and offers to open again; the rest goes on
  (`ui::guarded`).
- Things have one name everywhere: till, product, customer, main till, backup. Not register, item
  master, sync, encrypted.

## Fields

Typing is the slowest thing one can ask for.

- What can be picked is picked: countries, currencies, time zones, devices, ports, suppliers, reasons
  (`ui::usual`). A list of more than twelve can be searched.
- A field says what it holds (`Holds`). From that follow the keyboard of a phone, what gets in, how it
  reads once it was left, how long it may be, the example in it and what is said when it is wrong. No
  screen sets any of these itself (`tests/style.rs`).
- `Enter` goes to the next field, and in the last one does what the form is for.

## Moving with the keyboard

- `Tab` goes from group to group, the arrows move inside one: tiles, categories, cards, rows, pages
  (`ui::Roam`). They go to the neighbour one sees.
- What has the keyboard has an outline. After a click the arrows still belong to the bill.

## Logos of others

Where a service is named and its owner allows it, its own logo stands beside the name: unchanged,
see-through, smaller than the shop's. Where it is not allowed (Apple, makers of printers) there is only
the name.

## Before a screen is done

- [ ] What the person came for is the first thing they see, and one press away.
- [ ] It works with the keyboard alone, the focus can be seen, and a scan is heard after every press.
- [ ] It works with a thumb: 44 or more to press, 8 between.
- [ ] Light and dark; 1366×768, 1920×1080, a tablet both ways round, a phone.
- [ ] English, Sinhala and Tamil: words wrap and are not cut where they matter.
- [ ] Empty, loading and failed each say what to do next.
- [ ] Nothing is said by colour alone.
