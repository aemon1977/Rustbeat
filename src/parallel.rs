//! Pool de hilos persistente para repartir trabajo independiente (hoy: solo pedir el bloque a
//! varios plugins aislados a la vez) sin crear ni destruir ningún hilo dentro del callback de
//! audio, que es lo que de verdad sale caro a esa frecuencia. Los hilos se crean una sola vez al
//! abrir el motor y se aparcan (`park`) en cuanto no hay trabajo pendiente.
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

/// `generación (32 bits) | len (16 bits) | next (16 bits)` en una sola palabra: generación y
/// `len`/`next` se leen y se actualizan siempre juntos, así que un hilo que se haya quedado
/// dormido en una tanda vieja no puede reclamar un índice de la tanda nueva (que resetea `next` a
/// 0 y puede coincidir con el `len` de antes) sin que el CAS de abajo lo detecte y falle. 16 bits
/// bastan de sobra para cuántos plugins aislados hay a la vez; 32 para la generación tardarían
/// años en dar la vuelta a la frecuencia con la que se llama esto.
const GEN_SHIFT: u32 = 32;
const LEN_SHIFT: u32 = 16;
const FIELD_MASK: u64 = 0xFFFF;

fn pack(generation: u64, len: usize, next: usize) -> u64 {
    debug_assert!(len as u64 <= FIELD_MASK && next as u64 <= FIELD_MASK);
    (generation << GEN_SHIFT) | ((len as u64) << LEN_SHIFT) | (next as u64)
}

fn unpack(word: u64) -> (u64, usize, usize) {
    (word >> GEN_SHIFT, ((word >> LEN_SHIFT) & FIELD_MASK) as usize, (word & FIELD_MASK) as usize)
}

struct Shared {
    /// Ver `pack`/`unpack`. Se publica con `Release` después de `job`/`done`, y solo se avanza con
    /// un `compare_exchange` que falla solo si ha cambiado desde que se leyó.
    state: AtomicU64,
    /// Contador plano: solo lo toca el hilo que llama a `for_each` (productor único), así que no
    /// necesita ser parte del CAS de arriba.
    next_generation: AtomicU64,
    done: AtomicUsize,
    stop: AtomicBool,
    panicked: AtomicBool,
    /// Puntero type-erased (las dos palabras de un `&(dyn Fn(usize) + Sync)`) a la tarea de la
    /// tanda actual. Un hilo solo lo lee tras reclamar un índice con el CAS de `state`: mientras
    /// `for_each` no ha visto `done == len` nadie ha empezado la tanda siguiente, así que ese
    /// puntero sigue siendo válido.
    job: [AtomicUsize; 2],
}

/// Pool de hilos de trabajo. Vive tanto como el motor de audio: construirlo abre los hilos,
/// soltarlo los para y los espera a que terminen.
pub struct WorkerPool {
    shared: Arc<Shared>,
    handles: Vec<JoinHandle<()>>,
}

impl WorkerPool {
    /// `init` se llama una vez en cada hilo del pool, al arrancar (antes de aceptar ningún
    /// trabajo): sirve para darles la misma prioridad de sistema operativo que el hilo de audio.
    pub fn new(workers: usize, init: impl Fn() + Clone + Send + 'static) -> Self {
        let shared = Arc::new(Shared {
            state: AtomicU64::new(0),
            next_generation: AtomicU64::new(0),
            done: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
            panicked: AtomicBool::new(false),
            job: [AtomicUsize::new(0), AtomicUsize::new(0)],
        });
        let handles = (0..workers)
            .map(|_| {
                let shared = Arc::clone(&shared);
                let init = init.clone();
                std::thread::Builder::new()
                    .name("rustbeat-worker".into())
                    .spawn(move || {
                        init();
                        worker_loop(&shared);
                    })
                    .expect("no se pudo crear un hilo del pool de audio")
            })
            .collect();
        Self { shared, handles }
    }

    /// Ejecuta `f(i)` para cada `i` en `0..len`, repartido entre los hilos del pool y el hilo que
    /// llama (que también coge trabajo si el pool no da abasto, en vez de quedarse solo esperando).
    /// No vuelve hasta que todos han terminado. Con `len` 0 o 1 se ejecuta aquí mismo, sin tocar
    /// el pool. Devuelve `false` si algún `f(i)` entró en pánico (atrapado: un plugin que se cae
    /// no debe colgar ni tumbar el hilo de audio).
    pub fn for_each(&self, len: usize, f: impl Fn(usize) + Sync) -> bool {
        if len <= 1 {
            let mut ok = true;
            for i in 0..len {
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(i))).is_err() {
                    ok = false;
                }
            }
            return ok;
        }
        let trait_obj: &(dyn Fn(usize) + Sync) = &f;
        // SAFETY: un `&dyn Fn(usize) + Sync` es un puntero ancho (dato + vtable, dos palabras);
        // transmutirlo a `[usize; 2]` solo reinterpreta esos mismos bits, sin tocar su validez.
        // Sigue siendo válido mientras `f` (parámetro de esta llamada) siga viva, que es hasta
        // que `for_each` vuelve, momento que no llega hasta que `done == len` más abajo.
        let parts: [usize; 2] = unsafe { std::mem::transmute(trait_obj) };
        self.shared.job[0].store(parts[0], Ordering::Relaxed);
        self.shared.job[1].store(parts[1], Ordering::Relaxed);
        self.shared.done.store(0, Ordering::Relaxed);
        self.shared.panicked.store(false, Ordering::Relaxed);
        let generation = self.shared.next_generation.fetch_add(1, Ordering::Relaxed) + 1;
        self.shared.state.store(pack(generation, len, 0), Ordering::Release);
        for h in &self.handles {
            h.thread().unpark();
        }

        run_claimed(&self.shared);

        // Puede que algún hilo del pool haya cogido trabajo que todavía no ha terminado: esperar
        // a que "done" llegue a "len" antes de que `f`/`trait_obj` dejen de ser válidos al volver.
        let mut spins = 0u32;
        while self.shared.done.load(Ordering::Acquire) < len {
            spins += 1;
            if spins < 1000 {
                std::hint::spin_loop();
            } else {
                std::thread::yield_now();
            }
        }
        !self.shared.panicked.load(Ordering::Relaxed)
    }
}

