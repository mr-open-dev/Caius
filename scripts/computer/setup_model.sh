#!/usr/bin/env bash
# Starts a small local model with llama.cpp and points Caius at it, so that nothing needs setting up.
# Usage: setup_model.sh CAIUS_HOME
set -euo pipefail

HOME_DIR="$1"
MODEL_DIR="$HOME_DIR/models"
mkdir -p "$MODEL_DIR" "$HOME_DIR/config"

# llama.cpp prebuilt server for Linux (CPU).
gh release download --repo ggml-org/llama.cpp --pattern '*bin-ubuntu-x64.zip' --dir "$HOME_DIR/llama" --clobber
(cd "$HOME_DIR/llama" && unzip -q -o ./*.zip)
SERVER="$(find "$HOME_DIR/llama" -name llama-server -type f | head -n 1)"
chmod +x "$SERVER"
LIBDIR="$(dirname "$SERVER")"

# Qwen2.5 1.5B Instruct, 4-bit: about 1 GB, fast enough on a CPU runner.
MODEL="$MODEL_DIR/qwen2.5-1.5b-instruct-q4_k_m.gguf"
curl -fL --retry 3 -o "$MODEL" \
  "https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/main/qwen2.5-1.5b-instruct-q4_k_m.gguf"

LD_LIBRARY_PATH="$LIBDIR" nohup "$SERVER" -m "$MODEL" --host 127.0.0.1 --port 8080 -c 8192 \
  > "$HOME_DIR/logs-llama.txt" 2>&1 &
echo "$!" > "$HOME_DIR/llama.pid"

for _ in $(seq 1 120); do
  if curl -sf http://127.0.0.1:8080/health >/dev/null; then
    echo "llama.cpp is answering"
    break
  fi
  sleep 2
done
curl -sf http://127.0.0.1:8080/health >/dev/null || { echo "llama.cpp did not start"; tail -n 40 "$HOME_DIR/logs-llama.txt"; exit 1; }

cat > "$HOME_DIR/config/config.toml" <<'TOML'
[model]
provider = "local"
model = "qwen2.5-1.5b-instruct"

[providers.local]
kind = "openai_compatible"
base_url = "http://127.0.0.1:8080/v1"
TOML
echo "Caius is set to the local model"
