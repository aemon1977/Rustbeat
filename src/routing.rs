//! Orden de procesamiento de los insertos. Rechaza realimentación incluso en archivos alterados.
use crate::model::{MIXER_TRACKS, MixerTrack};

pub struct Plan {
    pub order: Vec<usize>,
    /// `order` agrupado en tandas: todas las pistas de una tanda son independientes entre sí (ninguna
    /// recibe un envío de otra de la misma tanda), así que se pueden procesar en paralelo; una tanda
    /// solo puede empezar cuando ha terminado la anterior, porque sus pistas pueden depender de ella.
    pub levels: Vec<Vec<usize>>,
    /// Por pista destino, de quién recibe un envío, en el mismo orden relativo que `order` (así la
    /// suma de los envíos entrantes da el mismo resultado en coma flotante que recorrer `order` cada
    /// vez). Deja a cada pista sumar sus envíos entrantes de una vez, antes de entrar en su propio
    /// bucle de muestra a muestra, en vez de recorrer `order` entero en cada una de sus 64 muestras.
    pub incoming: Vec<Vec<usize>>,
    edges: [[bool; MIXER_TRACKS]; MIXER_TRACKS],
}

fn reaches(edges: &[[bool; MIXER_TRACKS]; MIXER_TRACKS], start: usize, target: usize) -> bool {
    let mut pending = vec![start];
    let mut seen = [false; MIXER_TRACKS];
    while let Some(node) = pending.pop() {
        if node == target {
            return true;
        }
        if seen[node] {
            continue;
        }
        seen[node] = true;
        for (next, &edge) in edges[node].iter().enumerate() {
            if edge && !seen[next] {
                pending.push(next);
            }
        }
    }
    false
}

impl Plan {
    pub fn build(tracks: &[MixerTrack]) -> Self {
        let count = tracks.len().min(MIXER_TRACKS);
        let mut edges = [[false; MIXER_TRACKS]; MIXER_TRACKS];
        for from in 1..count {
            for &(to, level) in &tracks[from].sends {
                if to > 0
                    && to < count
                    && from != to
                    && level.is_finite()
                    && !reaches(&edges, to, from)
                {
                    edges[from][to] = true;
                }
            }
        }
        let mut indegree = [0usize; MIXER_TRACKS];
        for row in &edges {
            for (to, &edge) in row.iter().enumerate() {
                if edge {
                    indegree[to] += 1;
                }
            }
        }
        let mut order = Vec::with_capacity(count.saturating_sub(1));
        let mut done = [false; MIXER_TRACKS];
        while let Some(node) = (1..count).find(|&n| !done[n] && indegree[n] == 0) {
            done[node] = true;
            order.push(node);
            for (to, &edge) in edges[node].iter().enumerate() {
                if edge {
                    indegree[to] -= 1;
                }
            }
        }
        // Niveles para repartir entre hilos: la profundidad de cada pista es 1 + la mayor
        // profundidad de quien le envía (0 si no recibe de nadie). `order` ya está en orden
        // topológico, así que recorrerlo una vez basta para que cada `depth[from]` esté resuelto
        // antes de necesitarlo.
        let mut depth = [0usize; MIXER_TRACKS];
        for &node in &order {
            depth[node] = (0..MIXER_TRACKS)
                .filter(|&from| edges[from][node])
                .map(|from| depth[from] + 1)
                .max()
                .unwrap_or(0);
        }
        let mut levels = vec![Vec::new(); order.iter().map(|&n| depth[n]).max().map_or(0, |m| m + 1)];
        for &node in &order {
            levels[depth[node]].push(node);
        }
        let mut incoming = vec![Vec::new(); MIXER_TRACKS];
        for &from in &order {
            for to in 1..count {
                if edges[from][to] {
                    incoming[to].push(from);
                }
            }
        }
        Self { order, levels, incoming, edges }
    }

    pub fn allows(&self, from: usize, to: usize) -> bool {
        from < MIXER_TRACKS && to < MIXER_TRACKS && self.edges[from][to]
    }
}

