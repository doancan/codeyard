# A scratch home folder for an app or agent that a script starts to measure it, shared by scripts/memcheck.sh and scripts/perf/run.sh:
# a terminal in it is a login shell, which reads the start files of its home and rewrites the history there (docs/testing.md).
#   . scripts/scratch-home.sh; make_scratch_home DIR; env "${scratch_home[@]}" PROGRAM ARGS…
make_scratch_home() {
  mkdir -p "$1"
  # Toolchains and downloaded crates stay where they are, for the cargo that the app starts.
  scratch_home=(-u ZDOTDIR -u ENV -u BASH_ENV -u INPUTRC -u XDG_CONFIG_HOME -u XDG_CACHE_HOME -u XDG_DATA_HOME -u XDG_STATE_HOME
    HOME="$1" HISTFILE=/dev/null CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}")
}
