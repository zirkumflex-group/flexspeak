# Setup, controls and saved settings

How Flexspeak behaves, setting by setting. Streams have [a page of their own](streaming.md).

## First launch

Without a `settings.json`, the app opens setup. Only the nickname is required.

| Step | What it does |
| --- | --- |
| **Name and Server** | Your nickname and the servers to save, by address or `ts3server://` invitation |
| **Permissions** | Shown only where the system still has to be asked for something |
| **Audio** | Devices, volume and how you talk |
| **Account** | Signs in or creates an account; **Skip** goes on without one. Missing in a build without a backend |

- **Have an Account? Sign In** on the first step takes over the settings and servers of your account, then setup goes on.
- Settings are written when the Audio step is done. If you close setup before that, the next launch starts it again, unless an account's settings were taken over.
- A server that needs a password asks for it as you connect. Setup asks only if an invitation contains one.
- **Settings → General → Run setup again** repeats setup over what is saved. **Cancel** there changes nothing.

### A settings file that can't be read

The file is kept, and a card leads to **Settings → General → Settings File**, which names the error and its line. Repair the file and Flexspeak reads it by itself, or choose **Start Over**, which keeps it as `settings.damaged.json` and runs setup. Until then, nothing you change is saved.

### Settings from TeamSpeak

If TeamSpeak 3 or 6 is found, the first step offers **Use My TeamSpeak Settings**. Nothing is read before you press it.