pub fn can_send(tracks: &[MixerTrack], from: usize, to: usize) -> bool {
    if from == 0
        || to == 0
        || from == to
        || from >= tracks.len()
        || to >= tracks.len()
        || from >= MIXER_TRACKS
        || to >= MIXER_TRACKS
    {
        return false;
    }
    !reaches(&Plan::build(tracks).edges, to, from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ProjectState;

    #[test]
    fn backward_bus_is_processed_after_its_sources_and_cycles_are_rejected() {
        let mut p = ProjectState::new_empty();
        p.mixer_tracks[7].sends = vec![(2, 1.0)];
        p.mixer_tracks[2].sends = vec![(1, 0.8)];
        let plan = Plan::build(&p.mixer_tracks);
        let pos = |n| plan.order.iter().position(|v| *v == n).unwrap();
        assert!(pos(7) < pos(2) && pos(2) < pos(1));
        assert!(!can_send(&p.mixer_tracks, 1, 7));
        assert!(!can_send(&p.mixer_tracks, 2, 2));
        p.mixer_tracks[1].sends = vec![(7, 1.0)];
        let repaired = Plan::build(&p.mixer_tracks);
        assert_eq!(repaired.order.len(), MIXER_TRACKS - 1);
        assert!(!(repaired.allows(1, 7) && repaired.allows(7, 2) && repaired.allows(2, 1)));
    }

    /// Las tandas (`levels`) no cambian `order`: solo lo agrupan por profundidad, para saber qué
    /// pistas no dependen entre sí y se pueden procesar en paralelo.
    #[test]
    fn levels_group_order_by_depth_without_changing_it() {
        let mut p = ProjectState::new_empty();
        p.mixer_tracks[5].sends = vec![(2, 1.0)];
        let plan = Plan::build(&p.mixer_tracks);
        let mut seen: Vec<usize> = Vec::new();
        for level in &plan.levels {
            seen.extend(level);
        }
        assert_eq!(seen.len(), plan.order.len(), "cada pista del orden debe estar en una tanda");
        let mut sorted_levels = seen.clone();
        let mut sorted_order = plan.order.clone();
        sorted_levels.sort_unstable();
        sorted_order.sort_unstable();
        assert_eq!(sorted_levels, sorted_order, "las tandas deben contener exactamente las mismas pistas que el orden");
        let level_of = |n: usize| plan.levels.iter().position(|l| l.contains(&n)).unwrap();
        assert!(level_of(5) < level_of(2), "2 recibe de 5: debe ir en una tanda posterior");
        assert_eq!(level_of(1), level_of(3), "sin relación entre ellas: misma tanda");
    }
}

#[derive(Default)]
pub struct StereoDelay {
    data: Vec<[f32; 2]>,
    position: usize,
    nonzero: usize,
}

impl StereoDelay {
    pub fn set_length(&mut self, frames: usize) {
        if self.data.len() != frames {
            self.data = vec![[0.0; 2]; frames];
            self.position = 0;
            self.nonzero = 0;
        }
    }
    pub fn has_pending(&self) -> bool {
        self.nonzero > 0
    }
    /// Vacía la línea en el sitio (sin tocar su longitud ni reservar memoria nueva): válido en
    /// el hilo de audio, a diferencia de volver a `Default::default()` (que al perder la longitud
    /// fuerza una reserva nueva en la siguiente llamada a `set_length`).
    pub fn reset(&mut self) {
        self.data.fill([0.0; 2]);
        self.position = 0;
        self.nonzero = 0;
    }
    pub fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        if self.data.is_empty() {
            return input;
        }
        let output = self.data[self.position];
        if output[0] != 0.0 || output[1] != 0.0 {
            self.nonzero -= 1;
        }
        if input[0] != 0.0 || input[1] != 0.0 {
            self.nonzero += 1;
        }
        self.data[self.position] = input;
        self.position = (self.position + 1) % self.data.len();
        output
    }
}

