# Vendored crates

Patched copies of two crates from [ReSpeak/tsclientlib](https://github.com/ReSpeak/tsclientlib),
revision `ee3bc6f45a7137db7793ba5593a321df400d53e5`. They are third-party code under
`MIT OR Apache-2.0`; each folder carries both licence texts.

- [`tsclientlib`](tsclientlib): the client library the app connects with. Our changes are in
  [`tsclientlib/FLEXSPEAK-PATCH.md`](tsclientlib/FLEXSPEAK-PATCH.md).
- [`tsproto`](tsproto): the protocol layer under it. Our changes are in
  [`tsproto/FLEXSPEAK-PATCH.md`](tsproto/FLEXSPEAK-PATCH.md).

They live here rather than in a fork because the patch changes together with the app: most
changes to these crates come in the same pull request as the app code that needs them.

Both are members of the root Cargo workspace, so `cargo fmt` and `Cargo.lock` cover them. They
keep upstream's own formatting (`.rustfmt.toml` in each), not the repository's.

## Comparing with upstream

Format upstream with the vendored settings first; without that the diff is mostly formatting.

```sh
up=$(mktemp -d)
git -C "$up" init -q
git -C "$up" fetch -q --depth 1 https://github.com/ReSpeak/tsclientlib ee3bc6f45a7137db7793ba5593a321df400d53e5
git -C "$up" checkout -q FETCH_HEAD
for crate in tsclientlib tsproto; do
  rustfmt --edition 2018 --config-path "vendor/$crate/.rustfmt.toml" "$up/$crate/src/lib.rs"
  git diff --no-index "$up/$crate/src" "vendor/$crate/src"
done
```

## Moving to a newer upstream

The revision is pinned in several places, and they move together:

- the vendored crates' own git dependencies (`vendor/*/Cargo.toml`), and `tsclientlib`'s on
  `ts-bookkeeping`
- `tsproto-packets` and `tsproto-types` in `apps/desktop/Cargo.toml`
- `tsproto-packets` in `apps/ios/rust/Cargo.toml`
- `tsproto-types` in the dev-dependencies of `packages/backend/Cargo.toml`
- the revision named in this file and in both `FLEXSPEAK-PATCH.md` files

Carry the changes listed in each `FLEXSPEAK-PATCH.md` over, then run the app's checks
(`AGENTS.md`).
