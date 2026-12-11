#!/usr/bin/env bash
# End-to-end: start upsim once, change settings through the web API, snmpwalk each result.
# Needs Net-SNMP (snmpwalk, snmpget) and python3. Each walk is saved under $OUT.
set -u

# Run from the repo root, so relative paths work no matter where the script is started.
cd "$(dirname "$0")/.." || exit 1

BIN="${BIN:-./target/debug/upsim}"
OUT="${OUT:-./target/e2e}"
SNMP=127.0.0.1:1291
WEB=127.0.0.1:12091
ROOT=1.3.6.1.2.1.33
FAIL=0
AGENT_PID=""
trap '[ -n "$AGENT_PID" ] && kill "$AGENT_PID" 2>/dev/null; exit 130' INT TERM
mkdir -p "$OUT"

cargo build -q || exit 1
"$BIN" --bind "$SNMP" --web-bind "$WEB" >"$OUT/agent.log" 2>&1 &
AGENT_PID=$!
sleep 0.5
kill -0 "$AGENT_PID" 2>/dev/null || { cat "$OUT/agent.log"; exit 1; }

# put <json-patch>: start from the defaults, apply the patch, PUT the full settings.
# Prints the HTTP status, or the status and the error body.
put() {
  python3 -I -c '
import json, sys, urllib.request, urllib.error
RESET = {"phases": {"input": 3, "output": 1, "bypass": 1}, "output_source": 3, "alarms": [], "community": "public"}
url = "http://'"$WEB"'/api/state"
s = json.load(urllib.request.urlopen(url))["settings"]
s.update(RESET)
s.update(json.loads(sys.argv[1]))
req = urllib.request.Request(url, data=json.dumps(s).encode(), method="PUT", headers={"Content-Type": "application/json"})
try:
    urllib.request.urlopen(req)
    print(200)
except urllib.error.HTTPError as e:
    print(e.code, e.read().decode().strip())
' "$1"
}

# walk_count <community> <name>: saves the walk and counts OIDs (the end marker is not an OID)
walk_count() {
  snmpwalk -v2c -c "$1" -t 2 -r 1 "$SNMP" $ROOT >"$OUT/$2.walk" 2>&1
  grep ' = ' "$OUT/$2.walk" | grep -vc 'No more variables'
}

# check <name> <want-oids> <json-patch>
check() {
  local status got
  status=$(put "$3")
  if [ "${status%% *}" != 200 ]; then
    echo "FAIL $1: PUT $status"; FAIL=1; return
  fi
  got=$(walk_count public "$1")
  if [ "$got" -eq "$2" ]; then echo "PASS $1: $got OIDs"; else echo "FAIL $1: got $got, want $2 (see $OUT/$1.walk)"; FAIL=1; fi
}

check default-3-1-1 48 '{}'
check 1-1-1 44 '{"phases": {"input": 1, "output": 1, "bypass": 1}}'
check 3-3-3 58 '{"phases": {"input": 3, "output": 3, "bypass": 3}}'
check 3-3-3-alarm 60 '{"phases": {"input": 3, "output": 3, "bypass": 3}, "alarms": ["upsAlarmTempBad"]}'
check on-battery 48 '{"output_source": 5}'

# Invalid settings are refused with 400 and nothing changes
for bad in '{"phases": {"input": 1, "output": 3, "bypass": 3}}' '{"output_load": {"min": 90, "max": 10}}' '{"alarms": ["upsAlarmNope"]}'; do
  status=$(put "$bad")
  if [ "${status%% *}" = 400 ]; then echo "PASS refuse $bad"; else echo "FAIL refuse $bad: $status"; FAIL=1; fi
done
check after-refused 48 '{}'

# Community: the new one answers, the old one does not. Last, because it restarts the agent.
status=$(put '{"community": "abc"}')
sleep 1
if [ "${status%% *}" = 200 ] && snmpget -v2c -c abc -t 2 -r 1 "$SNMP" $ROOT.1.2.4.0 >/dev/null 2>&1 \
  && ! snmpget -v2c -c public -t 1 -r 0 "$SNMP" $ROOT.1.2.4.0 >/dev/null 2>&1; then
  echo "PASS community abc answers, public does not"
else
  echo "FAIL community ($status)"; FAIL=1
fi

kill "$AGENT_PID" 2>/dev/null; wait "$AGENT_PID" 2>/dev/null; AGENT_PID=""

# Startup flags and env that were removed, and invalid env, must exit 1
for bad in "--nope" "--bind"; do
  # shellcheck disable=SC2086
  "$BIN" $bad >/dev/null 2>&1; code=$?
  if [ "$code" -eq 1 ]; then echo "PASS reject '$bad'"; else echo "FAIL reject '$bad' (exit $code)"; FAIL=1; fi
done
if UPSIM_WEB_BIND=nope "$BIN" >/dev/null 2>&1; then echo "FAIL reject UPSIM_WEB_BIND=nope"; FAIL=1; else echo "PASS reject UPSIM_WEB_BIND=nope"; fi

echo "walks saved in $OUT"
exit $FAIL
