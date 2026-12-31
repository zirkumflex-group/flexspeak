# From a change to a release

Every merge to `main` that touches the app reaches every installed copy a few minutes later. `scripts/ship.py` does the mechanical parts.

## 1. Finish

Ship what was approved. If something is still to build, build it first; don't add scenes, reviews or rework to a change that is done.

Work on a branch from an up-to-date `main` and stage the files of the change by name. Then:

```sh
python scripts/ship.py check --quick
```

It checks formatting and the scripts in a few seconds. The pull request runs the rest, and nothing merges before it passes. Run it without `--quick` when you finish a change without shipping it, or when you doubt it; files that already passed are skipped.

Fix the cause of a failing check. A test that fails only now and then is a bug too.

## 2. Open the pull request

Open it as soon as the branch is pushed: its checks start, and the release is compiled beside them. Screenshots can follow, since editing the description reruns only `Description passed`.

**Title:** what is different, as `Area: result`, such as "Connection: comes back by itself after a server restart".

**Description:** one line for each change people can notice, first:

```
New: Search your messages. Press Ctrl+F, or the magnifier over the chat.
Fixed: While reconnecting, the app no longer says the server is too old.
```

- `New:`, `Fixed:` or `Changed:`, in plain words, 200 characters at most. The app shows these lines under What's new, and the GitHub release has the same ones.
- If nobody using the app would notice, write `No app change.` on a line of its own instead.
- Below them, under a heading: what changed and why, what was checked and what wasn't. This part stays out of the changelog.
- For a UI change, add a `## Screenshots` section with one picture per changed state. `python scripts/ship.py shots <file>.png …` uploads them to the `pr-screenshots` branch and prints the section.

The release writes these lines into the app. Edit `apps/desktop/CHANGELOG.md` only to reword an old entry.

## 3. Merge

```sh
python scripts/ship.py merge <number>
```

It says what the merge publishes, then GitHub squashes the pull request once the required checks pass. Only the changelog lines become the commit message. Run it again after editing the title or description, because GitHub keeps the text it was given.

If a check goes red, read its log, fix it and push. The merge still happens by itself.

## 4. Follow the release

```sh
python scripts/ship.py follow <number>
```

It waits for the merge and the release, then prints the published build with its notes. A change is shipped when its build is the latest release, not when it is merged.

- It takes two to three minutes from opening the pull request, and about two more if something else merged in between ([why](releases.md#automation)).
- A release waits while another pull request's release build has the build machine, up to ten minutes after a change of dependencies or Rust version. Cancelling that pull request's **Checks** run lets it through.
- If the release run fails, nobody has the change. Read the log, then rerun the failed job or ship the fix.
- If a workflow file on `main` changed in between, GitHub answers every rerun with 403. Start a new run: `gh workflow run release.yml --ref main`.

Then run `git switch main && git pull --ff-only`, and delete the branch (`git branch -D`), its worktree and its build folder.

The backend and the update mirror don't go live with a merge. They are deployed by hand.

## When a release is bad

1. Stop it spreading: `gh release edit <last good tag> --latest`. Copies that haven't updated yet are offered nothing newer than that build.
2. Ship a revert (`git revert <commit>`) or the fix. Copies with the bad build only move to a higher build number, so going back takes a new release.
