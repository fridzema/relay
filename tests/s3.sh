#!/usr/bin/env bash
# Requires S3rver 3.7.1 on PATH. The fixture accepts its documented test key.
set -euo pipefail
root=$(mktemp -d)
export HOME="$root" RELAY_DATA="$root/data" RELAY_REMOTES="$root/profiles.json"
export RELAY_LOCAL_ENDPOINT=https://127.0.0.1:20160 RELAY_LOCAL_PROVIDER=Other RELAY_LOCAL_REGION=us-east-1
export RELAY_LOCAL_ACCESS_KEY_ID=S3RVER RELAY_LOCAL_SECRET_ACCESS_KEY=S3RVER
export RELAY_CA_FILE="$root/cert.pem"
export SSL_CERT_FILE="$RELAY_CA_FILE" RCLONE_CONFIG_LOCAL_TYPE=s3
export RCLONE_CONFIG_LOCAL_PROVIDER="$RELAY_LOCAL_PROVIDER" RCLONE_CONFIG_LOCAL_ENDPOINT="$RELAY_LOCAL_ENDPOINT"
export RCLONE_CONFIG_LOCAL_REGION="$RELAY_LOCAL_REGION"
export RCLONE_CONFIG_LOCAL_ACCESS_KEY_ID="$RELAY_LOCAL_ACCESS_KEY_ID" RCLONE_CONFIG_LOCAL_SECRET_ACCESS_KEY="$RELAY_LOCAL_SECRET_ACCESS_KEY"
binary=${BIN:-target/release/relay}
cleanup(){
  if [[ -n ${server:-} ]]; then kill "$server" 2>/dev/null || true; wait "$server" || true; fi
  if [[ -n ${remote:-} ]]; then kill "$remote" 2>/dev/null || true; wait "$remote" || true; fi
  rm -rf -- "$root"
}
trap cleanup EXIT
mkdir "$root/share"
openssl req -x509 -newkey rsa:2048 -nodes -days 1 -keyout "$root/key" -out "$RELAY_CA_FILE" -subj /CN=localhost -addext subjectAltName=IP:127.0.0.1 2>/dev/null
s3rver -a 127.0.0.1 -p 20160 -d "$root/share" --key "$root/key" --cert "$RELAY_CA_FILE" --configure-bucket relay-test &
remote=$!
echo '{"LOCAL":{"kind":"s3","prefix":"relay-test/incoming","pickup":"in","upload":true,"download":"test.txt"}}' > "$RELAY_REMOTES"
echo 'sample data' > "$root/test.txt"
sleep 1
kill -0 "$remote"
rclone --config=/dev/null --retries=1 copyto "$root/test.txt" LOCAL:relay-test/incoming/test.txt
echo '{"schema":1,"name":"S3","source":"in","nodes":[{"id":"read","kind":"download.LOCAL"},{"id":"send","kind":"upload.LOCAL"}],"edges":[{"from":"read","to":"send"}]}' > "$root/flow.json"
"$binary" workflow import "$root/flow.json"
sleep 11
"$binary" serve --bind 127.0.0.1:20159 &
server=$!
for i in {1..100}; do
  kill -0 "$server"
  if compgen -G "$root/share/relay-test/incoming/*/send/test.txt*" >/dev/null; then break; fi
  sleep .2
done
sleep 2
kill "$server"
wait "$server"
server=''
"$binary" jobs list | grep -q '"status": "completed"'
cmp "$root/test.txt" "$root/data/inbox/in/test.txt"
echo 'S3 pickup, download and delivery passed'
