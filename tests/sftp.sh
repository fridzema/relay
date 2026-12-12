#!/usr/bin/env bash
# Synthetic loopback server and throwaway keys. No user SSH configuration.
set -euo pipefail
root=$(mktemp -d)
export HOME="$root" RELAY_DATA="$root/data" RELAY_REMOTES="$root/profiles.json"
export RELAY_LOCAL_HOST=127.0.0.1 RELAY_LOCAL_PORT=20157 RELAY_LOCAL_USER=relay
export RELAY_LOCAL_KEY_FILE="$root/client" RELAY_LOCAL_KNOWN_HOSTS_FILE="$root/hosts"
binary=${BIN:-target/release/relay}
cleanup(){
  if [[ -n ${server:-} ]]; then kill "$server" 2>/dev/null || true; wait "$server" || true; fi
  if [[ -n ${remote:-} ]]; then kill "$remote" 2>/dev/null || true; wait "$remote" || true; fi
  rm -rf -- "$root"
}
trap cleanup EXIT
mkdir -p "$root/share/incoming"
for key in client host; do ssh-keygen -q -t ed25519 -N '' -f "$root/$key"; done
printf '[127.0.0.1]:20157 %s\n' "$(cat "$root/host.pub")" > "$root/hosts"
echo '{"LOCAL":{"kind":"sftp","prefix":"incoming","pickup":"in","upload":true,"download":"test.txt"}}' > "$RELAY_REMOTES"
echo 'sample data' > "$root/share/incoming/test.txt"
touch -d '5 minutes ago' "$root/share/incoming/test.txt"
rclone serve sftp "$root/share" --config /dev/null --addr 127.0.0.1:20157 --key "$root/host" --authorized-keys "$root/client.pub" &
remote=$!
echo '{"schema":1,"name":"SFTP","source":"in","nodes":[{"id":"read","kind":"download.LOCAL"},{"id":"send","kind":"upload.LOCAL"}],"edges":[{"from":"read","to":"send"}]}' > "$root/flow.json"
"$binary" workflow import "$root/flow.json"
sleep 1
kill -0 "$remote"
"$binary" serve --bind 127.0.0.1:20158 &
server=$!
for i in {1..100}; do
  kill -0 "$server"
  if compgen -G "$root/share/incoming/*/send/test.txt" >/dev/null; then break; fi
  sleep .2
done
sleep 1
kill "$server"
wait "$server"
server=''
"$binary" jobs list | grep -q '"status": "completed"'
cmp "$root/share/incoming/test.txt" "$root/share/incoming/"*/send/test.txt
echo 'SFTP pickup, download and delivery passed'
