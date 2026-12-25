# From a change to a release

Every merge to `main` that touches the app is offered to every installed copy a few minutes later. `scripts/ship.py` does the mechanical parts.

## 1. Finish

Shipping starts when the change is finished: what was approved is what ships. If there is still something to build, say so and build it first. Don't add scenes, reviews or rework to a change that is already done and seen.

Work on a branch from an up-to-date `main`, stage the files that belong to the change by name, and leave the others alone. Then:

```sh
python scripts/ship.py check --quick
```

It checks the formatting and the scripts, and the website if that changed, in a few seconds. The pull request runs the rest, the same tests and Clippy on the same system, and nothing merges before they pass, so running them here first only takes the time twice. Without `--quick` it runs everything here too, and skips files that already passed: do that when you finish a change without shipping it, or when you doubt it. If a check fails, here or there, fix the cause; a test that only fails now and then is a bug to fix too, because it holds up the next pull request just the same.

## 2. Open the pull request

Open it as soon as the branch is pushed. Its checks start with it, and beside them the release itself is compiled. Screenshots can follow: editing the description repeats nothing but `Description passed`.

The title says what is different, as `Area: result`: "Connection: comes back by itself after a server restart". The description starts with one line for each change people can notice:

```
New: Search your messages. Press Ctrl+F, or the magnifier over the chat.
Fixed: While reconnecting, the app no longer says the server is too old.
```

- `New:`, `Fixed:` or `Changed:`, in plain words for people using the app, 200 characters at most. The app shows these lines under Settings → Updates, and the GitHub release has the same ones.
- When nobody using the app would notice, the description says `No app change.` on a line of its own instead.
- Below them, under a heading: what changed and why, for the other developer, and what was checked and what wasn't. Lines below the first heading never reach the changelog.
- For a UI change, a `## Screenshots` section. `python scripts/ship.py shots <file>.png …` uploads the pictures (to the `pr-screenshots` branch, so `main` stays free of them) and prints the section. One per changed state, named after its scene.

`Description passed` checks the lines on the pull request. The release writes them into the finished app; `apps/desktop/CHANGELOG.md` has only old entries, and is edited only to reword one.

## 3. Merge

```sh
python scripts/ship.py merge <number>
```

says what the merge publishes, then has GitHub squash the pull request by itself as soon as the required checks pass. Only the changelog lines become the commit message. After editing the title or the description, run it again: GitHub keeps the text it was given. GitHub's own button is fine too: the repository is set to use the pull request's title and description as the message.

If a required check goes red, read its log, fix it and push. The merge still happens by itself.

## 4. See it out

```sh
python scripts/ship.py follow <number>
```

waits for the merge, then for the release, and prints the published build with its notes. It takes two to three minutes from opening the pull request, so run it in the background. It takes about two more when something else was merged in between: the pull request then compiled other files than `main` has, and the release is built and tested again ([Automation](releases.md#automation)). A change is shipped when its build is the latest release, not when it is merged. A release also waits when another pull request's release build has the build machine: after a change of dependencies or of the Rust version that can take ten minutes, and cancelling that pull request's **Checks** run lets the release through. If the release run fails, nobody has the change: read the log, and rerun the failed job or ship the fix. When a workflow file on `main` changed in between, GitHub refuses the release with a 403 on every rerun, and only a new run helps: `gh workflow run release.yml --ref main`.

Then bring the checkout back: `git switch main && git pull --ff-only`, and delete the branch (`git branch -D`, since a squash merge doesn't count as merged) and its worktree and build folder (`~/.fs-builds/<name>`), if it had them.

A new backend image, or a change to the update mirror or the website, is not live after the merge. Someone deploys those on the server by hand.

## When a release is bad

1. Stop it spreading: `gh release edit <last good tag> --latest`. Copies that haven't updated yet are offered nothing newer than that build.
2. Ship a revert (`git revert <commit>`) or the fix. Copies that have the bad build only move on to a higher build number, so going back always takes a new release.
