//! Hilo dedicado a mandar reloj/transporte MIDI de salida ("sincronización maestra" de FL). Nunca
//! se llama a midir desde el callback de audio (no es tiempo real de verdad: el reloj MIDI no
//! necesita esa precisión): este hilo solo lee la foto del transporte (`ClockSnapshot`) que el
//! callback publica una vez por buffer, a su propio ritmo, y decide qué mandar con `advance`.
use crate::audio::{AudioTelemetry, ClockSnapshot};
use midir::MidiOutput;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Ticks de reloj MIDI (24 ppqn) por paso del motor (16avos, 4 por negra): 24 / 4.
const TICKS_PER_STEP: f64 = 6.0;

/// Un mensaje MIDI de transporte/reloj ya decidido, pendiente de salir a su hora.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Message {
    Start,
    Continue,
    Stop,
    ClockTick,
    /// Song Position Pointer, en semicorcheas (1/4 de negra; coincide con un paso del motor).
    Spp(u16),
}

impl Message {
    fn to_bytes(self) -> [u8; 3] {
        match self {
            Message::Start => [0xfa, 0, 0],
            Message::Continue => [0xfb, 0, 0],
            Message::Stop => [0xfc, 0, 0],
            Message::ClockTick => [0xf8, 0, 0],
            Message::Spp(v) => [0xf2, (v & 0x7f) as u8, ((v >> 7) & 0x7f) as u8],
        }
    }

    fn len(self) -> usize {
        match self {
            Message::Spp(_) => 3,
            _ => 1,
        }
    }
}

/// Estado que arrastra el hilo emisor entre fotos sucesivas de `ClockSnapshot`: qué época y qué
/// posición de referencia ("base") cree que ya le ha comunicado al dispositivo externo.
struct SenderState {
    seen: bool,
    epoch: u32,
    /// Si seguimos "al aire": ya mandamos Start/Continue y no ha llegado un Stop todavía.
    running: bool,
    /// Paso absoluto que le dijimos al dispositivo que era el origen de la tanda actual (0 si fue
    /// un Start; si no, el que lleva el SPP que precedió al Continue). Los ticks se cuentan desde
    /// aquí, no desde `ClockSnapshot::origin` directamente (ver `attach` en `reanchor`).
    base: f64,
    /// `snapshot.steps` en el momento de fijar `base`: 0 si vimos la tanda desde su arranque; el
    /// valor real de ese instante si nos enganchamos a una reproducción que ya estaba en marcha.
    steps_baseline: f64,
    /// `base` menos la posición absoluta real en el momento de fijarlo (en [0, 1)): cuánto le
    /// falta todavía a la reproducción para alcanzar el paso que acabamos de anunciar.
    offset: f64,
    /// Próximo índice de tick (6 por paso) pendiente de mandar desde `base`.
    next_tick: i64,
}

impl SenderState {
    fn new() -> Self {
        Self { seen: false, epoch: 0, running: false, base: 0.0, steps_baseline: 0.0, offset: 0.0, next_tick: 0 }
    }
}

