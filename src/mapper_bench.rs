// vim: shiftwidth=2

// Benchmark and behavior fingerprint for the per-keystroke remapping logic
// (`key_transforms::Mapper`). Both are ignored tests, so they only run when
// asked for:
//
//   cargo +1.89.0 test --release mapper_bench -- --ignored --nocapture
//
// `fingerprint_mapper_output` replays long pseudo-random event sequences
// against every built-in layout and prints a hash of everything the mapper
// produced. Run it before and after changing `key_transforms.rs`: if the
// hashes match, the change did not alter behavior on these sequences. Set
// MAPPER_FINGERPRINT_DIR to also write the full outputs there for diffing.
//
// `bench_mapper_step` reports the time per input event.

#[cfg(test)]
mod tests {
  use crate::default_fancy_layouts::DEFAULT_LAYOUTS;
  use crate::fancy_layout_interpreting::convert;
  use crate::key_transforms::Mapper;
  use crate::keys::{Event, KeyCode, Layout, Pressed, Released};
  use crate::layout_parsing_formatting::parse_layout_from_json;
  use std::fmt::Write as _;
  use std::time::Instant;

  // Small deterministic PRNG (xorshift64*) so runs are reproducible without
  // adding a dependency.
  struct Rng(u64);

  impl Rng {
    fn next(&mut self) -> u64 {
      let mut x = self.0;
      x ^= x >> 12;
      x ^= x << 25;
      x ^= x >> 27;
      self.0 = x;
      x.wrapping_mul(0x2545F4914F6CDD1D)
    }

    fn below(&mut self, n: usize) -> usize {
      (self.next() % (n as u64)) as usize
    }
  }

  fn load_layouts() -> Vec<(String, Layout)> {
    let mut names: Vec<&String> = DEFAULT_LAYOUTS.keys().collect();
    names.sort();
    names.into_iter().map(|name| {
      let json = serde_json::from_str(DEFAULT_LAYOUTS[name]).unwrap();
      let fancy = parse_layout_from_json(&json).unwrap();
      (name.clone(), convert(&fancy).unwrap())
    }).collect()
  }

  // Every key the layout mentions, plus the usual modifiers.
  fn key_pool(layout: &Layout) -> Vec<KeyCode> {
    use KeyCode::*;
    let mut keys: Vec<KeyCode> = vec![LEFTSHIFT, RIGHTSHIFT, LEFTCTRL, LEFTALT, LEFTMETA, A, E, SPACE];
    for m in &layout.mappings {
      for k in m.from.iter().chain(m.to_before.iter().flatten()).chain(m.to.iter()).chain(m.absorbing.iter()) {
        if !keys.contains(k) {
          keys.push(*k);
        }
      }
    }
    keys.sort();
    keys
  }

  enum Input {
    Ev(Event),
    ReleaseAll
  }

  // Chord-heavy random sequence: up to 5 keys held at once, the occasional
  // repeated press of a held key and release of an unheld key, and the
  // occasional release_all (what tablet mode does).
  fn random_inputs(pool: &[KeyCode], seed: u64, n: usize) -> Vec<Input> {
    let mut rng = Rng(seed);
    let mut held: Vec<KeyCode> = Vec::new();
    let mut res = Vec::with_capacity(n);
    for _ in 0 .. n {
      let r = rng.below(1000);
      if r < 2 {
        held.clear();
        res.push(Input::ReleaseAll);
      }
      else if r < 12 {
        res.push(Input::Ev(Pressed(pool[rng.below(pool.len())])));
      }
      else if r < 20 {
        res.push(Input::Ev(Released(pool[rng.below(pool.len())])));
      }
      else if !held.is_empty() && (held.len() >= 5 || r < 520) {
        let k = held.remove(rng.below(held.len()));
        res.push(Input::Ev(Released(k)));
      }
      else {
        let k = pool[rng.below(pool.len())];
        if !held.contains(&k) {
          held.push(k);
        }
        res.push(Input::Ev(Pressed(k)));
      }
    }
    res
  }

  // Ordinary typing: mostly single letters, with shift some of the time and
  // a layer key (the first non-letter `from` key of the layout) now and then.
  fn typing_inputs(pool: &[KeyCode], seed: u64, n: usize) -> Vec<Input> {
    use KeyCode::*;
    let letters = [A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y, Z, SPACE, DOT, COMMA];
    let mut rng = Rng(seed);
    let mut res = Vec::with_capacity(n);
    while res.len() < n {
      let modifier = match rng.below(20) {
        0 | 1 => Some(LEFTSHIFT),
        2 => Some(pool[rng.below(pool.len())]),
        _ => None
      };
      let k = letters[rng.below(letters.len())];
      if let Some(m) = modifier {
        if m != k {
          res.push(Input::Ev(Pressed(m)));
          res.push(Input::Ev(Pressed(k)));
          res.push(Input::Ev(Released(k)));
          res.push(Input::Ev(Released(m)));
          continue;
        }
      }
      res.push(Input::Ev(Pressed(k)));
      res.push(Input::Ev(Released(k)));
    }
    res
  }

  fn fnv1a(hash: &mut u64, bytes: &[u8]) {
    for b in bytes {
      *hash ^= *b as u64;
      *hash = hash.wrapping_mul(0x100000001b3);
    }
  }

  #[test]
  #[ignore]
  fn fingerprint_mapper_output() {
    let out_dir = std::env::var("MAPPER_FINGERPRINT_DIR").ok();
    let mut total: u64 = 0xcbf29ce484222325;

    for (name, layout) in load_layouts() {
      let pool = key_pool(&layout);
      let mut text = String::new();
      for seed in 1 ..= 20u64 {
        let mut mapper = Mapper::for_layout(&layout);
        for input in random_inputs(&pool, seed * 7919, 20_000).iter().chain(typing_inputs(&pool, seed, 5_000).iter()) {
          match input {
            Input::Ev(ev) => {
              let out = mapper.step(ev.clone());
              writeln!(text, "{:?} -> {:?} {:?}", ev, out.events, out.repeat).unwrap();
            },
            Input::ReleaseAll => {
              writeln!(text, "release_all -> {:?}", mapper.release_all()).unwrap();
            }
          }
        }
      }
      let mut hash: u64 = 0xcbf29ce484222325;
      fnv1a(&mut hash, text.as_bytes());
      fnv1a(&mut total, text.as_bytes());
      println!("{:32} {:016x} ({} lines)", name, hash, text.lines().count());
      if let Some(dir) = &out_dir {
        std::fs::write(format!("{}/{}.txt", dir, name), &text).unwrap();
      }
    }
    println!("{:32} {:016x}", "all", total);
  }

  #[test]
  #[ignore]
  fn bench_mapper_step() {
    for (name, layout) in load_layouts() {
      let pool = key_pool(&layout);
      for (kind, inputs) in [("typing", typing_inputs(&pool, 1, 200_000)), ("chords", random_inputs(&pool, 1, 200_000))] {
        let mut best = f64::MAX;
        for _ in 0 .. 5 {
          let mut mapper = Mapper::for_layout(&layout);
          let mut sink: usize = 0;
          let start = Instant::now();
          for input in &inputs {
            match input {
              Input::Ev(ev) => sink += mapper.step(ev.clone()).events.len(),
              Input::ReleaseAll => sink += mapper.release_all().len()
            }
          }
          let ns = start.elapsed().as_nanos() as f64 / inputs.len() as f64;
          std::hint::black_box(sink);
          best = best.min(ns);
        }
        println!("{:32} {:7} {:4} mappings  {:7.1} ns/event", name, kind, layout.mappings.len(), best);
      }
    }
  }
}
