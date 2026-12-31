//! Puente acotado entre dispositivos de entrada y salida independientes.
use crossbeam_channel::{Receiver, Sender, bounded};
use std::sync::{
    Arc,
    atomic::{AtomicU32, AtomicU64, Ordering},
};

pub const MAX_INPUT_CHANNELS: usize = 64;
#[derive(Clone, Copy)]
pub struct InputFrame {
    pub samples: [f32; MAX_INPUT_CHANNELS],
    pub channels: usize,
    pub sample_rate: u32,
}

/// Margen fijo sobre los bloques reales de entrada y salida, para absorber que los dos
/// dispositivos tienen relojes independientes (no van exactamente a la misma velocidad).
/// ponytail: margen estático, no corrige el desvío de verdad; si con esto no basta, lo que
/// hace falta es re-muestrear según el llenado de la cola, no agrandar esta constante a ciegas.
const DRIFT_MARGIN_FRAMES: usize = 256;

/// Margen extra (histéresis) por encima de lo sano antes de recortar, para no recortar por
/// fluctuaciones normales. Se SUMA, no se multiplica: si fuera un factor sobre lo sano (que ya
/// crece con el búfer elegido), el peor caso antes de recortar crecería con el búfer en vez de
/// quedarse acotado por una constante.
const TRIM_HYSTERESIS_FRAMES: usize = 256;

/// Bastante más que el peor caso antes de recortar (los dos bloques al máximo que ofrece la
/// interfaz, 2048 muestras, más los dos márgenes) para que `prepare()` siempre pueda recortar: si
/// la capacidad del canal fuera menor, el canal se saturaría antes (perdiendo muestras en vez de
/// recortar la cola) y el retardo quedaría clavado cerca del límite del canal.
const QUEUE_CAPACITY_FRAMES: usize = 16384;

#[derive(Clone)]
pub struct MonitorSend {
    tx: Sender<InputFrame>,
    lost: Arc<AtomicU64>,
    /// Último tamaño de bloque (en frames) que entregó de verdad el dispositivo de entrada
    input_block: Arc<AtomicU32>,
    /// Frecuencia de la entrada activa; 0 si todavía no se sabe (ver `prepare`).
    input_rate: Arc<AtomicU32>,
}

pub struct MonitorReader {
    rx: Receiver<InputFrame>,
    lost: Arc<AtomicU64>,
    input_block: Arc<AtomicU32>,
    input_rate: Arc<AtomicU32>,
    pair: Option<(InputFrame, InputFrame)>,
    phase: f64,
    /// Retardo (en frames de entrada) que de verdad guarda la cola tras el último `prepare()`
    queued_frames: usize,
}

pub fn bridge() -> (MonitorSend, MonitorReader) {
    let (tx, rx) = bounded(QUEUE_CAPACITY_FRAMES);
    let lost = Arc::new(AtomicU64::new(0));
    let input_block = Arc::new(AtomicU32::new(0));
    let input_rate = Arc::new(AtomicU32::new(0));
    (
        MonitorSend {
            tx,
            lost: lost.clone(),
            input_block: input_block.clone(),
            input_rate: input_rate.clone(),
        },
        MonitorReader {
            rx,
            lost,
            input_block,
            input_rate,
            pair: None,
            phase: 0.0,
            queued_frames: 0,
        },
    )
}

