//! Hilo dedicado a mandar reloj/transporte MIDI de salida ("sincronización maestra" de FL). Nunca
//! se llama a midir desde el callback de audio (no es tiempo real de verdad: el reloj MIDI no
//! necesita esa precisión): este hilo solo lee del telemetry compartido, a su propio ritmo.
use crate::audio::AudioTelemetry;
use midir::{MidiOutput, MidiOutputConnection};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub struct MasterSyncSender {
    stop: Arc<AtomicBool>,
    flush_notes_off: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl MasterSyncSender {
    /// `None` si no se pudo abrir el puerto (nombre que ya no existe, en uso por otro programa...).
    /// `offset_ms`: solo retrasa el reloj enviado (compensar un sintetizador externo lento). No hay
    /// forma de enviarlo antes de tiempo, así que un valor negativo no hace nada.
    pub fn start(
        device_name: &str,
        telemetry: Arc<AudioTelemetry>,
        send_all_notes_off: bool,
        offset_ms: f32,
    ) -> Option<Self> {
        let output = MidiOutput::new("Rustbeat").ok()?;
        let port = output
            .ports()
            .into_iter()
            .find(|p| output.port_name(p).as_deref() == Ok(device_name))?;
        let mut connection = output.connect(&port, "rustbeat-sync").ok()?;
        if send_all_notes_off {
            send_all_notes_off_and_sound_off(&mut connection);
        }
        let delay = Duration::from_secs_f32(offset_ms.max(0.0) / 1000.0);
        let stop = Arc::new(AtomicBool::new(false));
        let flush_notes_off = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let flush_thread = flush_notes_off.clone();
        let handle = std::thread::spawn(move || {
            // Cola de bytes ya decididos, pendientes de salir cuando venza su `delay` (en vez de
            // bloquear el hilo con `sleep` antes de cada envío, que a tempos altos convertía el
            // offset en ráfagas y paraba el reloj mientras dormía).
            let mut queue: VecDeque<(Instant, u8)> = VecDeque::new();
            let mut last_tick: i64 = -1;
            let mut was_playing = false;
            while !stop_thread.load(Ordering::Relaxed) {
                if flush_thread.swap(false, Ordering::Relaxed) {
                    send_all_notes_off_and_sound_off(&mut connection);
                }
                let playing = telemetry.is_playing.load(Ordering::Relaxed);
                let step = telemetry.playhead_step();
                let due = Instant::now() + delay;
                if playing && !was_playing {
                    // Desde el principio (como al arrancar desde parado) manda Start; si no, Continue.
                    queue.push_back((due, if step < 0.5 { 0xfa } else { 0xfb }));
                }
                if !playing && was_playing {
                    queue.push_back((due, 0xfc));
                }
                was_playing = playing;
                if playing {
                    // 4 pasos por negra (ver `recordings_dir`/conversión de pasos a tiempo en
                    // main.rs), 24 ticks de reloj MIDI por negra.
                    let beat = step as f64 / 4.0;
                    let tick = (beat * 24.0).floor() as i64;
                    let (new_last_tick, count) = ticks_to_send(last_tick, tick);
                    for _ in 0..count {
                        queue.push_back((due, 0xf8));
                    }
                    last_tick = new_last_tick;
                } else {
                    last_tick = -1;
                }
                let now = Instant::now();
                while queue.front().is_some_and(|&(due, _)| due <= now) {
                    let (_, byte) = queue.pop_front().expect("comprobado arriba con front()");
                    let _ = connection.send(&[byte]);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            if send_all_notes_off {
                send_all_notes_off_and_sound_off(&mut connection);
            }
        });
        Some(Self { stop, flush_notes_off, handle: Some(handle) })
    }

    /// Manda ya "All notes off" + "All sound off", sin esperar a que se cierre la salida (p. ej.
    /// al terminar una exportación).
    pub fn send_all_notes_off(&self) {
        self.flush_notes_off.store(true, Ordering::Relaxed);
    }
}

impl Drop for MasterSyncSender {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

// Este hilo solo lee la posición del telemetry (que el callback de audio actualiza una vez por
// buffer), así que el salto entre dos lecturas puede ser de varios ticks de golpe. Con el máximo
// que deja elegir la pestaña de Audio (2048 muestras, 240 BPM) ya llega a 2048/44100*240/60*24 ≈
// 4.5 ticks — justo por encima del umbral de 4 que había antes, de ahí que se perdieran ticks en
// uso normal. Un buffer "Automático" sin límite de Rustbeat puede ser aún mayor; `ponytail:` 64
// deja margen para eso, a costa de que un seek corto hacia delante (menos de 64 ticks, ~2.7
// negras) mande una ráfaga en vez de resincronizar con un solo tick — inofensivo, solo cosmético.
const SEEK_JUMP_THRESHOLD_TICKS: i64 = 64;

/// Cuántos ticks de reloj (0xF8) mandar al pasar de `last_tick` a `tick` (ambos absolutos, en
/// ticks de 24 ppqn), y con qué `last_tick` quedarse. `last_tick` negativo significa "recién
/// arrancado". Un salto hacia atrás (la canción volvió al principio del bucle) o uno grande hacia
/// delante (un seek) se resincroniza con un solo tick, no con una ráfaga.
fn ticks_to_send(last_tick: i64, tick: i64) -> (i64, u32) {
    if tick == last_tick {
        (last_tick, 0)
    } else if last_tick < 0 || tick < last_tick || tick - last_tick > SEEK_JUMP_THRESHOLD_TICKS {
        (tick, 1)
    } else {
        (tick, (tick - last_tick) as u32)
    }
}

fn send_all_notes_off_and_sound_off(connection: &mut MidiOutputConnection) {
    for channel in 0..16u8 {
        let _ = connection.send(&[0xb0 | channel, 123, 0]);
        let _ = connection.send(&[0xb0 | channel, 120, 0]);
    }
}

#[cfg(test)]
mod tests {
    use super::ticks_to_send;

    #[test]
    fn normal_advance_sends_one_tick_at_a_time() {
        assert_eq!(ticks_to_send(5, 5), (5, 0));
        assert_eq!(ticks_to_send(5, 6), (6, 1));
        assert_eq!(ticks_to_send(5, 7), (7, 2));
    }

    #[test]
    fn loop_wrap_or_a_big_seek_resyncs_with_a_single_tick_instead_of_a_burst() {
        assert_eq!(ticks_to_send(900, 3), (3, 1));
        assert_eq!(ticks_to_send(5, 500), (500, 1));
    }

    #[test]
    fn a_full_audio_buffer_worth_of_ticks_is_not_mistaken_for_a_seek() {
        // Un buffer de 2048 muestras (el máximo que ofrece la pestaña de Audio) a 400 BPM (el
        // tempo máximo que admite un proyecto) adelanta la reproducción unos 7 ticks de golpe
        // entre dos lecturas del telemetry: eso es un avance normal, no un seek, y debe mandar
        // los 7 ticks, no colapsarlos a uno solo (que perdería 6 pulsos de reloj).
        assert_eq!(ticks_to_send(100, 107), (107, 7));
    }

    #[test]
    fn starting_mid_song_does_not_burst_either() {
        assert_eq!(ticks_to_send(-1, 500), (500, 1));
    }
}
