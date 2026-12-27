# Streaming notification hook

This is the `tsclientlib` crate from ReSpeak/tsclientlib revision
`ee3bc6f45a7137db7793ba5593a321df400d53e5`. Its protocol dependencies remain
pinned to that revision. Original MIT/Apache notices are included.

Local changes:

- Replace sibling path dependencies with the original pinned Git dependencies.
- Newer support crates than upstream pins: base64 0.23 and itertools 0.16.
- `tsproto` is the patched copy in `vendor/tsproto`, from the same revision; see its
  `FLEXSPEAK-PATCH.md`.
- Expose TS6 stream notifications and client streaming-flag updates through
  `StreamItem::StreamCommand` and the synchronous equivalent. UTF-8 payloads are
  capped at 128 KiB. Ordinary client updates still pass through bookkeeping.
- Streaming discovery reads the raw optional flag, avoiding changes to generated
  protocol declarations or unrelated handshake/crypto behavior.
- `ConnectOptions::metadata` sets `client_meta_data` in `clientinit` (upstream always sends
  it empty), so Flexspeak can name its build to other Flexspeak clients.
- `src/resolver.rs`: the steps of a lookup (tsdns, SRV records, the name itself) run side by
  side with 5 s each, in the same order of preference: once one has an address, the better ones
  get 2 s more. Upstream runs them in turn, without a limit. An SRV answer with other records
  in it no longer panics, and records of weight 0 are used (upstream drops them).
- Reconnecting: `RECONNECT_DELAYS` and where they start depend on why the connection was lost,
  the last known address is tried alongside the lookup (`try_addresses`; the server's identity
  is checked before anything about us is sent), `Connection::reconnect` drops a live connection,
  or replaces a wait or a running attempt, and `StreamItem::NextReconnect` tells when the next
  one starts. `ConnectOptions::keep_trying` does the same for a first connect.
- `StreamItem::CameFromChannel` names a client that comes into view from another channel, which
  the book events alone can't tell from one that connects.
- `StreamItem::SentAway` has the message a kick or ban came with and how long a ban lasts,
  which the book events leave out.
- Being away no longer counts as muted (`can_send_audio`): TeamSpeak lets you talk while you
  are. A new message from someone who is away already reaches the book
  (`follow_away_messages`); upstream keeps the old one.
- Subscribing to every channel includes the one we are in, which the server doesn't mention
  (`subscribe_own_channel`). Upstream, the channel we started in reads as not subscribed once
  we have left it.
- `Connection::remember_channel_password` keeps the password of the channel we are in for a
  reconnect, and moving elsewhere forgets it.
- `Connection::get_server_address` and `get_server_silence`, and `ConnectOptions::on_socket`,
  which hands out the UDP socket once it is made.
- `Connection::set_identity` has the next connection go by another identity, so that changing it
  is a reconnect.
- The return code of a command with several parts goes into the first (`write_return_code`);
  upstream appends it to the last.
- The jitter buffer in `src/audio.rs` is largely rewritten: packets that come out of order at
  the start of an utterance are in time, the buffer grows only for packets that were really
  late and shrinks again, a talker's network is remembered between utterances, a delay left by
  a stall is worked off by leaving out pitch periods, and a packet that doesn't decode is
  filled in. `AudioHandler` also counts packets for each talker.
- `src/audio/decoder.rs` calls the Opus decoder directly, so it can set the complexity that
  turns on neural concealment. The `audiopus-unstable` feature is gone with audiopus's decoder.
- `Connection::send_audio` no longer warns about a whisper sent without the talk power for the
  channel: it doesn't need any, and the warning came with every packet. "Sending audio while
  muted" is a debug line: the packet that ends what was being said follows every mute.
- Keep the stable upstream formatting options and allow five pre-existing Clippy
  lint categories only in this vendored crate; application lints remain strict.

The extension approach follows the MIT/Apache-licensed
[Moepchi unknown-command hook](https://github.com/Moepchi/tsclientlib/commit/e9dd82e8035bb6a5248b2a8dac01cfa2e8726cef).
Only this narrow hook is adapted; the remainder of that fork is not imported.
