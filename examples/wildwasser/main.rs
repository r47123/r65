//! A thousand kayaks: one moment of WILDWASSER, many copies of the running machine, each steered
//! differently. Only the paths are kept, never the machines.
//!
//!   cargo run --release --example wildwasser -- MODE ...   (run.sh does it all)
//!
//!   run    PRG LABELS PLAY.in SECTION WAIT random|player COUNT SEED MAXFRAMES THREADS OUT
//!   course PRG LABELS PLAY.in SECTION WAIT OUT.rgb      the course from real screens
//!   prove  PRG LABELS PLAY.in SECTION WAIT random|player SEED ID MAXFRAMES OUTDIR
//!
//! The moment: PLAY.in is played (c64run's --input format) until SECTION is on, then WAIT frames more.
//! OUT.txt gets one line per kayak, OUT.bin its path: per game frame x (i16), way (i16), joystick,
//! speed (u8). x is the middle of the hull in screen pixels, way its distance from map row 0.
use r65::c64::{C64, CYCLES_PER_FRAME, PALETTE, PIC_W, Roms};
use std::collections::HashMap;
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const UP: u8 = 1;
const DOWN: u8 = 2;
const LEFT: u8 = 4;
const RIGHT: u8 = 8;
const FIRE: u8 = 16;
const NAMES: [(u8, &str); 5] = [(UP, "up"), (DOWN, "down"), (LEFT, "left"), (RIGHT, "right"), (FIRE, "fire")];

// the "good player": tries every choice on a copy of the machine and keeps the best
const AHEAD: u32 = 40; // frames a choice is tried for
const HOLD: u32 = 14; // of these with the choice held; then it follows the racing line
const EVERY: u32 = 14; // frames between two choices
const DELAY: u32 = 4; // frames from choice to hand
const MISTAKES: u32 = 10; // percent of the choices that are replaced by a random one

macro_rules! addrs { ($($n:ident),*) => {
    #[derive(Clone, Copy)] struct Addr { $($n: u16),* }
    impl Addr { fn new(l: &HashMap<String, u16>) -> Addr { Addr { $($n: l[stringify!($n)]),* } } }
} }
addrs!(read_joy, level, state, toprow, yscr, pl_xl, pl_xh, pl_y, vy, caps, boats, timeleft, penalty,
       score, gatesok, pathp, inv, hitlog, bowhit, o_t);

/// xorshift64*: the same numbers on every machine, nothing to install
struct Rng(u64);
impl Rng {
    fn new(seed: u64, id: u64) -> Rng {
        let mut r = Rng((seed << 32 | id).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        for _ in 0..8 {
            r.next();
        }
        r
    }
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) as u32
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
}

/// left, straight on or right (a third each); sprint 45 %, let it drift 40 %, back-paddle 15 %
fn random_joy(r: &mut Rng) -> u8 {
    let side = [LEFT, 0, RIGHT][r.below(3) as usize];
    side | match r.below(100) {
        0..45 => UP,
        45..85 => 0,
        _ => DOWN,
    }
}

fn bcd(v: u8) -> i32 {
    ((v >> 4) * 10 + (v & 15)) as i32
}

#[derive(Clone)]
struct Game {
    m: C64,
    a: Addr,
    start: u64,
}

