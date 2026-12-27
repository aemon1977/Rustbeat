//! Puente acotado entre dispositivos de entrada y salida independientes.
use crossbeam_channel::{Receiver, Sender, bounded};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

pub const MAX_INPUT_CHANNELS: usize = 64;
#[derive(Clone, Copy)]
pub struct InputFrame {
    pub samples: [f32; MAX_INPUT_CHANNELS],
    pub channels: usize,
    pub sample_rate: u32,
}

#[derive(Clone)]
pub struct MonitorSend {
    tx: Sender<InputFrame>,
    lost: Arc<AtomicU64>,
}

pub struct MonitorReader {
    rx: Receiver<InputFrame>,
    lost: Arc<AtomicU64>,
    pair: Option<(InputFrame, InputFrame)>,
    phase: f64,
}

pub fn bridge() -> (MonitorSend, MonitorReader) {
    let (tx, rx) = bounded(4096);
    let lost = Arc::new(AtomicU64::new(0));
    (
        MonitorSend {
            tx,
            lost: lost.clone(),
        },
        MonitorReader {
            rx,
            lost,
            pair: None,
            phase: 0.0,
        },
    )
}

impl MonitorSend {
    pub fn send(&self, frame: InputFrame) {
        if self.tx.try_send(frame).is_err() {
            self.lost.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl MonitorReader {
    #[cfg(test)]
    pub fn lost_frames(&self) -> u64 {
        self.lost.load(Ordering::Relaxed)
    }

    /// Limita el retardo tras una pausa de la salida; no reproduce audio antiguo indefinidamente.
    pub fn prepare(&mut self) {
        if self.rx.len() > 2048 {
            while self.rx.len() > 1024 {
                if self.rx.try_recv().is_err() {
                    break;
                }
                self.lost.fetch_add(1, Ordering::Relaxed);
            }
            self.pair = None;
            self.phase = 0.0;
        }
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
        for _ in 0..5000 {
            tx.send(frame(0.25, 48000));
        }
        assert_eq!(rx.rx.len(), 4096);
        assert_eq!(rx.lost_frames(), 904);
        rx.prepare();
        assert_eq!(rx.rx.len(), 1024);
        assert_eq!(rx.next(48000.0).unwrap().samples[0], 0.25);
    }
}
