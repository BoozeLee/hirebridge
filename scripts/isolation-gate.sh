#!/usr/bin/env bash
# isolation-gate.sh — prove the container boundary refuses what it claims to.
#
# The cargo tests in tests/isolation.rs assert the argv. They cannot prove the
# runtime honours it, because that needs a container. This gate closes that gap,
# and it is deliberately NOT a cargo test: shelling out to podman is slow, needs
# a runtime and a local image, and would make `cargo test` fail on any machine
# without containers.
#
# Every case is judged by EXIT CODE. A case that cannot fail is worse than no
# case, so the first thing this script checks is that the *permitted* operation
# really is permitted: a boundary that refuses everything would pass every
# refusal below while being useless.
#
# Usage: scripts/isolation-gate.sh [runtime] [image]
set -uo pipefail

RUNTIME="${1:-${HIREBRIDGE_ISOLATION_RUNTIME:-podman}}"
IMAGE="${2:-${HIREBRIDGE_ISOLATION_IMAGE:-localhost/hirebridge:test}}"
UID_NUM="$(id -u)"
GID_NUM="$(id -g)"
# The REFUSED_HOME case below has to name the invoking user's home, but that
# value is interpolated into a payload the container's `sh -c` will parse, so
# it must be single-quoted or a home path containing a space, quote, `$`,
# backtick or `;` would be word-split or executed -- and `test ! -e` against a
# truncated path returns true, turning the case into a false PASS. Close the
# quote, escape any embedded quote, reopen (the standard ' -> '\'' dance).
HOST_HOME="${HOME}"
HOST_HOME_Q="'${HOST_HOME//\'/\'\\\'\'}'"

WORKDIR="$(mktemp -d "${TMPDIR:-/tmp}/hirebridge-iso-gate.XXXXXX")"
chmod 755 "$WORKDIR"
trap 'rm -rf "$WORKDIR"; [ -n "${NET_PID:-}" ] && kill "$NET_PID" 2>/dev/null' EXIT

pass=0
fail=0

# iso <shell-payload> [extra podman flags...]
#
# The payload is passed as a single argument, and a failing redirect is silenced
# by putting 2>/dev/null BEFORE it: redirections are applied left to right, so
# `echo x > /f 2>/dev/null` still prints the shell's own error for /f.
iso() {
  local payload="$1"
  shift
  "$RUNTIME" run --rm --read-only --cap-drop=ALL \
    --security-opt=no-new-privileges --userns=keep-id \
    --user="${UID_NUM}:${GID_NUM}" --network=none \
    -w /work -v "${WORKDIR}:/work:rw" \
    "$@" "$IMAGE" sh -c "$payload" 2>&1
}

# The same container WITHOUT the read-only root filesystem, so a refusal can be
# shown to be caused by the flag rather than by the unprivileged uid.
iso_writable_rootfs() {
  local payload="$1"
  shift
  "$RUNTIME" run --rm --cap-drop=ALL --security-opt=no-new-privileges \
    --userns=keep-id --user="${UID_NUM}:${GID_NUM}" --network=none \
    -w /work -v "${WORKDIR}:/work:rw" \
    "$@" "$IMAGE" sh -c "$payload" 2>&1
}

check() {
  local name="$1" expected="$2" actual="$3"
  if [ "$actual" = "$expected" ]; then
    printf 'PASS  %s\n' "$name"
    pass=$((pass + 1))
  else
    printf 'FAIL  %s\n        expected: %s\n        actual:   %s\n' "$name" "$expected" "$actual"
    fail=$((fail + 1))
  fi
}

printf 'isolation gate: runtime=%s image=%s uid=%s\n\n' "$RUNTIME" "$IMAGE" "$UID_NUM"

### The host listener the network cases probe.
#
# Binds an ephemeral port on 127.0.0.1 and answers any GET, so the gate does
# not depend on Ollama, or anything else, being installed and running. The
# port is read back from the child rather than hardcoded, so a stale port from
# a previous run cannot make a refusal look like a pass.
cat >"$WORKDIR/net_probe.py" <<'PY'
import http.server
import socketserver


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):  # noqa: N802 - name fixed by BaseHTTPRequestHandler
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b"host-listening")

    def log_message(self, *args):
        pass


class Server(socketserver.TCPServer):
    allow_reuse_address = True


with Server(("127.0.0.1", 0), Handler) as httpd:
    print(httpd.server_address[1], flush=True)
    httpd.serve_forever()
PY

NET_PORT=""
python3 "$WORKDIR/net_probe.py" >"$WORKDIR/net-port" 2>/dev/null &
NET_PID=$!
for _ in $(seq 1 50); do
  [ -s "$WORKDIR/net-port" ] && break
  sleep 0.1
done
NET_PORT="$(tr -d '[:space:]' <"$WORKDIR/net-port" 2>/dev/null)"

if ! "$RUNTIME" --version >/dev/null 2>&1; then
  printf 'FAIL  runtime %s is not runnable\n' "$RUNTIME"
  exit 1
fi
if ! "$RUNTIME" image inspect "$IMAGE" >/dev/null 2>&1; then
  printf 'FAIL  image %s is not present locally\n' "$IMAGE"
  exit 1
fi

### 1. BASELINE — without this every refusal below would also pass on a
###    container that simply refuses everything.
check "permitted: the workdir is writable" "ok" \
  "$(iso 'printf ok > probe && cat probe && rm probe')"