impl Game {
    fn new(prg: &[u8], a: Addr) -> Game {
        let mut m = C64::with_seed(Roms::find().expect("C64 ROMs"), 1);
        m.autostart_like_vice(prg).expect("autostart");
        let mut g = Game { start: m.bus.frame, m, a };
        g.to_joy();
        g
    }
    fn to_joy(&mut self) {
        let max = self.m.bus.clock + 80 * CYCLES_PER_FRAME; // a clock value, not a duration
        self.m.run_until_pc(self.a.read_joy, max).expect("read_joy not reached");
    }
    fn frame(&self) -> u64 {
        self.m.bus.frame - self.start
    }
    /// One game frame with this joystick.
    fn tick(&mut self, joy: u8) {
        self.m.bus.joy2 = !joy;
        self.m.step();
        self.to_joy();
    }
    fn b(&self, a: u16) -> u8 {
        self.m.bus.ram[a as usize]
    }
    fn w(&self, a: u16) -> i32 {
        self.b(a) as i32 | (self.b(a + 1) as i32) << 8
    }
    /// map pixel in raster line 0 of the screen: map row r lies at 8r-7 ..= 8r
    fn origin(&self) -> i32 {
        self.w(self.a.toprow) as i16 as i32 * 8 + self.b(self.a.yscr) as i32 + 48
    }
    fn way(&self) -> i32 {
        self.origin() - self.b(self.a.pl_y) as i32 - 10
    }
    /// sprite x of the kayak; its middle is at screen pixel x - 12
    fn x(&self) -> i32 {
        self.b(self.a.pl_xl) as i32 | (self.b(self.a.pl_xh) as i32) << 8
    }
    fn line(&self, rows: i32) -> i32 {
        let row = self.w(self.a.toprow) - (self.b(self.a.pl_y) as i32 - 38 - self.b(self.a.yscr) as i32) / 8 + rows;
        2 * self.b((self.w(self.a.pathp) + (row.max(0) >> 2)) as u16) as i32
    }
    fn follow(&self) -> u8 {
        let d = self.line(4) - self.x();
        (if d > 7 { RIGHT } else if d < -7 { LEFT } else { 0 }) | if self.b(self.a.vy) < 20 { UP } else { 0 }
    }
    fn points(&self) -> i32 {
        (0..3).fold(0, |s, i| s * 100 + bcd(self.b(self.a.score + i)))
    }
    fn value(&self, from: &Game) -> i32 {
        let a = &self.a;
        if self.b(a.level) != from.b(a.level) || self.b(a.state) == 1 {
            return 100_000 + self.points();
        }
        let mut v = if self.b(a.state) == 2 { -50_000 } else { 0 };
        v += self.way() - from.way();
        v += (self.points() - from.points()).min(1000) * 6 / 10;
        v -= 700 * (from.b(a.boats) as i32 - self.b(a.boats) as i32);
        if self.b(a.caps) > 0 && from.b(a.caps) == 0 {
            v -= 350;
        }
        let secs = |g: &Game| bcd(g.b(a.timeleft)) - g.b(a.penalty) as i32;
        v += 45 * (secs(self) - secs(from)).min(5);
        v - (self.x() - self.line(4)).abs()
    }
}

fn attempt(g: &Game, joy: u8) -> i32 {
    let mut t = g.clone();
    for i in 0..AHEAD {
        let j = if i < HOLD { joy } else { t.follow() };
        t.tick(j);
    }
    t.value(g)
}

enum Hand {
    /// holds a random direction for 8 to 40 frames, then another
    Random { rng: Rng, joy: u8, left: u32 },
    Player { rng: Rng, joy: u8, now: u32, queue: Vec<(u32, u8)>, wrong: u32 },
}
impl Hand {
    fn new(kind: &str, seed: u64, id: usize) -> Hand {
        let rng = Rng::new(seed, id as u64);
        match kind {
            "random" => Hand::Random { rng, joy: 0, left: 0 },
            "player" => Hand::Player { rng, joy: 0, now: 0, queue: vec![], wrong: 0 },
            _ => panic!("random or player"),
        }
    }
    fn steer(&mut self, g: &Game) -> u8 {
        match self {
            Hand::Random { rng, joy, left } => {
                if *left == 0 {
                    *joy = random_joy(rng);
                    *left = 8 + rng.below(33);
                }
                *left -= 1;
                *joy
            }
            Hand::Player { rng, joy, now, queue, wrong } => {
                if *now % EVERY == 0 {
                    // decide first, so that every kayak draws the same number of random numbers
                    let slip = rng.below(100) < MISTAKES;
                    let any = random_joy(rng);
                    let j = if slip {
                        *wrong += 1;
                        any
                    } else {
                        let f = g.follow();
                        let mut c = vec![f, f | UP, LEFT, RIGHT, DOWN];
                        c.sort();
                        c.dedup();
                        c.into_iter().max_by_key(|&j| attempt(g, j)).unwrap()
                    };
                    queue.push((*now + DELAY, j));
                }
                while queue.first().is_some_and(|q| q.0 <= *now) {
                    *joy = queue.remove(0).1;
                }
                *now += 1;
                *joy
            }
        }
    }
}

struct Run {
    id: usize,
    fate: &'static str,
    path: Vec<(i16, i16, u8, u8)>,
    timeleft: i32,
    gates: i32,
    wrong: u32,
    took: Duration,
}

/// One kayak from the moment `base` until it is through, over, out of time or `max` frames old.
/// The path has one entry more than joysticks were given: the position after the last.
fn kayak(base: &Game, kind: &str, seed: u64, id: usize, max: usize) -> (Run, Game, Vec<(u64, u8)>) {
    let t0 = Instant::now();
    let mut g = base.clone();
    let mut h = Hand::new(kind, seed, id);
    let (mut path, mut log) = (vec![], vec![]);
    let a = g.a;
    let fate = loop {
        let fate = if g.b(a.state) == 1 {
            "through"
        } else if g.b(a.state) == 2 {
            "time"
        } else if g.b(a.caps) > 0 {
            if g.b(a.hitlog) != 0 { "log" } else if g.b(a.bowhit) != 0 { "rock" } else { "bank" }
        } else if path.len() >= max {
            "going"
        } else {
            ""
        };
        let j = if fate.is_empty() { h.steer(&g) } else { 0 };
        path.push(((g.x() - 12) as i16, g.way() as i16, j, g.b(a.vy)));
        if !fate.is_empty() {
            break fate;
        }
        log.push((g.frame(), j));
        g.tick(j);
    };
    let wrong = if let Hand::Player { wrong, .. } = h { wrong } else { 0 };
    let r = Run { id, fate, path, timeleft: bcd(g.b(a.timeleft)), gates: bcd(g.b(a.gatesok)), wrong, took: t0.elapsed() };
    (r, g, log)
}

