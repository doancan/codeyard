#!/bin/sh
# Run as an unprivileged Linux desktop user with xfce4-session, Xvfb and dbus-x11.
set -eu
runtime=$(realpath "${1:?usage: test-runtime-xfce-login.sh /path/to/codeyard-runtime}")
root=$(mktemp -d /tmp/cy-xfce-login.XXXXXX)
export CODEYARD_RUNTIME_STORE="$root/store"
export XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data" XDG_CACHE_HOME="$root/cache"
export XDG_STATE_HOME="$root/state" XDG_RUNTIME_DIR="$root/run"
mkdir -m 700 "$root/home" "$XDG_RUNTIME_DIR"
cleanup() {
    "$runtime" shutdown || true
    rm -rf "$root"
}
trap cleanup EXIT
export XDG_CURRENT_DESKTOP=XFCE
export SESSION_MARKER="$root/session-started"
mkdir -p "$XDG_CONFIG_HOME/autostart"
cat >"$XDG_CONFIG_HOME/autostart/session-probe.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Session probe
Exec=/usr/bin/touch $SESSION_MARKER
EOF

session() {
    rm -f "$SESSION_MARKER"
    env HOME="$root/home" xvfb-run -a dbus-run-session -- sh -eu -c '
        xfce4-session >"$1/session.log" 2>&1 &
        manager=$!
        trap "kill $manager 2>/dev/null || true" EXIT
        ping_engine() {
            curl -fsS --max-time 1 --unix-socket "$CODEYARD_RUNTIME_STORE/docker.sock" http://localhost/_ping 2>/dev/null
        }
        for i in $(seq 1 300); do
            kill -0 "$manager" || { cat "$1/session.log" >&2; exit 1; }
            if [ -f "$SESSION_MARKER" ]; then
                if [ "$2" = disabled ] || [ "$(ping_engine)" = OK ]; then break; fi
            fi
            sleep .1
        done
        test -f "$SESSION_MARKER"
        if [ "$2" = enabled ]; then
            test "$(ping_engine)" = OK
            "$3" shutdown
        else
            # The positive control ran in this session. Allow outstanding launches to finish.
            sleep 2
            test ! -S "$CODEYARD_RUNTIME_STORE/docker.sock"
        fi
        xfce4-session-logout --logout --fast
        wait "$manager"
        trap - EXIT
    ' sh "$root" "$1" "$runtime"
}

"$runtime" start-at-login enable
session enabled
"$runtime" start-at-login disable
session disabled
echo 'A fresh Xfce login started the enabled engine; the following login kept it stopped.'