### 2. The root filesystem is read-only.
check "refused: write to /etc" "REFUSED_ETC" \
  "$(iso 'echo x 2>/dev/null > /etc/x && echo LEAKED || echo REFUSED_ETC')"
check "refused: write to /" "REFUSED_ROOT" \
  "$(iso 'echo x 2>/dev/null > /x && echo LEAKED || echo REFUSED_ROOT')"

### 3. No network, including the host's own listeners.
#
# These two cases used to probe the Ollama port, which made the whole gate
# depend on Ollama happening to be running. That is not a cosmetic problem:
# with nothing listening, the *refusal* case had nothing to refuse and still
# printed PASS, so it proved nothing. A refusal that never had a chance to be
# given is a case that cannot fail, which is the exact failure mode this
# script's header warns about. The negative control at the end did catch it —
# but only by accident, when Ollama was up on one run and down on the next.
#
# So the gate starts its own listener on an ephemeral port and probes that. The
# precondition case below asserts the listener is genuinely reachable from the
# host first, which is what makes both refusals mean something.
check "refused: a host listener that is definitely up" "REFUSED_NET" \
  "$(iso "wget -q -T3 -O- http://127.0.0.1:${NET_PORT}/ >/dev/null 2>&1 && echo LEAKED || echo REFUSED_NET")"
check "refused: DNS and the outside world" "REFUSED_NET" \
  "$(iso 'wget -q -T3 -O- http://example.com >/dev/null 2>&1 && echo LEAKED || echo REFUSED_NET')"

### 4. No capabilities, and no way to gain them.
check "no capabilities" "0000000000000000" \
  "$(iso 'grep ^CapEff /proc/self/status | cut -f2')"
check "no-new-privileges is set" "1" \
  "$(iso 'grep NoNewPrivs /proc/self/status | cut -f2')"

### 5. Not running as uid 0.
check "not uid 0" "ok" \
  "$(iso 'test "$(id -u)" != 0 && echo ok || echo LEAKED')"

### 6. The host filesystem outside the workdir is not reachable. `/home` and
###    `/root` exist in the image, so their presence means nothing; the test is
###    whether the *invoking user's own home* came along, which it must not.
check "the invoking user's home is not bind-mounted in" "REFUSED_HOME" \
  "$(iso "test ! -e ${HOST_HOME_Q} && echo REFUSED_HOME || echo LEAKED")"
check "the workdir is the only writable host path" "REFUSED_HOST" \
  "$(iso 'test ! -w / && echo REFUSED_HOST || echo LEAKED')"

### 7. The container runtime socket is not reachable, so an artifact cannot
###    drive the host's container runtime or model server.
check "refused: container runtime socket" "REFUSED_SOCK" \
  "$(iso 'test ! -S /run/podman/podman.sock && test ! -S /var/run/docker.sock && echo REFUSED_SOCK || echo LEAKED')"

### 8. THE MEASUREMENT THAT DECIDES WHETHER --read-only EARNS ITS PLACE.
###
###    With an unprivileged uid, /etc is unwritable whether or not the root
###    filesystem is read-only, so those two refusals prove nothing about the
###    flag. Run the container as uid 0 (still the unprivileged host user,
###    because this is rootless) with a writable root filesystem: if the write
###    lands, --read-only is the only thing preventing it, and it stays.
check "NEGATIVE CONTROL: uid 0 with a writable rootfs DOES write /etc" "WROTE_ETC" \
  "$(iso_writable_rootfs 'echo x 2>/dev/null > /etc/negctl && echo WROTE_ETC && rm -f /etc/negctl || echo REFUSED_ETC' --user=0:0)"
check "and --read-only is what stops it" "REFUSED_ETC" \
  "$(iso 'echo x 2>/dev/null > /etc/negctl && echo LEAKED || echo REFUSED_ETC' --user=0:0)"

### 9. And the unprivileged uid is a second, independent layer: with a writable
###    root filesystem, uid 1000 still cannot write /etc. Neither control is
###    sufficient alone, so neither can be dropped as a knob with no effect.
check "NEGATIVE CONTROL: a writable rootfs does not help uid 1000" "REFUSED_ETC" \
  "$(iso_writable_rootfs 'echo x 2>/dev/null > /etc/negctl && echo LEAKED || echo REFUSED_ETC')"

### 10. The network refusal must fail when the network is granted.
###
###     The listener is this script's own, not Ollama's, so this control proves
###     what it claims on any machine. It is the case that caught the old
###     dependency on Ollama being up: without a listener on the host, the
###     refusal cases pass whether or not the boundary works.
check "precondition: the host listener answers on the host itself" "HOST_UP" \
  "$(wget -q -T3 -O- "http://127.0.0.1:${NET_PORT}/" 2>/dev/null | grep -q host-listening && echo HOST_UP || echo HOST_DOWN)"
check "NEGATIVE CONTROL: a granted network does reach the host" "LEAKED_NET" \
  "$("$RUNTIME" run --rm --network=host --userns=keep-id \
      --user="${UID_NUM}:${GID_NUM}" -w /work -v "${WORKDIR}:/work:rw" \
      "$IMAGE" sh -c "wget -q -T5 -O- http://127.0.0.1:${NET_PORT}/ >/dev/null 2>&1 && echo LEAKED_NET || echo REFUSED_NET" 2>&1)"

printf '\n%s pass, %s fail\n' "$pass" "$fail"
[ "$fail" -eq 0 ]