fn script(text: &str) -> Vec<(u64, u8)> {
    let mut v = vec![];
    for l in text.lines() {
        let p: Vec<&str> = l.split('#').next().unwrap().split_whitespace().collect();
        if p.len() == 3 {
            assert_eq!(p[1], "joy2");
            let bits = p[2].split('+').map(|n| NAMES.iter().find(|k| k.1 == n).map_or(0, |k| k.0)).sum();
            v.push((p[0].parse().unwrap(), bits));
        }
    }
    v
}

/// Plays the script up to the moment; returns the machine there and the joystick log so far.
fn moment(prg: &[u8], a: Addr, play: &[(u64, u8)], section: u8, wait: u32) -> (Game, Vec<(u64, u8)>) {
    let mut g = Game::new(prg, a);
    let mut log = vec![];
    let mut left = wait;
    loop {
        if g.b(a.level) == section - 1 && g.b(a.state) == 0 {
            if left == 0 {
                return (g, log);
            }
            left -= 1;
        }
        let f = g.frame();
        let j = play.iter().rev().find(|p| p.0 <= f).map_or(0, |p| p.1);
        log.push((f, j));
        g.tick(j);
        assert!(f < 20_000, "section {section} not reached");
    }
}

fn save(out: &str, runs: &[Run]) {
    let mut txt = String::from("# id fate frames timeleft gates mistakes milliseconds\n");
    let mut bin = std::io::BufWriter::new(std::fs::File::create(format!("{out}.bin")).unwrap());
    for r in runs {
        txt += &format!("{} {} {} {} {} {} {}\n", r.id, r.fate, r.path.len(), r.timeleft, r.gates, r.wrong, r.took.as_millis());
        for p in &r.path {
            bin.write_all(&p.0.to_le_bytes()).unwrap();
            bin.write_all(&p.1.to_le_bytes()).unwrap();
            bin.write_all(&[p.2, p.3]).unwrap();
        }
    }
    std::fs::write(format!("{out}.txt"), txt).unwrap();
}

/// The course as the VIC draws it: a copy that cannot be hurt goes down the racing line, and every
/// frame gives the map lines that have come into view. Driftwood is taken out (it floats somewhere
/// else in every run), all the rest is the game's own picture.
fn course(base: &Game, out: &str) {
    let mut g = base.clone();
    let a = g.a;
    let mut rows: Vec<Option<Vec<u8>>> = vec![];
    let mut last = g.origin();
    let (mut tail, mut n) = (0, 0);
    let (mut seen, mut differ) = (0u64, 0u64);
    while tail < 60 {
        g.m.bus.ram[a.inv as usize] = 100;
        g.m.bus.ram[a.timeleft as usize] = 0x99;
        for i in 0..6 {
            if g.b(a.o_t + i) == 3 {
                g.m.bus.ram[(a.o_t + i) as usize] = 0;
            }
        }
        let j = g.follow();
        let top = g.w(a.toprow);
        g.tick(j);
        if g.b(a.state) != 0 {
            tail += 1;
        }
        // The game starts to build the next screen in the frame in which it switches, on the one the
        // beam still shows: for that frame rocks and trees jump 16 lines. Such a picture is left out.
        // The first pictures of a section are still dark.
        n += 1;
        if g.w(a.toprow) != top || n < 4 {
            last = g.origin();
            continue;
        }
        // the picture on show belongs to the state one tick ago
        g.m.bus.draw();
        let pic = g.m.bus.picture();
        // the first screens give everything above the kayak and the river below it too
        for line in (56..112).rev().chain(112..226) {
            let u = last - line;
            if u < 0 || (line >= 112 && u > base.way() + 200) {
                continue;
            }
            let u = u as usize;
            if rows.len() <= u {
                rows.resize(u + 1, None);
            }
            let y = (line - 16) as usize;
            let px: Vec<u8> = pic[y * PIC_W + 32..y * PIC_W + 352].to_vec();
            match &rows[u] {
                None => rows[u] = Some(px),
                Some(old) if line < 112 => {
                    // banks and rocks must be where they were: the check that `last` is right
                    for (p, q) in old.iter().zip(&px) {
                        if [5, 9, 2, 11, 1].contains(&(p & 15)) || [5, 9, 2, 11, 1].contains(&(q & 15)) {
                            seen += 1;
                            differ += (p != q) as u64;
                        }
                    }
                }
                _ => {}
            }
        }
        last = g.origin();
    }
    println!("course: {} map lines, {} missing; land and rock pixels seen again: {seen}, of them different: {differ}",
             rows.len(), rows.iter().filter(|r| r.is_none()).count());
    let mut f = Vec::with_capacity(rows.len() * 960);
    for r in &rows {
        for x in 0..320 {
            let p = PALETTE[r.as_ref().map_or(0, |r| r[x] & 15) as usize];
            f.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8]);
        }
    }
    std::fs::write(out, f).unwrap();
}

