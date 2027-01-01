#!/usr/bin/env bash
# Points Caius at Gemini when the GEMINI_API_KEY secret is set. The key is only read from the
# environment (api_key_ref = "env:GEMINI_API_KEY"); it is never written to a file.
# Usage: use_gemini.sh CAIUS_HOME   (run after setup_model.sh; does nothing without the key)
set -euo pipefail
HOME_DIR="$1"
if [ -z "${GEMINI_API_KEY:-}" ]; then
  echo "No GEMINI_API_KEY secret: keeping the local model."
  exit 0
fi
mkdir -p "$HOME_DIR/config"
cat > "$HOME_DIR/config/config.toml" <<'TOML'
[model]
provider = "gemini"
model = "gemini-3.5-flash-lite"

[providers.gemini]
kind = "openai_compatible"
base_url = "https://generativelanguage.googleapis.com/v1beta/openai"
api_key_ref = "env:GEMINI_API_KEY"
TOML
echo "Caius is set to Gemini (gemini-3.5-flash-lite); the key comes from the secret."