/// Reclama y ejecuta índices de la tanda actual hasta que se agota. El CAS compara la palabra
/// entera (generación incluida), así que si otro hilo ya reclamó ese índice, o la tanda cambió
/// mientras tanto, simplemente falla y se reintenta con el estado fresco: nunca se ejecuta un
/// índice de una tanda que ya no es la vigente.
fn run_claimed(shared: &Shared) {
    loop {
        let old = shared.state.load(Ordering::Acquire);
        let (generation, len, next) = unpack(old);
        if next >= len {
            return;
        }
        let new = pack(generation, len, next + 1);
        if shared.state.compare_exchange_weak(old, new, Ordering::AcqRel, Ordering::Acquire).is_err() {
            continue;
        }
        let data = shared.job[0].load(Ordering::Relaxed);
        let vtable = shared.job[1].load(Ordering::Relaxed);
        // SAFETY: reconstruye el mismo puntero ancho publicado en `for_each`. El CAS de arriba
        // acaba de tener éxito reclamando `next` de esta generación, así que `for_each` todavía no
        // ha visto `done == len` y por tanto no ha vuelto ni soltado `f`.
        let f: &(dyn Fn(usize) + Sync) = unsafe { std::mem::transmute([data, vtable]) };
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(next))).is_err() {
            shared.panicked.store(true, Ordering::Relaxed);
        }
        shared.done.fetch_add(1, Ordering::Release);
    }
}

fn worker_loop(shared: &Arc<Shared>) {
    let mut last_seen = 0u64;
    loop {
        if shared.stop.load(Ordering::Relaxed) {
            return;
        }
        let (generation, _, _) = unpack(shared.state.load(Ordering::Acquire));
        if generation == last_seen {
            std::thread::park();
            continue;
        }
        last_seen = generation;
        run_claimed(shared);
    }
}

impl Drop for WorkerPool {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        for h in &self.handles {
            h.thread().unpark();
        }
        for h in self.handles.drain(..) {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    #[test]
    fn runs_every_index_exactly_once() {
        let pool = WorkerPool::new(3, || {});
        let counters: Vec<AtomicU32> = (0..200).map(|_| AtomicU32::new(0)).collect();
        for _ in 0..20 {
            let ok = pool.for_each(counters.len(), |i| {
                counters[i].fetch_add(1, Ordering::Relaxed);
            });
            assert!(ok);
        }
        for c in &counters {
            assert_eq!(c.load(Ordering::Relaxed), 20);
        }
    }

    #[test]
    fn zero_or_one_items_never_touch_the_pool() {
        let pool = WorkerPool::new(2, || {});
        let calls = AtomicU32::new(0);
        pool.for_each(0, |_| {
            calls.fetch_add(1, Ordering::Relaxed);
        });
        pool.for_each(1, |_| {
            calls.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn a_panicking_job_is_caught_and_reported_without_blocking_the_rest() {
        let pool = WorkerPool::new(2, || {});
        let done = AtomicU32::new(0);
        let ok = pool.for_each(8, |i| {
            if i == 3 {
                panic!("boom");
            }
            done.fetch_add(1, Ordering::Relaxed);
        });
        assert!(!ok);
        assert_eq!(done.load(Ordering::Relaxed), 7);
    }

    /// El escenario que de verdad hace falta cubrir: muchas tandas seguidas, de tamaño variable
    /// (incluido 2, el mínimo que toca el CAS), para dar ocasión a que un hilo se quede "atrasado"
    /// entre tandas si la corrección de la carrera no fuera real.
    #[test]
    fn many_consecutive_batches_of_varying_size_stay_correct() {
        let pool = WorkerPool::new(4, || {});
        for round in 0..100_000usize {
            let len = 2 + (round % 5);
            let counters: Vec<AtomicU32> = (0..len).map(|_| AtomicU32::new(0)).collect();
            let ok = pool.for_each(len, |i| {
                counters[i].fetch_add(1, Ordering::Relaxed);
            });
            assert!(ok);
            for c in &counters {
                assert_eq!(c.load(Ordering::Relaxed), 1);
            }
        }
    }
}
