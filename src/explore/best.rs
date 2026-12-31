//! Many versions, the best kept: for programs whose states are too many to see them all
//! (`explore --best`).
//!
//! A *version* goes on from a kept moment with inputs thrown by dice, a few steps far. On
//! its way it leaves moments worth going on from: the best of each kind (`keep`) by the
//! score. The next versions begin there, more of them at good moments, fewer where many led
//! to nothing. The first to reach the goal ends it.
//!
//! Nothing is proved by it: a goal not reached may still be there. What is found is sure,
//! though: the way is an input script, and [`Best::replay`] plays it from the start in one
//! go and compares the machine at every moment a version went on from.

use super::*;
use crate::state::hash;
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

// ---- the score ----------------------------------------------------------------------

/// `3*hp - abs([px+1] - 20)`: a name alone is what stands there, a number is a number.
#[derive(Clone, Debug)]
pub(super) enum Expr {
    Number(i64),
    /// Bytes from an address on: added up, as digits (highest first), or low and high byte.
    Sum(u16, u32),
    Bcd(u16, u32),
    Word(u16),
    Neg(Box<Expr>),
    Two(char, Box<Expr>, Box<Expr>),
    Abs(Box<Expr>),
    Min(Vec<Expr>),
    Max(Vec<Expr>),
}

struct Text<'a> {
    rest: &'a str,
    labels: &'a Labels,
    deep: u32,
    /// Numbers, names and functions so far: a sum of them is a tree as deep, walked by calls.
    parts: u32,
}

/// More than anyone writes, and no danger to the stack.
const MAX_PARTS: u32 = 500;

impl Text<'_> {
    fn next(&mut self, c: char) -> bool {
        self.rest = self.rest.trim_start();
        let there = self.rest.strip_prefix(c);
        self.rest = there.unwrap_or(self.rest);
        there.is_some()
    }

    fn want(&mut self, c: char) -> Result<(), String> {
        if self.next(c) { Ok(()) } else { Err(format!("{c:?} is missing before {:?}", self.rest)) }
    }

    /// Up to a closing bracket: an address, with a count or without.
    fn inside(&mut self, close: char) -> Result<(u16, u32), String> {
        let (t, rest) = self.rest.split_once(close).ok_or_else(|| format!("{close:?} is missing after {:?}", self.rest))?;
        self.rest = rest;
        range(t, self.labels)
    }

    fn sum(&mut self) -> Result<Expr, String> {
        self.deep += 1;
        if self.deep > 50 {
            return Err("too many brackets".into());
        }
        let mut e = self.product()?;
        loop {
            let op = if self.next('+') { '+' } else if self.next('-') { '-' } else { break };
            e = Expr::Two(op, Box::new(e), Box::new(self.product()?));
        }
        self.deep -= 1;
        Ok(e)
    }

    fn product(&mut self) -> Result<Expr, String> {
        let mut e = self.one()?;
        loop {
            let op = if self.next('*') { '*' } else if self.next('/') { '/' } else { return Ok(e) };
            let by = self.one()?;
            if op == '/' && !matches!(by, Expr::Number(n) if n > 0) {
                return Err("divide by a number above 0".into());
            }
            e = Expr::Two(op, Box::new(e), Box::new(by));
        }
    }

    fn one(&mut self) -> Result<Expr, String> {
        self.parts += 1;
        if self.parts > MAX_PARTS {
            return Err(format!("more than {MAX_PARTS} parts: use several score lines, they are added up"));
        }
        if self.next('-') {
            // (`- - - x` without end would be brackets too)
            let e = if self.rest.trim_start().starts_with('-') { Err("two minus signs".to_string()) } else { self.one() };
            return Ok(Expr::Neg(Box::new(e?)));
        }
        if self.next('(') {
            let e = self.sum()?;
            self.want(')')?;
            return Ok(e);
        }
        if self.next('[') {
            return self.inside(']').map(|(a, n)| Expr::Sum(a, n));
        }
        let stop = |c: char| c.is_whitespace() || "+-*/()[],".contains(c);
        let end = self.rest.find(stop).unwrap_or(self.rest.len());
        let (name, rest) = self.rest.split_at(end);
        self.rest = rest;
        if name.is_empty() {
            return Err(if rest.is_empty() { "something is missing at the end".into() } else { format!("not understood: {rest:?}") });
        }
        if let Some(n) = number(name) {
            return Ok(Expr::Number(n as i64));
        }
        if !self.next('(') {
            return address(name, self.labels).map(|a| Expr::Sum(a, 1));
        }
        match name {
            "sum" => self.inside(')').map(|(a, n)| Expr::Sum(a, n)),
            "bcd" => match self.inside(')')? {
                (a, n) if n <= 8 => Ok(Expr::Bcd(a, n)),
                _ => Err("bcd takes up to 8 bytes".into()),
            },
            "word" => match self.inside(')')? {
                (a, 1) if a < 0xffff => Ok(Expr::Word(a)),
                _ => Err("word(ADDR) is the low byte at ADDR and the high byte behind it".into()),
            },
            "abs" | "min" | "max" => {
                let mut v = vec![self.sum()?];
                while self.next(',') {
                    v.push(self.sum()?);
                }
                self.want(')')?;
                match name {
                    "abs" if v.len() == 1 => Ok(Expr::Abs(Box::new(v.remove(0)))),
                    "abs" => Err("abs takes one value".into()),
                    "min" => Ok(Expr::Min(v)),
                    _ => Ok(Expr::Max(v)),
                }
            }
            _ => Err(format!("no function {name} (there are sum bcd word abs min max)")),
        }
    }
}

