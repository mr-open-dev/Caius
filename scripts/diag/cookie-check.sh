#!/usr/bin/env bash
# Diagnostic: does a saved provider come back on the next request, over http and over https?
# Talks to the real Next server the way the browser does (x-caius header, cookie jar).
set -u
MOCK=http://127.0.0.1:4010
BASE=http://127.0.0.1:3100
J=$(mktemp -d)
echo "== add a provider, plain http (like the local tests)"
curl -s -D "$J/h1" -o "$J/b1" -c "$J/jar" -b "$J/jar" -H 'x-caius: 1' -H 'content-type: application/json' \
  -d "{\"format\":\"openai_chat\",\"name\":\"Diag\",\"base\":\"$MOCK/v1\",\"key\":\"sk-mock-key-1234\"}" "$BASE/api/cloud/ai/add"
echo "status: $(head -1 "$J/h1")"; echo "set-cookie: $(grep -i '^set-cookie' "$J/h1" | cut -c1-120)"; echo "reply: $(head -c 300 "$J/b1")"
echo "-- next request, same cookie jar:"
curl -s -b "$J/jar" -H 'x-caius: 1' "$BASE/api/cloud/me" | python3 -c "import sys,json;v=json.load(sys.stdin);print('providers:',[p['name'] for p in v.get('providers',[])] or 'NONE', '| raw keys:', list(v)[:5])" || echo "me failed"

echo "== same, as a https deployment (proxy says https)"
H=(-H 'x-caius: 1' -H 'x-forwarded-proto: https' -H 'x-forwarded-host: caius.example.test' -H 'content-type: application/json')
curl -s -D "$J/h2" -o "$J/b2" "${H[@]}" -d "{\"format\":\"openai_chat\",\"name\":\"Diag2\",\"base\":\"$MOCK/v1\",\"key\":\"sk-mock-key-1234\"}" "$BASE/api/cloud/ai/add"
echo "status: $(head -1 "$J/h2")"; echo "set-cookie: $(grep -i '^set-cookie' "$J/h2" | cut -c1-160)"; echo "reply: $(head -c 300 "$J/b2")"
SID=$(grep -i '^set-cookie' "$J/h2" | sed -n 's/.*caius_sid=\([^;]*\).*/\1/p')
echo "-- next request with that cookie value:"
curl -s -H 'x-caius: 1' -H 'x-forwarded-proto: https' -H 'x-forwarded-host: caius.example.test' -H "cookie: caius_sid=$SID" "$BASE/api/cloud/me" | python3 -c "import sys,json;v=json.load(sys.stdin);print('providers:',[p['name'] for p in v.get('providers',[])] or 'NONE')" || echo "me failed"
echo "-- next request WITHOUT cookie:"
curl -s -H 'x-caius: 1' -H 'x-forwarded-proto: https' -H 'x-forwarded-host: caius.example.test' "$BASE/api/cloud/me" | python3 -c "import sys,json;v=json.load(sys.stdin);print('providers:',[p['name'] for p in v.get('providers',[])] or 'NONE')" || echo "me failed"
