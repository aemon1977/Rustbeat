#!/bin/bash
# Los tests de plugins reales (~/.clap, ~/.vst3) y el de X11 ya van en `cargo test`: cada uno se lanza
# en su propio proceso con un Xvfb propio y sin tocar el audio, y se salta si falta el plugin.
cd "$(dirname "$0")/.." || exit 1
exec cargo test --release -- --nocapture 2>&1 | grep -E "SALTADO|FAILED|failed|test result"
