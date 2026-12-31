#!/bin/bash
# Fuente de prueba aislada: no cambia dispositivos predeterminados ni usa el micrófono.
set -euo pipefail
cd "$(dirname "$0")/.."
command -v pactl >/dev/null
command -v paplay >/dev/null
command -v ffmpeg >/dev/null
cargo test --quiet --no-run
virtual_dir=$(mktemp -d /tmp/flrs-audio-test.XXXXXX)
virtual_name="flrs_audio_test_$$"
virtual_module=$(pactl load-module module-null-sink "sink_name=$virtual_name" channels=2 rate=48000)
player_pid=""
output_module=""
cleanup() {
    if [[ -n "$player_pid" ]]; then kill "$player_pid" 2>/dev/null || true; fi
    if [[ -n "$output_module" ]]; then pactl unload-module "$output_module" 2>/dev/null || true; fi
    pactl unload-module "$virtual_module" 2>/dev/null || true
    rm -rf -- "$virtual_dir"
}
trap cleanup EXIT
output_name="${virtual_name}_output"
output_module=$(pactl load-module module-null-sink "sink_name=$output_name" channels=2 rate=48000)
pactl list sources short | awk -v name="$virtual_name.monitor" '$2==name {found=1} END {exit !found}'

cat > "$virtual_dir/alsa.conf" <<EOF
</usr/share/alsa/alsa.conf>
pcm.flrs_virtual_input {
    type pulse
    device "$virtual_name.monitor"
    hint {
        show on
        description "FLRS virtual capture test"
        ioid "Input"
    }
}
pcm.flrs_virtual_output {
    type pulse
    device "$output_name"
    hint {
        show on
        description "FLRS virtual playback test"
        ioid "Output"
    }
}
EOF
mkdir -p "$virtual_dir/config/rustbeat"
python3 - "$virtual_dir" <<'PYTEST'
import json,pathlib,sys
root=pathlib.Path(sys.argv[1])
(root/'config/rustbeat/audio.json').write_text(json.dumps({
    'input_device':'FLRS virtual capture test','output_device':'FLRS virtual playback test',
    'recording_directory':str(root/'recordings')
}))
PYTEST
ffmpeg -hide_banner -loglevel error -f lavfi -i 'sine=frequency=440:sample_rate=48000:duration=20' -ac 2 -y "$virtual_dir/tone.wav"
paplay --device="$virtual_name" "$virtual_dir/tone.wav" &
player_pid=$!
export ALSA_CONFIG_PATH="$virtual_dir/alsa.conf" XDG_CONFIG_HOME="$virtual_dir/config" PIPEWIRE_NODE="$virtual_name.monitor" FLRS_VIRTUAL_INPUT=1
cargo test --quiet recorder_hardware_path -- --ignored --nocapture --test-threads=1
cargo test --quiet recorder_reused_across_two_takes_without_closing_the_stream -- --ignored --nocapture --test-threads=1
cargo test --quiet virtual_input_stream_monitors -- --ignored --nocapture --test-threads=1
cargo test --quiet virtual_input_stream_honors_the_configured_buffer_size -- --ignored --nocapture --test-threads=1

cargo test --quiet virtual_app_monitor_record_transition -- --ignored --nocapture --test-threads=1
