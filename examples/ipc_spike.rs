//! Medición: ida y vuelta de un bloque de 64 frames estéreo (512 bytes) a N procesos hijos en serie, por tuberías.
//! `cargo run --release --example ipc_spike -- 10`
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::Instant;

const BLOCK_BYTES: usize = 64 * 2 * 4;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("child") {
        let (mut i, mut o) = (std::io::stdin().lock(), std::io::stdout().lock());
        let mut buf = [0u8; BLOCK_BYTES];
        while i.read_exact(&mut buf).is_ok() {
            if o.write_all(&buf).and_then(|_| o.flush()).is_err() {
                break;
            }
        }
        return;
    }
    let n: usize = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(1);
    let exe = std::env::current_exe().unwrap();
    let mut kids: Vec<_> = (0..n)
        .map(|_| Command::new(&exe).arg("child").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap())
        .collect();
    let mut io: Vec<_> = kids.iter_mut().map(|k| (k.stdin.take().unwrap(), k.stdout.take().unwrap())).collect();
    let mut buf = [1u8; BLOCK_BYTES];
    let mut times = Vec::new();
    for round in 0..6000 {
        let t = Instant::now();
        for (w, r) in io.iter_mut() {
            w.write_all(&buf).unwrap();
            r.read_exact(&mut buf).unwrap();
        }
        if round >= 1000 {
            times.push(t.elapsed().as_micros() as u64);
        }
        // simula el ritmo de una llamada de audio (~1,45 ms por bloque)
        std::thread::sleep(std::time::Duration::from_micros(1450));
    }
    times.sort();
    let p = |q: f64| times[((times.len() - 1) as f64 * q) as usize];
    println!("{n} hijos en serie: p50 {} µs, p99 {} µs, p99.9 {} µs, máx {} µs (presupuesto 1450 µs)", p(0.5), p(0.99), p(0.999), times.last().unwrap());
    for mut k in kids { drop(io.pop()); let _ = k.kill(); let _ = k.wait(); }
}
