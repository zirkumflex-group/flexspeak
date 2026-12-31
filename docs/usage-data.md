# Usage data and problem reports

Flexspeak can save usage statistics to your account for a monthly and yearly recap, and send crash and problem reports. Both are preset to on, but nothing is counted or sent before you press **OK** on the card that asks. Turn either off in **Settings → Profile**.

Both go only to the Flexspeak server. The exact fields are in [`usage.rs`](../packages/api/src/usage.rs) and [`report.rs`](../packages/api/src/report.rs). A build without `FLEXSPEAK_BACKEND_URL` has neither.

## Usage data

For each day:

- **Time spent**, by the hour: on servers, alone, with others and the longest stretch of it, talking, talking over others, deafened, listening to music bots, sharing, with a camera, watching and being watched
- **Counts**, by the hour: times you spoke and the longest, times you talked while muted, mutes and deafens, shares, streams watched, messages, files and their size, pokes sent and received, whispers, channel changes, kicks, lost connections and updates; the largest group and audience
- **People** you were with, watched or were watched by for a minute or more: TeamSpeak ID, name and how long
- **Channels and servers** you were in with others for a minute or more: name and how long
- **A random number** for the computer, so that several add up

It never includes what is said, written, shared or shown, and private messages aren't counted.

Each day goes to your Flexspeak account once it is over. Without an account it stays on your computer. Only your account can get it back out. **Settings → Profile → Delete usage data** deletes it from your computer and your account, and so does deleting the account.

## Problem reports

After a run with a crash or a problem:

- Day and length of the run, version, operating system, processor and memory size
- What failed and where in the code, the last places in the code before a crash, error codes and memory use
- How many streams were watched and shared
- A random number that tells computers apart, until you turn reports off

They hold no names, addresses, chat or servers, aren't tied to your account and are deleted after 90 days. Your own [log](logs.md) shows each one in full.