- It brings over your name, server bookmarks, [identities](#teamspeak-identities), microphone and speakers (matched by name), how you talk and the push-to-talk release delay. TeamSpeak 3 also has [friends and blocked people](#friends-and-blocked-people).
- What you had typed stays. With both versions installed, each server comes once, and TeamSpeak 6 wins for the rest.
- A server keeps the identity TeamSpeak uses there. A server you type in gets TeamSpeak's default identity.
- Server passwords, shortcuts and the voice activation level are not imported. Choose the push-to-talk key in the Audio step.
- TeamSpeak documents neither file, so anything unexpected is skipped and the card names what couldn't be read. TeamSpeak 6 keeps the display name in one record with login data: only the name is copied, the rest is neither kept nor logged.

| | Settings file |
| --- | --- |
| TeamSpeak 6, Windows | `%APPDATA%\TeamSpeak\Default\settings.db` |
| TeamSpeak 6, macOS | `~/Library/Preferences/TeamSpeak/Default/settings.db` |
| TeamSpeak 3, Windows | `%APPDATA%\TS3Client\settings.db` |

The Linux location of TeamSpeak 6's file is assumed, not confirmed.

### Devices

Microphone and output start as **System default** and follow the system's choice within a few seconds. A device you pick from the list is saved by its ID. While it isn't connected, the system's default [stands in](error-handling.md#missing-devices).

The microphone test makes no server connection and needs both devices. It uses the way of talking you chose, so with Push to Talk you hold the key.

### Permissions

The Permissions step, and the page of that name in Settings on a Mac, show what the system allows for microphone, screen sharing and your PC's sound: **Allowed**, **Not allowed**, **Not allowed yet** (never asked), **Not needed** or **Unknown**. Reading the status never prompts.

- **Give Access** shows the system's prompt, or opens the privacy settings if access was denied before.
- macOS may need the app reopened before a screen recording grant takes effect.
- Windows restricts only the microphone. If it refuses it, **Microphone access** shows under the microphone in **Settings → Audio** and in setup.
- Camera access is requested when you go live with a camera. Accessibility permission is never requested.

For contributors: macOS has no public status call for system audio, so it is read with TCC's `TCCAccessPreflight`, loaded at runtime, and falls back to **Unknown**. Requesting it runs a brief output loopback whose samples are discarded.

## Window and tray

The window is at least **760 × 560** logical pixels. On Windows it reopens where it was last closed, unless that place is no longer on a connected display. Only one copy runs: opening Flexspeak again brings the running window to the front.

- **×**, Alt+F4 and **Close window** on the taskbar button disconnect and quit at once. They ask only while files are being sent or downloaded.
- **Settings → General → When you close the window** can hide the window to the tray instead (**Minimize** without the tray icon), or ask each time. Without a server, × always quits.
- Hidden, every server stays connected. Click the tray icon or choose **Show Flexspeak** to return. **Quit Flexspeak** in the tray menu always quits, and asks only about files.
- **Disconnect** asks first only while files are still being sent to that server's chat.
- **Start with Windows** opens Flexspeak at sign-in through a Run entry for the current user. It shows off if Task Manager disabled it, and turning it on clears that. **Start minimized** starts in the notification area.

## Saved servers

The home screen has a card with one row per server, each with a pencil and its own **Connect** button. Return connects to the first one. **Settings → Servers** has the same list.

**Add Server…** asks only for the address; the rest is under **More options**. Added from Settings, a server only joins the list. Added anywhere else, Flexspeak connects to it.

The pencil opens everything about a server:

- **Name**: without one, the server's own name shows, and its address until you have connected once.
- Icon: a picture you choose, or the server's initials. A few known servers bring their own. A chosen picture stays on this computer.
- **Address**: a hostname or IP address, with a port if needed. It must be unique in the list.
- **Password**: kept until the app quits. On Windows, **Remember password** keeps it in the settings file, sealed with DPAPI for the signed-in user. Other systems don't offer that.
- **Your nickname** and **Your identity** on this server.
- **Connect when Flexspeak opens**.

While you are on a server, its address and password can't be changed and it can't be removed. A new identity there needs a new connection: the button says **Save and Reconnect**. **Remove** asks for a second press.

### Nickname

**Nickname** in **Settings → Profile** counts on every server without a nickname of its own. A new one takes effect at once while connected. **Change Nickname…** on your own row in the channel tree opens the one that counts there.

- If a server refuses a nickname, a card says so and you keep the old one there.
- After a crash or a cut line, the server may still hold your name. You then have another one until the old connection is gone.

### Connecting by itself

A server with **Connect when Flexspeak opens** is connected to at every start, and the first such server is shown. Flexspeak keeps trying until you cancel; its row says why it can't connect and when it tries next, and **Try Now** skips the wait. A server with a password needs **Remember password**, so this works on Windows only. A restart for an update returns to the servers and channels you were in instead.

Right-click a channel and tick **Join on Connect** to join it on every connection to that server. There is one such channel per server. A channel that was removed or that you may not join is skipped, and one with a password asks for it.

### Bookmarks and invitations

**Import From TeamSpeak…** beside **Add Server…** lists the bookmarks that aren't saved yet. They come with name and identity, but without the password.

A `ts3server://` invitation pasted as the address fills in the password, nickname and channel where those are empty. If you already have the server, the invitation takes you there, into its channel, and leaves what is saved unchanged. If you chose a name, nickname, identity, icon or automatic connection in the dialog, it stays open and points to the saved server instead.

## Server view

The sidebar holds the channel tree, the server log, your screen share and the voice buttons. The rest of the window is the stage, where streams play. The sidebar is 208 pixels wide, and can be dragged only with the [large chat](#large-chat).

**Log** lists who connected, moved and left, kicks and bans with their reason, and who shared. It keeps the last 1000 entries of each server. Its magnifier searches the lines as they read and can filter to one person.

**Share**, on a TeamSpeak 6 server, goes live with your main screen in one click and no confirmation. A button above it does the same with the game you are playing. The speaker beside it includes your PC's sound, which is remembered, and the sliders open the share dialog.

These one-click shares are **public**, unless you last picked **Private** yourself in the share dialog or a private share is already running. See [streaming](streaming.md).

Opening Statistics or Settings leaves your share and the streams you watch running.

## TeamSpeak identities

A server knows you, and the groups it gave you, by your identity: a private key, not your name. Flexspeak makes one at the first launch and uses it everywhere until you choose another. To be the person a server already knows, bring over the identity TeamSpeak has:

- **In setup**, with everything else from TeamSpeak.
- **On the server**: if you arrive as a guest and TeamSpeak is on this computer, a card asks **Used TeamSpeak here before?** **Use My Identity** reads your identities, takes the one TeamSpeak uses for this server and reconnects you into the same channel. **No** doesn't ask on this server again. Nothing of TeamSpeak's is read before you press the button.
- **In the server's dialog**, under **Your identity**: the list has **Flexspeak's Own**, every identity that came over (marked **TeamSpeak:**), and more **From TeamSpeak** or **From a File…**.

Each server can have its own identity. A new server starts with the one more than half of the others use, else with Flexspeak's own. Changing it on a server you are on reconnects you to the same channel; the chat and what you typed stay.

**Settings → Profile → TeamSpeak Identities** lists and imports them:

- **Import From TeamSpeak…** copies every identity TeamSpeak 3 and 6 have here. TeamSpeak's own files are only read. Importing again adds what is new, or takes over a higher security level.
- **From a File…** reads one that TeamSpeak 3 exported (Tools → Identities → Export).
- An identity can be removed once no saved server uses it. That removes Flexspeak's copy only.

**Settings → Profile → Linked identities** links them to your account. Shared channel history, and what your channel sees of your collection, need the identity you use on that server to be linked.

Good to know:

- If the file of a chosen identity is missing, Flexspeak doesn't connect to that server, rather than arriving as someone else.
- A server lets one identity connect only so often at a time. TeamSpeak running with the same identity, or an old connection the server hasn't dropped, can keep you out.
- Identities, and which server uses which, stay on this computer.
- They are saved as one file each in `identities`, beside Flexspeak's own `identity.txt` (`--identity-path` prints where), with owner-only permissions on Unix. **They are private keys: whoever has the file can be you on a server.** They are never logged and not part of Save Diagnostics.

## Extras

**Settings → Extras** has a switch for each optional part. One that is off shows nowhere, and the backend isn't asked anything for it. What you saved in it stays.

| Extra | At first | When off |
| --- | --- | --- |
| **Whisper** | Off, unless you have a list or a whisper-back key | Lists stay, their shortcuts are free for something else. Whispers *to* you still play |
| **Friends and blocked people** | Off | Marks stay, and blocked people stay muted |
| **Monster** | Off, until your account has a can | No button in the title bar and no caffeine beside names. A card somebody opens is an ordinary chat line, without sound or pop-up |
| **Large Chat** | Off, with a switch for each saved server | The chat opens over the stage's corner |
| **LiveYourLife** | On as soon as you are on that server | Its channels and people show as on any other server |

- LiveYourLife's row shows only while you are on that server or have it saved.
- If something else took a whisper shortcut in the meantime, it keeps it and the list has none.
- Switches you set travel with your account. What is on by itself is worked out on each computer.

Two more switches are there while you are signed in, both on by default:

- **Share what you track**: others can open your Monster board and see your caffeine beside your name. This holds even while Monster is off, until you switch it off here.
- **Tell my channel about new cards** (while Monster is on): opening a card writes a line in your channel's chat, once an identity is linked to your account.

### Large chat

For servers where people write but nobody shares a screen. On a server switched on under **Large Chat**, the chat fills the window beside the channels. Ctrl+Shift+C (⇧⌘C on a Mac) moves the cursor into the message box and out again.

Drag the line between channels and chat to change the width, and double-click it to reset. The width counts for all servers with the large chat and stays on this computer.

If somebody shares their screen, **Watch** with their name stands beside the search. While you watch, the stream has the window and the chat moves to its corner.

## Friends and blocked people

An [extra](#extras). When on, a person's menu in the channel tree has **Add Friend** and **Block**.

- A friend's name is green and a blocked person's red, in the tree and in the chat.
- Both have their own sounds for joining and leaving your channel. Being kicked, banned or losing the connection keeps its usual sound.
- Blocking someone also mutes them. **Unmute** lets you hear them while they stay blocked. Unblocking them, or making them a friend, unmutes them.
- Blocking doesn't hide what they write and doesn't stop their pokes.

A mark goes by the person's identity and holds on every server that knows them by it. TeamSpeak 3 and TeamSpeak 6 servers know the same person by different identities, so mark them once on each. Marks travel with your account. Turning the extra off keeps the marks and the mutes.

**Import From TeamSpeak…** on the page reads the ones TeamSpeak 3 has on this computer and never changes them. Someone you marked differently here is not preselected. A blocked person you unmuted in TeamSpeak stays unmuted. Custom names and volumes aren't imported. TeamSpeak 6 keeps its contacts online, so there is nothing to read.

Only TeamSpeak 3 has recordings for these sounds. With TeamSpeak 6 alone, Flexspeak's own sounds play.

## Several servers at once

The server's name in the title bar opens the list of servers, with **Add Server…**, **Edit Server…**, **Disconnect** and, for the server on screen, **Show Every Channel's People**. Unticked, that narrows the tree to your own channel; each server keeps its own choice. A new server comes to the front once connected, unless you picked another meanwhile or are in full screen.

**Your microphone goes to every server you are unmuted on, whichever is on screen, and you hear every server you haven't deafened.**

**The mute and deafen buttons, the global shortcuts and the tray menu change only the server on screen.** People on other servers go on hearing you.

With two or more servers connected, a rail on the left has a tile for each. Click it, or press Ctrl+1 to Ctrl+8 (⌘ on a Mac), to show that server.

| On a tile | Meaning |
| --- | --- |
| Open microphone | People there hear you; green while your voice goes out |
| Struck microphone | You are muted there |
| Microphone with a lock | You are unmuted, but the channel doesn't let you talk |
| Struck headphones | You are deafened there |
| Green ring | Someone is talking there |
| Number | Messages wait for you |
| Hand | Someone poked you |
| Small screen | You are live there |
| Amber dot | Connecting or coming back |

- Press the microphone or headphones under a tile to change just that server, without switching to it.
- A tile's right-click menu also has **Find Me** (scrolls to your row in the tree), **Talk Only Here** (mutes you on all the others), **Stop Sharing** and **Disconnect**. A server that is down has **Try Now**. With one server there is no rail; right-click its name in the title bar.
- The streams you watch stop when you switch away and come back when you return, if they are still live. A stream whose streamer let you in by hand doesn't come back. Your own share keeps running.
- All servers share the microphone, playback device and echo cancellation. A device that goes [disconnects nobody](error-handling.md#missing-devices).
- A poke on another server waits until you switch to it. A server you deafened makes no sounds for people or streams while it is off screen.
- Devices, processing and transmission can be changed while connected, without a gap.
- The microphone test runs only without a server; connecting ends it.
- An update's restart reconnects every server, muted, deafened and away as before.

## Global shortcuts

They work while any app is in front, on every page, for the [server on screen](#several-servers-at-once), and only while connected. Set them in **Settings → Shortcuts**.

| Action | Default |
| --- | --- |
| **Mute microphone** | `Ctrl+Shift+M` |
| **Deafen** (stops playback and your microphone; undeafening restores the mute state from before) | `Ctrl+Shift+D` |
| **Push-to-talk key**, see [voice transmission](#voice-transmission) | `Ctrl+Shift+Space` |

**Change** records a new shortcut and saves it at once. Escape cancels, Backspace clears it.

- Each action needs a different shortcut, or none.
- A single key works, but no other app gets that key while Flexspeak runs. Function keys avoid the problem.
- On Windows a shortcut can also be the middle or a side mouse button, with or without modifiers. Those are only listened to, so other apps get them as well.
- A key that another app holds says **In use by another app**, and Flexspeak takes it once it is free. A failed change keeps the previous shortcut.
- In the settings file, shortcuts look like `Ctrl+Alt+D`, `F8` or `CmdOrCtrl+Shift+M` (Command on macOS, Control elsewhere).

A shortcut needs exactly its own modifiers. **Also while holding Shift, Ctrl or Alt** (off by default) lets all of them work while one of those is held for something else, such as Shift to run in a game:

- Each extra combination is then taken from other apps too. One that another app holds is skipped without a message.
- A combination that is set for something keeps its own action. If two shortcuts match, the one that names more of the combination wins.
- The Windows key (⌘) never counts, and `Alt+F4` still closes windows.
- On Windows, Shift with a number pad digit does nothing, because Windows reports it as another key.

### Platforms

- macOS and Windows use the native hotkeys, Linux uses X11. Native Wayland isn't supported and is reported as unavailable.
- Some Windows games turn off other programs' hotkeys (`RIDEV_NOHOTKEYS` or exclusive DirectInput). Mute, deafen and whisper keys still work there, because Flexspeak also hears them through raw input. The game then gets the key too.
- If the game runs as administrator, the shortcuts work only if Flexspeak does too.

### Keys and keyboard layouts

The settings file names keys as a US keyboard does (`Slash`, `Backslash`, `Z`).

- **Windows**: a name stands for a virtual key code, and your layout decides which key has it. On a German layout, `Slash` is `#` and `Backslash` is `^`. The app shows what the key types. After a layout change, a shortcut stays with its code. `keyboard.rs` translates both ways, also for shortcuts imported from TeamSpeak.
- **macOS**: a name is a position, shown by its US name.
- **X11**: a name is the character a key types, which recording doesn't take into account yet.

AltGr counts as Ctrl and Alt: `AltGr+E` is recorded as `Ctrl+Alt+E` and can then no longer type `€`. A few keys have no name here, such as `!` on a French layout, and can't be a shortcut.

## Whispering

A whisper goes to chosen people, channels or a group instead of your channel. While you whisper, **nobody else hears you, on any server**. Your microphone opens for it, also with Push to Talk and in a channel that doesn't let you talk. Muted or deafened, you stay unheard. Whispering is an [extra](#extras).

Three ways to whisper:

- **A list's shortcut**, held, or pressed to start and again to stop, as the list is set.
- **Whisper → Whisper Now** in the menu of a person, a channel or several selected people. **Stop** in the bar over the voice buttons ends it. This needs no global shortcut, so it also works on Wayland.
- **Whisper back**, a held key in **Settings → Whisper**, answers whoever whispered to you last, and stays with them until you let go.

The bar over the voice buttons says who hears you. If nobody does, it turns yellow and says why, and what you say goes **nowhere**: a whisper never falls back to your channel, also when its list changes or is deleted meanwhile. After you let go, the end of your sentence, including the push-to-talk release delay, still goes to the people you whispered to.

### Whisper lists

**New List…** under **Whisper** in a person's or channel's menu starts a list with them on it. The same menu adds them to lists you have. **Settings → Whisper** holds all lists.

- **Who hears you**: people and channels, each channel optionally with its subchannels. **A Group** has a server group, a channel group, channel commanders or everyone, and how far around your channel the whisper reaches.
- **Name**: if empty, the list goes by who is on it.
- **Server**: a list with only people is for any server. One with channels is for the server you picked them on. A list for a group always belongs to one server, since group numbers differ between servers.

People are remembered by identity and channels by name. A list for any server goes where somebody on it is, and to the server on screen first. If you change a saved server's address, its lists follow, except those for a group.

A whisper names at most **64** people and channels, because TeamSpeak 3 servers may drop larger ones. The last ones are left out, and the list says so.

**Import From TeamSpeak…** offers the lists of TeamSpeak 3 and 6 on this computer, or an exported `.whisperlist` file, which can also be dropped on the page. TeamSpeak isn't changed. A shortcut that is taken here or can't be carried over is left out, and the dialog says so beforehand.

### Whispers to you

They are heard whether the extra is on or not. Under **Advanced** in **Settings → Audio**:

- **Accept whispers**: off drops them with no sound.
- **Quieter channel while someone whispers** plays everyone else at half volume meanwhile.

Whisper settings stay on this computer.

## The Settings window

Open it with the gear or Ctrl+, (⌘, on a Mac). It isn't available during setup.

- **Search** (or press `/`) finds settings on all pages, also by TeamSpeak's words for them. ↑ and ↓ move through the results, Enter opens one.
- Escape clears the search, then closes the window.
- Every setting saves as it changes; sliders save when Settings closes or the app quits. Quitting waits up to five seconds for the file.
- **General** has starting and closing, updates, setup, the bug report and the Error Log. Its **Advanced** part has **Debug logging**, and **Log files** and **Settings file** with **Open Folder**.

## Microphone activity

**Input level** in **Settings → Audio** shows the level during a test, or while you are unmuted and allowed to speak in a call. **Test** checks the microphone without connecting.

**When you connect** decides how the microphone starts:

- **Start Muted** (default) mutes it on every server you connect to.
- **As I Left It** restores microphone and sound as they were when you were last on that server. A server you haven't been on since choosing this starts muted.

A dropped connection that comes back, and a restart for an update, keep what you had either way.

Two notices in **Settings → Notifications**, both on by default:

- **Tell me when my microphone is on**: when a connection comes up with the microphone open, a notice with **Mute** shows for eight seconds, or a system notification if the window is minimized or hidden. It also shows when settings synced from another computer open the microphone.
- **Tell me when I talk while muted** (macOS and Windows): shows **Unmute** after about a second of talking, at most once a minute. It pauses for ten seconds after you mute yourself, while you hear others or a stream, and with Push to Talk unless the key is held.

While the window is out of sight, on Windows also behind a full-screen game, the sound **Talking while muted** can say it instead, also with the notice off. It is off by default. What the microphone hears for this is looked at on this computer and discarded at once.

## Playback volume

**Settings → Audio → Volume** sets this app's volume from 0 to 100% (default 100%). It doesn't change the system volume, and 0% doesn't mute your microphone.

## Channels and clients

Click a channel to join it. Right-click it for **Join**, **Collapse** or **Expand**, **Join on Connect**, **Move Everyone Here** and **About Channel**, which has its topic, limit, password and description.

- A health dot stands before each name, and microphone or sound icons only while someone is muted or deafened. Someone away has a grey name and a moon. The tooltip has their groups and away message.
- Headphones or a microphone with a small cross mean that the device is missing.
- Only a folded channel has a number: the people in it and below it.
- A channel whose members the server doesn't show is marked as such, not shown as empty.
- The server decides about joining. A channel that turned you away as full stays grey until somebody leaves, or its limit or your groups change. Channel passwords are kept in memory only.
- Flexspeak doesn't support TeamSpeak's old voice codecs, so you can't join such a channel. If you end up in one, you stay connected, but can neither talk nor hear anyone there.

### Spacers and large servers

Channels named as TeamSpeak spacers (`[cspacer]`, `[lspacer]`, `[rspacer]`, `[*spacer]`, `[spacer]`, with an optional counter) show as section labels that can't be joined.

A server with **40 or more channels** is drawn more quietly:

- Lines and empty spacers become space, and an empty channel is one low grey row.
- Three or more empty channels in a row that differ only in a number share one row, with a number for each.
- Click a label to hide the empty channels under it; the label says how many. A section starts closed only if you can't join any of them. **Show Empty Channels** in the server name's list shows them all.

### Yourself

Your own row's menu has:

- **Away…** with an optional message, ended by **I'm Back**. It lasts until you disconnect. Your microphone and sound stay as they are.
- **Change Nickname…** and **Change Identity…**.

For a name that is only for now, double-click your own row, or press Return on it. It is saved nowhere and lasts until you disconnect or an update restarts the app. An empty field brings the saved name back.

### Other people

Right-click someone, or a selection:

- **Mute** and **Volume…** (0 to 200%) change only what you hear. They are remembered by identity, across servers.
- **Message**, **Poke…**, **Stats**.
- **Move to Your Channel** and **Move to Channel**.
- **Manage** has **Groups…**, **Kick From Channel…**, **Kick From Server…** and **Ban…**. Kick and ban show only where the server allows them for everyone selected, and ask for a reason and confirmation.

Select as in a file list: click, Ctrl-click (⌘), Shift-click for a range, Space on the keyboard, Escape to clear. A range skips people who are folded away.

**Move Everyone Here** in a channel's menu takes everybody in your channel there, yourself included. People you can't move stay behind and are named in the menu.

**Groups…** applies each change at once:

- **Server Groups** can be ticked in any number. **Some** means that only some of the selected people have the group.
- **Channel Group** is a single choice, for the channel they are in.
- The server's default group is greyed out, since nobody can be added to or removed from it.

### LiveYourLife

An [extra](#extras) for the community server `ts.lyl.gg`. While it is on:

- All channels show in the server's order, with nothing to open or close. Rooms that differ in a number share one line.
- Names lose their emoji and what their heading already says. The tooltip has the full name.
- People carry up to three of the server's role icons. Within a channel they are sorted by talk power, then by role, then by name.
- Only roles that say who someone is are shown.
- Icons are fetched from the server when first needed and kept in `role-icons` beside the settings file.

## Text chat

The chat opens over the stage's bottom right corner and never resizes a stream. On a server with the [large chat](#large-chat) it fills the window. Ctrl+Shift+C (⇧⌘C on a Mac) or the chat button opens and folds it, and Escape in the message box folds it too. Drag its top edge to change the height, and double-click it to reset.

It has three places: your channel, the whole server, and single people.

### Layout

**Settings → Chat** picks one of two:

- **Tabs**: a tab for each conversation, and **All** for every one together. A channel you left keeps a fainter tab while it has something to read; you can't write there. **Conversations in the bar**, under **Advanced**, is **Side by Side** (the bar scrolls) or **Grouped** (one tab each for channels, the server and people).
- **One Feed**: every line in one stream, tagged `#Channel`, `Server`, `to you` or `to Name`. Chips narrow it to one kind. The channel's **#** at the start of the message box chooses where it sends, and Escape there returns to the channel.

Close a conversation with **×**, a middle click or Delete.

### Writing

- The empty message box names who gets the message. A **To** line shows where the message goes if that isn't the obvious place, such as after you changed channels with a message half written.
- Double-click someone in the channel tree, or choose **Message**, to write to them. You can write back to someone the tree doesn't show, such as a query bot, once they wrote to or poked you.
- Unsent text waits with its conversation. If a server throws you off, the text comes back once you are on it again; attached files don't.
- ↑ in an empty box brings back your last message.
- A message holds up to 1024 bytes. If the server refuses it, you get the text back, or the line is marked **Not sent** with **Try Again**.
- A private conversation is filed under the person's identity. The message box locks while they are off the server.
- A line's sender is who wrote it, even if someone else has the name now.

### Unread messages and mentions

A line that names you is tinted. Your whole name counts, or its first word of three letters or more, in any case. A clan tag in brackets and small words such as "The" or "Der" are skipped.

- While Flexspeak isn't the window in front, new messages wait as unread. A private message or a mention also flashes the taskbar button. **New** marks where the unread ones start. The sound **Private message or mention you don't see** plays whenever the conversation isn't on screen, also while Flexspeak is in front.
- Minimized or hidden, a system notification says who wrote to you or mentioned you, never what they wrote. **Settings → Notifications → Notify me in the background** switches these off.
- On Windows a click on a notification opens what it is about. If none come, check Flexspeak's switch under Windows' **Settings → System → Notifications**.
- While the chat is folded, a new message shows on its corner for five seconds. **Show while chat is folded** and **Only private messages** in **Settings → Notifications** change that.

### History

TeamSpeak servers keep no history, so Flexspeak keeps its own in `chat.db` beside `settings.json`: SQLite, **plain text**, on this computer only. It has messages and pokes, filed under the server's identity, so another address or port of the same server finds them.

- Each conversation brings back its latest 200 lines. A server keeps its latest 10,000.
- **Keep chat history** in **Settings → Chat** turns off both saving and reading. **Clear History…** forgets every server's conversations.
- The server's welcome message, and its host message if it asks for one, shows once when you connect and isn't saved.

**Shared channel history.** On your account's TeamSpeak server, the one the Flexspeak backend keeps channel chat for, a channel also shows what was said before you joined: up to 30 days back, its latest 200 lines.

- The Flexspeak apps in a channel send the backend what is said there, **by everyone**.
- Before it keeps or shows anything, the backend checks that the identity you use is linked to your account, and asks the TeamSpeak server whether it is in that channel.
- It needs you signed in. On any other server nothing is sent, and private messages and pokes never are.
- Lines read back this way stay with the backend, not in `chat.db`.
- **Share channel history** in **Settings → Chat** turns it off.

### Files

On your account's TeamSpeak server, signed in, chat takes files and folders: drop them on the chat, paste them, or press the paperclip. They wait in the message box, and nothing leaves your computer until you send the message. On other servers the paperclip doesn't show, and a dropped file is turned down with the reason. TeamSpeak's own file transfer isn't used.

Each file goes to Zirkumflex Files. Once it is there, the conversation gets a line with its name, size, the day it is kept until and a link that **anyone can open** in a browser.

| Limit | |
| --- | --- |
| Files in a message | 20 |
| Size of a file, or of a folder's files | 25 GB |
| Sent per account | 50 GB a day |
| Kept | 7 days |

- Files are sent one at a time, only as fast as your voice allows. A transfer that broke off can be tried again and carries on where it stopped.
- If one of the attached files can't go, nothing is sent and the box keeps text and files.
- A file still sending when you leave its channel isn't posted in the new one. It waits with its link, and **Try again** posts it once you are back.
- A folder is sent as one zip. Links and junctions are left out. If a file in it can't be read, the folder isn't sent and the list names the file.
- The zip is a temporary file in `zips` beside the logs, so it needs that much free disk space. It is deleted once sent or removed, or when the app ends.

### Search and pokes

Ctrl+F (⌘F), or the magnifier, searches all conversations of this server at once: everything in `chat.db` and what was said since you connected. It finds lines that hold every word you type, in the text or the sender's name. **Show** opens a line in its conversation.

The chat draws a conversation's latest 300 lines, and **Show Earlier Messages** adds 300 more at a time.

Pokes you receive and send stay in the conversation as faded lines with a bell. Right-click one to write to them, poke them back or copy its message.

## Notifications and sounds

**Play sounds** in **Settings → Notifications** switches all sounds on or off. A poke always shows a system notification, also while Flexspeak is in front.

**What makes a sound** has the sounds in groups, each with a switch, and every sound with its own switch and a button to hear it. A group's switch keeps the switches of its sounds.

**Sound volume**: 100% plays the sounds as they are, every tenth below that is 4 dB quieter, and 0% is silent. A new install starts at 50%, which is 20 dB under full. All packs play equally loud.

**Sound pack** is Flexspeak's own, Soft, TeamSpeak's, or another one TeamSpeak 3 has:

- TeamSpeak's sounds aren't shipped with Flexspeak. They are read from a TeamSpeak install on this computer, and the choice shows only if there is one. With both versions installed, TeamSpeak 6's come first.
- The install location is confirmed on Windows and macOS for TeamSpeak 6, and on Windows for TeamSpeak 3. The others are assumed.
- TeamSpeak 3's male voice and downloaded packs (`%APPDATA%\TS3Client\sound`) are listed by name. Their `settings.ini` says which file is for what, and nothing outside TeamSpeak's `sound` folders is read.
- An event a pack has no file for plays Flexspeak's own sound. For people joining or leaving your stream, TeamSpeak's pack plays its stream sounds, slightly raised.
- A chosen pack that is gone plays as TeamSpeak's until it is back. The settings file has its folder in `sounds.folder`.

How sounds play:

- One sound waits for the one before it. At most two wait, the same sound isn't repeated within a second, and one that would start more than three seconds late is skipped.
- Your own mute, deafen, channel switch and disconnect play at once, in place of whatever was playing.
- People joining or leaving your stream play 6 dB under the other sounds.

## Connection health

The title bar shows a dot and your ping, or what is wrong: packet loss, a server that doesn't answer, or one that limits your requests. Point at it for loss in both directions and ping, each with a minute of history, and the app's CPU and memory (resident memory, RSS). **All Statistics** opens the [Statistics](statistics.md) page.

| | Good | Fair | Poor |
| --- | --- | --- | --- |
| Packet loss | below 1% | from 1% | from 5% |
| Ping | below 100 ms | from 100 ms | from 200 ms |
| Ping variation | below 20 ms | from 20 ms | from 50 ms |

These are guidelines of the app, not guarantees of a server. The worst reading decides, and Good needs all of them. Missing readings, and those older than 15 seconds, show as `—` and **Unavailable**, never as healthy. Idle time is no fault.

**People in Your Channel**, in Statistics, has the same readings for everyone else in your channel; click a row for its charts. The dots in the channel tree use the same data. People in other channels aren't sampled.

How it is sampled, while the server view or Statistics is visible:

- At most one statistics request per second and one outstanding, for you and everyone in your channel together.
- Your own readings every five seconds, with priority. Each other person at most every five seconds, the oldest first, so a large channel takes longer.
- A refusal or timeout stops the requests for that person until they or you rejoin.
- Only displayed figures are kept from the server's answers, not client IP addresses.

## Appearance

**Settings → Appearance** has **Colour Scheme** (System, Light or Dark) and **Themes**: Flexspeak (blue), Grove (green), Ocean (teal), Ember (orange) and Iris (violet). Each has a light and a dark swatch, and you choose one theme for light and one for dark.

System follows the computer within a second on macOS and Windows. On Linux it reads GNOME's `color-scheme` once at launch.

**Interface size** is 100, 110, 125 or 150%, also with Ctrl+Plus and Ctrl+Minus (⌘ on a Mac). A size the window is too small for takes effect once there is room. **Disable animations** (off by default) stops movement; without it, the system's Reduce Motion setting applies. **Hide system clients** (on by default), under **Advanced**, leaves server query logins out of the channel tree.

On an Omarchy desktop, Flexspeak follows the active Omarchy theme. Turn off **Match Omarchy theme** to use the themes here instead.

### More themes

**More Themes** lists the bundled Tokyo Night, Catppuccin and Omarchy palettes, and your own from `custom_themes` in the settings file. A theme added there appears as you save the file. The format is T3 Code's; roles beyond these are ignored:

```json
{
  "custom_themes": [{
    "id": "my-theme",
    "label": "My Theme",
    "appearance": "dark",
    "colors": {
      "canvas": "#101014", "chrome": "#16161c", "surface": "#1c1c24", "surfaceRaised": "#2a2a34",
      "text": "#e8e8f0", "textMuted": "#a0a0b0", "placeholder": "#707080",
      "accent": "#8ea8ff", "accentForeground": "#0b0f1c",
      "border": "#ffffff14", "error": "#ff7a8a", "warning": "#f2c46b", "success": "#6fdc9a"
    },
    "variants": { "light": { "canvas": "#ffffff", "surface": "#ffffff", "text": "#000000", "accent": "#264adc" } },
    "collection": { "id": "mine", "label": "Mine" }
  }]
}
```

- `canvas`, `surface`, `text` and `accent` are required.
- Colours may be `#rgb`, `#rrggbb` (either with alpha), `rgb()` or `oklch()`. One that would be hard to read on the theme's backgrounds is darkened or lightened.
- A theme that can't be read is skipped and named under the section. It never stops the settings from loading.
- A theme with the `id` of a bundled one replaces it.

The bundled palettes are derived from [Tokyo Night](https://github.com/folke/tokyonight.nvim) (Apache-2.0), [Catppuccin](https://github.com/catppuccin/palette) (MIT) and [Omarchy](https://github.com/basecamp/omarchy) (MIT). The [design system](design-system.md) describes the app's own colours, type and spacing.

## Account and privacy

**Settings → Profile** signs you in and out, changes your username, links identities and deletes the account. A build without a backend has only your name and identities there.

Others see your username, on the leaderboard and over your collection, **never your email address**. Until you pick one, it is `User` and a number. Usernames are unique.

### Settings sync

Signed in, your settings are the same on all your computers. What belongs to one computer stays there, such as devices, shortcuts, whisper settings, identities, chosen server icons and server passwords.

If this computer and your account have different settings when they first meet, Flexspeak asks which to keep. One set replaces the other, servers included, and nothing syncs before you answer. After that, changes from two computers are joined, down to a single server, person or switch. Where both changed the same thing, the change that reached the account first stays.

### Usage data and reports

**Usage data** (statistics for a recap) and **Crash and problem reports** are preset to on, but nothing is counted or sent before you press OK on the card about them, or switch one on yourself. See [what they hold](usage-data.md).

- Usage data is counted into `recap.sqlite` beside `settings.json` and sent to the account a day at a time. Each account on a computer has its own counts and switch. Switching it off keeps what was counted. **Delete usage data** removes it here and from the account, and stops the account's other computers too.
- Reports are switched for this computer only, as `problem_reports` in `settings.json` (`true`, `false`, or absent before you answered). `reports.json` beside it holds a random number for this computer and which runs were looked at. Switching reports off deletes it.

## Errors and rate limiting

Problems show as cards in a corner of the window, each with a close button and, where it helps, one action such as **Try Again**. The window behind stays usable. A closed problem stays quiet until you retry or it recovers.

If a server says you send too much, Flexspeak pauses optional requests for 10 to 60 seconds and slows down. Muting takes effect locally at once, and a refused mute or unmute is sent again after 1.5 seconds. See [errors and command pacing](error-handling.md).

## JSON file

The file is `settings.json` beside the local identity file. **Settings file**, under **Advanced** in **Settings → General**, shows where, and `--settings-path` prints it. `NATIVE_VOICE_SETTINGS` sets another path. On macOS it is:

```text
~/Library/Application Support/io.Venator.TeamSpeakNative/settings.json
```

[`settings.example.json`](../apps/desktop/settings.example.json) shows the portable format:

```json
{
  "servers": [
    {
      "address": "ts.zirkumflex.io"
    }
  ],
  "nickname": "Flexspeak",
  "playback_volume_percent": 100,
  "audio_processing": {
    "noise_suppression": false,
    "suppression_level": "moderate",
    "automatic_gain": false,
    "echo_cancellation": false
  },
  "transmission": {
    "mode": "continuous",
    "ptt_release_ms": 150,
    "voice_threshold_db": -40
  },
  "keybinds": {
    "toggle_mute": "Ctrl+Shift+M",
    "toggle_deafen": "Ctrl+Shift+D",
    "push_to_talk": "Ctrl+Shift+Space"
  }
}
```

Optional keys, most of them written only once they differ from the default:

| Key | Meaning |
| --- | --- |
| `name`, `nickname`, `default_channel` (`id` and `name`) in a server's entry | Its name, your nickname there, the channel to join |
| `input_device_id`, `output_device_id` | Chosen devices, for this computer only |
| `share_output` | The output a share takes your PC's sound from, for this computer only |
| `appearance` | `scheme`, `light_theme` and `dark_theme`, such as `"system"`, `"grove"` and `"ember"` |
| `auto_download_updates` | `false` stops background [update downloads](releases.md#in-app-updates) |
| `share_after_update` | `false` keeps your shares from going live again after an update's restart |
| `mic_start` | `"muted"` or `"as_left"`; `mic_left` holds how each server was left |
| `mic_on_notice`, `muted_notice`, `message_notices` | The notices about your microphone and messages |
| `announce_cards` | **Tell my channel about new cards** |
| `own_channel_only`, `closed_sections` | Servers narrowed to your channel, and closed sections in the tree |

- **Edits while Flexspeak runs** are taken over within a second. A change you just made in the app stays, unless the edit is about the same setting. An edit that can't be read is named by a card and copied aside as `settings.damaged.json` before the next save.
- **Missing keys** get their defaults. Invalid JSON, unknown keys, invalid shortcuts and an out-of-range volume are errors, and the file isn't rewritten. An older build refuses a file with a key it doesn't know.
- **Saving** writes a temporary file and renames it into place, so a failed write leaves no half-written settings.
- **Copying to another computer**: leave out the device keys or choose devices again. A remembered server password doesn't open on another computer or account.
- **Not in the file**: channel passwords and the private TeamSpeak identity. Server passwords are in it only if remembered, on Windows.
- A file with one `server_address` instead of `servers` still loads and is converted.
- Mouse buttons in shortcuts are `"Mouse3"` to `"Mouse5"`.

## Audio processing options

In **Settings → Audio**, **Noise suppression** is under **Talking** and the rest under **Advanced**:

| Setting | Effect | Platforms |
| --- | --- | --- |
| **Noise suppression: Standard** | WebRTC's suppressor, for little CPU: fans, hum and other steady noise. **Suppression level** is Low, Moderate, High or Very high; higher levels take some voice with them | macOS, Windows |
| **Noise suppression: Strong** | [RNNoise](https://github.com/xiph/rnnoise) through the pure-Rust `nnnoiseless`: also keyboard clicks and other clatter | All |
| **Automatic gain** | Keeps your voice at one level. Doesn't change the system's microphone volume | macOS, Windows |
| **Echo cancellation** (experimental) | Removes this app's own playback, voices and streams, from the microphone. Sound of other apps isn't removed | macOS, Windows |

- A **new install** starts with Strong noise suppression, automatic gain, voice activation and **Even out voices** on where available, and echo cancellation off. An effect that an existing settings file leaves out is **off**.
- Changes apply at once, also during a call or test.
- The microphone test bypasses echo cancellation, since hearing yourself through speakers is a feedback loop.
- Automatic gain remembers its level for each microphone in `microphone-gain.json` beside the settings file.
- On Linux, WebRTC preferences are kept but not applied.
- Shared system audio is never processed.
- If echo cancellation can't work with an output, the audio stops and a card says to turn it off or choose another output. Your voice is never sent unprocessed instead.
- A microphone channel that stays more than 20 dB below the loudest, such as the empty input of an audio interface, is left out.

For contributors:

- `noise_suppression` and `typing_suppression` hold one choice. `typing_suppression` on means Strong, whatever the other says. `noise_suppression` alone means Standard. Strong writes both on macOS and Windows, for builds that still have two switches.
- The order is: high-pass filter (with any WebRTC effect), echo cancellation, Standard suppression; then Strong suppression; then automatic gain; then the transmission mode; then Opus. Gain comes last because WebRTC doesn't raise a voice if that lifts the noise beside it above −50 dBFS.
- Processing runs in 10 ms frames of 480 samples at 48 kHz, Opus in 20 ms frames. With all effects off, samples pass through untouched.
- Echo cancellation's reference is the actual playback buffer, after volume, channel mapping and format conversion. After a reset, capture is discarded until reference timing arrives, at most 500 ms.
- Changing servers throws away the 70 ms the processors still hold, so nothing said to one server reaches the next.

## Voice transmission

**How you talk**, in **Settings → Audio** and in setup:

- **Always On** (`continuous`): everything is sent while you are unmuted.
- **Push to Talk**: sent while the key is held, whatever window is in front, and for the **Release delay** after it (0–500 ms, default 150 ms, under **Advanced**). You must be unmuted as well.
- **Voice Activation** (macOS and Windows): sent while you speak and are louder than **Sensitivity** (−60 to 0 dBFS, default −40).

A new install starts with Voice Activation, or with Always On where that isn't available. A settings file that names no mode means Always On.

Mute, deafen, a channel that doesn't let you talk and disconnecting override all modes. Without a push-to-talk key you still connect and hear everyone, and a notice says that nobody hears you. The same goes for Push to Talk on native Wayland.

### Push to talk on Windows

The key is only listened to, through raw input (`push_to_talk.rs`) and only in this mode:

- Other apps get the key as well. In Flexspeak's message box it types as usual; elsewhere in Flexspeak's window it only talks while you are connected.
- It can be a mouse button, or Shift, Ctrl or Alt by itself, left or right.
- Other modifiers may be held along with it: with `F8`, `Shift+F8` talks too. A mute or deafen shortcut that contains the key doesn't.
- Locking the screen, an administrator prompt or unplugging the keyboard ends talking. While you talk, the key is checked every 50 ms in case its release got lost.
- While a program running as administrator is in front, a key works only as a global shortcut, with exactly its own modifiers. A mouse button, or Shift, Ctrl or Alt by itself, doesn't work there.

On macOS and Linux (X11) the key is always a global shortcut.

### Voice activation

- The level is measured after microphone processing, so it differs from **Input level**. The slider shows it in its track, also while you are muted.
- With Strong noise suppression, RNNoise's speech probability opens the gate at 0.8 and holds it at 0.4. Speech for 100 ms in a row by WebRTC's detector counts too, which lets whispering through. Without Strong, WebRTC's detector decides alone, and typing opens the gate more often.
- An open gate holds down to 6 dB under the threshold and for 400 ms after the last speech. Up to 60 ms from before a word is sent along, 100 ms with Strong.
- Some background sounds, such as low, ringing key sounds, can still pass for a voice.

### Packet loss

While the server reports more than 1% of your voice packets lost, each packet also carries a rougher copy of the one before (Opus in-band recovery data). It uses part of the same bitrate and stops after a minute without loss. It needs a channel with Opus Voice at quality 6 or above. The log says `voice recovery data` when it changes.

### Native code

`apps/desktop/native/audio.cpp` is a small C interface to the WebRTC binary the app already links: two processors (echo cancellation with suppression, and gain alone) and speech detection.

- `cc` and `webrtc-sys-build` must use the same headers, defines and artifact as `libwebrtc`, so keep their pins aligned.
- `webrtc-sys` and `webrtc-sys-build` are patched to a fork (`[patch.crates-io]` in the root `Cargo.toml`). An upgrade means rebasing that fork's branch onto the new release tag.
- A native error stops the audio session instead of bypassing the speech gate.

## The voices you hear

**Even out voices** in **Settings → Audio** (on for a new install) brings everyone to −20 LKFS, before the volume you set for each of them. **Even out with everyone else** in someone's **Volume** dialog leaves them out.

`voice-levels.json` beside `settings.json` holds the level of the last 300 people, by the start of their identity, so they start at the right volume. It stays on this computer. If you delete it, the levels are learned again.

Each talker has their own buffer (`vendor/tsclientlib/src/audio.rs`). It grows when packets come late and shrinks once they come in time. After a stall, everything held up is played slightly faster until the delay is gone: about 3 s after a stall of 0.3 s, under 6 s after one of 0.9 s. With debug logging on, the `levels` line (`flexspeak::voice`) shows each person's rebuilt, filled in, dropped and late packets.
