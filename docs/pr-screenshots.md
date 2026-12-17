# Screenshots for UI changes

`AGENTS.md` (UI changes) says when these are needed: a change that adds, removes or alters visible UI shows every changed state in the thread, and its PR carries the same shots. This is how.

## Rendering

Render every affected screen and state with the tooling build:

```sh
cargo run --release --locked --features tooling -- --snap <file>.png --scene <name>
```

`--list-scenes` names the scenes, and a new state gets a new scene in `apps/desktop/src/ui/scenes.rs` ([development](development.md#previews) has the other flags). Shipped builds leave the tooling out. On Windows the app is a GUI-subsystem executable, so starting the built exe directly from PowerShell returns before the PNG exists; start it with `Start-Process -Wait` and read the file after it exits.

In the thread, embed each PNG in your reply with Markdown image syntax and an absolute path, including a state that was removed from the UI.

A before shot comes from `main`. Render the before and after from the same settings, because a scene shows the switches and output device of whatever settings it loads and a missing file gives defaults: point `NATIVE_VOICE_SETTINGS` at one scratch copy of `settings.json` (without `backend_session`) for both, and `NATIVE_VOICE_LOGS` at a scratch folder. Builds older than #129 also wrote scene chat and settings into the real files during a tooling run, so for those the scratch paths are required, not just tidy.

## In the PR

The PR carries the same screenshots, in a `## Screenshots` section of its description: one image per changed state, captioned with the scene name, plus a before shot (rendered from `main`) for a state that changed or was removed. Push the PNGs to the `pr-screenshots` branch in a folder named after the PR branch, never to the PR branch itself, so they stay out of `main`:

```sh
wt=$(mktemp -d) && git worktree add --detach "$wt" && cd "$wt"
git fetch origin pr-screenshots && git switch pr-screenshots || git switch --orphan pr-screenshots
mkdir -p "<pr-branch>" && cp /path/to/*.png "<pr-branch>/"
git add . && git commit -m "Screenshots for <pr-branch>" && git push origin pr-screenshots
cd - && git worktree remove "$wt"
```

Embed each by its raw URL: `![<scene>](https://raw.githubusercontent.com/zirkumflex-group/flexspeak/pr-screenshots/<pr-branch>/<file>.png)`. When the UI changes again during review, push the new shots under new file names, since GitHub caches images by URL, and update the section.