/// Reengancha `state` a la posición real: a `snapshot.origin` si veníamos siguiendo esta tanda
/// desde su inicio, o a `snapshot.position` (posición absoluta actual, con los bucles ya resueltos)
/// si `attach` es cierto — la primera foto que ve este `SenderState`, con la reproducción ya en
/// marcha desde antes de que existiera (p. ej. se acaba de cambiar el dispositivo de salida). Usar
/// `origin` en ese caso mandaría un SPP con la posición de hace rato, no la de ahora. Manda `Stop`
/// primero si todavía estábamos "al aire" de una tanda anterior (un seek durante la reproducción:
/// la época cambia sin que `running` llegue a pasar por `false`).
fn reanchor(state: &mut SenderState, snap: &ClockSnapshot, delay: Duration, attach: bool, out: &mut Vec<(Instant, Message)>) {
    // `steps_baseline` es 0 al seguir una tanda desde su arranque: `AudioCore` ya publica `steps`
    // como "pasos desde el origen" (ver `clock_origin`/`clock_steps` en audio.rs), así que la
    // primera foto de una época nueva YA trae de serie los pasos que avanzó ese mismo bloque de
    // audio — nunca 0 de verdad. Solo al enganchar a una reproducción ya en marcha (`attach`) hace
    // falta anclar a `snap.steps` tal cual, porque ahí sí queremos contar "desde ahora".
    let (anchor_absolute, baseline) = if attach {
        (snap.position.max(0.0), snap.steps)
    } else {
        (snap.origin.max(0.0), 0.0)
    };
    // Instante real en que esta tanda alcanzó `anchor_absolute` (retroactivo si ya hemos tardado
    // en detectarlo, hasta un buffer entero): sin esto, Start/Continue/Stop siempre se anunciaban
    // en `snap.end_at` (el final del bloque, hasta ~46ms tarde con buffers grandes).
    let elapsed = ((snap.steps - baseline) / snap.steps_per_sec.max(f64::EPSILON)).max(0.0);
    let at = snap.end_at - Duration::from_secs_f64(elapsed) + delay;
    if state.running {
        out.push((at, Message::Stop));
        state.running = false;
    }
    state.base = if anchor_absolute == 0.0 { 0.0 } else { anchor_absolute.ceil() };
    state.offset = state.base - anchor_absolute;
    state.steps_baseline = baseline;
    state.next_tick = 0;
    if snap.running {
        if state.base == 0.0 {
            out.push((at, Message::Start));
        } else {
            // 16383 = límite de 14 bits del SPP; una canción tan larga no cabe en el mensaje, así
            // que a partir de ahí el SPP se queda clavado en el límite (solo afecta a proyectos de
            // miles de compases, y solo a la posición que se anuncia, no al reloj en sí).
            out.push((at, Message::Spp(state.base.min(16383.0) as u16)));
            out.push((at, Message::Continue));
        }
        state.running = true;
    }
}

/// El corazón de `MasterSyncSender`: función de estado (foto del transporte + lo que arrastra el
/// hilo emisor) que decide qué mandar y cuándo, sin tocar ningún puerto MIDI de verdad — así se
/// puede probar sin hardware ni hilos. `delay` es el "offset" de la pestaña de ajustes MIDI
/// (retrasar el reloj para compensar un sintetizador externo lento).
fn advance(state: &mut SenderState, snap: &ClockSnapshot, delay: Duration) -> Vec<(Instant, Message)> {
    let mut out = Vec::new();
    let attach = !state.seen;
    let is_new_epoch = attach || snap.epoch != state.epoch;
    state.seen = true;
    state.epoch = snap.epoch;
    if is_new_epoch {
        reanchor(state, snap, delay, attach, &mut out);
    } else if snap.running && !state.running {
        // No debería pasar sin una época nueva (en `AudioCore::render_block`, `running` solo pasa
        // a true a la vez que se incrementa `clock_epoch`), pero si algún cambio futuro rompiera
        // esa relación, reenganchar como con un `attach` es más seguro que seguir sumando ticks a
        // un `base`/`offset` que ya no describe la tanda actual.
        reanchor(state, snap, delay, true, &mut out);
    } else if !snap.running && state.running {
        out.push((snap.end_at + delay, Message::Stop));
        state.running = false;
    }
    if snap.running && state.running {
        let local_steps = snap.steps - state.steps_baseline;
        loop {
            let target = state.offset + state.next_tick as f64 / TICKS_PER_STEP;
            if target > local_steps {
                break;
            }
            // El tick ya debería haber salido hace `behind` segundos: repartirlos así en vez de
            // mandarlos todos con el mismo `snap.end_at` es lo que evita la ráfaga (varios ticks
            // de golpe en vez de uno cada pocos milisegundos).
            let behind = ((local_steps - target) / snap.steps_per_sec.max(f64::EPSILON)).max(0.0);
            let due = snap.end_at - Duration::from_secs_f64(behind) + delay;
            out.push((due, Message::ClockTick));
            state.next_tick += 1;
        }
    }
    out
}

