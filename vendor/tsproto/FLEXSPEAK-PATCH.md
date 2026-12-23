# Incoming loss count

This is the `tsproto` crate from ReSpeak/tsclientlib revision
`ee3bc6f45a7137db7793ba5593a321df400d53e5`. Its sibling crates `tsproto-packets` and
`tsproto-types` remain pinned to that revision. Original MIT/Apache notices are included.

Local changes:

- Replace sibling path dependencies with the original pinned Git dependencies, and leave out
  the benches and examples with their dependencies.
- Newer RustCrypto and support crates than upstream pins: aes 0.9, eax 0.6, sha1 0.11 (in
  place of the renamed `sha-1`), sha2 0.11, num-bigint 0.5, num-derive 0.5 and base64 0.23.
  `src/algorithms.rs` encrypts and decrypts through `AeadInOut` (eax 0.6 deprecates
  `AeadInPlace`), and packet keys and nonces are plain `[u8; 16]` (`src/connection.rs`), so
  the crate no longer names `generic-array`. `curve25519-dalek-ng` stays: its types cross
  into the pinned `tsproto-types`.
- `src/packet_codec.rs`: a voice packet or an ack that arrives late no longer moves the next
  expected packet id back. Upstream accepts such a packet, which is right, but then expects
  its successor again. That successor had already arrived, so the packet after it looked like
  one that skipped an id. Each pair of packets that swapped on the way was counted as one
  lost packet: a music bot whose packets swapped about 1.5 times a second read as 2.5%
  incoming loss, with spikes to 14%, while every packet arrived.
- Connecting takes a few round trips instead of a second and more. The server acknowledges
  `clientek` with a packet encrypted under the fake key, which upstream drops; it was then sent
  again after a second, and `clientinit` waited for that. `src/packet_codec.rs` now reads that
  ack, and `src/client.rs` sends `clientinit` without waiting for it. Either packet is still
  sent again until it is answered, and `initserver` settles both.
- `src/packet_codec.rs`: a command packet that overtook another is logged at trace level, not as
  a warning. Every connect to a large server has a dozen, and they wait for their turn; one too
  far ahead for that is still an error.
- `src/resend.rs`: the first round trip measured replaces the guess of half a second, and so
  does the next one when the first took longer than a second (a packet that was held up).
  Each packet waits longer from one resend to the next on its own, up to 1 s, instead of all of
  them after an outage; losses shrink the send window once per round trip rather than once per
  packet, and after five quiet seconds it starts over.
- `src/resend.rs`, `src/connection.rs`: a ping leaves when it is due, not when the connection is
  polled next, which had added that wait to its round trip. Pings go out every second whatever
  arrives, and between commands too while no answer measures the round trip: once that has grown
  past the resend wait, every command goes out twice, and none of them can. Only answers (acks
  and pongs) count as a sign of life: voice can still arrive over a way on which nothing of ours
  gets through. So a connection is given up after 30 s without an answer even if voice still
  comes in.
- `src/lib.rs`: allow five pre-existing Clippy lint categories in this vendored crate only, and
  apply the stable formatting options; application lints remain strict.
- `src/resend.rs`: a test-only reader for the incoming voice counters.
- `src/client.rs`: tests for voice in order, swapped pairs and a packet that is missing, and a
  stand-in for a server that takes a client through the whole handshake over a line that loses
  chosen packets. They run on tokio's paused clock (`test-util`, for tests only).
- Fewer allocations per packet, same bytes on the wire. `src/connection.rs` keeps its
  1500-byte receive buffer and hands on an exact-size copy of each packet, so a packet in a
  queue no longer pins a whole buffer; `hand_back_buffer` is now a no-op kept for
  `tsclientlib`. `src/algorithms.rs` decrypts in place in the packet buffer (EAX checks the
  MAC first, so a failed attempt leaves the buffer as it was and the real key can follow the
  fake one) and keeps the header meta on the stack when encrypting.

The tests are not part of the app's CI. Run them here with `cargo test --lib`.