impl Expr {
    pub(super) fn parse(text: &str, labels: &Labels) -> Result<Expr, String> {
        match Self::parse_list(text, labels)? {
            mut v if v.len() == 1 => Ok(v.remove(0)),
            _ => Err("one value, please (more lines are added up)".into()),
        }
    }

    /// Separated by commas.
    pub(super) fn parse_list(text: &str, labels: &Labels) -> Result<Vec<Expr>, String> {
        let mut t = Text { rest: text, labels, deep: 0, parts: 0 };
        let mut v = vec![t.sum()?];
        while t.next(',') {
            v.push(t.sum()?);
        }
        if t.rest.trim().is_empty() { Ok(v) } else { Err(format!("not understood: {:?}", t.rest)) }
    }

    /// None: past what 64 bits hold on the way.
    fn value(&self, mem: &[u8; 0x10000]) -> Option<i64> {
        let bytes = |a: u16, n: u32| mem[a as usize..a as usize + n as usize].iter().map(|&b| b as i64);
        Some(match self {
            Expr::Number(n) => *n,
            Expr::Sum(a, n) => bytes(*a, *n).sum(),
            Expr::Bcd(a, n) => bytes(*a, *n).fold(0, |v, b| v * 100 + (b >> 4) * 10 + (b & 15)),
            Expr::Word(a) => bytes(*a, 1).sum::<i64>() + 256 * bytes(*a + 1, 1).sum::<i64>(),
            Expr::Neg(e) => e.value(mem)?.checked_neg()?,
            Expr::Abs(e) => e.value(mem)?.checked_abs()?,
            Expr::Min(v) => v.iter().map(|e| e.value(mem)).collect::<Option<Vec<_>>>()?.into_iter().min()?,
            Expr::Max(v) => v.iter().map(|e| e.value(mem)).collect::<Option<Vec<_>>>()?.into_iter().max()?,
            Expr::Two(op, a, b) => {
                let (a, b) = (a.value(mem)?, b.value(mem)?);
                match op {
                    '+' => a.checked_add(b)?,
                    '-' => a.checked_sub(b)?,
                    '*' => a.checked_mul(b)?,
                    _ => a.div_euclid(b),
                }
            }
        })
    }
}

// ---- the search ---------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct BestLimits {
    pub versions: u64,
    pub seconds: f64,
    /// How many steps a version goes on from its moment.
    pub length: u32,
    /// Bytes the kept moments may take, about; beyond, the worst are dropped. One version gets
    /// a 32nd of it for its moments and its steps; the best one always stays.
    pub memory: usize,
    /// Changes only the time (unless `seconds` ends it).
    pub threads: usize,
    /// Another number, other dice.
    pub seed: u64,
}

impl Default for BestLimits {
    fn default() -> Self {
        BestLimits { versions: u64::MAX, seconds: 60.0, length: 20, memory: 1 << 30, threads: 2, seed: 1 }
    }
}

/// One step of the way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turn {
    /// Which of the description's inputs.
    pub input: usize,
    /// Of an input of several parts, how many were played: the goal can come before the last.
    pub parts: usize,
    /// How many frames each of them lasted (empty: the step goes to an address or is a call).
    pub frames: Vec<u32>,
}

#[derive(Clone)]
pub(super) enum Saved {
    Blocks(Delta),
    /// A machine whose state has another length than the start's.
    All(Box<[u8]>),
}

impl Saved {
    pub(super) fn bytes(&self) -> usize {
        match self {
            Saved::Blocks(d) => size_of_val(&**d),
            Saved::All(b) => b.len(),
        }
    }
}