fn main() {
    let arg: Vec<String> = std::env::args().collect();
    let prg = std::fs::read(&arg[2]).expect("PRG");
    let mut labels = HashMap::new();
    for l in std::fs::read_to_string(&arg[3]).expect("labels").lines() {
        if let Some((n, v)) = l.split_once('=')
            && let Some(h) = v.split(';').next().unwrap().trim().strip_prefix('$')
            && let Ok(v) = u16::from_str_radix(h, 16)
        {
            labels.insert(n.trim().to_string(), v);
        }
    }
    let num = |i: usize| arg[i].parse::<u64>().unwrap_or_else(|_| panic!("argument {i} is no number"));
    let play = script(&std::fs::read_to_string(&arg[4]).expect("PLAY.in"));
    let t = Instant::now();
    let (base, before) = moment(&prg, Addr::new(&labels), &play, num(5) as u8, num(6) as u32);
    println!("the moment: section {}, frame {} after the start, x {}, way {} ({:.1} s to get there)",
             arg[5], base.frame(), base.x() - 12, base.way(), t.elapsed().as_secs_f64());
    match arg[1].as_str() {
        "run" => {
            let (kind, count, seed, max, threads, out) = (&arg[7], num(8) as usize, num(9), num(10) as usize, num(11), &arg[12]);
            let t = Instant::now();
            for _ in 0..200 {
                std::hint::black_box(base.clone());
            }
            println!("one copy of the machine: {:.0} us", t.elapsed().as_micros() as f64 / 200.0);
            let t = Instant::now();
            let (next, res) = (AtomicUsize::new(0), Mutex::new(vec![]));
            std::thread::scope(|s| {
                for _ in 0..threads {
                    s.spawn(|| loop {
                        let id = next.fetch_add(1, Ordering::Relaxed);
                        if id >= count {
                            break;
                        }
                        let r = kayak(&base, kind, seed, id, max).0;
                        let mut v = res.lock().unwrap();
                        v.push(r);
                        if v.len() % 50 == 0 {
                            println!("{} done, {:.0} s", v.len(), t.elapsed().as_secs_f64());
                        }
                    });
                }
            });
            let mut runs = res.into_inner().unwrap();
            runs.sort_by_key(|r| r.id);
            save(out, &runs);
            let frames: usize = runs.iter().map(|r| r.path.len() - 1).sum();
            let cpu: f64 = runs.iter().map(|r| r.took.as_secs_f64()).sum();
            println!("{} kayaks, {frames} frames of play, {:.1} s ({:.2} ms per frame and thread, {:.0}x real time)", runs.len(),
                     t.elapsed().as_secs_f64(), cpu * 1000.0 / frames as f64, frames as f64 / 50.125 / cpu);
            let mut n: HashMap<&str, usize> = HashMap::new();
            runs.iter().for_each(|r| *n.entry(r.fate).or_default() += 1);
            println!("{n:?}");
        }
        "course" => course(&base, &arg[7]),
        "prove" => {
            let (kind, seed, id, max, dir) = (&arg[7], num(8), num(9) as usize, num(10) as usize, &arg[11]);
            let (r, mut g, log) = kayak(&base, kind, seed, id, max);
            // stop at a clock that c64run can be told: the RAM there must be the same byte for byte
            let stop = g.m.bus.clock + 100;
            g.m.run_until(stop);
            let mut s = format!("# {kind} seed {seed} kayak {id}: {}\n", r.fate);
            let mut last = 0;
            for (f, j) in before.iter().chain(&log) {
                if *j != last {
                    let n: Vec<&str> = NAMES.iter().filter(|k| j & k.0 != 0).map(|k| k.1).collect();
                    s += &format!("{f} joy2 {}\n", if n.is_empty() { "-".into() } else { n.join("+") });
                    last = *j;
                }
            }
            std::fs::write(format!("{dir}/{kind}{id}.in"), s).unwrap();
            std::fs::write(format!("{dir}/{kind}{id}.ram"), &g.m.bus.ram[..]).unwrap();
            let p = r.path.last().unwrap();
            println!("PROVE {kind}{id} {stop} {} x {} way {} frames {}", r.fate, p.0, p.1, r.path.len() - 1);
        }
        _ => panic!("run, course or prove"),
    }
}
