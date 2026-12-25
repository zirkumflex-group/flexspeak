# Beelink Windows runner

Windows checks and release builds can run on a Windows Server 2022 VM on the Beelink
(`bee`, `/srv/flexspeak-ci`) instead of GitHub's `windows-2022` runner. It keeps Cargo's
output between jobs, so a run compiles only what changed instead of restoring a cache first.

## Switching

The repo variable `WINDOWS_RUNNER` (Settings → Secrets and variables → Actions →
Variables) names the runner label, `flexspeak-win`, to which the workflows add the kind of
work: `flexspeak-win-checks` or `flexspeak-win-release`. The next run uses it:

```sh
gh variable set WINDOWS_RUNNER --body flexspeak-win   # Beelink
gh variable delete WINDOWS_RUNNER                     # back to GitHub's runner
```

Jobs wait in the queue while the Beelink is down; delete the variable to move them back. A
release that was waiting for a build there gives up after three minutes and then builds on
GitHub's runner; pull requests that were waiting have to be rerun.
GitHub's runner still restores its caches when it takes over, though they are as old as
the last run it made.

## Who it runs for

Only `yungtristxn` and `Jan-GJ`, and never a pull request from a fork. The workflows send
every other run to GitHub's runner (`FLEXSPEAK_WINDOWS_RUNNER` in their `platforms` job).
A pull request can edit its own workflow, so the runner checks again before every job
(`oem/allow-job.ps1`, a job-started hook) and fails one it doesn't trust before any of its
code runs. A release also only takes a program that a run by these two compiled
(`scripts/publish.py`). To change who it trusts, edit all of these lists, which a script test
compares, and copy the hook into the VM (`C:\ci\allow-job.ps1`).

## The VM

[dockur/windows](https://github.com/dockur/windows) runs it as a container with KVM:
all 16 threads at a quarter of the CPU weight of anything else on the box, 12 GB of RAM, a disk
of up to 128 GB. It reaches the internet and nothing else: `firewall.sh`
(`flexspeak-ci-firewall.service`) drops what it sends to private networks and to the
Beelink itself. Its ports are bound to the Beelink's localhost.

| Files on `bee` | |
|---|---|
| `compose.yaml` | the container; the Windows password is in `.env` |
| `oem/` | copied to `C:\OEM` on install: `install.bat` turns on SSH, `setup.ps1` installs the tools and runners |
| `vm` | runs a command in the VM over SSH: `/srv/flexspeak-ci/vm hostname` |
| `storage/` | the VM's disk |

Two runners run as services under the VM's user `ci`: `beelink-1` takes the checks and the
release's test, `beelink-2` the release builds, which pull requests already make while their
checks run (`Release build` in `ci.yml`). That way each always has what the last run of
its kind compiled. When either could take any job, the one that hadn't seen the latest
dependencies compiled them all over again. If one is out of order, give the other its label
too (Settings → Actions → Runners).
Build output lives in `C:\ci\target\checks-<runner>` (the checks and the release's test)
and `C:\ci\target\release-<runner>`, one of each per runner so neither links what the other
built from another commit, and Opus in `C:\ci\opus`; deleting them makes the next run start
from scratch. `build-directory.ps1` points each job at its folder, turns on incremental builds
for the checks, and starts a folder over once the disk has less than 20 GB free, because Cargo
never removes what older dependencies left there. Defender leaves those, the checkouts and the
toolchain alone (`setup.ps1`).

After a change of dependencies, of the Rust version or of a build profile, the next checks and
the next release build each compile everything once, which takes six minutes or more. sccache
doesn't help here: two servers can't share its local cache, and the crates that matter most
have their build folder's path in them.

The web console is at `ssh -L 8006:127.0.0.1:8006 bee`, then http://127.0.0.1:8006.

### Rebuilding it

```sh
cd /srv/flexspeak-ci && docker compose down && rm -rf storage/*   # on bee
docker compose up -d                                              # installs Windows (~20 min)
./vm "powershell -ExecutionPolicy Bypass -File C:\OEM\setup.ps1 -Token <token> -Password <ci's password>"
```

The token comes from `gh api -X POST repos/zirkumflex-group/flexspeak/actions/runners/registration-token -q .token`
and lasts an hour. Remove the old runners under Settings → Actions → Runners first.

### Licence

It runs the free Windows Server evaluation, which lasts 180 days. `slmgr /dlv` shows the
days left; `slmgr /rearm` and a restart add another 180 days, up to five times. After
that, rebuild it as above.