/// How a moment was come to: from another, by these steps.
struct Leg {
    from: Option<usize>,
    turns: Vec<Turn>,
    hash: u128,
    clock: u64,
}

struct Moment {
    leg: usize,
    steps: usize,
    score: i64,
    saved: Saved,
    /// Versions from here that left nothing better, since one last did.
    barren: u64,
}

/// What a version left.
struct Left {
    cell: Vec<i64>,
    score: i64,
    turns: usize,
    /// None: this version came to a better one of the same kind.
    saved: Option<Saved>,
    hash: u128,
    clock: u64,
}

/// What a kind of moment takes.
fn cell_bytes(c: &Cell) -> usize {
    size_of::<Cell>() + size_of_val(&c[..])
}

impl Left {
    /// What its machine and its kind take (the version has the kind twice).
    fn bytes(&self) -> usize {
        self.saved.as_ref().map_or(0, |s| s.bytes() + 2 * cell_bytes(&self.cell))
    }

    /// Its machine and its kind go, `score` stays; the bytes it gives back.
    fn drop_it(&mut self) -> usize {
        let bytes = self.bytes();
        (self.cell, self.saved) = (Vec::new(), None);
        bytes
    }
}

struct Version {
    from: usize,
    /// Its moment's leg and steps: by the time the version is taken in, another moment may
    /// have the place.
    leg: usize,
    before: usize,
    turns: Vec<Turn>,
    left: Vec<Left>,
    end: String,
    /// The last of `left` is the goal.
    goal: bool,
}

/// Where versions begin: the start, or the best of a cell.
type Cell = Vec<i64>;

/// What a search for the best found.
pub struct Best<'d> {
    d: &'d Description,
    start: World<'d>,
    legs: Vec<Leg>,
    last: usize,
    saved: Saved,
    pub goal: bool,
    /// Of the goal, or of the best moment so far.
    pub score: i64,
    pub versions: u64,
    pub steps: u64,
    pub seconds: f64,
    /// Moments kept at the end.
    pub kept: usize,
    /// How the versions ended, the most frequent first.
    pub ends: Vec<(String, u64)>,
    /// What ended the search if the goal did not.
    pub stopped: &'static str,
}

/// The way played from the start in one go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replay {
    /// Moments where the machine was the same as in the search, of so many, in order up to
    /// the first that was not.
    pub same: usize,
    pub of: usize,
}

impl World<'_> {
    fn bytes(&mut self) -> Vec<u8> {
        match &mut self.m {
            Machine::Flat(f) => f.mem.to_vec(),
            Machine::Whole(w) => w.now.save_state(),
        }
    }

    fn start_bytes(&self) -> &[u8] {
        match &self.m {
            Machine::Flat(_) => &self.origin,
            Machine::Whole(w) => &w.start_bytes,
        }
    }

    pub(super) fn keep_it(&mut self) -> Saved {
        let bytes = self.bytes();
        let start = self.start_bytes();
        if bytes.len() != start.len() {
            return Saved::All(bytes.into());
        }
        let mut v = vec![];
        for (i, (a, b)) in bytes.chunks(BLOCK).zip(start.chunks(BLOCK)).enumerate() {
            if a != b {
                let mut block = [0; BLOCK];
                block[..a.len()].copy_from_slice(a);
                v.push((i as u32, block));
            }
        }
        Saved::Blocks(v.into())
    }

    pub(super) fn all_of(&self, s: &Saved) -> Vec<u8> {
        match s {
            Saved::All(b) => b.to_vec(),
            Saved::Blocks(d) => {
                let mut bytes = self.start_bytes().to_vec();
                for (i, b) in d.iter() {
                    let at = *i as usize * BLOCK;
                    let n = BLOCK.min(bytes.len() - at);
                    bytes[at..at + n].copy_from_slice(&b[..n]);
                }
                bytes
            }
        }
    }

    fn go_to(&mut self, s: &Saved) -> Result<(), String> {
        let bytes = self.all_of(s);
        match &mut self.m {
            Machine::Flat(f) => {
                f.mem.copy_from_slice(&bytes);
                f.log.clear();
            }
            Machine::Whole(w) => w.now = C64::load_state(&bytes, w.roms.clone())?,
        }
        Ok(())
    }

    fn print(&mut self) -> (u128, u64) {
        match &mut self.m {
            Machine::Flat(f) => (hash(&f.mem[..]), 0),
            Machine::Whole(w) => (w.now.state_hash(), w.now.bus.clock),
        }
    }

    fn score(&mut self) -> Result<i64, String> {
        let d = self.d;
        let mut sum = 0i64;
        for (e, when) in &d.score {
            if when.is_empty() || self.holds(when) {
                sum = e.value(self.mem()).and_then(|v| sum.checked_add(v)).ok_or("the score goes past what 64 bits hold")?;
            }
        }
        Ok(sum)
    }

    fn cell(&self, score: i64) -> Result<Cell, String> {
        let d = self.d;
        if d.keep.is_empty() {
            return Ok(vec![score]);
        }
        let all: Option<Cell> = d.keep.iter().map(|e| e.value(self.mem())).collect();
        all.ok_or("a keep value goes past what 64 bits hold".into())
    }

    /// Which `lose` it was.
    fn lost_by(&mut self) -> String {
        let d = self.d;
        let which = (0..d.lose.len()).find(|&i| self.holds(&d.lose[i..=i].to_vec()));
        which.map_or(String::new(), |i| d.lose_names[i].clone())
    }
}