/// Alineación de las entradas locales, envíos y salidas al Master. Las líneas se reutilizan.
pub struct Compensation {
    pub native: Vec<StereoDelay>,
    pub direct: Vec<StereoDelay>,
    pub master: Vec<StereoDelay>,
    /// Líneas de retardo de los envíos, indexadas por pista de origen (no por `(from, to)` en un
    /// `HashMap`): así cada pista solo toca su propia entrada, lo que permite repartir pistas entre
    /// hilos sin que dos puedan pisarse la una a la otra. El tercer campo es la salida ya retardada
    /// del envío en el trozo actual (la escribe la pista de origen; la de destino solo la lee: así
    /// "tira" de sus envíos en vez de que el origen "empuje" a un array compartido entre pistas).
    pub edges: Vec<Vec<(usize, StereoDelay, [[f32; 2]; 64])>>,
    pub source: [usize; MIXER_TRACKS],
    pub input: [usize; MIXER_TRACKS],
    pub output: [usize; MIXER_TRACKS],
    signature: Vec<usize>,
    pub limited: bool,
}

impl Default for Compensation {
    fn default() -> Self {
        Self {
            native: (0..MIXER_TRACKS).map(|_| StereoDelay::default()).collect(),
            direct: (0..MIXER_TRACKS).map(|_| StereoDelay::default()).collect(),
            master: (0..MIXER_TRACKS).map(|_| StereoDelay::default()).collect(),
            edges: (0..MIXER_TRACKS).map(|_| Vec::new()).collect(),
            source: [0; MIXER_TRACKS],
            input: [0; MIXER_TRACKS],
            output: [0; MIXER_TRACKS],
            signature: Vec::new(),
            limited: false,
        }
    }
}

impl Compensation {
    pub fn invalidate(&mut self) {
        self.signature.clear();
    }

    pub fn configure(
        &mut self,
        tracks: &[MixerTrack],
        plan: &Plan,
        fx: [usize; MIXER_TRACKS],
        source: [usize; MIXER_TRACKS],
    ) {
        if self.signature.len() == MIXER_TRACKS * 2
            && self.signature[..MIXER_TRACKS] == fx
            && self.signature[MIXER_TRACKS..] == source
        {
            return;
        }
        self.signature.clear();
        self.signature.extend(fx);
        self.signature.extend(source);
        self.source = source;
        self.input = source;
        self.output = [0; MIXER_TRACKS];
        for &to in &plan.order {
            for from in 1..tracks.len().min(MIXER_TRACKS) {
                if plan.allows(from, to) {
                    self.input[to] = self.input[to].max(self.output[from]);
                }
            }
            self.output[to] = self.input[to].saturating_add(fx[to]);
        }
        for (i, track) in tracks.iter().enumerate().skip(1).take(MIXER_TRACKS - 1) {
            if track.route_to_master {
                self.input[0] = self.input[0].max(self.output[i]);
            }
        }
        self.output[0] = self.input[0].saturating_add(fx[0]);
        // Un plugin defectuoso no debe poder reservar memoria ilimitada por anunciar un retardo enorme.
        let total = (0..MIXER_TRACKS)
            .map(|i| {
                self.source[i]
                    .saturating_add(self.input[i].saturating_sub(self.source[i]))
                    .saturating_add(self.input[0].saturating_sub(self.output[i]))
            })
            .fold(0usize, usize::saturating_add);
        let mut edge_total = 0usize;
        for from in 1..MIXER_TRACKS {
            for to in 1..MIXER_TRACKS {
                if plan.allows(from, to) {
                    edge_total =
                        edge_total.saturating_add(self.input[to].saturating_sub(self.output[from]));
                }
            }
        }
        self.limited = total.saturating_add(edge_total) > 8_000_000
            || self.output.iter().any(|&v| v > 1_000_000);
        if self.limited {
            self.source.fill(0);
            self.input.fill(0);
            self.output.fill(0);
        }
        for i in 0..MIXER_TRACKS {
            self.native[i].set_length(self.source[i]);
            self.direct[i].set_length(self.input[i].saturating_sub(self.source[i]));
            self.master[i].set_length(if i > 0 {
                self.input[0].saturating_sub(self.output[i])
            } else {
                0
            });
        }
        for from in 0..MIXER_TRACKS {
            self.edges[from].retain(|(to, _, _)| plan.allows(from, *to));
        }
        for from in 1..MIXER_TRACKS {
            for to in 1..MIXER_TRACKS {
                if plan.allows(from, to) {
                    let len = self.input[to].saturating_sub(self.output[from]);
                    match self.edges[from].iter_mut().find(|(t, _, _)| *t == to) {
                        Some((_, delay, _)) => delay.set_length(len),
                        None => {
                            let mut delay = StereoDelay::default();
                            delay.set_length(len);
                            self.edges[from].push((to, delay, [[0.0; 2]; 64]));
                        }
                    }
                }
            }
        }
    }

