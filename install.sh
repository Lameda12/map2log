#!/bin/sh
# Installs map2log and its New York map on macOS or Linux, on Intel or ARM.
#
#   curl -fsSL https://github.com/Lameda12/map2log/releases/latest/download/install.sh | sh
#
# or run it from the unpacked zip. Nothing needs root. Settings, all optional:
#   MAP2LOG_BIN   folder for the program   (default ~/.local/bin)
#   MAP2LOG_DATA  folder for the maps      (default ~/.map2log)
#   MAP2LOG_FROM  where to download from   (default the latest GitHub release)
set -eu

say() { printf '%s\n' "$*"; }
fail() { say "The install stopped: $*" >&2; exit 1; }

# Downloads one file of the release into $tmp and compares it with the release's checksums.
get() {
    command -v curl >/dev/null || fail "curl is needed"
    [ -f "$tmp/SHA256SUMS" ] || curl -fsSL --retry 3 -o "$tmp/SHA256SUMS" "$from/SHA256SUMS" || fail "cannot download $from/SHA256SUMS"
    curl -fL --progress-bar --retry 3 -o "$tmp/$1" "$from/$1" || fail "cannot download $from/$1"
    want=$(awk -v f="$1" '$2 == f || $2 == "*" f { print $1 }' "$tmp/SHA256SUMS")
    if command -v sha256sum >/dev/null; then got=$(sha256sum "$tmp/$1")
    else got=$(shasum -a 256 "$tmp/$1"); fi
    [ -n "$want" ] && [ "$want" = "${got%% *}" ] || fail "$1 does not match its checksum"
}

main() {
    bin=${MAP2LOG_BIN:-$HOME/.local/bin}
    data=${MAP2LOG_DATA:-$HOME/.map2log}
    from=${MAP2LOG_FROM:-https://github.com/Lameda12/map2log/releases/latest/download}

    case "$(uname -s)-$(uname -m)" in
        Darwin-*) name=map2log-macos ;;
        Linux-x86_64 | Linux-amd64) name=map2log-linux-x86_64 ;;
        Linux-aarch64 | Linux-arm64) name=map2log-linux-arm64 ;;
        *) fail "no ready-made program for $(uname -s) $(uname -m); build it from source" ;;
    esac

    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT
    trap 'exit 1' HUP INT TERM

    # Piped into sh there is no script file, and whatever lies in the current folder is not ours.
    case "$0" in
        install.sh | */install.sh) here=$(dirname -- "$0") ;;
        *) here= ;;
    esac
    if [ -n "$here" ] && [ -f "$here/map2log" ]; then
        new=$here/map2log
    else
        say "Downloading $name"
        get "$name.tar.gz"
        tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
        new=$tmp/$name/map2log
    fi

    mkdir -p "$bin"
    # Copied next to the old one and renamed, so a running map2log is not disturbed.
    # The unpacked zip keeps the "downloaded from the internet" mark on macOS; cat leaves it behind.
    cat "$new" > "$bin/.map2log.new"
    chmod 755 "$bin/.map2log.new"
    "$bin/.map2log.new" --version >/dev/null || { rm -f "$bin/.map2log.new"; fail "the program does not run on this computer"; }
    mv -f "$bin/.map2log.new" "$bin/map2log"

    say "Installed $("$bin/map2log" --version) in $bin"

    # A New York map that this version can read stays, so a newer one is not replaced.
    if ! "$bin/map2log" call search '{"city":"new-york","category":"park","limit":1}' --data "$data" >/dev/null 2>&1; then
        mkdir -p "$data"
        if [ -n "$here" ] && [ -f "$here/new-york.idx" ]; then
            cat "$here/new-york.idx" > "$data/.new-york.new"
        else
            say "Downloading the New York map"
            get new-york.idx.gz
            gunzip -c "$tmp/new-york.idx.gz" > "$data/.new-york.new"
        fi
        mv -f "$data/.new-york.new" "$data/new-york.idx"
        say "Installed the New York map in $data"
    fi

    case ":$PATH:" in
        *":$bin:"*) run=map2log ;;
        *)
            run=$bin/map2log
            say "To type just map2log, add this line to your shell profile:"
            say "  export PATH=\"$bin:\$PATH\""
            ;;
    esac
    say "Start it:  $run serve"
    say "Then open: http://127.0.0.1:7070 to see New York, or to add another city."
}

# On the last line, so a download cut short runs nothing.
main "$@"