/// Seeds that lie side by side must not throw alike.
fn dice(seed: u64, version: u64) -> Random {
    let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(version).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ x >> 30).wrapping_mul(0x94d0_49bb_1331_11eb);
    Random((x ^ x >> 31) | 1)
}

/// Versions that begin from the same kept moments; then they are taken in, in order.
const ROUND: u64 = 32;
/// How a version ended that was not done.
const TIME_UP: &str = "the time was up";
/// Of so many versions one begins at the start, whatever has been kept.
const FROM_START: u64 = 16;

/// Try versions until one reaches the goal or a limit does. `progress` hears of each round:
/// versions so far, steps, the best score, moments kept.
pub fn best<'d>(
    d: &'d Description, limits: &BestLimits, mut progress: impl FnMut(u64, u64, i64, usize),
) -> Result<Best<'d>, String> {
    if d.score.is_empty() {
        return Err("--best needs a score line".into());
    }
    // is there a way to write the way down?
    if d.whole_machine {
        for (n, i) in d.inputs.iter().enumerate() {
            if d.script_of((0..i.parts.len()).map(|p| (n, p, 1)), false).is_none() {
                return Err(format!("input {}: an input script can't say that (joysticks, keys, type and pokes of plain numbers it can)", i.name));
            }
        }
        if d.script_of([].into_iter(), false).is_none() {
            return Err("setup: an input script can't say that (plain pokes it can)".into());
        }
    }
    let t0 = Instant::now();
    let mut start = World::new(d)?;
    if let Machine::Flat(f) = &start.m {
        start.origin = std::sync::Arc::new(f.mem.to_vec());
    }
    match kind(&mut start) {
        Kind::Going => {}
        Kind::Goal => return Err("the goal holds at the start already".into()),
        Kind::Lost => return Err(format!("the start is lost already: {}", start.lost_by())),
    }
    let (at_start, clock) = start.print();
    let first = start.score()?;
    let mut legs = vec![Leg { from: None, turns: vec![], hash: at_start, clock }];
    let moment = |saved| Moment { leg: 0, steps: 0, score: first, saved, barren: 0 };
    let kind_of = start.cell(first)?;
    let key = cell_bytes(&kind_of);
    // (a version leaves two at the least, and has each key twice)
    if key > (limits.memory / ROUND as usize / 4).max(1 << 10) {
        return Err(format!("keep: {key} bytes for each moment is too much for this memory limit"));
    }
    let mut cells: HashMap<Cell, usize> = HashMap::from([(kind_of, 1)]);
    // [0]: the start; the others belong to a cell, or are free
    let mut kept: Vec<Moment> = vec![moment(start.keep_it()), moment(start.keep_it())];
    let mut free: Vec<usize> = vec![];
    // bytes of the saved moments, and of the ways to them
    let (mut memory, mut history) = (key + kept[1].saved.bytes() + size_of::<Moment>(), 0);
    let mut ends: BTreeMap<String, u64> = BTreeMap::new();
    let (mut versions, mut steps) = (0u64, 0u64);
    let threads = limits.threads.max(1);
    let mut workers: Vec<World> = (0..threads).map(|_| start.clone()).collect();
    let late = || t0.elapsed().as_secs_f64() >= limits.seconds;
    let mut won: Option<Moment> = None;
    let mut cut = false;
    let stopped = loop {
        if cut {
            break "the time";
        }
        if versions >= limits.versions {
            break "the number of versions";
        }
        if late() {
            break "the time";
        }
        // the better the likelier, the more often in vain the less
        let mut order: Vec<(&Cell, usize)> = cells.iter().map(|(c, &i)| (c, i)).collect();
        order.sort_by(|a, b| {
            let (x, y) = (&kept[a.1], &kept[b.1]);
            y.score.cmp(&x.score).then(x.steps.cmp(&y.steps)).then(a.0.cmp(b.0))
        });
        let weights: Vec<u64> = order.iter().enumerate().map(|(rank, c)| (1 << 40) / ((1 + rank as u64) * (1 + kept[c.1].barren))).collect();
        let sum: u64 = weights.iter().sum();
        let order: Vec<usize> = order.iter().map(|c| c.1).collect();
        let round = ROUND.min(limits.versions - versions);
        let next = AtomicU64::new(0);
        // versions behind one that reached the goal are not wanted any more
        let enough = AtomicU64::new(u64::MAX);
        let done: Mutex<Vec<(u64, Version)>> = Mutex::new(vec![]);
        // the first that failed: it counts unless one before it reached the goal
        let failed: Mutex<Option<(u64, String)>> = Mutex::new(None);
        std::thread::scope(|s| {
            for w in &mut workers {
                s.spawn(|| {
                    loop {
                        let n = next.fetch_add(1, Ordering::Relaxed);
                        if n >= round || n > enough.load(Ordering::Relaxed) || late() || failed.lock().unwrap().as_ref().is_some_and(|f| f.0 < n) {
                            return;
                        }
                        let mut dice = dice(limits.seed, versions + n);
                        let from = if (versions + n) % FROM_START == 0 {
                            0
                        } else {
                            let mut x = dice.below(sum as usize) as u64;
                            let i = weights.iter().position(|&w| {
                                let here = x < w;
                                x = x.wrapping_sub(if here { 0 } else { w });
                                here
                            });
                            order[i.unwrap_or(0)]
                        };
                        let stop = || n > enough.load(Ordering::Relaxed);
                        match version(w, from, &kept, &cells, &mut dice, limits, stop, late) {
                            Ok(Some(v)) => {
                                if v.goal {
                                    enough.fetch_min(n, Ordering::Relaxed);
                                }
                                done.lock().unwrap().push((n, v));
                            }
                            Ok(None) => {}
                            Err(e) => {
                                let mut first = failed.lock().unwrap();
                                if first.as_ref().is_none_or(|f| n < f.0) {
                                    *first = Some((n, e));
                                }
                            }
                        }
                    }
                });
            }
        });
        if let Some((n, e)) = failed.into_inner().unwrap()
            && n < enough.load(Ordering::Relaxed)
        {
            return Err(e);
        }
        let mut done = done.into_inner().unwrap();
        done.sort_by_key(|v| v.0);
        done.retain(|v| v.0 <= enough.load(Ordering::Relaxed));
        for (_, v) in done {
            versions += 1;
            steps += v.turns.len() as u64;
            cut |= v.end == TIME_UP;
            *ends.entry(v.end).or_insert(0) += 1;
            // (the way to a moment goes over the moments this version left before it, so
            // that no step is kept twice)
            let (mut leg, mut at) = (v.leg, 0);
            let mut news = false;
            let last = v.left.len();
            for (i, l) in v.left.into_iter().enumerate() {
                let Some(saved) = l.saved else { continue };
                let steps = v.before + l.turns;
                let goal = v.goal && i + 1 == last;
                if !goal && !cells.get(&l.cell).is_none_or(|&k| better(&kept[k], l.score, steps)) {
                    continue;
                }
                news = true;
                let new = Leg { from: Some(leg), turns: v.turns[at..l.turns].to_vec(), hash: l.hash, clock: l.clock };
                history += new.bytes();
                legs.push(new);
                (leg, at) = (legs.len() - 1, l.turns);
                let mut m = Moment { leg, steps, score: l.score, saved, barren: 0 };
                if goal {
                    won = Some(m);
                    break;
                }
                memory += m.saved.bytes();
                if let Some(&k) = cells.get(&l.cell) {
                    memory -= kept[k].saved.bytes().min(memory);
                    m.barren = if l.score > kept[k].score { 0 } else { kept[k].barren / 2 };
                    kept[k] = m;
                } else {
                    let k = free.pop().unwrap_or(kept.len());
                    if k == kept.len() { kept.push(m) } else { kept[k] = m }
                    memory += cell_bytes(&l.cell) + size_of::<Moment>();
                    cells.insert(l.cell, k);
                }
            }
            if kept[v.from].leg == v.leg {
                let b = &mut kept[v.from].barren;
                *b = if news { *b / 2 } else { *b + 1 };
            }
        }
        if won.is_some() {
            break "";
        }
        if memory + history > limits.memory {
            // ways to moments that are gone
            history = forget(&mut legs, &mut kept);
        }
        if memory + history > limits.memory {
            // the worst go, down to three quarters
            let mut all: Vec<(i64, std::cmp::Reverse<usize>, &Cell, usize)> =
                cells.iter().map(|(c, &i)| (kept[i].score, std::cmp::Reverse(kept[i].steps), c, i)).collect();
            all.sort();
            all.pop();
            let mut gone = vec![];
            for (_, _, c, i) in all {
                if memory + history <= limits.memory / 4 * 3 {
                    break;
                }
                memory -= (kept[i].saved.bytes() + cell_bytes(c) + size_of::<Moment>()).min(memory);
                gone.push(i);
                kept[i].saved = Saved::All(Box::new([]));
                kept[i].leg = 0;
            }
            let out: std::collections::HashSet<usize> = gone.iter().copied().collect();
            cells.retain(|_, i| !out.contains(i));
            free.extend(gone);
            history = forget(&mut legs, &mut kept);
        }
        let top = cells.values().map(|&i| kept[i].score).max().unwrap_or(first);
        progress(versions, steps, top, cells.len());
    };
    let goal = won.is_some();
    let m = won.unwrap_or_else(|| {
        let top = cells.iter().min_by(|a, b| {
            let (x, y) = (&kept[*a.1], &kept[*b.1]);
            y.score.cmp(&x.score).then(x.steps.cmp(&y.steps)).then(a.0.cmp(b.0))
        });
        let i = *top.expect("one is always kept").1;
        kept.swap_remove(i)
    });
    let mut ends: Vec<(String, u64)> = ends.into_iter().collect();
    ends.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    Ok(Best {
        d,
        start,
        legs,
        last: m.leg,
        saved: m.saved,
        goal,
        score: m.score,
        versions,
        steps,
        seconds: t0.elapsed().as_secs_f64(),
        kept: cells.len(),
        ends,
        stopped,
    })
}