    /// Línea de retardo del envío `from -> to` y su buffer de salida del trozo actual (que la
    /// pista de origen rellena al procesarse), si el envío existe (lo decide `Plan::allows`).
    pub fn edge_mut(&mut self, from: usize, to: usize) -> Option<(&mut StereoDelay, &mut [[f32; 2]; 64])> {
        self.edges.get_mut(from)?.iter_mut().find(|(t, _, _)| *t == to).map(|(_, d, buf)| (d, buf))
    }

    pub fn edge(&self, from: usize, to: usize) -> Option<&StereoDelay> {
        self.edges.get(from)?.iter().find(|(t, _, _)| *t == to).map(|(_, d, _)| d)
    }

    /// Solo el buffer de salida del envío `from -> to` del trozo actual (para que la pista de
    /// destino lo lea al "tirar" de sus envíos entrantes).
    pub fn edge_buf(&self, from: usize, to: usize) -> Option<&[[f32; 2]; 64]> {
        self.edges.get(from)?.iter().find(|(t, _, _)| *t == to).map(|(_, _, buf)| buf)
    }
}

#[cfg(test)]
mod compensation_tests {
    use super::*;
    use crate::model::ProjectState;

    #[test]
    fn parallel_sources_and_backward_sends_arrive_together() {
        let mut p = ProjectState::new_empty();
        p.mixer_tracks[5].sends = vec![(2, 1.0)];
        let plan = Plan::build(&p.mixer_tracks);
        let mut fx = [0; MIXER_TRACKS];
        fx[5] = 64;
        let mut c = Compensation::default();
        c.configure(&p.mixer_tracks, &plan, fx, [0; MIXER_TRACKS]);
        assert_eq!(c.input[2], 64);
        assert_eq!(c.output[0], 64);
        let mut mock_fx = StereoDelay::default();
        mock_fx.set_length(64);
        let mut result = Vec::new();
        for n in 0..192 {
            let impulse = if n == 0 { 1.0 } else { 0.0 };
            let processed = mock_fx.process([impulse; 2]);
            let send = c.edge_mut(5, 2).unwrap().0.process(processed);
            let local_bus = c.direct[2].process([impulse; 2]);
            let bus = c.master[2].process([local_bus[0] + send[0]; 2]);
            let source = c.master[5].process(processed);
            let parallel = c.master[3].process([impulse; 2]);
            result.push(bus[0] + source[0] + parallel[0]);
        }
        assert_eq!(result[64], 4.0);
        assert!(result.iter().enumerate().all(|(i, &v)| i == 64 || v == 0.0));
    }

    #[test]
    fn delay_tails_survive_silence_and_excessive_latency_is_bounded() {
        let mut delay = StereoDelay::default();
        delay.set_length(5);
        assert_eq!(delay.process([1.0, -1.0]), [0.0; 2]);
        for _ in 0..4 {
            assert_eq!(delay.process([0.0; 2]), [0.0; 2]);
        }
        assert_eq!(delay.process([0.0; 2]), [1.0, -1.0]);
        let p = ProjectState::new_empty();
        let mut c = Compensation::default();
        let mut fx = [0; MIXER_TRACKS];
        fx[1] = usize::MAX;
        c.configure(
            &p.mixer_tracks,
            &Plan::build(&p.mixer_tracks),
            fx,
            [0; MIXER_TRACKS],
        );
        assert!(c.limited);
        assert_eq!(c.output[0], 0);
    }
}
