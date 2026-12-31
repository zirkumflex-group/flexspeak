# Self-hosted Windows runner

Windows checks and release builds can run on a Windows Server 2022 VM instead of GitHub's `windows-2022` runner. It keeps Cargo's output between jobs, so a run compiles only what changed.

## Switching

The repository variable `WINDOWS_RUNNER` holds the runner label. The workflows add the kind of work to it: `flexspeak-win-checks` or `flexspeak-win-release`. A change applies from the next run.

```sh
gh variable set WINDOWS_RUNNER --body flexspeak-win   # self-hosted
gh variable delete WINDOWS_RUNNER                     # back to GitHub's runner
```

While the host is down, jobs wait in the queue; delete the variable to move them back, and rerun waiting pull requests. A release gives up after three minutes and builds on GitHub's runner by itself.

## Who it runs for

Only the maintainers listed in the workflows, and never a pull request from a fork. Every other run goes to GitHub's runner.

A pull request can edit its own workflow, so the runner checks again before every job (`oem/allow-job.ps1`) and fails one it doesn't trust before any of its code runs. A release takes only a program that a trusted run compiled (`scripts/publish.py`).

To change who is trusted, edit all of these lists, which a script test compares, and copy the hook into the VM (`C:\ci\allow-job.ps1`).

## The VM

[dockur/windows](https://github.com/dockur/windows) runs it as a KVM container with 16 threads at low CPU priority, 12 GB of RAM and a disk of up to 128 GB. `firewall.sh` lets it reach the internet but no private network and not its host. Its ports are bound to the host's localhost.

| On the host, in `/srv/flexspeak-ci` | |
| --- | --- |
| `compose.yaml` | The container; the Windows password is in `.env` |
| `oem/` | Copied to `C:\OEM` on install. `install.bat` turns on SSH, `setup.ps1` installs the tools and runners |
| `vm` | Runs a command in the VM over SSH: `./vm hostname` |
| `storage/` | The VM's disk |

- Two runners run as services under the user `ci`: one takes the checks and the release's test, the other the release builds. If one is out of order, give the other its label too (Settings → Actions → Runners).
- Build output is in `C:\ci\target\checks-<runner>` and `C:\ci\target\release-<runner>`, Opus in `C:\ci\opus`. Delete them to start from scratch.
- `build-directory.ps1` points each job at its folder and empties it once the disk has less than 20 GB free.
- Defender skips the build folders, checkouts and toolchain (`setup.ps1`).
- After a change of dependencies, Rust version or build profile, the next run compiles everything, which takes six minutes or more.
- The web console listens on the host's port 8006: `ssh -L 8006:127.0.0.1:8006 <host>`, then http://127.0.0.1:8006.

### Rebuilding it

Remove the old runners under Settings → Actions → Runners, then on the host:

```sh
cd /srv/flexspeak-ci && docker compose down && rm -rf storage/*
docker compose up -d   # installs Windows, about 20 minutes
./vm "powershell -ExecutionPolicy Bypass -File C:\OEM\setup.ps1 -Token <token> -Password <ci's password>"
```

The token lasts an hour: `gh api -X POST repos/zirkumflex-group/flexspeak/actions/runners/registration-token -q .token`

### Licence

It runs the free Windows Server evaluation, which lasts 180 days. `slmgr /dlv` shows the days left. `slmgr /rearm` and a restart add 180 days, up to five times; then rebuild it.