impl Leg {
    fn bytes(&self) -> usize {
        size_of::<Leg>() + self.turns.iter().map(|t| size_of::<Turn>() + size_of_val(&t.frames[..])).sum::<usize>()
    }
}

/// Drop the legs no kept moment came by; the bytes of the others.
fn forget(legs: &mut Vec<Leg>, kept: &mut [Moment]) -> usize {
    let mut wanted = vec![false; legs.len()];
    wanted[0] = true;
    for m in kept.iter() {
        let mut at = m.leg;
        while !wanted[at] {
            wanted[at] = true;
            at = legs[at].from.unwrap_or(0);
        }
    }
    let mut place = vec![0; legs.len()];
    let mut n = 0;
    for (i, &w) in wanted.iter().enumerate() {
        place[i] = n;
        n += w as usize;
    }
    let mut i = 0;
    legs.retain(|_| {
        i += 1;
        wanted[i - 1]
    });
    for l in legs.iter_mut() {
        l.from = l.from.map(|f| place[f]);
    }
    for m in kept {
        m.leg = place[m.leg];
    }
    legs.iter().map(Leg::bytes).sum()
}

/// Shall another moment take this one's place? Also one just as good, where this one led
/// nowhere so often: what the score does not see may be better there.
fn better(old: &Moment, score: i64, steps: usize) -> bool {
    score > old.score || score == old.score && (steps < old.steps || old.barren >= 16)
}

