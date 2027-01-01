# Flexspeak design system

The interface is built with [Rune](https://github.com/anomalyco/rune) and rune-kit. Tokens live in [`src/ui/theme.rs`](../apps/desktop/src/ui/theme.rs), shared building blocks in [`src/ui/widgets/`](../apps/desktop/src/ui/widgets). Use those constructors instead of styling single elements. Sizes are in points (pt), and source paths are relative to `apps/desktop/src/` unless they start at the root.

This describes today's design, so that a change can fit in or depart from it knowingly. It is not a limit: a better idea wins over a rule here, and the rule is rewritten in the same change.

## Principles

- **A desktop app, not a web page.** Compact controls, flat grouped surfaces, labels beside their controls, effects only where they carry state. The page title is in the header and never repeated in the page.
- **A quiet frame around a picture.** The stage gets every point that isn't needed elsewhere. A stream has one bar over it, and only the chat may stand over it, in one corner.
- **Nothing that opens or folds moves or resizes the stage.** A stream that shifts reads as a stutter.
- **Reuse a place before adding one:** the server's menu, the connection's card, the log, a stream's ⋯ menu.
- **What is read at a glance goes on the right.**
- **Offer a thing where it is missed.** An empty list says what to add and how, and a name that says who you are opens where it is changed.
- **Look for a default before adding a row, a step or a page.** What few people change is folded under Advanced, or More options in a dialog, where search still finds it.
- **Don't ask before something people can simply come back to,** such as leaving a server or closing the app during a call or a share. Ask only where something would be lost, such as files on their way.
- **What happens by itself, such as a poke, is a notice card, not a dialog,** so it never covers a stream.

## Colour

Five themes (Flexspeak, Grove, Ocean, Ember, Iris) have a light and a dark palette each. `Theme::new(name, dark)` builds one; views take the current one from `ui::theme(s)` and never name colours themselves.

- Themes change the tinted neutrals and the accent. Status, live and chart colours are shared, with darker variants for light palettes.
- Hover, press and track overlays use `wash(alpha)`: white on dark palettes, black on light ones. Wells use `recess`.
- `Theme::kit` themes rune-kit's components from the same palette.
- `Theme::health` colours a state. `Theme::reading` colours a figure, plain while it is fine, so a colour means something is off.

The Flexspeak dark palette:

| Token | Colour | Use |
| --- | --- | --- |
| `canvas` | `#16181d` | The frame (title bar, rail, sidebar), pages without a stage, the chat; at 94% what floats over a picture |
| `chrome` | `#1e2026` | Settings' sidebar, the strip about a connection in trouble |
| `surface` | `#23262d` | Groups, cards, dialogs, a stream's trouble sign |
| `stage` | `#0d0e12` | The stream pane, so the picture is the brightest thing. `canvas` 50% toward black on dark palettes, a little off `chrome` on light ones |
| `screen` | `#0d0e12` | Behind a picture: letterbox bars, a stream not yet watched. `stage` on dark palettes, `#1b1c20` on light ones. Full screen uses black |
| `raised` | `#2e323b` | Controls, menus, notice cards, selected navigation |
| `hairline` | white 9% | Dividers and group edges |
| `text` / `muted` / `faint` | `#eceef3` / `#a3a7b4` / `#787c8a` | Primary, supporting and tertiary text |
| `accent` | `#8ea8ff` | Default buttons, focus, selection, the current channel, chat lines that name you |
| `good` / `fair` / `poor` / `unknown` | `#6fdc9a` / `#f2c46b` / `#ff6b63` / `#8c95ab` | Health, and nothing else. `poor` is also the ink of controls that stop or remove something |
| `live` | `#ff6b63` | Running streams, shares and trace recording. Use sparingly |
| `private` | `#d2a8ff` | Private messages wherever chat shows one, and whispers both ways |
| `cpu` / `ram` | `#46cfe0` / `#a98ff8` | Resource charts and bars |

`live` and `poor` are the same red, so the window has one: a filled dot or a tint is live, red ink on a control stops or removes.

Check a new or changed palette against these ratios, on cards and on chrome:

| Ink | At least |
| --- | --- |
| Primary text | 7:1 |
| Muted text; the accent, also on its own 16% selection tint; words on accent buttons | 4.5:1 |
| Faint text and status colours | 3:1 |

`Colors::legible` does this for More Themes, a person's own themes and a live Omarchy one. It moves an unreadable colour toward the text's, no further than needed, and leaves backgrounds alone.

`Theme::name_ink` marks friends green (`#6fdc9a` dark, `#0a6635` light) and blocked people red (`#ff6b63` dark, `#ae1f1d` light), in the tree and in chat, for those who turned that on. The inks are the same in every theme, whose own `good` and `poor` can be any colour. The tooltip and the screen reader's name say it in words. A theme whose error is hardly another colour than its success keeps the shared `poor`, so a mute never looks like somebody talking.

## Shape

- The connected window is two tones, frame and stage, which meet with no line between them.
- Avoid boxes inside boxes and cards floating on the window. Reach for a hairline, a heading or spacing first. Settings groups are the exception.
- `widgets::card` and `widgets::group` are `surface` boxes with a hairline edge, for things that stand alone: the list of servers, Settings groups, dialogs, stream tiles.
- No shadows or halos on content. Elevation belongs to what floats: menus, popovers, dialogs, notices.
- `widgets::well` is recessed (an inset hairline and a `recess` fill) and holds charts and code-like details. Fields and pickers look the same, so what you type into reads apart from what you press.

| Radius | pt | Use |
| --- | ---: | --- |
| `CARD` | 10 | Groups, cards, dialogs, stream tiles |
| `CONTROL` | 6 | Buttons, fields, icon buttons |
| `ROW` | 6 | Channel and member rows, wells |
| `PILL` | full | Small tags and counts, a drag's label, choices on the Monster page |

| Size | pt | Use |
| --- | ---: | --- |
| `CONTROL`, `ICON_BUTTON` | 28 | Buttons, fields, pickers |
| `GAP` | 8 | Between related controls |
| `PAGE` | 24 | A page's margin |
| `CARD_PAD` | 14 | Padding of a card and of a group's rows |
| `FORM_LABEL`, `FORM_CONTROL` | 120, 300 | A row's label at least; its control |
| `HEADER`, `PANEL_HEADER`, `DOCK_HEADER` | 40, 44, 36 | Title bar; line over several streams; line that heads the log |
| `SIDEBAR` | 208 | Sidebar |
| `EDGE`, `LEAD`, `LEAD_GAP` | 12, 18, 10 | [The frame's grid](#window-frame) |
| `SWITCH`, `SWITCH_KNOB` | 30 × 18, 14 | Every switch |
| `TREE_ROW` | 28 | A channel or a person in the tree |
| `CHART_MIN_WIDTH` | 110 | A chart at least |

## Type

Inter, bundled by Rune. Numbers use tabular figures.

| Style | Size/weight | Use |
| --- | --- | --- |
| `DISPLAY` | 22/650 | Setup, names that head a Monster page |
| `TITLE` | 17/620 | A pane's title |
| `SERVER`, `SUBTITLE` | 14/620 | The server's name in the title bar; titles of dialogs and cards |
| `HEADING` | 13/600 | Group titles, the header |
| `BODY`, `BODY_STRONG` | 13/400, 13/560 | Body text |
| `LABEL` | 13/400 | Controls |
| `SMALL`, `SMALL_STRONG` | 11.5/400, 11.5/600 | Supporting text; labels in the tree, file names |
| `CAPTION`, `OVERLINE` | 11/400, 11/600 | Supporting text; a small label over a list, in sentence case |
| `CHAT` | 14/400 | What people write, in `Theme::said` (between `text` and `muted`). Larger than body text |
| `CHAT_STRONG`, `CHAT_PLACE` | 14/680, 12/600 | Who wrote it, in `text`; where it was said |
| `POKE` | 15/500 | What a poke says |
| `TREE`, `TREE_MEDIUM`, `TREE_STRONG` | 14/420, 14/540, 14/640 | People and empty channels; a channel with people, somebody talking; your own channel |
| `RUN_NUMBER`, `RUN_NUMBER_STRONG` | 13/400, 13/680 | A channel known by its number; one with people |
| `NUMERIC`, `BIG_VALUE` | 11.5/500, 20/600 | Figures |
| `FIGURE_LARGE`, `FIGURE`, `FIGURE_SMALL` | 76/700, 42/680, 26/680 | A page's headline figure; those beside it; one in a list |

## Controls

| Control | Size | Notes |
| --- | --- | --- |
| `button` | 28 high, 12 side padding | Optional 14 pt leading icon. Sized to its label, never stretched across a card |
| `icon_button` | 28 × 28, 16 pt icon | Always has a tooltip, which also names it for screen readers. `icon_button_with` takes a glyph drawn by the caller |
| `switch_line` | 32 high | Glyph, words and switch on one line, for a choice that goes for the buttons beside it. The words never change with it, so switching moves nothing |
| `choice` | 28 high | A few options on one track. The chosen one tells screen readers so and keeps the keyboard. `choice_of_words` has no glyphs, `choice_with_help` has tooltips |
| Switch | 30 × 18 | A setting that applies at once |
| Checkbox | rune-kit's | Something agreed to with a button, as in a dialog |
| `tick_row` with `pressed_whole` | 32 high in dialogs | A list to tick from, pressed anywhere on the row. A box is ticked, a ring picked, a dash means only some |
| `field`, `search_field` | 28 high | An empty field says what goes in it. A search has the magnifier, and Escape empties it before it closes anything |
| `picker`, `select_field` | 28 high | rune-kit `Select` |
| `with_figure` | 48 pt figure | A slider with its value in a column of its own, so its length never changes |
| `slider_with_home` | | A slider with a resting value: a tick marks it, a double-click returns to it |
| `threshold_slider` | 22 high, 4 pt track, 16 pt handle | The least a level must reach. Its track shows the level, `faint` up to the handle and `good` past it |
| `fold_line`, `fold_row`, `fold_button` | 44, 44, 28 high | What folds away, behind a chevron that turns down: in a group, in a box of its own, in a form |

| Button variant | For |
| --- | --- |
| Primary | A view's default action (Connect, Save, Continue) |
| Secondary | Other actions |
| Danger | What ends, deletes or removes something |
| Ghost | No edge until pointed at |
| Active, Lit | A toggle that is on; the same without the box, for the live bar |
| Quiet, Hangup | The sidebar's foot, a flat wash; Disconnect there, red only under the pointer |
| Floating, Leave | Over a picture; what ends or hides something, red only under the pointer |

- Disabled controls keep their geometry and fade to 42%.
- A group's actions align to its trailing edge.
- At the start or end of a line a Ghost button needs `flush_start` or `flush_end`, so that its words stand on the line everything else ends on.
- Some glyphs mean one thing everywhere: a screen with an arrow leaving it shares yours, sliders open options (a gear is only Settings), an ear is whispering, ⋯ is only a menu of further actions.
- `widgets::struck` draws what is switched off two-tone, the glyph in `muted` and only its strike or cross in `poor`, so a tree full of muted people isn't red.

### Keyboard

- The focus ring, in `accent`, shows only for the keyboard.
- Return presses the button the keyboard is on, and only without one the dialog's default button (`Cx::press_on_return`). On a Mac, Return is always the default button's and Space presses the rest.
- A dialog that starts in no text field gives its default button `.autofocus()`, or the keyboard starts on its ×.
- Focus also moves to the × when the focused control goes away. With a default button the × leaves Return to that one (`widgets::close_leaves_return`, for all dialogs at once).
- Boxes, switches and the chosen option in a dialog have `.no_press_on_return()`, so Return still answers the dialog.
- A button that asks to be pressed again takes no Return for its second press (`widgets::keeps_return`). Return in the text field of a kick or ban doesn't send it.
- Escape takes one step back at a time: full screen, folded streams, then the grid. From a utility page it returns to the server.

## Forms

- Settings-style content is a `widgets::group` of `widgets::form_row`s: the label leads, the control trails at `FORM_CONTROL` (260 pt in Settings under a 900 pt window), inset hairlines part the rows. The control goes under its label only where that would have less than `FORM_LABEL`.
- A `group_title` sits above each group, an optional `group_note` below. What goes for the whole group (add, import) is at the end of the title's line.
- A label says it all. The line under it is a few words on what is off limits right now and why, or on what would surprise: never a restatement, a list of the options or how the control works. Longer detail belongs in a tooltip.
- `form_row_with` takes that line in a look of its own, such as a warning's `fair`. In a dialog, `widgets::line` puts a field's name before it.
- A list that can grow long in a dialog is a `scroll_group` in a `dialog_body`, so what is above it and the buttons stay.
- In a list to tick from, what was ticked as it opened stands first and stays there when unticked, so no row moves under the pointer.
- A Primary button says what will happen: Connect, Add Server, Save, or Save and Reconnect.

**Shortcuts** stand in the same well everywhere (`settings::key_well`), with Not set, or In use by another app while another app holds it. While one is recorded, the field says what is held and that a key is missing: Ctrl + …. Where the row is about something else, the well itself is pressed (`settings::shortcut_field`) and keeps the keyboard afterwards.

**The server dialog** (460 pt) is the same wherever it is opened from. Adding asks for the address alone, with the rest under More options, where nothing an invitation filled in may hide. Editing shows all of it. Fields about you begin with Your, so that Name isn't taken for the nickname.

**Identities** from TeamSpeak have TeamSpeak before their names, because most are called Default. A `faint` line says that your groups and permissions belong to the identity. A server that has you as a guest asks once, with a card (`identity_app.rs`), whether you used TeamSpeak there: No is remembered, × puts it off until the server refuses something. Import buttons have the same words everywhere (`settings::bookmarks::from_teamspeak`), and an import ends with a line on what came over.

**A whisper list** (`settings::whisper_editor`, 480 pt) is one question, who hears you, with a default for everything after it. Everyone who can be on it stands in one list to tick, so nobody is added with one control and taken away with another.

**Groups…** (`ui/groups.rs`, 420 pt) is a dialog because a server can have two hundred. A search shows from 13 groups on, and the dialog keeps its height while that narrows the list (440 pt at most). What the server refuses is said over Done in `poor`, since notice cards are behind the scrim.

## Window frame

The header (40 pt) is also the macOS title bar and drags the window. On a utility page the back button takes the logo's place and the page's title the server's name, so nothing moves. On Windows 11 its caption buttons are 46 pt wide with 10 pt glyphs (`CAPTION_*` icons) and the system red on Close, and its own icons use a 1.5 pt stroke to match.

Put a new row in the title bar or sidebar on this grid instead of giving it an inset of its own:

- Buttons keep 12 pt clear of a panel's edge (`size::EDGE`).
- Marks are centred in an 18 pt column after it (`size::LEAD`, `widgets::lead`).
- Words start 10 pt later (`size::LEAD_GAP`), 40 pt from the edge.
- The channel tree reaches the same 40 pt more tightly, because its rows hold the longest names: 6 pt clear (`home::ROW_EDGE`), a 13 pt column for the chevron (`home::FOLD`), the 15 pt glyph, 6 pt.

**The server's name** opens the menu of servers: those you are on, then the saved ones at 75%, one press from connected. Its right-click menu is the server's own, as on the rail, and ends in Edit Server… and Disconnect (`rail::leaving`). Only while the tree is narrowed does a lit button beside the name say so.

**The connection** (`ui/connection.rs`) is a dot and one figure: the ping in `muted` while all is well, otherwise what isn't, in its health colour ("12% loss", "Offline"). One that isn't up says Connecting the first time, later Connection lost between two attempts and Reconnecting during one, as the tray's tooltip does. Pointing at it opens a 272 pt card with 84 × 18 pt sparklines, and a press or the keyboard pins it until Escape. There is no status bar.

**A connection in trouble** has a 40 pt strip over the server's window (`home::strip`): a dot in its health colour, what is wrong in `BODY_STRONG`, more in `muted`, what to do about it at the end. Every kind of trouble uses it, so nothing moves from one to the next. Whatever needs the connection is meanwhile at 45% and out of reach (`home::needs_connection`).

**The sidebar** is always 208 pt wide, except beside the [large chat](#large-chat). That leaves a maximised 2560 × 1440 window a stage a 16:9 screen spans. What doesn't fit wraps, fades out or moves to where it is asked for.

**The log** (`ui/log.rs`) stands under the channels, with a hairline above that drags its height (two rows at least). Entries wrap instead of being cut, and the channels always keep a few rows.

### Rail

The rail (`ui/rail.rs`) shows only while you are on several servers. **A tile is them, the mark under it is you.**

- Both stand on a 52 × 70 pt plate that never changes size or place: a round 40 pt tile and a 22 pt mark.
- The tile is the server's picture (`server_icons.rs`, 128 px) or its initials, in one of eight hues at one lightness. A taken hue gives the next free one, then the same eight darker, so up to sixteen never look alike and none passes for a status colour.
- The server on screen has its plate tinted `accent` at 11%, and leaves out what the sidebar already says. A ring (2 pt `good`) means only that someone talks there. A tile that isn't connected is at 45%.
- The top corner has what waits for you there, the bottom corner that you are live or that it is connecting.
- The mark is always there, since your voice goes to every server where it is open. A press changes that server alone and doesn't switch to it.
- Find Me tints your row `accent` at 30% for 1.8 s.

| Mark | Means |
| --- | --- |
| Microphone in `text`, `good` while your voice goes out | You are heard there |
| Struck microphone or headphones | Muted or deafened |
| `muted` microphone with a `fair` lock (`widgets::blocked_microphone`) | On, but the channel doesn't let you talk. A strike would look as if unmuting had failed |
| Microphone with a small cross | On, but a device is missing |

## Voice and sharing

- The voice controls are 34 pt high and, like the keys and the tray menu, about the server on screen alone. With several servers their tooltips name it, and in full screen a `good` dot at the microphone's corner says that another one hears you.
- Under them runs your microphone's meter, 4 pt high, in `good` while you are heard. Its track stays while you are muted.
- While you whisper, a bar says to whom (`home::whisper_bar`): `private` at 14% (10% on light palettes), all `fair` once nobody hears you. It has Stop only when you didn't start it by holding a key.
- Share is one control in three parts: Share, live with one press; the speaker, `Active` while your PC's sound goes along; and the sliders for the share dialog. A 12 pt `muted` lock follows the words while one press goes live privately.
- The live bar (`streams::live_bar`) takes the same box, lit in `live` at 10%, so going live moves nothing. Its dot is the only strong red at rest. What is used while live is one press away, with no lines or boxes around it: a toggle that is on is `Lit`, Stop is `muted` and `Leave`.
- With several shares each has a 28 pt line, named in a word or in full where two would read the same, with its controls in the same columns. A camera without sound keeps the speaker's place empty.
- Its menus stand on the bar and are as wide (`streams::share_menu`), so they move neither the log nor the channels.
- A speaker crossed out in `fair` means the sound should go out but can't be recorded.
- Requests to watch show one at a time under the line they are for, and on a notice card where the live bar isn't in view.
- The share dialog (`streams::share_dialog`) asks in the order people decide: what to show, who may watch, sound, preset, Advanced. All but Advanced fits the smallest window without scrolling. A running share's dialog has only what can still change.

## Channel tree

- Rows are 28 pt (`TREE_ROW`) and as wide as the tree whatever their depth, so a lit, hovered or picked one always starts and ends in the same place.
- Subchannels and members both step in 14 pt, so they line up. 6 pt of extra space sets off a channel whose people show.
- The chevron takes presses from the margin before it too, because a press that misses it joins the channel.
- A folded channel stands for those below it: their number of people in `NUMERIC`, their ink and their whisper marks.
- A channel's name is `accent` while you are in it (its row tinted at 11%), `text` with people in it, `muted` when empty and `faint` when you can't join it. A spacer follows the same, but is `faint` while empty.
- People have no avatar or colour of their own. Colour there means state, except for a friend's and a blocked person's name.
- You stand first, the rest by name. Your own row says so only in its tooltip and menu, as a note after the name would cost a long one its end.
- Marks trail the name only when they apply. A volume you set shows only in the tooltip. Someone away is `muted` with a moon.
- Whisper marks (14 pt, `private`) stand first after the name: a bubble on whoever whispers, an ear on everyone who hears you. A channel you whisper to is lit in `private` at 14%.

A member row leads with a 15 pt voice column. Sound off wins over both microphone states, and muted over switched off.

| Mark | Means |
| --- | --- |
| 8 pt dot, `faint` at 70% | Quiet. Filled, since a hollow ring reads as a checkbox |
| 10 pt dot in `good` with a glow | Heard |
| Struck microphone or headphones | Muted |
| Microphone with a small cross beside it | Switched off in their client or missing. Another shape, so it can't pass for a mute |

Keyboard: the whole tree is one stop for Tab. Up, Down, Home and End go from row to row. Space picks a person as a click does (`Pick`: Ctrl adds, Shift picks all up to them). Return opens the chat with them, joins a channel, or on your own row opens the field for another name (`home/passing_name.rs`).

Dragging: people dragged to the tree's edge scroll it, and dragging somebody you may not move only shows a not-allowed pointer.

### Large trees

From 40 channels on, the tree is drawn for finding people and a free room (`ui/sections.rs`). Only rooms with people have a glyph, weight and full height.

- Lines and empty spacers are 14 pt of space. A label is a heading, `SMALL_STRONG` `faint` and 24 pt high, without the dashes drawn around it, and folds its section.
- An empty channel is a 24 pt row in `BODY` `muted`. Three or more that differ only in a number are one name with the numbers under it (`RUN_NUMBER`), each a button.
- A section starts closed only where you may join none of its empty channels.
- A label with people in it and nothing to head is drawn as the room it is.

A server with hundreds of channels can have a steady tree (`Tree::steady`, `ui/lyl.rs`): every channel has its row in the server's order, nothing folds, and only people make rows come and go.

- A channel and a person take 24 pt each (`DENSE` in `ui/home/channels.rs`), so whoever comes or goes moves the rest by one step.
- A channel with people is a block with them on `wash` at 4.5%, or `accent` at 11% for yours, its name in `TREE_STRONG`. An empty one is a line of `BODY` `muted`. None has a speaker, as all of them would.
- What only describes a room stands at the row's end in `CAPTION` `faint`, with a 12 pt lock. What doesn't fit is left to the tooltip.
- Rooms that differ in a number share one line, with `RUN_NUMBER_STRONG` for those with people.
- The voice marks of people in other channels stand back at 55% until they are heard, as a mute matters only to those who would hear them.
- A heading is 10 pt from what is above it and stays at the top edge while its section is in view.
- People stand by rank. Up to three role icons (16 pt, enlarged only by whole steps, as they are pixel art) end the row, or up to two role names in `CAPTION` `muted`, which give way to the person's name.

### Staying in place

- While people come and go, the list holds what you are looking at (`home::Watched`): the channel or person under the pointer, else your own channel if you see yourself in it, else the topmost row, as on every server (`widgets::scroll_list`).
- Rows glide to their new places, except where a shorter list can't scroll far enough. There they close up at once (`home::Sight::closes_up`), or everything in view would drop and come back.

## Menus

- A right-click menu hangs below and to the right of the pointer (`menus::at_pointer`), on its other side where the window ends, and slides up until all of it shows. Submenus open under a resting pointer as well as on a press.
- It is headed by who or what it is about, in `BODY_STRONG` over a hairline (`menus::heading`).
- Glyphs are quieter than the words (`muted` at 80%, `menus::glyph`), and no two look alike. Those Lucide has nothing plain enough for are drawn on a 14-unit grid in `ui/icons.rs`: `POKE`, `SPEAKER_X`, `SPEAKER_ON`, `BARS`, `MOVE_IN`, `MOVE_OUT`, `FRIEND_ADD`, `FRIEND_REMOVE`.
- What stands beside or under an entry is `muted`, not `faint`, and there only when it says something: a volume that isn't 100%, or why an entry is off.
- A person's menu (`members::menu`) goes from talking to them, over how you hear and see them, to who they are. Kicking and banning are under Manage, so it has no red. With several people picked it has only what makes sense for all.
- Whisper is the same for a person, several and a channel (`members::whisper_item`). A tick there leaves the menu open.
- A list of channels is the tree as a menu (`ui/places.rs`). One that can't be chosen is greyed out, with the reason as its tooltip.

Stats and a channel's About page (`ui/channel_info.rs`) stand in the menu's place as tables to read: 24 pt rows, the label in `muted` in a 72 pt column, the value in `text`, no glyphs, nothing lit under the pointer. Leave out what says nothing. What is still on its way is a `faint` dash, so no line moves while it is read. About is 336 pt wide from the start, and a description over 220 pt scrolls.

## Stage

- An empty stage has one composed state: a `TITLE` that says how things stand, a `muted` line only where there is more to say, and what to do about it. Watch is the Primary button if someone is live, otherwise Share Your Screen.
- People live in other channels are listed below, at most five and 360 pt wide, in 44 pt rows with 26 pt initials. They have Join, since a stream can only be watched from its channel.
- A lone stream has the pane before you watch it as after, with no header and no box, so Watch moves nothing.
- A picture is never cropped, as a shared screen has buttons and a clock at its very edge. It has no tooltip, which would cover it. The pointer is a hand only where a click does something.
- A stream you don't watch is a `screen` box with its words in white ink in the centre, initials from 160 pt of height, and Watch. All of it is a place to press.

### Bars over a picture

What floats over a picture (`streams::frosted`) is `canvas` at 94% with a hairline and one soft shadow, under `text` ink (`Variant::Floating`), so it reads over anything.

- A large stream's bar is one 38 pt line, only as wide as what it holds: whose it is, its sound, and the ways to change and leave it. Where it is too narrow, the muted words go first, then the figure, then the slider, and the name last.
- Bars on several streams are inset 8 pt, on small tiles 4 pt. A press between a bar's buttons acts as one on the picture.
- In full screen your microphone and sound lead the bar, since the sidebar is out of sight.
- It shows while the pointer is over the stream, while the keyboard is on its box or bar, or while it connects. It rises 4 pt on `BAR` and goes once the pointer has rested on the picture for 3 s, in full screen with the pointer. 4 pt of movement bring both back, so a nudged desk doesn't.
- The wheel, or ↑ and ↓, turn the volume by 5%, and M mutes. The bar shows it for 1.5 s.
- The ⋯ menu holds what is needed once in a while, as text with checks and no glyphs. A right-click opens the same, led by what the bar has as buttons.
- What a stream waits for stands in its box, not on the bar. Its trouble sign is a `surface` chip edged in its health colour.
- The open chat covers no bar and no Watch: they are centred in what it leaves, unless that is too little to stand in.

### Several streams

- They sit 12 pt in from the pane's edges with 10 pt between them, under a 44 pt header with the stage's tools at its end. In full screen the tools have a frosted bar at the top right. A header that is too long (under an 870 pt window while you are live) drops how many run, then your viewers, then the end of the channel's name.
- A box takes its stream's own shape once a picture arrives and 16:9 until then, so there are no bands beside a picture.
- The grid picks the arrangement that makes the smallest picture largest. A short row comes last and centred. In two rows it leads, but only where that makes it at least 15% larger without shrinking the others. When even the best leaves pictures under 200 pt wide, the grid scrolls in pairs.
- One large stream takes at least two thirds of the pane, and the others share the rest, with at least 120 pt of picture. Spare room gathers at the pane's edges, not between them.
- A stream that joins starts small, unless you chose the grid.
- F or the tools take the whole stage full screen. Double-clicking a stream takes that one alone.
- Hidden streams (`EYE_OFF`) show in one place only, a Secondary button among the tools ("1 hidden").
- The fold handle puts all small streams away and brings them back: a frosted grip, 22 × 44 pt beside the large stream or 44 × 18 pt below it. Folded to the side it is a 24 × 58 pt tab flush with the pane's edge, so that in full screen the pointer only has to be thrown there. It shows only while the pointer is over the streams, and keeps 10 pt clear of the chat.
- A stream you ask for brings the folded ones back, so it doesn't join out of sight.

## Chat

- The chat (`ui/chat.rs`) stands flush in the stage's bottom right corner, over the stage and never beside it, in the frame's own tone: a `CARD` radius on its one free corner, a hairline on its free sides, one soft shadow, no scrim.
- It is 40% of the stage wide (280 to 360 pt) and 46% tall (300 to 560 pt). Its top edge drags, from 220 pt to the stage's header, and a double-click gives the usual height back.
- A 40 pt line with the search and a chevron leads it.
- Escape in the message box folds the chat before it leaves full screen.
- Folded, it is a 38 pt frosted button 12 pt in from the corner, or among the stage's tools with several streams. Over a picture it shows only along with the stream's bar, or while something waits unread: a count for private messages, a 9 pt `accent` dot for the rest. In full screen only a private message keeps it there.
- A message that arrives shows in its place for five seconds, at most three lines long (`chat::peek`). A private one adds a `private` outline.

**One colour per place, everywhere:** the channel is `accent`, the server `muted`, a private message `private`.

- Tabs has a tab for each conversation, One Feed has all lines with chips that filter them.
- Where conversations are mixed, a heading in `CHAT_PLACE` with a 12 pt glyph names the place where it changes, and a 2 pt line runs down the side of what was said there (`Places`).
- Filter chips are 26 pt high and keep their places whatever is chosen. The chosen one sits on 16% of its place's colour. Under 340 pt of width chips are glyphs.
- Unread counts are 16 pt high in the place's colour.

### Lines

- The name is in strong, the time at the row's end, links in `accent` and underlined only under the pointer. Lines one person writes within five minutes stand under one name.
- Private lines sit on a `private` tint, a line that names you on `accent` (12% dark, 9% light) with your name at weight 650. Your own name is `muted` with a `faint` "you".
- A new day, and "New" over the first unread message, are a centred `faint` caption between two hairlines.
- A poke is history, not chat: a bell, `faint` text and the note in italics, at 85%.
- A line the server turned away is `muted` over "Not sent" in `fair`, with Try Again or the reason. The Menu key opens its menu too.
- Message, Poke Back and a sender's name go to whoever wrote the line, never to whoever has that name now.
- 300 lines are drawn at once. Show Earlier Messages adds 300 and holds the lines in view still. While you read back, new lines stay unread behind a control that jumps to them.

### Message box

- One recessed frame, edged in the place's colour while it has the keyboard. Empty, it names who gets the message ("Message #Lobby"). It grows to five lines, as far as files over it leave room.
- Enter sends, Shift+Enter starts a line. A count of bytes left shows within 100 of the limit.
- Where nobody can get a message, it says why in `muted` and isn't dimmed, since that is there to be read.
- **A private message is never sent by mistake.** In One Feed, writing to anyone but the channel, or to the channel while the feed shows other lines, puts a 26 pt **To** line over the field, with the name in the place's colour and a way back. The same line shows when the box holds something begun in another channel.
- The box follows the chips while it is empty. Words in it stay with whoever they were for: only a pick in the list of receivers takes them along.
- A tab with unsent text shows an 11 pt `faint` pencil. A channel you have left keeps a `faint` tab with the field locked.

### Tabs and search

- Side by side, the wheel scrolls the tabs. Grouped, the bar never scrolls, and a name is cut only once the bar is full.
- A group's list opens after 50 ms under the pointer (`HoverList::quick`), one at a time, in 30 pt rows, 420 pt tall at most.
- A middle click or Delete closes a conversation. Its × is 16 pt on the open tab, 20 pt on a list row.
- The search (Ctrl+F) takes the bar's place, and the message box stays. The line Show leads to keeps an `accent` tint for two seconds.

### Files

- A file doesn't go at once. It waits in the message box as a 40 pt row with a 32 pt thumbnail or a 16 pt glyph, and Enter sends text and files together, which is the confirmation.
- A file's extension is always in view, and a cut name is whole in its tooltip.
- Transfers list over the message box with an `accent` meter, `fair` when they failed. One that fails out of sight says so on a notice, which waits until the window is in front.
- These lists share half of what the panel has over its field (`ui/file_lists.rs`), so the field never leaves the panel. A longer list scrolls, ending inside a row, under a 26 pt line that folds it.
- Files dragged over the chat lay `canvas` at 88% across it, under an `accent` frame (12% dark, 9% light, a 1.5 pt edge at 60%).
- A sent file is a `well` under its line (`ui/file_card.rs`). Its preview loads once the card is on screen, two at a time, or one while a download runs.
- Previews: a picture at most 280 × 220 pt and never enlarged, which opens full size on `canvas` at 96%; text in an 11.5 pt mono face, folded after eight lines; Markdown, after twelve; the first eight files of a zip.
- An expired file keeps its card at 80%. A preview that failed three times leaves a `faint` line that tries again when pressed.

### Large chat

On servers where nobody shares a screen, the chat can take the stage's whole place (`large_chat.rs`, `chat::page`), switched on for each in Settings › Extras.

- Everything stands on one left edge, `size::EDGE` in, and a short conversation starts at the top. The time follows the name, since the row's end is far away. Tints reach 8 pt past the words, so a tinted line doesn't step in.
- Paragraphs are at most 880 pt wide, cards 420, tabs 220. The bar is 32 pt high, so its words are level with the first channel's.
- The sidebar's edge drags (7 pt to take hold of, 2 pt of `accent` while held) from 180 pt to what leaves the chat 360 pt; a double-click gives 208 pt back. All these servers share one width, so switching moves nothing.
- A stream that is live is offered in the bar. Watching it gives the stage back until you stop.

## Notice cards

- A card (`ui::notices`) starts with a bare 16 pt glyph in the tint of what it is about. It takes no keyboard and stands below the connection's strip (`home::strip_height`).
- Its button is Secondary and without a glyph, because several bright ones over each other all look urgent. Primary is only for a card that asks a question and waits for the answer.
- One question at a time: a card that asks waits until the one before it is answered.
- Cards about your microphone leave after 8 s. A request to watch, a poke, a share that ended, the question about usage data and the first settings sync stay until they are answered or no longer true.
- One person's pokes share a card, with the words in `POKE`. A field to answer in is on one card at a time, and stays with your words if they leave.
- While the stage is out of view, a message is a card with Reply. A private one adds a `private` outline.

## Settings window

- Settings is a modal panel (`settings::window`), up to 936 × 800 pt with a 28 pt margin (16 pt under a 900 pt window) and a radius of 12. The app behind it is blurred at σ 18 pt under black at 38%, or 16% in light palettes.
- The sidebar is 232 pt wide, 204 pt when narrow. Pages are ordered by how soon they are needed, who you are first and General last.
- Titles and cards share both edges, `size::PAGE` in. A page's first section has no title where it would repeat the page's.
- A page's last section is Advanced (`settings::advanced`), folded at every start of the app.
- An extra's page stands 16 pt in, under Extras, only while that extra is on. Rows on the Extras page (`ui/settings/extras_page.rs`) are 56 pt with a 28 pt tile.
- Every row carries a title and search terms. Choosing a result (`settings::results`, 40 pt rows) opens what the row is folded into, centres it and washes it in `accent` at 16% (12% on light palettes) for 1.8 s.
- The samples of the chat's layouts are 210 pt tall, or 150 pt where the two have less than 560 pt.

## Setup, start page and Statistics

- Setup has one question per step, as the title over the fields that answer it, with no paragraph between. The step about permissions shows only where the system has to be asked. Everything in a step shares its left and right edge.
- Back and the one way on stand in the same place on every step. The way on is Secondary while the step offers something better, such as Use My TeamSpeak Settings, or can be skipped.
- The start page is one card of your servers, at most 560 pt wide, in 52 pt rows led by the server's tile (`rail::face`, the same everywhere). While one connects, how that is going takes its address's place on an `accent` tint, and the row stays as high.
- Statistics is headings, charts and plain tables on `canvas`, with nothing boxed except wells. What a figure means is in its tooltip.

## The Monster page

An extra, drawn by `ui/monster.rs` and a file per part in `ui/monster/`. The rules of cans, points and privacy are in [Monster collection](monster.md).

- Its parts stand on the page itself, at most 1400 pt wide and 40 pt apart. Only cards, shelves and the tiles you press have a ground of their own. Colour comes from the cans.
- A figure that is on its way or can't be fetched is a `faint` dash, never a zero.
- Figures, cards and lines change when an opening is over, not before, so that none gives the card away.
- Back and Escape climb one level at a time. Escape first puts away what was typed or tried.
- Pressing a flavour asks first, since a can can't be removed.
- The collection lays out 48 cards at a time, since every card is 5 to 12 rune-fx layers. Luck (`monster::facts::luck`) shows from ten cans on.
- Sugar and energy are not shown; `monster::nutrition` is for the iPhone app.

| Layout | pt |
| --- | --- |
| Four figures side by side; below that in pairs under the top row | from 760 |
| Cabinet and the column beside it end on one line | column from 640 |
| Year and top flavours side by side | from 1120 |
| A flavour's rarities beside its cabinet | from 700 |
| A day in the year | up to 18 |

`monster::facts` also picks the five flavours on offer (`picks`) and the day's comparison under the litres (`adds_up_to`).

### Caffeine

| What is assumed (`monster::Caffeine`) | Value |
| --- | --- |
| In a can | 160 mg, drunk steadily over 20 minutes |
| From the gut to the blood | At a rate of 3 an hour, so a can tops out after about an hour at some 85% |
| Half-life | 5 hours; with Use my weight on, 5 × (kg ÷ 70)^0.25 |
| Sleep-ready (`CAFFEINE_SLEEP_MG`) | Under 50 mg, a rough mark |
| Safe in a day (`CAFFEINE_DAY_MG`) | 400 mg, after the European Food Safety Authority |

- The chart is 148 pt high, six hours back and eighteen ahead. Pointing reads off a moment. Pressing tries a can there without adding it, and your own curve steps back to 35%.
- With the keyboard on it, the arrow keys step by 15 minutes, Home returns to now, Enter or Space puts a can there, Escape takes it away.
- With no cans it is one line, not an empty chart.
- Show caffeine beside names (`settings::Caffeine`, on at first) puts the level under a name in the tree in `NUMERIC` `faint`, in whole milligrams from 1 mg on. The row grows from 28 to 41 pt, so a long name gives up no room. Others' levels come from the collection server (`monster::Levels`).
- Warn when caffeine runs low (on at first, 20 to 200 mg, starting at 80) raises one notice card, in `accent` and not a health colour, since nothing is wrong with the app. It comes only on the way down, never at launch, and stays out of the Error Log.
- Use my weight (40 to 150 kg, off at first) changes only your own estimate. The weight stays in this computer's settings file: not in the account, on a server, in the log or in Save Diagnostics. Others are worked out for 70 kg.

### Cards and cans

- Flavour palettes and rarity colours are in `apps/desktop/src/monster.rs`, layer stacks in `ui::fx::CardFx`. They belong to the cards, not to the theme.
- Cards sit on a fixed near-black cabinet in every theme, because glow and fire vanish on a pale panel.
- The can is pixel art that is real 3D (`ui::can3d`): one ray for each cell of a 72-row grid, traced against a 500 ml can's cross-section (`ui/can_shape.wgsl`, which `scripts/can-blender.py` also builds), lit in four dithered steps with an inked outline.
- Plain cans sway, from Rare up they turn fully, and a Legendary's is gold.
- The print is an original design, not Monster's artwork.

### Opening a can

An opening plays in the cabinet (`ui/monster/stage.rs`), in the beats of `monster::Beat`. The can comes out of the dark without its print and tells what it is clue by clue.

| | Clue | When | Says | What you see | What you hear |
| --- | --- | --- | --- | --- | --- |
| 1 | The pour | from the start | the flavour's line | How the still colourless liquid moves (below) | A sound of the same movement |
| 2 | The colour | 0.56 s | the flavour | The liquid takes its two colours | A call of two notes, its own for each flavour |
| 3 | The hoops | from 0.94 s, one every 0.42 to 0.48 s | the rarity | The can takes a step toward you and throws a hoop of liquid around itself, which stays: one for a Common, five for a Legendary. The light takes each hoop's colour | A step and a glass note, higher each time |
| 4 | The drop | while it holds still | the first of its card | A drop falls on the lid and splashes up as a crown | A single plink |

The pours: Classic shoots up in two fountains, Ultra rises in bubbles, Juice gushes from left and right in turn, Java swirls around the foot, Rehab rains, Reserve comes down as a curtain, Espresso runs in two thin threads, and any other flavour is one blob circling the can.

Rules of the clues (`monster/clues.rs`, held by tests):

- They always come in this order, and each is tied to one thing of the card.
- Each differs in shape, movement or count and in sound, never in colour alone.
- None ever lies, and there is no near miss: the can holds still before one more hoop would have been due.
- Until a clue is due, openings that differ only in it are the same to the last drop, the light, the sound and what a screen reader finds included.

Then it opens, with the one bright flash there is. The can shows its print, and its drink forms the card and, from Uncommon up and where there is room, the rarity in letters. A Common only fizzes. Only a Legendary splashes out of the cabinet, so that it stays an event.

| | Common | Uncommon | Rare | Mythic | Legendary |
| --- | --- | --- | --- | --- | --- |
| It holds still | 1.2 s | 1.6 s | 2.1 s | 2.5 s | 3.0 s |
| It opens | 1.5 s | 2.1 s | 2.5 s | 3.0 s | 3.6 s |
| The card shows | 2.0 s | 3.2 s | 3.7 s | 4.3 s | 5.0 s |
| It is over | 3.2 s | 5.7 s | 6.2 s | 6.9 s | 7.9 s |

- The clues are explained only afterwards, by a line under the card's name that says what this can's were ("Gushes: Juice · 3 hoops: Rare").
- The can is saved before any of it. A click or Escape goes to the card, a second one to the end. Leaving in any way ends it as if it had run out, and your channel is told once, at that moment.
- A card that arrives while the page is out of view isn't opened. Under Reduce Motion the card is simply there.
- `ui/opening.rs` draws it, `ui/opening/walkout.rs` has what happens when, `pours.rs` beside it the clues' liquid, `forming.rs` the card and letters.
- The drink is a seeded particle fluid (`apps/desktop/fluid`), worked out on its own thread (`worker.rs`) ahead of the picture, which never waits for it. A large window is drawn coarser to spare weak graphics chips.
- Pipelines are built and drawn with once soon after launch (`ui/fx.rs`), and textures keep their size, so nothing is made in the middle of an opening.
- Motion and sound follow the window's clock. The sound (`reveal_sound.rs`) is synthesised on its own output stream, so it plays while disconnected.

### Leaderboard and account

- The podium (`ui/monster/podium.rs`) is the dark cabinet in light mode too, with scores in `FIGURE`. Rows after it are 64 pt, yours on 8% of `accent`.
- Bars have the colours of the rarities the points are from. In the race (`ui/monster/race.rs`), which the arrow keys read off too, the first three have their medal's colour, you `accent`, the others grey.
- What a can brought is said under its card, never while it is still being opened.
- Someone else's board is built from the same parts, but read-only.
- Signing in (`ui::monster::sign_in`, Settings › Profile) is one card with one thing in it at a time: a title, one muted sentence and a single Primary button, which reads Sending… while its request is out. The server's own words for a failure show as error text above it. In setup it is at most 460 pt wide.
- It shows only when the build has a collection server (`FLEXSPEAK_BACKEND_URL`).
- The account's address is masked, because the window may be on a stream.
- A row names its subject once: its button says only what pressing it does (Change…, Delete…), and all of it to a screen reader.
- Settings sync has no switch. While this computer and the account first differ, nothing changes until Use My Account's or Keep This Computer's is pressed; a computer without settings takes the account's unasked. `settings::Synced` is the allow-list of what travels.

## Interface size

Settings › Appearance › Interface Size (100, 110, 125 or 150%; Ctrl with + or − to step, Ctrl+0 to reset) zooms the whole window as a browser does (`Cx::zoom`), so every size in this document grows together. It is held back while the window is too small for it (`ui::interface_zoom`), and doesn't sync, since it suits one screen and not another.

## Motion

Springs, not curves:

| Token | Time | Use |
| --- | --- | --- |
| `PROMPT` | 0.08 s | What opens under the pointer |
| `OPEN` | 0.22 s in, 0.16 s out | What a press opens over the stage, such as the chat |
| `BAR` | 0.14 s in, 0.18 s out | The bar over a stream |
| `PRESS` | 0.16 s | A switch |
| `QUICK` | 0.22 s | Hover and small state changes |
| `SETTLE` | 0.38 s, slight bounce | Panels and layout |
| `READING` | 0.45 s | Colours following data, such as health |

- Nothing animates on the first frame, except that the card of your servers fades in on launch. Rune honours Reduce Motion.
- Idle windows draw nothing. Only the 1 s usage tick and pulse loops request frames.
- Readings that change every second or faster step without a spring, so a call doesn't keep the window drawing. The microphone's meter (`widgets::live_meter`) and the voice in the threshold's slider are `Live` values, which move without the view being built again.
- `widgets::pulse` (12 fps) is for short-lived work: connecting, pending, recording. Between two attempts to reconnect the dot holds still. Lasting states get `widgets::lit_dot`.
- Pages cross-fade. Members, stream rows, requests and peer details fade in and out.
- Streams glide (`SETTLE`) when you change the layout, the large one over the others. Changes from the server land at once.
- Every stream's box keeps its key on one canvas (`tiles` in `ui/streams/stage.rs`) in every layout that fits the pane. Under another parent it would be a new element, and the stream would be drawn twice while one copy fades. A grid that scrolls has its boxes elsewhere and cross-fades.

## Charts

- Charts are Rune vector shapes sized from layout.
- Connection charts show 60 s with health-coloured segments, a translucent band for how much the ping varied, and gaps for missing data. Stale or unavailable data never appears healthy.
- CPU and memory history shows 5 min as a line over a 12% area fill, with the latest reading marked.
- The caffeine chart is `accent`, since it measures no health. The past is a line over a 16% fill, the projection carries on at 55% over a 7% fill, so an estimate never passes for a reading. The sleep-ready level is a dashed `wash` line.
- Its scale has room for one more can, so trying one doesn't change it. It moves on once a minute and never animates, and the reading under the pointer is drawn over the cached curve.

## Words

- Say it once: not in the title and again under it, not in a label and again beside its control.
- No line explains a control that explains itself. If a page needs a paragraph, the control is wrong.
- Buttons, menu entries, headings and the dialogs they open use title case (Kick From Channel…, Join on Connect), except a title that is a question (Delete your account?). Everything else is sentence case, an icon button's tooltip too (Stop sending).
- A menu entry ends in … only when a dialog follows.
- What went wrong is told in the app's words: what didn't work, and why if that is known ("Can't read that file: it isn't there any more."). `file_words::sentence` makes that sentence of an error. What the system, a library or a server says goes to the log.
- The same thing has one name everywhere: Include your PC's sound (Include this app's sound for a window on Windows), Share Options…, Always Watch, tray icon.
- Spelling is British, with -ize: colour, flavour, grey, recognize. Settings are found by the American words too.
- A date has its day first and a time 24 hours: "12 Dec", "Yesterday, 21:40". The year is only there when it isn't this one ("14 Mar 2024").
- Thousands have a comma ("1,284"). Sizes are in KB, MB and GB, bitrates in kbit/s and Mbit/s.
- People, channels, servers, files and devices are named by others, up to the longest name there can be and without a gap in it. On one line a name or a button's words are cut, with all of it in a tooltip wherever it stands nowhere else. Text that wraps breaks inside a word where it has to (`wrap_anywhere`), and a dialog's title with a name in it goes through `widgets::title_with`.

## Previews

`cargo run --locked -- --snap out.png --scene <name> --scale 1` renders a screen headlessly with demo data, and `python scripts/scenes.py` names the scenes a change shows in. The scenes are in `apps/desktop/src/ui/scenes/`, a file for each topic. The test `scenes/tests/fit.rs` fails where something runs out of its box at a side or a text is wider than its room. [Previews](development.md#previews) has the rest.