/// Si, tras mandar de verdad `msg` por el puerto, el dispositivo externo cree que el transporte
/// sigue "al aire" (ha recibido Start/Continue sin un Stop después). Distinto de
/// `SenderState::running`, que es "decidido", no "enviado": un Stop puede quedar en la cola sin
/// salir todavía si el hilo se cierra antes de que venza su instante — mirar `running` ahí haría
/// creer que ya se avisó al dispositivo cuando en realidad el mensaje nunca llegó al cable.
fn updates_on_wire(current: bool, msg: Message) -> bool {
    match msg {
        Message::Start | Message::Continue => true,
        Message::Stop => false,
        Message::ClockTick | Message::Spp(_) => current,
    }
}

/// Cuerpo del hilo emisor, aparte de `MasterSyncSender::start` para poder probarlo de verdad (con
/// sus `sleep` e instantes reales) sin un puerto MIDI ni un dispositivo: en vez de escribir en una
/// `MidiOutputConnection`, `send` es cualquier cierre — las pruebas pasan uno que solo apunta los
/// bytes recibidos.
fn run_sender(
    telemetry: &AudioTelemetry,
    stop: &AtomicBool,
    flush_notes_off: &AtomicBool,
    delay: Duration,
    send_all_notes_off: bool,
    mut send: impl FnMut(&[u8]),
) {
    let mut state = SenderState::new();
    let mut on_wire = false;
    // Cola de mensajes ya decididos, pendientes de salir cuando venza su instante (en vez de
    // bloquear el hilo con `sleep` antes de cada envío, que a tempos altos convertía el offset en
    // ráfagas y paraba el reloj mientras dormía).
    let mut queue: VecDeque<(Instant, Message)> = VecDeque::new();
    while !stop.load(Ordering::Relaxed) {
        if flush_notes_off.swap(false, Ordering::Relaxed) {
            send_all_notes_off_and_sound_off_with(&mut send);
        }
        let snap = *telemetry.clock.lock();
        for (due, msg) in advance(&mut state, &snap, delay) {
            // Nunca adelantar a lo que ya está en cola: mantiene el orden de los mensajes en el
            // cable aunque el redondeo de punto flotante dé un instante algo antes.
            let due = queue.back().map_or(due, |&(last, _)| due.max(last));
            queue.push_back((due, msg));
        }
        let now = Instant::now();
        while queue.front().is_some_and(|&(due, _)| due <= now) {
            let (_, msg) = queue.pop_front().expect("comprobado arriba con front()");
            let bytes = msg.to_bytes();
            send(&bytes[..msg.len()]);
            on_wire = updates_on_wire(on_wire, msg);
        }
        let now = Instant::now();
        let sleep_for = queue
            .front()
            .map_or(Duration::from_millis(2), |&(due, _)| due.saturating_duration_since(now));
        std::thread::sleep(sleep_for.min(Duration::from_millis(2)));
    }
    // Al cerrar: con el transporte "al aire" el dispositivo externo nunca se entera de que
    // Rustbeat se detuvo si no se le manda Stop aquí — "All notes off" calla las notas, pero no
    // para a un secuenciador externo que siga el reloj. Mirar `on_wire`, lo que de verdad salió
    // por el puerto, no `state.running` (lo decidido): un Stop puede seguir en la cola, sin haber
    // salido todavía, si el hilo se cierra justo antes de que venza.
    if on_wire {
        send(&Message::Stop.to_bytes()[..1]);
    }
    if send_all_notes_off {
        send_all_notes_off_and_sound_off_with(&mut send);
    }
}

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
            send_all_notes_off_and_sound_off_with(&mut |bytes: &[u8]| {
                let _ = connection.send(bytes);
            });
        }
        let delay = Duration::from_secs_f32(offset_ms.max(0.0) / 1000.0);
        let stop = Arc::new(AtomicBool::new(false));
        let flush_notes_off = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let flush_thread = flush_notes_off.clone();
        let handle = std::thread::spawn(move || {
            run_sender(&telemetry, &stop_thread, &flush_thread, delay, send_all_notes_off, |bytes| {
                let _ = connection.send(bytes);
            });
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

fn send_all_notes_off_and_sound_off_with(send: &mut impl FnMut(&[u8])) {
    for channel in 0..16u8 {
        send(&[0xb0 | channel, 123, 0]);
        send(&[0xb0 | channel, 120, 0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(running: bool, epoch: u32, origin: f64, position: f64, steps: f64, steps_per_sec: f64, end_at: Instant) -> ClockSnapshot {
        ClockSnapshot { running, epoch, origin, position, steps, steps_per_sec, end_at }
    }

    fn only_messages(out: &[(Instant, Message)]) -> Vec<Message> {
        out.iter().map(|&(_, m)| m).collect()
    }

    /// Consume el enganche inicial (siempre "attach", al ser la primera foto que ve el
    /// `SenderState`) con una foto inactiva, para que las pruebas de un Play real puedan ejercer
    /// la rama normal (`origin`, no `position`) en vez de colarse por la de "ya estaba sonando".
    fn primed(steps_per_sec: f64) -> SenderState {
        let mut state = SenderState::new();
        advance(&mut state, &snapshot(false, 0, 0.0, 0.0, 0.0, steps_per_sec, Instant::now()), Duration::ZERO);
        state
    }

    #[test]
    fn play_from_zero_sends_start_with_the_first_tick_at_step_zero() {
        let mut state = primed(100.0);
        let t0 = Instant::now();
        // AudioCore ya ha avanzado 0.1 pasos en el mismísimo bloque que arranca la época: la
        // primera foto de una tanda nueva nunca trae `steps == 0` de verdad (ver `reanchor`).
        let out = advance(&mut state, &snapshot(true, 1, 0.0, 0.0, 0.1, 100.0, t0), Duration::ZERO);
        let at = t0 - Duration::from_secs_f64(0.1 / 100.0);
        assert_eq!(out, vec![(at, Message::Start), (at, Message::ClockTick)], "Start y el primer tick, ambos retrasados al instante real del paso 0");
    }

    #[test]
    fn play_from_mid_song_sends_spp_then_continue() {
        let mut state = primed(100.0);
        let t0 = Instant::now();
        // origen en el paso 40.3 (no entero): el SPP redondea hacia arriba y el tick 0 todavía no
        // ha llegado a esa frontera, así que de momento no sale ningún ClockTick.
        let out = advance(&mut state, &snapshot(true, 1, 40.3, 40.3, 0.05, 100.0, t0), Duration::ZERO);
        let at = t0 - Duration::from_secs_f64(0.05 / 100.0);
        assert_eq!(out, vec![(at, Message::Spp(41)), (at, Message::Continue)]);
    }

    #[test]
    fn seek_while_playing_sends_stop_then_resyncs_without_waiting_for_running_to_drop() {
        let mut state = primed(100.0);
        let t_play = Instant::now();
        advance(&mut state, &snapshot(true, 1, 0.0, 0.0, 0.0, 100.0, t_play), Duration::ZERO);
        assert!(state.running);
        // sigue sonando (running sigue a true) pero la época cambia: es un seek a mitad de marcha
        let t_seek = t_play + Duration::from_millis(50);
        let out = advance(&mut state, &snapshot(true, 2, 80.0, 80.0, 0.0, 100.0, t_seek), Duration::ZERO);
        assert_eq!(only_messages(&out), vec![Message::Stop, Message::Spp(80), Message::Continue, Message::ClockTick]);
        assert!(out.iter().all(|&(d, _)| d == t_seek), "con origin/steps ambos en 0 en el instante del seek, nada se retrasa");
    }

    #[test]
    fn pause_then_resume_sends_stop_then_a_fresh_start_or_continue() {
        let mut state = primed(100.0);
        let t_play = Instant::now();
        advance(&mut state, &snapshot(true, 1, 0.0, 0.0, 0.0, 100.0, t_play), Duration::ZERO);
        // pausa: running cae a false, la época NO cambia (Pause no la toca)
        let t_pause = t_play + Duration::from_millis(10);
        let out_pause = advance(&mut state, &snapshot(false, 1, 0.0, 5.0, 5.0, 100.0, t_pause), Duration::ZERO);
        assert_eq!(only_messages(&out_pause), vec![Message::Stop]);
        assert!(!state.running);
        // reanudar desde el paso 5 (entero): Play siempre incrementa la época
        let t_resume = t_pause + Duration::from_millis(10);
        let out_resume = advance(&mut state, &snapshot(true, 2, 5.0, 5.0, 0.0, 100.0, t_resume), Duration::ZERO);
        assert_eq!(only_messages(&out_resume), vec![Message::Spp(5), Message::Continue, Message::ClockTick]);
    }

    #[test]
    fn attaching_mid_playback_uses_the_current_position_not_the_stale_origin_and_does_not_burst_past_ticks() {
        let mut state = SenderState::new();
        let now = Instant::now();
        // la tanda arrancó hace rato en el paso 0 (origin), pero ya lleva 500 pasos (steps) — un
        // sender que se engancha ahora (tras cambiar de dispositivo de salida, p. ej.) no vivió
        // ese arranque y debe anunciar DÓNDE ESTÁ AHORA (position=500), no origin=0.
        let out = advance(&mut state, &snapshot(true, 7, 0.0, 500.0, 500.0, 100.0, now), Duration::ZERO);
        assert_eq!(only_messages(&out), vec![Message::Spp(500), Message::Continue, Message::ClockTick]);
        assert!(out.iter().all(|&(d, _)| d == now), "al enganchar, nada estaba ya 'atrasado': todo sale en el instante de la foto");
        // y sobre todo: nada de mandar de golpe los 500 pasos * 6 ticks que ya "deberían" haber
        // salido desde el origen real — solo el que corresponde a este mismo instante.
        assert_eq!(out.iter().filter(|&&(_, m)| m == Message::ClockTick).count(), 1);
    }

    #[test]
    fn fractional_origin_delays_the_first_tick_until_the_next_whole_step() {
        let mut state = primed(6.0);
        let t0 = Instant::now();
        // origen en el paso 10.4, visto en el instante mismo en que arranca (steps=0): el SPP
        // redondea hacia arriba (11) y el primer tick nuevo no sale hasta que la reproducción
        // alcanza ese paso entero, no en el mismo instante que Continue.
        let out = advance(&mut state, &snapshot(true, 1, 10.4, 10.4, 0.0, 6.0, t0), Duration::ZERO);
        assert_eq!(only_messages(&out), vec![Message::Spp(11), Message::Continue]);
        // con 6 pasos/seg hace falta 0.6/6 = 0.1s para llegar del paso 10.4 al 11
        let out2 = advance(&mut state, &snapshot(true, 1, 10.4, 11.0, 0.6, 6.0, t0 + Duration::from_millis(100)), Duration::ZERO);
        assert_eq!(only_messages(&out2), vec![Message::ClockTick]);
    }

    #[test]
    fn a_full_audio_buffer_worth_of_ticks_is_spread_across_time_not_bunched_at_the_end() {
        let mut state = primed(400.0);
        let t0 = Instant::now();
        advance(&mut state, &snapshot(true, 1, 0.0, 0.0, 0.0, 400.0, t0), Duration::ZERO);
        // 2048 muestras a 44100 Hz ~ 46ms; con el buffer avanzando a 400 pasos/s eso son ~18.6
        // pasos, bastante más de un tick (1/6 de paso): deben salir varios, cada uno antes que el
        // siguiente y todos antes de `end_at`.
        let end_at = t0 + Duration::from_secs_f64(2048.0 / 44100.0);
        let steps = 400.0 * 2048.0 / 44100.0;
        let out = advance(&mut state, &snapshot(true, 1, 0.0, steps, steps, 400.0, end_at), Duration::ZERO);
        let ticks: Vec<Instant> = out.iter().filter(|&&(_, m)| m == Message::ClockTick).map(|&(d, _)| d).collect();
        assert!(ticks.len() >= 3, "a 400 pasos/s en ~46ms deben caber varios ticks, no uno solo");
        assert!(ticks.windows(2).all(|w| w[0] < w[1]), "cada tick debe caer estrictamente antes que el siguiente");
        assert!(ticks.iter().all(|&d| d <= end_at), "ningún tick debe quedar programado después de `end_at`");
    }

    #[test]
    fn a_loop_wrap_does_not_stall_or_burst_ticks_even_though_position_goes_backwards() {
        let mut state = primed(6.0);
        let t0 = Instant::now();
        advance(&mut state, &snapshot(true, 1, 0.0, 0.0, 0.0, 6.0, t0), Duration::ZERO);
        // `position` retrocede (el bucle volvió al principio) pero `steps`, monótono, sigue
        // subiendo con normalidad: derivar los ticks de la posición envuelta en vez de `steps`
        // perdía pulsos al volver al principio del bucle.
        let t1 = t0 + Duration::from_secs(1);
        let out = advance(&mut state, &snapshot(true, 1, 0.0, 2.0, 6.0, 6.0, t1), Duration::ZERO);
        let ticks = out.iter().filter(|&&(_, m)| m == Message::ClockTick).count();
        // 6 pasos de avance monótono (de steps=0 a steps=6) son 6*TICKS_PER_STEP=36 ticks.
        assert_eq!(ticks, 36, "6 pasos de avance monótono deben dar 36 ticks (6 por paso), ninguno perdido por el bucle");
    }

    #[test]
    fn an_idle_snapshot_produces_nothing() {
        let mut state = SenderState::new();
        let out = advance(&mut state, &snapshot(false, 0, 0.0, 0.0, 0.0, 100.0, Instant::now()), Duration::ZERO);
        assert!(out.is_empty());
    }

    #[test]
    fn a_decided_stop_still_pending_in_the_queue_does_not_clear_on_wire_until_it_is_actually_sent() {
        let mut state = primed(100.0);
        let t0 = Instant::now();
        advance(&mut state, &snapshot(true, 1, 0.0, 0.0, 0.0, 100.0, t0), Duration::ZERO);
        let mut on_wire = false;
        on_wire = updates_on_wire(on_wire, Message::Start);
        assert!(on_wire);
        // Pausa: `advance` decide un Stop (`SenderState::running` pasa a false), pero en el hilo de
        // verdad ese mensaje puede quedarse en la cola, sin salir todavía, si el reloj de pared no
        // ha llegado aún a su instante — `on_wire` (lo mandado de verdad) no debe moverse solo por
        // haberlo decidido. Esto es justo lo que antes perdía el Stop final al cerrar el hilo.
        let t1 = t0 + Duration::from_millis(10);
        let out = advance(&mut state, &snapshot(false, 1, 0.0, 1.0, 1.0, 100.0, t1), Duration::ZERO);
        assert_eq!(out, vec![(t1, Message::Stop)]);
        assert!(!state.running, "SenderState ya lo da por decidido");
        assert!(on_wire, "pero mientras ese Stop siga en la cola del hilo sin mandar, seguimos al aire de cara al cierre");
        on_wire = updates_on_wire(on_wire, Message::Stop);
        assert!(!on_wire, "una vez sale de verdad por el puerto, ya no hace falta otro al cerrar");
    }

    #[test]
    fn playing_a_real_audio_core_through_a_loop_wrap_sends_evenly_spaced_ticks_with_none_missing() {
        let mut p = crate::model::ProjectState::new_empty();
        p.bpm = 300.0; // alto a propósito: cruza el bucle de 16 pasos varias veces en la prueba
        let mut core = crate::audio::AudioCore::new(44100.0, p);
        let frames = 512usize;
        let period = Duration::from_secs_f64(frames as f64 / 44100.0);
        let t0 = Instant::now();
        let mut state = SenderState::new();
        advance(&mut state, &core.clock_snapshot(t0), Duration::ZERO);
        core.handle_command(crate::audio::AudioCommand::Play);
        let (mut l, mut r) = (vec![0.0f32; frames], vec![0.0f32; frames]);
        let mut events: Vec<(Instant, Message)> = Vec::new();
        let blocks = 300u32;
        for k in 1..=blocks {
            core.render_block(&mut l, &mut r);
            let snap = core.clock_snapshot(t0 + period * k);
            events.extend(advance(&mut state, &snap, Duration::ZERO));
        }
        assert_eq!(events[0].1, Message::Start);
        let start_delta = events[0].0.saturating_duration_since(t0) + t0.saturating_duration_since(events[0].0);
        assert!(start_delta < Duration::from_micros(10), "Start debe caer prácticamente en t0, el paso 0 real");

        let steps_per_sec = core.steps_per_sample() * 44100.0;
        let ticks: Vec<Instant> = events.iter().filter(|&&(_, m)| m == Message::ClockTick).map(|&(d, _)| d).collect();
        for (n, &due) in ticks.iter().enumerate() {
            let expected = t0 + Duration::from_secs_f64(n as f64 / (TICKS_PER_STEP * steps_per_sec));
            let delta = due.saturating_duration_since(expected) + expected.saturating_duration_since(due);
            assert!(delta < Duration::from_millis(1), "tick {n}: esperado ~{expected:?}, salió en {due:?}");
        }
        assert!(ticks.windows(2).all(|w| w[0] < w[1]), "los ticks deben salir en orden estricto, nunca repetidos ni fuera de orden");

        let total_steps = steps_per_sec * (blocks as f64 * period.as_secs_f64());
        let expected_ticks = (total_steps * TICKS_PER_STEP).floor() as usize;
        assert!(
            ticks.len().abs_diff(expected_ticks) <= 1,
            "con el reloj derivado de `steps` (monótono a través del bucle), no debe perderse ni un tick: esperados ~{expected_ticks}, salieron {}",
            ticks.len()
        );
    }

    #[test]
    fn seeking_a_real_audio_core_during_playback_sends_stop_spp_continue_and_the_first_tick_together() {
        let mut p = crate::model::ProjectState::new_empty();
        p.bpm = 120.0;
        p.loop_mode = crate::model::LoopMode::Song;
        p.song_loop_start = Some(0.0);
        p.song_loop_end = Some(1000.0);
        let mut core = crate::audio::AudioCore::new(44100.0, p);
        let frames = 512usize;
        let period = Duration::from_secs_f64(frames as f64 / 44100.0);
        let t0 = Instant::now();
        let mut state = SenderState::new();
        advance(&mut state, &core.clock_snapshot(t0), Duration::ZERO);
        core.handle_command(crate::audio::AudioCommand::Play);
        let (mut l, mut r) = (vec![0.0f32; frames], vec![0.0f32; frames]);
        let mut k = 1u32;
        for _ in 0..5 {
            core.render_block(&mut l, &mut r);
            advance(&mut state, &core.clock_snapshot(t0 + period * k), Duration::ZERO);
            k += 1;
        }
        assert!(state.running);
        core.handle_command(crate::audio::AudioCommand::SeekStep(32.0));
        core.render_block(&mut l, &mut r);
        let seek_snapshot = core.clock_snapshot(t0 + period * k);
        let out = advance(&mut state, &seek_snapshot, Duration::ZERO);
        assert_eq!(only_messages(&out), vec![Message::Stop, Message::Spp(32), Message::Continue, Message::ClockTick]);
        // el origen real de esta tanda es el paso 32 exacto (un seek siempre cae en un paso
        // entero: lo pide el usuario): todo cae retroactivamente en el mismo instante, el del
        // propio seek dentro de ese bloque, no en el final del bloque que lo reveló.
        let at = out[0].0;
        assert!(out.iter().all(|&(d, _)| d == at));
        assert!(at <= seek_snapshot.end_at);
    }

    /// Las dos pruebas de abajo corren `run_sender` de verdad, en su propio hilo, con sus
    /// `sleep`/instantes reales — nada de llamar a `advance` a mano — para que un cambio que
    /// rompiera algo entre `SenderState::running` (decidido) y lo que de verdad sale por `send`
    /// (`on_wire`) no pueda esconderse detrás de una prueba que solo ejercita `advance`.
    #[test]
    fn shutdown_sends_stop_for_a_message_still_queued_when_the_stop_flag_flips() {
        let telemetry = AudioTelemetry::new("prueba".into());
        let stop = AtomicBool::new(false);
        let flush = AtomicBool::new(false);
        let sent: parking_lot::Mutex<Vec<Vec<u8>>> = parking_lot::Mutex::new(Vec::new());
        // 200ms de retardo: así el Stop que decide `advance` al ver `running: false` se queda un
        // rato en la cola, sin mandar todavía, cuando se baja la bandera de parada del hilo.
        let delay = Duration::from_millis(200);
        std::thread::scope(|scope| {
            let handle = scope.spawn(|| {
                run_sender(&telemetry, &stop, &flush, delay, false, |bytes: &[u8]| {
                    sent.lock().push(bytes.to_vec());
                });
            });
            *telemetry.clock.lock() =
                ClockSnapshot { running: true, epoch: 1, origin: 0.0, position: 0.0, steps: 0.0, steps_per_sec: 100.0, end_at: Instant::now() };
            let deadline = Instant::now() + Duration::from_millis(600);
            while sent.lock().is_empty() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(sent.lock().first().cloned(), Some(vec![0xfa]), "debe haber salido ya el Start real, con su retardo");
            *telemetry.clock.lock() =
                ClockSnapshot { running: false, epoch: 1, origin: 0.0, position: 1.0, steps: 1.0, steps_per_sec: 100.0, end_at: Instant::now() };
            // el hilo ya ha visto el `running: false` y decidido un Stop, pero con 200ms de
            // retardo todavía no le toca salir — justo lo que antes hacía que se perdiera.
            std::thread::sleep(Duration::from_millis(20));
            stop.store(true, Ordering::Relaxed);
            handle.join().unwrap();
        });
        let last = sent.lock().last().cloned();
        assert_eq!(last, Some(vec![0xfc]), "el Stop final del cierre debe salir aunque el que decidió `advance` siguiera en cola sin mandar");
    }

    #[test]
    fn mid_song_start_sends_the_spp_as_one_atomic_three_byte_message_then_continue() {
        let telemetry = AudioTelemetry::new("prueba".into());
        let stop = AtomicBool::new(false);
        let flush = AtomicBool::new(false);
        let sent: parking_lot::Mutex<Vec<Vec<u8>>> = parking_lot::Mutex::new(Vec::new());
        std::thread::scope(|scope| {
            let handle = scope.spawn(|| {
                run_sender(&telemetry, &stop, &flush, Duration::ZERO, false, |bytes: &[u8]| {
                    sent.lock().push(bytes.to_vec());
                });
            });
            *telemetry.clock.lock() =
                ClockSnapshot { running: true, epoch: 1, origin: 40.0, position: 40.0, steps: 0.0, steps_per_sec: 100.0, end_at: Instant::now() };
            let deadline = Instant::now() + Duration::from_millis(500);
            while sent.lock().len() < 2 && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            stop.store(true, Ordering::Relaxed);
            handle.join().unwrap();
        });
        let sent = sent.lock();
        assert!(sent.len() >= 2, "deben haber salido al menos el SPP y el Continue");
        assert_eq!(sent[0], vec![0xf2, 40, 0], "el SPP debe salir como un único envío de 3 bytes, no tres mensajes de 1");
        assert_eq!(sent[1], vec![0xfb]);
    }
}
