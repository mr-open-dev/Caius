#!/usr/bin/env bash
# Starts a small local model with llama.cpp and points Caius at it, so that nothing needs setting up.
# Usage: setup_model.sh CAIUS_HOME
set -euo pipefail
trap 'echo "::error title=Model setup::failed at line $LINENO"' ERR

HOME_DIR="$1"
MODEL_DIR="$HOME_DIR/models"
mkdir -p "$MODEL_DIR" "$HOME_DIR/config"

# llama.cpp, built from its source on this runner (the latest release has no Linux binary).
SRC="$HOME_DIR/llama-src"
git clone --depth 1 https://github.com/ggml-org/llama.cpp "$SRC"
cmake -S "$SRC" -B "$SRC/build" -DCMAKE_BUILD_TYPE=Release -DLLAMA_CURL=OFF -DGGML_NATIVE=OFF
cmake --build "$SRC/build" --config Release --target llama-server -j "$(nproc)"
SERVER="$SRC/build/bin/llama-server"
[ -x "$SERVER" ] || { echo "llama-server was not built"; exit 1; }
LIBDIR="$(dirname "$SERVER")"

# Qwen2.5 3B Instruct, 4-bit: about 2 GB. The 1.5B model picked the wrong tool, so this one is used.
MODEL="$MODEL_DIR/qwen2.5-3b-instruct-q4_k_m.gguf"
curl -fL --retry 3 -o "$MODEL" \
  "https://huggingface.co/Qwen/Qwen2.5-3B-Instruct-GGUF/resolve/main/qwen2.5-3b-instruct-q4_k_m.gguf"

LD_LIBRARY_PATH="$LIBDIR" nohup "$SERVER" -m "$MODEL" --host 127.0.0.1 --port 8080 -c 8192 --jinja \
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
model = "qwen2.5-3b-instruct"

[providers.local]
kind = "openai_compatible"
base_url = "http://127.0.0.1:8080/v1"
TOML
echo "Caius is set to the local model"
