//! Pool de hilos persistente para repartir trabajo independiente (hoy: solo pedir el bloque a
//! varios plugins aislados a la vez) sin crear ni destruir ningún hilo dentro del callback de
//! audio, que es lo que de verdad sale caro a esa frecuencia. Los hilos se crean una sola vez al
//! abrir el motor y se aparcan (`park`) en cuanto no hay trabajo pendiente.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

struct Shared {
    next: AtomicUsize,
    len: AtomicUsize,
    /// Cambia en cada `for_each`: un hilo aparcado lo comprueba al despertar para saber si hay
    /// una tanda nueva (y no, por ejemplo, una señal de parada perdida).
    generation: AtomicUsize,
    done: AtomicUsize,
    stop: AtomicBool,
    panicked: AtomicBool,
    /// Puntero type-erased (las dos palabras de un `&(dyn Fn(usize) + Sync)`) a la tarea de la
    /// tanda actual. Solo es válido mientras `done < len`: `for_each` no vuelve antes de que
    /// `done` llegue a `len`, momento en el que la última lectura ya ha ocurrido en todos los
    /// hilos (la publica y la consume el mismo par generation/done con Release/Acquire).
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
            next: AtomicUsize::new(0),
            len: AtomicUsize::new(0),
            generation: AtomicUsize::new(0),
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
        self.shared.next.store(0, Ordering::Relaxed);
        self.shared.done.store(0, Ordering::Relaxed);
        self.shared.panicked.store(false, Ordering::Relaxed);
        self.shared.len.store(len, Ordering::Relaxed);
        self.shared.generation.fetch_add(1, Ordering::Release);
        for h in &self.handles {
            h.thread().unpark();
        }

        run_claimed(&self.shared, len);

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

fn run_claimed(shared: &Shared, len: usize) {
    loop {
        let i = shared.next.fetch_add(1, Ordering::Relaxed);
        if i >= len {
            return;
        }
        let data = shared.job[0].load(Ordering::Relaxed);
        let vtable = shared.job[1].load(Ordering::Relaxed);
        // SAFETY: reconstruye el mismo puntero ancho publicado en `for_each`, bits por bits
        // idéntico a como se guardó. Sigue siendo válido: `for_each` no vuelve (y por tanto no
        // suelta `f`) hasta que `done` llega a `len`, y este hilo todavía no ha contado el suyo.
        let f: &(dyn Fn(usize) + Sync) = unsafe { std::mem::transmute([data, vtable]) };
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(i))).is_err() {
            shared.panicked.store(true, Ordering::Relaxed);
        }
        shared.done.fetch_add(1, Ordering::Release);
    }
}

fn worker_loop(shared: &Arc<Shared>) {
    let mut last_seen = 0usize;
    loop {
        if shared.stop.load(Ordering::Relaxed) {
            return;
        }
        let generation = shared.generation.load(Ordering::Acquire);
        if generation == last_seen {
            std::thread::park();
            continue;
        }
        last_seen = generation;
        let len = shared.len.load(Ordering::Relaxed);
        run_claimed(shared, len);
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
}