#[allow(clippy::too_many_arguments)]
fn version(
    w: &mut World, from: usize, kept: &[Moment], cells: &HashMap<Cell, usize>, dice: &mut Random, limits: &BestLimits,
    stop: impl Fn() -> bool, late: impl Fn() -> bool,
) -> Result<Option<Version>, String> {
    let d = w.d;
    w.go_to(&kept[from].saved)?;
    let (leg, before) = (kept[from].leg, kept[from].steps);
    let mut v = Version { from, leg, before, turns: vec![], left: vec![], end: String::new(), goal: false };
    // a round's versions wait together; one that fills its part leaves no more moments but
    // its best, and its way ends where that alone would fill it
    let (mut bytes, most) = (0, limits.memory / ROUND as usize);
    let (mut way, mut over, mut top) = (0, None::<usize>, i64::MIN);
    let mut mine: HashMap<Cell, usize> = HashMap::new();
    // some versions change their mind at every step, others hold on to an input
    let holds_on = [0, 2, 4, 7][dice.below(4)];
    let mut last: Option<usize> = None;
    let mut open = vec![];
    for _ in 0..limits.length {
        if stop() {
            return Ok(None);
        }
        if late() {
            // what it has come to so far counts
            v.end = TIME_UP.into();
            return Ok(Some(v));
        }
        open.clear();
        open.extend((0..d.inputs.len()).filter(|&i| w.may(i)));
        if open.is_empty() {
            v.end = "no input is allowed".into();
            return Ok(Some(v));
        }
        let input = match last {
            Some(i) if dice.below(8) < holds_on && open.contains(&i) => i,
            _ => open[dice.below(open.len())],
        };
        last = Some(input);
        let ok = w.step_with(input, |(lo, hi)| lo + dice.below((hi - lo + 1) as usize) as u32);
        way += size_of::<Turn>() + w.lasted.len() * 4;
        v.turns.push(Turn { input, parts: w.played, frames: w.lasted.clone() });
        if let Err(why) = ok {
            v.end = format!("failed: {why}");
            return Ok(Some(v));
        }
        let kind = kind(w);
        if kind == Kind::Lost {
            v.end = w.lost_by();
            return Ok(Some(v));
        }
        let score = w.score()?;
        let cell = w.cell(score)?;
        let turns = v.turns.len();
        v.goal = kind == Kind::Goal;
        let new = cells.get(&cell).is_none_or(|&k| better(&kept[k], score, before + turns));
        let more = mine.get(&cell).is_none_or(|&i| score > v.left[i].score);
        let room = bytes == 0 || bytes < most;
        if v.goal || new && more && (room || score > top) {
            if !room && let Some(s) = over.replace(v.left.len()) {
                mine.remove(&v.left[s].cell);
                bytes -= v.left[s].drop_it();
            }
            top = top.max(score);
            let (hash, clock) = w.print();
            let left = Left { cell, score, turns, saved: Some(w.keep_it()), hash, clock };
            bytes += left.bytes();
            if let Some(i) = mine.insert(left.cell.clone(), v.left.len()) {
                bytes -= v.left[i].drop_it();
            }
            v.left.push(left);
        }
        if v.goal {
            v.end = "the goal".into();
            return Ok(Some(v));
        }
        if way > most.max(1 << 16) {
            v.end = "nothing decided within the memory limit".into();
            return Ok(Some(v));
        }
    }
    v.end = format!("nothing decided after {} steps", limits.length);
    Ok(Some(v))
}

