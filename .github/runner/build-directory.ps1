# Tells the rest of a job on the self-hosted runner where it keeps what it builds:
#   ./.github/runner/build-directory.ps1 checks|release
# "checks" is also the release's test, which builds the same things the same way.
param([Parameter(Mandatory)][ValidateSet('checks', 'release')][string]$Kind)
$ErrorActionPreference = 'Stop'

# One per runner, although each normally has only one kind of work: two runners sharing one
# could link a crate the other just built from another commit.
$directory = [IO.Path]::GetFullPath("$env:FLEXSPEAK_CI_DIR/target/$Kind-$env:RUNNER_NAME")

# Cargo keeps what older lock files and profiles built, several GB each time. When the disk
# runs low this folder starts over, which makes this one build slow. `rd` removes the links
# inside it (cxx makes some into Cargo's own checkouts) without following them.
$free = (Get-Item $env:FLEXSPEAK_CI_DIR).PSDrive.Free
if ($free -lt 20GB -and (Test-Path $directory)) {
    Write-Output "::notice::$([int]($free / 1GB)) GB left on the runner's disk, so $directory starts over."
    cmd /c rd /s /q $directory
}

"CARGO_TARGET_DIR=$directory" >> $env:GITHUB_ENV
if ($Kind -eq 'checks') {
    # The toolchain action turns this off for runners that start empty. Here the last run's
    # work is still there, and only the app's own crates use it. Never for a release: code
    # built this way is optimized less.
    'CARGO_INCREMENTAL=1' >> $env:GITHUB_ENV
} else {
    "FLEXSPEAK_OPUS_DIR=$env:FLEXSPEAK_CI_DIR/opus" >> $env:GITHUB_ENV
}