impl MonitorSend {
    pub fn send(&self, frame: InputFrame) {
        if self.tx.try_send(frame).is_err() {
            self.lost.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Una vez por cada bloque que entrega de verdad el dispositivo de entrada (no una vez por
    /// muestra), para que la cola sepa a qué tamaño de bloque está grabando en realidad.
    pub fn note_input_block(&self, frames: usize) {
        self.input_block.store(frames as u32, Ordering::Relaxed);
    }

    /// Frecuencia real del dispositivo de entrada: hace falta para pasar `output_block_frames` a
    /// frames de entrada en `prepare` cuando entrada y salida van a frecuencias distintas.
    pub fn note_input_rate(&self, rate: u32) {
        self.input_rate.store(rate, Ordering::Relaxed);
    }

    /// Último tamaño de bloque (en frames) que de verdad entregó el dispositivo de entrada
    pub fn last_input_block(&self) -> u32 {
        self.input_block.load(Ordering::Relaxed)
    }
}

impl MonitorReader {
    /// Frames perdidos por desbordamiento del canal del monitor (cola llena) desde que se creó
    pub fn lost_frames(&self) -> u64 {
        self.lost.load(Ordering::Relaxed)
    }

    /// Retardo real de la cola (en frames de entrada) tras el último `prepare()`
    pub fn queued_frames(&self) -> usize {
        self.queued_frames
    }

    /// Limita el retardo al tamaño real de los bloques de entrada y salida (más un margen por el
    /// desvío de los dos relojes), en vez de a un tope fijo ajeno a la configuración real.
    /// `output_block_frames`/`output_rate` son el tamaño y la frecuencia del bloque de salida que
    /// se está rellenando ahora mismo; se convierten a frames de entrada antes de comparar, porque
    /// `input_block` ya está en frames de ENTRADA (si las dos frecuencias difieren, p.ej. 96kHz de
    /// entrada contra 48kHz de salida, comparar los frames en bruto recorta la cola de más).
    pub fn prepare(&mut self, output_block_frames: usize, output_rate: u32) {
        let input_block = self.input_block.load(Ordering::Relaxed).max(1) as usize;
        let input_rate = self.input_rate.load(Ordering::Relaxed);
        let output_as_input_frames = if input_rate > 0 && output_rate > 0 && input_rate != output_rate {
            (output_block_frames as u64 * input_rate as u64 / output_rate as u64) as usize
        } else {
            output_block_frames
        };
        let healthy = input_block.max(output_as_input_frames) + DRIFT_MARGIN_FRAMES;
        if self.rx.len() > healthy + TRIM_HYSTERESIS_FRAMES {
            while self.rx.len() > healthy {
                if self.rx.try_recv().is_err() {
                    break;
                }
                self.lost.fetch_add(1, Ordering::Relaxed);
            }
            self.pair = None;
            self.phase = 0.0;
        }
        self.queued_frames = self.rx.len();
    }

    pub fn next(&mut self, output_rate: f32) -> Option<InputFrame> {
        if output_rate <= 0.0 || !output_rate.is_finite() {
            return None;
        }
        if self.pair.is_none() {
            let first = self.rx.try_recv().ok()?;
            if first.sample_rate == 0 {
                return None;
            }
            let second = self.rx.try_recv().unwrap_or(first);
            self.pair = Some((first, second));
            self.phase = 0.0;
        }
        while self.phase >= 1.0 {
            let (_, second) = self.pair?;
            let Ok(next) = self.rx.try_recv() else {
                self.pair = None;
                self.phase = 0.0;
                return None;
            };
            self.pair = Some((second, next));
            self.phase -= 1.0;
        }
        let (first, second) = self.pair?;
        let mut frame = first;
        frame.channels = first.channels.min(second.channels).min(MAX_INPUT_CHANNELS);
        for i in 0..frame.channels {
            let value =
                first.samples[i] + (second.samples[i] - first.samples[i]) * self.phase as f32;
            frame.samples[i] = if value.is_finite() { value } else { 0.0 };
        }
        self.phase += first.sample_rate as f64 / output_rate as f64;
        Some(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(value: f32, rate: u32) -> InputFrame {
        let mut samples = [0.0; 64];
        samples[0] = value;
        samples[1] = -value;
        InputFrame {
            samples,
            channels: 2,
            sample_rate: rate,
        }
    }
    #[test]
    fn resampling_preserves_time_channel_separation_and_silences_underruns() {
        let (tx, mut rx) = bridge();
        for n in 0..8 {
            tx.send(frame(n as f32, 24000));
        }
        for n in 0..12 {
            let frame = rx.next(48000.0).unwrap();
            assert_eq!(frame.samples[0], n as f32 * 0.5);
            assert_eq!(frame.samples[1], -n as f32 * 0.5);
        }
        for _ in 0..32 {
            rx.next(48000.0);
        }
        assert!(rx.next(48000.0).is_none());
        tx.send(frame(2.0, 24000));
        tx.send(frame(4.0, 24000));
        assert_eq!(rx.next(48000.0).unwrap().samples[0], 2.0);
    }
    #[test]
    fn overflow_and_recovery_are_bounded() {
        let (tx, mut rx) = bridge();
        let sent = QUEUE_CAPACITY_FRAMES + 904;
        for _ in 0..sent {
            tx.send(frame(0.25, 48000));
        }
        assert_eq!(rx.rx.len(), QUEUE_CAPACITY_FRAMES);
        assert_eq!(rx.lost_frames(), 904);
        rx.prepare(128, 48000); // sin note_input_block: se asume 1 frame de entrada, manda la salida
        assert_eq!(rx.rx.len(), 128 + DRIFT_MARGIN_FRAMES);
        assert_eq!(rx.next(48000.0).unwrap().samples[0], 0.25);
    }

    #[test]
    fn the_queue_adapts_to_the_real_block_sizes_instead_of_a_fixed_cap() {
        let (tx, mut rx) = bridge();
        tx.note_input_block(64);
        for _ in 0..5000 {
            tx.send(frame(0.25, 48000));
        }
        rx.prepare(64, 48000);
        assert_eq!(rx.rx.len(), 64 + DRIFT_MARGIN_FRAMES);
        assert_eq!(rx.queued_frames(), 64 + DRIFT_MARGIN_FRAMES);
    }

    #[test]
    fn a_backlog_within_the_healthy_margin_is_left_alone() {
        let (tx, mut rx) = bridge();
        tx.note_input_block(128);
        for _ in 0..300 {
            tx.send(frame(0.5, 48000));
        }
        rx.prepare(128, 48000);
        assert_eq!(rx.rx.len(), 300, "un retardo normal no debe recortarse");
    }

    #[test]
    fn the_queue_still_trims_at_the_largest_buffer_the_ui_offers() {
        // Con bloques de 2048 muestras (el mayor que ofrece el diálogo de audio), el umbral de
        // recorte debe seguir cabiendo bajo la capacidad del canal; si no, el canal se satura
        // antes de poder recortar y el retardo queda clavado cerca del límite.
        let (tx, mut rx) = bridge();
        tx.note_input_block(2048);
        for _ in 0..(QUEUE_CAPACITY_FRAMES + 1000) {
            tx.send(frame(0.25, 48000));
        }
        rx.prepare(2048, 48000);
        let healthy = 2048 + DRIFT_MARGIN_FRAMES;
        assert_eq!(rx.rx.len(), healthy);
        assert_eq!(rx.queued_frames(), healthy);
    }

    #[test]
    fn the_worst_case_before_trimming_does_not_grow_with_the_configured_buffer() {
        // El hueco entre "sano" y "se recorta" (TRIM_HYSTERESIS_FRAMES) tiene que ser el mismo
        // tanto con un búfer pequeño como con el mayor que ofrece la interfaz: si en vez de
        // sumarse se multiplicara por "sano" (que ya crece con el búfer elegido), el peor caso
        // antes de recortar crecería con el búfer en vez de quedarse acotado.
        for block in [64usize, 2048] {
            let (tx, mut rx) = bridge();
            tx.note_input_block(block);
            let healthy = block + DRIFT_MARGIN_FRAMES;
            let right_at_the_edge = healthy + TRIM_HYSTERESIS_FRAMES;
            for _ in 0..right_at_the_edge {
                tx.send(frame(0.25, 48000));
            }
            rx.prepare(block, 48000);
            assert_eq!(
                rx.rx.len(),
                right_at_the_edge,
                "justo en el límite todavía no se recorta (bloque {block})"
            );
            tx.send(frame(0.25, 48000));
            rx.prepare(block, 48000);
            assert_eq!(
                rx.rx.len(),
                healthy,
                "un paso por encima del límite sí se recorta, y siempre al mismo sitio (bloque {block})"
            );
        }
    }

    #[test]
    fn mismatched_input_and_output_rates_are_converted_before_comparing() {
        // Entrada a 96kHz, salida a 48kHz: un bloque de salida de 2048 frames equivale a 4096
        // frames de entrada. `note_input_block` se deja pequeño (64) para que no sea él quien
        // domine el margen sano: si no se convirtiera `output_block_frames` a frames de entrada,
        // el margen sano saldría de 2048 (la salida sin convertir) en vez de 4096, y este retardo
        // -- sano de verdad una vez convertido -- se recortaría de más.
        let (tx, mut rx) = bridge();
        tx.note_input_block(64);
        tx.note_input_rate(96000);
        let sent = 2048 + DRIFT_MARGIN_FRAMES + TRIM_HYSTERESIS_FRAMES + 1;
        for _ in 0..sent {
            tx.send(frame(0.25, 96000));
        }
        rx.prepare(2048, 48000);
        assert_eq!(
            rx.rx.len(),
            sent,
            "un retardo sano en frames de entrada no debe recortarse solo por mirar frames de salida sin convertir"
        );
    }
}
