# Makes sure the compiler rust-toolchain.toml names is on the self-hosted runner, for the jobs in
# ci.yml that do without an action for it. A new version is installed once. Both jobs of a pull
# request then want it at the same moment and in the same folder, and two rustups there leave a
# toolchain without half its programs that later ones take for complete. So they take turns.
export RUSTUP_AUTO_INSTALL=0 # asking for a version installs nothing
complete() { rustc --version && cargo --version && cargo clippy --version && cargo fmt --version; }

turn="${RUSTUP_HOME:-$HOME/.rustup}/flexspeak-installing"
[ ! -d "$turn" ] && complete && exit 0

# An install takes a minute or two. One that is still there after ten belongs to a job that was
# cancelled in the middle of it.
for _ in $(seq 300); do
  mkdir "$turn" 2> /dev/null && break
  sleep 2
done
trap 'rmdir "$turn"' EXIT

version=$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)
for pause in 10 30 30 0; do
  complete && exit 0 # the other job has installed it
  rustup toolchain install --no-self-update && complete && exit 0
  # rustup leaves alone what it takes for complete.
  rustup toolchain uninstall "$version"
  sleep "$pause"
done
echo "::error::Rust $version can't be installed."
exit 1