impl Best<'_> {
    /// The moments of the way, the start first.
    fn chain(&self) -> Vec<&Leg> {
        let mut v = vec![&self.legs[self.last]];
        while let Some(i) = v.last().unwrap().from {
            v.push(&self.legs[i]);
        }
        v.reverse();
        v
    }

    /// From the start to the goal, or to the best moment.
    pub fn way(&self) -> Vec<Turn> {
        self.chain().iter().flat_map(|l| l.turns.iter().cloned()).collect()
    }

    /// The way as an input script for c64run: with the description's program, or with
    /// `--load-state` and the file it loads. None in flat memory.
    pub fn script(&self) -> Option<String> {
        self.script_for(&self.way())
    }

    fn script_for(&self, way: &[Turn]) -> Option<String> {
        let Machine::Whole(w) = &self.start.m else { return None };
        let standing = self.d.stands(&w.start);
        let parts = way.iter().flat_map(|t| {
            (0..t.parts).map(move |p| (t.input, p, t.frames.get(p).copied().unwrap_or(0)))
        });
        self.d.script_of(parts, standing)
    }

    /// The machine at the end of the way, for `--load-state` or a description's `load`
    /// (flat memory: its 64 KB).
    pub fn state(&self) -> Vec<u8> {
        self.start.all_of(&self.saved)
    }

    /// Frames from the start to the end of the way (0 in flat memory).
    pub fn frames(&self) -> u64 {
        let Machine::Whole(w) = &self.start.m else { return 0 };
        C64::load_state(&self.state(), w.roms.clone()).map_or(0, |m| m.bus.frame - w.start.bus.frame)
    }

    /// Play the way from the start in one go, taking nothing back, and compare the machine at
    /// each moment a version began, and at the end. The whole machine is switched on again (or
    /// loaded) and gets the way as c64run would, from the script.
    pub fn replay(&self) -> Result<Replay, String> {
        let chain = self.chain();
        self.replay_of(&chain, self.script())
    }

    fn replay_of(&self, chain: &[&Leg], script: Option<String>) -> Result<Replay, String> {
        let mut r = Replay { same: 0, of: chain.len() };
        let (Machine::Whole(whole), Some(script)) = (&self.start.m, script) else {
            let mut w = World::new(self.d)?;
            for l in chain {
                for t in &l.turns {
                    if !w.may(t.input) || w.step(t.input).is_err() {
                        return Ok(r);
                    }
                }
                if w.print().0 != l.hash {
                    return Ok(r);
                }
                r.same += 1;
            }
            return Ok(r);
        };
        let (mut m, mut script) = self.d.power_on(&script, &whole.roms)?;
        for (i, l) in chain.iter().enumerate() {
            while m.bus.clock < l.clock {
                script.poll(&mut m);
                m.step();
            }
            let mut now = m.state_hash();
            if i == 0 {
                // what `play` and `setup` do at the start itself comes there at once with the
                // first input: a script of theirs alone shows it
                let (mut m, mut script) = self.d.power_on(&self.script_for(&[]).unwrap_or_default(), &whole.roms)?;
                while m.bus.clock < l.clock {
                    script.poll(&mut m);
                    m.step();
                }
                script.poll(&mut m);
                now = m.state_hash();
            }
            if m.bus.clock != l.clock || now != l.hash {
                return Ok(r);
            }
            r.same += 1;
        }
        Ok(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The replay must be able to say no.
    #[test]
    fn a_way_that_went_elsewhere_is_noticed() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/explore");
        let read = |name: &str, more: &str| {
            let text = std::fs::read_to_string(folder.join(name)).unwrap() + more;
            Description::parse(&text, &folder).unwrap()
        };
        let limits = BestLimits { versions: 100_000, seconds: f64::INFINITY, ..BestLimits::default() };
        let mut all = vec![read("flat.txt", "\nscore moves\nkeep pos, have, sum(map:63)\n")];
        if Roms::find().is_ok() {
            all.push(read("best.txt", ""));
        }
        for d in &all {
            let mut b = best(d, &limits, |_, _, _, _| ()).unwrap();
            let r = b.replay().unwrap();
            assert!(b.goal && r.same == r.of && r.of > 1, "{r:?}");
            // another hash at the end
            let last = b.last;
            b.legs[last].hash ^= 1;
            assert_eq!(b.replay().unwrap(), Replay { same: r.of - 1, of: r.of });
            b.legs[last].hash ^= 1;
            // another input at the end of the last leg
            b.legs[last].turns.last_mut().unwrap().input ^= 1;
            assert_eq!(b.replay().unwrap(), Replay { same: r.of - 1, of: r.of });
        }
    }

    #[test]
    fn expressions() {
        let labels = Labels::parse("hp = $10\nab = $11\n").unwrap();
        let mut mem = Box::new([0u8; 0x10000]);
        mem[0x10..0x14].copy_from_slice(&[7, 0x12, 0x34, 0xff]);
        let value = |t: &str| Expr::parse(t, &labels).map(|e| e.value(&mem));
        for (text, wanted) in [
            ("hp", 7),
            ("3*hp - 1", 20),
            ("3*(hp - 1)", 18),
            ("10 - 2 - 3", 5),
            ("-hp + 1", -6),
            ("2 + 3 * 4", 14),
            ("100/7/2", 7),
            ("(0-7)/2", -4),
            ("[$10] + [hp+1]", 7 + 0x12),
            ("[ab:3]", 0x12 + 0x34 + 0xff),
            ("sum(ab:3)", 0x12 + 0x34 + 0xff),
            ("bcd(ab:2)", 1234),
            ("word(ab)", 0x3412),
            ("abs(hp - 20)", 13),
            ("min(hp, 3, 9)", 3),
            ("max(hp, 3) * 2", 14),
        ] {
            assert_eq!(value(text), Ok(Some(wanted)), "{text}");
        }
        for bad in ["", "hp +", "nobody", "(hp", "hp)", "hp/0", "hp/hp", "[hp", "bcd(hp", "min()", "1 2", "[$ffff0]", "[$ffff:2]", "[$0001+4294967295]", "word($ffff)"] {
            assert!(value(bad).is_err(), "{bad}");
        }
        assert!(Expr::parse(&"(".repeat(100_000), &labels).is_err());
        assert!(Expr::parse(&"-".repeat(100_000), &labels).is_err());
        let sum = |n: usize| Expr::parse(&vec!["1"; n].join("+"), &labels).map(|e| e.value(&mem));
        assert_eq!(sum(MAX_PARTS as usize), Ok(Some(MAX_PARTS as i64)));
        // too big on the way, although the end would fit
        assert_eq!(value("4294967295 * 4294967295 - 4294967295 * 4294967294"), Ok(None));
        assert!(sum(MAX_PARTS as usize + 1).is_err() && sum(100_000).is_err());
    }
}
