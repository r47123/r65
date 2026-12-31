//! Searching a program's states: can a goal be reached, what is the shortest way, and from
//! where can it never be reached again? (`explore`, whose help has the description file.)
//!
//! The program itself is the rule book. A *step* runs its own code, a routine in flat
//! memory or the whole C64 from one place to its next visit there, once for every *input*;
//! two moments count as the same *state* if the described bytes are the same. The search
//! goes breadth first, so the first way found is a shortest one.
//!
//! What can go wrong is the description: if it leaves out a byte that matters, two states
//! look like one and the answer may be wrong. Two checks look for that. In flat memory
//! every byte is watched that a step reads before writing it: if none of them was ever
//! changed, no byte is missing, and that is proved for the search made. In both machines
//! [`Search::walks`] plays random ways through the graph again without ever putting
//! anything back, and compares.

use crate::c64::{C64, CYCLES_PER_FRAME, Roms};
use crate::input::{Action, Script};
use crate::profile::Labels;
use crate::{Bus, Mpu, tables};
use std::path::Path;
use std::time::Instant;

mod best;
pub use best::{Best, BestLimits, Replay, Turn, best};

// ---- the description ----------------------------------------------------------------

/// A byte: a number, or what stands at an address.
#[derive(Clone, Copy, Debug)]
enum Value {
    Number(u8),
    At(u16),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Debug)]
enum Test {
    Compare(u16, Op, Value),
    /// One of these bytes is another than when the step (or this part of it) began.
    Changes(u16, u32),
}

/// Any of the lists, in which all must hold.
type Condition = Vec<Vec<Test>>;

#[derive(Clone, Debug)]
enum Act {
    Poke { at: u16, bytes: Vec<Value>, add: bool },
    Copy { from: u16, to: u16, len: u32 },
    Call(u16),
    /// A, X, Y before the step's routine.
    Register(char, Value),
    /// Joystick, keys (the whole machine).
    Device(Action),
}

#[derive(Clone, Debug)]
struct Input {
    name: String,
    when: Condition,
    /// Each part: its actions, then the step once.
    parts: Vec<Vec<Act>>,
    /// `for N-M`: how long that part's step is.
    frames: Vec<Option<(u32, u32)>>,
}

#[derive(Clone, Debug)]
enum Stride {
    /// Call the routine, again and again until the condition holds (at most `max` times).
    Call { at: u16, until: Condition, max: u32 },
    /// Run to the `times`th arrival.
    To { at: u16, times: u32 },
    /// So many frames; from-to: [`best`] throws dice for each step.
    Frames(u32, u32),
}

/// A description file, read.
#[derive(Clone)]
pub struct Description {
    programs: Vec<Vec<u8>>,
    pub labels: Labels,
    whole_machine: bool,
    real_chip: bool,
    setup: Vec<Act>,
    start: Option<(u16, u32)>,
    start_script: String,
    /// A saved machine, in place of program, play and start.
    load: Option<Vec<u8>>,
    stride: Stride,
    inputs: Vec<Input>,
    /// The bytes that make up a state.
    state: Vec<u16>,
    auto: bool,
    /// Left out on purpose (`forget`): `state auto` does not add them.
    without: Vec<u16>,
    ignored: Vec<u16>,
    goal: Condition,
    lose: Condition,
    /// As written, one for each alternative of `lose`.
    lose_names: Vec<String>,
    /// For [`best`]: what adds up to the score, and the kinds of moments to keep one of each.
    score: Vec<(best::Expr, Condition)>,
    keep: Vec<best::Expr>,
    /// Cycles one call, or one way to the next arrival, may take.
    cycles: u64,
    /// The bytes `step call … until changes` compares, in order, none twice.
    watched: Vec<(u16, u32)>,
}

/// A file no bigger than what it can be.
fn read_up_to(p: &Path, max: u64) -> Result<Vec<u8>, String> {
    let v = crate::files::read(p, max, "").map_err(|e| e.to_string())?;
    if v.len() as u64 > max { Err(format!("more than {max} bytes, too big")) } else { Ok(v) }
}

/// A label or number, with `+N`: `lv_start+2`.
fn address(text: &str, labels: &Labels) -> Result<u16, String> {
    let t = text.trim();
    if let Some(a) = labels.address(t) {
        return Ok(a);
    }
    if let Some((l, n)) = t.rsplit_once('+')
        && let (Some(a), Some(n)) = (labels.address(l.trim()), number(n))
    {
        return u16::try_from(a as u64 + n as u64).map_err(|_| format!("{t} is past $ffff"));
    }
    Err(format!("no label or address: {t:?}"))
}

fn number(t: &str) -> Option<u32> {
    let t = t.trim();
    match (t.strip_prefix('$').or_else(|| t.strip_prefix("0x")), t.strip_prefix('%')) {
        (Some(h), _) => u32::from_str_radix(h, 16).ok(),
        (_, Some(b)) => u32::from_str_radix(b, 2).ok(),
        _ => t.parse().ok(),
    }
}

/// `$1f`, `31`, `%11111`, a label's value (`ST_DEAD`, `<map`, `>map`), or `[ADDR]`.
fn value(text: &str, labels: &Labels) -> Result<Value, String> {
    let t = text.trim();
    if let Some(a) = t.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
        return Ok(Value::At(address(a, labels)?));
    }
    if let Some(l) = t.strip_prefix('<') {
        return Ok(Value::Number(address(l, labels)? as u8));
    }
    if let Some(l) = t.strip_prefix('>') {
        return Ok(Value::Number((address(l, labels)? >> 8) as u8));
    }
    let n = match number(t) {
        Some(n) => n,
        None => labels.addr(t).ok_or_else(|| format!("no number or label: {t:?}"))? as u32,
    };
    u8::try_from(n).map(Value::Number).map_err(|_| format!("{t} is no byte (what stands at an address is [{t}])"))
}

/// `ADDR[:COUNT]`.
fn range(text: &str, labels: &Labels) -> Result<(u16, u32), String> {
    let (a, n) = counted(text, labels)?;
    if n > 0x10000 - a as u32 {
        return Err(format!("{text} goes past $ffff"));
    }
    Ok((a, n))
}

/// The same where COUNT is not bytes but arrivals.
fn counted(text: &str, labels: &Labels) -> Result<(u16, u32), String> {
    let (a, n) = match text.split_once(':') {
        Some((a, n)) => (a, number(n).filter(|&n| n > 0).ok_or_else(|| format!("no count: {n:?}"))?),
        None => (text, 1),
    };
    Ok((address(a, labels)?, n))
}

fn condition(text: &str, labels: &Labels) -> Result<Condition, String> {
    let test = |t: &str| {
        let t = t.trim();
        if let Some(r) = t.strip_prefix("changes ") {
            let (a, n) = range(r.trim(), labels)?;
            return Ok(Test::Changes(a, n));
        }
        // the two-character ones first
        for (s, op) in [("!=", Op::Ne), ("<=", Op::Le), (">=", Op::Ge), ("=", Op::Eq), ("<", Op::Lt), (">", Op::Gt)] {
            if let Some((l, r)) = t.split_once(s) {
                return Ok(Test::Compare(address(l, labels)?, op, value(r, labels)?));
            }
        }
        Err(format!("no condition: {t:?} (ADDR = VALUE, also != < <= > >=, or: changes ADDR[:N])"))
    };
    text.split('|').map(|all| all.split('&').map(test).collect()).collect()
}

/// `N` or `N-M` frames.
fn frames(text: &str) -> Result<(u32, u32), String> {
    let (lo, hi) = text.split_once('-').unwrap_or((text, text));
    match (number(lo), number(hi)) {
        (Some(lo), Some(hi)) if 0 < lo && lo <= hi && hi <= 100_000 => Ok((lo, hi)),
        _ => Err(format!("no number of frames (N, or N-M): {text:?}")),
    }
}

fn word(s: &str) -> (&str, &str) {
    let s = s.trim();
    s.split_once(char::is_whitespace).map_or((s, ""), |(a, b)| (a, b.trim()))
}

fn act(text: &str, labels: &Labels) -> Result<Act, String> {
    let (mut verb, mut rest) = word(text);
    // `a=1` as well as `a = 1`
    if let Some((r @ ("a" | "x" | "y"), _)) = verb.split_once('=') {
        (verb, rest) = (r, text.trim()[1..].trim());
    }
    Ok(match verb {
        "poke" => {
            let (l, r) = rest.split_once('=').ok_or("poke wants ADDR=VALUE[,VALUE] or ADDR+=VALUE")?;
            let (l, add) = l.trim().strip_suffix('+').map_or((l, false), |l| (l, true));
            Act::Poke {
                at: address(l, labels)?,
                bytes: r.split(',').map(|v| value(v, labels)).collect::<Result<_, _>>()?,
                add,
            }
        }
        "copy" => {
            let (from, to) = word(rest);
            let (from, len) = range(from, labels)?;
            let to = address(to, labels)?;
            if to as u32 + len > 0x10000 {
                return Err("copy goes past $ffff".into());
            }
            Act::Copy { from, to, len }
        }
        "call" => Act::Call(address(rest, labels)?),
        "a" | "x" | "y" => {
            let v = rest.strip_prefix('=').ok_or("a register wants: a = VALUE")?;
            Act::Register(verb.chars().next().unwrap(), value(v, labels)?)
        }
        _ => match crate::input::parse_action(text, labels)? {
            crate::input::Action::Disk(_) => return Err("the explorer has no drive to change disks in".into()),
            a => Act::Device(a),
        },
    })
}

impl Description {
    /// Read a description; files it names lie beside it, in `folder`.
    pub fn parse(text: &str, folder: &Path) -> Result<Description, String> {
        let mut d = Description {
            programs: vec![],
            labels: Labels::default(),
            whole_machine: false,
            real_chip: false,
            setup: vec![],
            start: None,
            start_script: String::new(),
            load: None,
            stride: Stride::Call { at: 0, until: vec![], max: 1 },
            inputs: vec![],
            state: vec![],
            auto: false,
            without: vec![],
            ignored: vec![],
            goal: vec![],
            lose: vec![],
            lose_names: vec![],
            score: vec![],
            keep: vec![],
            cycles: 100_000,
            watched: vec![],
        };
        let lines: Vec<(usize, &str, &str)> = text
            .lines()
            .enumerate()
            .map(|(n, l)| (n + 1, l.split('#').next().unwrap_or("")))
            .filter(|(_, l)| !l.trim().is_empty())
            .map(|(n, l)| (n, word(l).0, word(l).1))
            .collect();
        // (`type READY for 1` is a text there where no part has a length)
        let step_frames = lines.iter().any(|l| l.1 == "step" && word(l.2).0 == "frames");
        // labels first, wherever they stand
        for &(n, key, rest) in lines.iter().filter(|l| l.1 == "labels") {
            let err = |e: String| format!("line {n}: {key} {rest}: {e}");
            let text = read_up_to(&folder.join(rest), 16_000_000).map_err(err)?;
            d.labels = Labels::parse(&String::from_utf8_lossy(&text)).map_err(err)?;
        }
        let mut stride = None;
        let mut limit = false;
        for &(n, key, rest) in &lines {
            let err = |e: String| format!("line {n}: {key} {rest}: {e}");
            d.line(key, rest, folder, step_frames, &mut stride, &mut limit).map_err(err)?;
        }
        d.stride = stride.ok_or("no step line")?;
        if d.load.is_some() {
            if !d.whole_machine {
                return Err("load needs: machine c64".into());
            }
            if !d.programs.is_empty() || d.start.is_some() || !d.start_script.is_empty() {
                return Err("load takes the place of program, play and start".into());
            }
        } else if d.programs.is_empty() {
            return Err("no program line".into());
        }
        if d.inputs.is_empty() {
            return Err("no input line (a program that wants none: input run:)".into());
        }
        if d.goal.is_empty() {
            return Err("no goal line".into());
        }
        if let Stride::To { .. } | Stride::Frames(..) = d.stride
            && !d.whole_machine
        {
            return Err("step to ADDR and step frames N need: machine c64".into());
        }
        if !matches!(d.stride, Stride::Frames(..)) && d.inputs.iter().any(|i| i.frames.iter().any(|f| f.is_some())) {
            return Err("a part of an input lasts `for N` frames only with: step frames N".into());
        }
        if d.whole_machine {
            if matches!(d.stride, Stride::Call { .. }) {
                return Err("machine c64 needs: step to ADDR, or step frames N".into());
            }
            if d.start.is_none() && d.load.is_none() {
                return Err("machine c64 needs: start ADDR[:N], or load FILE".into());
            }
            if d.auto {
                return Err("state auto works in flat memory only".into());
            }
            if d.programs.len() > 1 {
                return Err("machine c64 takes one program".into());
            }
            if !limit {
                d.cycles = 50 * CYCLES_PER_FRAME;
            }
            let wrong = |a: &Act| matches!(a, Act::Call(_) | Act::Register(..));
            if d.setup.iter().chain(d.inputs.iter().flat_map(|i| i.parts.iter().flatten())).any(wrong) {
                return Err("call and a= x= y= work in flat memory only".into());
            }
        } else if d.inputs.iter().any(|i| i.parts.iter().flatten().any(|a| matches!(a, Act::Device(_)))) {
            return Err("joysticks and keys need: machine c64 (in flat memory, poke what the program reads)".into());
        } else if d.start.is_some() || !d.start_script.is_empty() {
            return Err("start and play need: machine c64 (in flat memory: setup)".into());
        }
        if d.state.is_empty() && !d.auto && d.score.is_empty() {
            return Err("no state line (for --best: no score line)".into());
        }
        let changes = |c: &Condition| c.iter().flatten().any(|t| matches!(t, Test::Changes(..)));
        if changes(&d.goal) || changes(&d.lose) || d.score.iter().any(|s| changes(&s.1)) || d.inputs.iter().any(|i| changes(&i.when)) {
            return Err("changes belongs into: step call … until".into());
        }
        let state = Marks::of(&d.state);
        if let Some(a) = d.ignored.iter().find(|&&a| state.has(a)) {
            return Err(format!("{} is both state and ignore", d.name(*a)));
        }
        d.watched = d.watched();
        Ok(d)
    }

    fn line(
        &mut self, key: &str, rest: &str, folder: &Path, step_frames: bool, stride: &mut Option<Stride>, limit: &mut bool,
    ) -> Result<(), String> {
        let labels = &self.labels;
        match key {
            "labels" => {}
            "program" => {
                if self.programs.len() == 256 {
                    return Err("more than 256 programs".into());
                }
                self.programs.push(read_up_to(&folder.join(rest), 65_538)?)
            }
            "machine" => {
                self.whole_machine = match rest {
                    "flat" => false,
                    "c64" => true,
                    _ => return Err("flat or c64".into()),
                }
            }
            "cpu" => {
                self.real_chip = match rest {
                    "real" => true,
                    "py65" => false,
                    _ => return Err("real or py65".into()),
                }
            }
            "setup" => {
                let a = act(rest, labels)?;
                self.setup.push(a);
            }
            "load" => {
                if self.load.is_some() {
                    return Err("a second load".into());
                }
                self.load = Some(read_up_to(&folder.join(rest), crate::state::MAX_BYTES)?);
            }
            "score" => {
                let (e, when) = match rest.split_once(" when ") {
                    Some((e, c)) => (e, condition(c, labels)?),
                    None => (rest, vec![]),
                };
                let e = best::Expr::parse(e, labels)?;
                self.score.push((e, when));
            }
            "keep" => {
                let e = best::Expr::parse_list(rest, labels)?;
                self.keep.extend(e);
            }
            "start" => {
                self.start = Some(counted(rest, labels)?);
            }
            "play" => {
                self.start_script += rest;
                self.start_script.push('\n');
            }
            "step" => {
                if stride.is_some() {
                    return Err("a second step".into());
                }
                let (verb, rest) = word(rest);
                *stride = Some(match verb {
                    "call" => {
                        let (rest, max) = match rest.rsplit_once(" max ") {
                            Some((r, m)) => (r, number(m).filter(|&m| m > 0).ok_or("max wants a number")?),
                            None => (rest, 1000),
                        };
                        match rest.split_once(" until ") {
                            Some((a, c)) => {
                                Stride::Call { at: address(a, labels)?, until: condition(c, labels)?, max }
                            }
                            None => Stride::Call { at: address(rest, labels)?, until: vec![], max: 1 },
                        }
                    }
                    "to" => {
                        let (at, times) = counted(rest, labels)?;
                        Stride::To { at, times }
                    }
                    "frames" => {
                        let (lo, hi) = frames(rest)?;
                        Stride::Frames(lo, hi)
                    }
                    _ => return Err("step call ADDR [until CONDITION [max N]], step to ADDR[:N], or step frames N[-M]".into()),
                });
            }
            "input" => {
                let (head, acts) = rest.split_once(':').ok_or("input NAME [when CONDITION]: ACTION, ACTION")?;
                let (name, when) = match head.split_once(" when ") {
                    Some((n, c)) => (n, condition(c, labels)?),
                    None => (head, vec![]),
                };
                let name = name.trim().to_string();
                if name.is_empty() || name.contains(char::is_whitespace) {
                    return Err("an input's name is one word".into());
                }
                if self.inputs.iter().any(|i| i.name == name) {
                    return Err("a second input of this name".into());
                }
                if self.inputs.len() == 1 << 16 {
                    return Err("more than 65536 inputs".into());
                }
                let (mut parts, mut lasts) = (vec![], vec![]);
                let typed = |a: &str| word(a.rsplit(';').next().unwrap_or("")).0 == "type";
                for p in acts.split(" / ") {
                    // `joy2 fire for 4-8`
                    let (p, last) = match p.trim_end().rsplit_once("for ") {
                        // (not the end of a text: `type "for 1"`)
                        Some((a, n)) if (step_frames || !typed(a)) && !n.contains('"') && (a.is_empty() || a.ends_with(char::is_whitespace)) && n.starts_with(|c: char| c.is_ascii_digit()) => (a, Some(frames(n)?)),
                        _ => (p, None),
                    };
                    lasts.push(last);
                    parts.push(p.split(';').filter(|a| !a.trim().is_empty()).map(|a| act(a, labels)).collect::<Result<_, _>>()?);
                }
                self.inputs.push(Input { name, when, parts, frames: lasts });
            }
            "state" if rest == "auto" => self.auto = true,
            "state" | "ignore" => {
                for r in rest.split_whitespace() {
                    let (a, n) = range(r, labels)?;
                    let list = if key == "state" { &mut self.state } else { &mut self.ignored };
                    let there = Marks::of(list);
                    list.extend((a..=(a as u32 + n - 1) as u16).filter(|&a| !there.has(a)));
                }
            }
            "goal" => self.goal.extend(condition(rest, labels)?),
            "lose" => {
                self.lose.extend(condition(rest, labels)?);
                self.lose_names.extend(rest.split('|').map(|t| t.trim().to_string()));
            }
            "cycles" => {
                self.cycles = number(rest).filter(|&n| n > 0).ok_or("wants a number")? as u64;
                *limit = true;
            }
            _ => return Err("not one of: program labels machine cpu setup load start play step input state ignore goal lose score keep cycles".into()),
        }
        Ok(())
    }

    /// An address as the programmer calls it: `rnd ($2c)`, `cells+81 ($c051)`.
    pub fn name(&self, a: u16) -> String {
        let hex = if a < 256 { format!("${a:02x}") } else { format!("${a:04x}") };
        if a < 256 {
            // a constant of the same value can stand there too: up to three names
            let all: Vec<&str> = self.labels.all_at(a).take(3).collect();
            return if all.is_empty() { hex } else { format!("{} ({hex})", all.join("/")) };
        }
        match self.labels.names().take_while(|n| n.0 <= a).last() {
            Some((b, n)) if b == a => format!("{n} ({hex})"),
            Some((b, n)) if a - b < 1024 && b >= 256 => format!("{n}+{} ({hex})", a - b),
            _ => hex,
        }
    }

    pub fn is_flat(&self) -> bool {
        !self.whole_machine
    }

    pub fn input_names(&self) -> Vec<&str> {
        self.inputs.iter().map(|i| i.name.as_str()).collect()
    }

    /// Leave a byte out of the described state (to see whether the checks notice), also out
    /// of what `state auto` finds.
    pub fn forget(&mut self, addr: &str) -> Result<(), String> {
        let (a, n) = range(addr, &self.labels)?;
        let before = self.state.len();
        self.state.retain(|&s| s < a || (s - a) as u32 >= n);
        self.without.extend(a..=(a as u32 + n - 1) as u16);
        if self.state.len() == before && !self.auto { Err(format!("{addr} is not in the state")) } else { Ok(()) }
    }
}

// ---- the two machines ---------------------------------------------------------------

/// A bit for every address.
#[derive(Clone)]
struct Marks(Box<[u64; 1024]>);

impl Marks {
    fn new() -> Marks {
        Marks(Box::new([0; 1024]))
    }
    #[inline]
    fn has(&self, a: u16) -> bool {
        self.0[a as usize >> 6] >> (a & 63) & 1 != 0
    }
    #[inline]
    fn set(&mut self, a: u16) {
        self.0[a as usize >> 6] |= 1 << (a & 63);
    }
    fn clear(&mut self, a: u16) {
        self.0[a as usize >> 6] &= !(1 << (a & 63));
    }
    fn of(list: &[u16]) -> Marks {
        let mut m = Marks::new();
        list.iter().for_each(|&a| m.set(a));
        m
    }
    fn add(&mut self, o: &Marks) {
        self.0.iter_mut().zip(o.0.iter()).for_each(|(a, b)| *a |= b);
    }
    fn both(&self, o: &Marks) -> Vec<u16> {
        (0..=0xffffu16).filter(|&a| self.has(a) && o.has(a)).collect()
    }
}

const TRAP: u16 = 0xfff0;
/// What a call in `setup` may take.
const SETUP_CYCLES: u64 = 100_000_000;

/// 64K of memory that remembers what a step did to it.
#[derive(Clone)]
struct Flat {
    mem: Box<[u8; 0x10000]>,
    /// As each call finds it.
    cpu: Mpu,
    /// What stood where, before each write of this step.
    log: Vec<(u16, u8)>,
    /// The step in which an address was last written.
    written: Box<[u32; 0x10000]>,
    step: u32,
    /// The instruction now running, and for each address the first that read it.
    pc: u16,
    reader: Box<[u16; 0x10000]>,
    /// Read in a step before that step wrote it; left changed by a step.
    read: Marks,
    changed: Marks,
    /// The search's edge being tried, and in which each mark was made (true: `read`).
    edge: usize,
    made: Vec<(usize, bool, u16)>,
}

impl Flat {
    fn next_step(&mut self) {
        self.log.clear();
        self.step += 1;
        if self.step == u32::MAX {
            self.written.fill(0);
            self.step = 1;
        }
    }

    #[inline]
    fn mark_read(&mut self, a: u16) {
        if self.written[a as usize] != self.step && !self.read.has(a) {
            self.read.set(a);
            self.made.push((self.edge, true, a));
            self.reader[a as usize] = self.pc;
        }
    }
}

impl Bus for Flat {
    #[inline]
    fn read(&mut self, a: u16) -> u8 {
        self.mark_read(a);
        self.mem[a as usize]
    }
    #[inline]
    fn write(&mut self, a: u16, v: u8) {
        self.log.push((a, self.mem[a as usize]));
        self.written[a as usize] = self.step;
        self.mem[a as usize] = v;
    }
}

const BLOCK: usize = 64;

/// A saved machine: the blocks that differ from the start's.
type Delta = Box<[(u32, [u8; BLOCK])]>;

#[derive(Clone)]
struct Whole {
    now: C64,
    /// The state all of a node's inputs start from.
    here: C64,
    start: C64,
    start_bytes: std::sync::Arc<Vec<u8>>,
    roms: Roms,
}

#[derive(Clone)]
enum Machine {
    Flat(Box<Flat>),
    Whole(Box<Whole>),
}

/// The program at its start, ready for steps.
#[derive(Clone)]
struct World<'d> {
    d: &'d Description,
    m: Machine,
    before: Vec<u8>,
    /// Flat memory at the start, for [`best`]'s saved moments.
    origin: std::sync::Arc<Vec<u8>>,
    /// Frames each part of the last step really took: a transfer of the RAM expansion halts
    /// the CPU, also past the frame where a part should end.
    lasted: Vec<u32>,
    /// How many parts of its input that was.
    played: usize,
}

impl<'d> World<'d> {
    fn new(d: &'d Description) -> Result<World<'d>, String> {
        if d.whole_machine {
            let roms = Roms::find().map_err(|e| e.to_string())?;
            let (mut m, mut script) = d.power_on(&d.start_script, &roms)?;
            if script.changes_disks() {
                return Err("the explorer has no drive to change disks in".into());
            }
            if let Some((at, n)) = d.start {
                script.wait_for_arrival(at, n as u64);
            }
            let end = m.bus.clock + 600 * 50 * CYCLES_PER_FRAME;
            loop {
                script.poll(&mut m);
                if script.waiting().is_none() {
                    break;
                }
                if m.cpu.jammed || m.bus.clock > end {
                    let why = if m.cpu.jammed { "the CPU jammed" } else { "10 minutes went by" };
                    let wait = script.waiting().map_or(String::new(), |w| format!(", still waiting for {w}"));
                    return Err(format!("the start was not reached: {why}{wait}"));
                }
                m.step();
            }
            if d.load.is_none() && !script.done() {
                return Err("the start comes before the last line of play".into());
            }
            let mut w = World {
                d,
                m: Machine::Whole(Box::new(Whole {
                    now: m.clone(),
                    here: m.clone(),
                    start: m,
                    start_bytes: Default::default(),
                    roms,
                })),
                before: vec![],
                origin: Default::default(),
                lasted: vec![],
                played: 0,
            };
            w.acts(&d.setup, SETUP_CYCLES)?;
            if let Machine::Whole(w) = &mut w.m {
                w.start = w.now.clone();
                w.here = w.now.clone();
                w.start_bytes = std::sync::Arc::new(w.now.save_state());
            }
            return Ok(w);
        }
        let mut mem = Box::new([0u8; 0x10000]);
        for p in &d.programs {
            let at = p.first_chunk::<2>().map(|b| u16::from_le_bytes(*b) as usize).ok_or("the program is empty")?;
            let to = at + p.len() - 2;
            mem.get_mut(at..to).ok_or("the program goes past $ffff")?.copy_from_slice(&p[2..]);
        }
        let f = Flat {
            cpu: Mpu::new(&mut *mem),
            mem,
            log: vec![],
            written: Box::new([0; 0x10000]),
            step: 1,
            pc: 0,
            reader: Box::new([0; 0x10000]),
            read: Marks::new(),
            changed: Marks::new(),
            edge: 0,
            made: vec![],
        };
        let mut w = World { d, m: Machine::Flat(Box::new(f)), before: vec![], origin: Default::default(), lasted: vec![], played: 0 };
        w.acts(&d.setup, SETUP_CYCLES).map_err(|e| format!("setup: {e}"))?;
        if let Machine::Flat(f) = &mut w.m {
            f.log.clear();
            f.read = Marks::new();
            f.made.clear();
            f.step += 1;
        }
        Ok(w)
    }

    fn mem(&self) -> &[u8; 0x10000] {
        match &self.m {
            Machine::Flat(f) => &f.mem,
            Machine::Whole(w) => &w.now.bus.ram,
        }
    }

    fn peek(&mut self, a: u16) -> u8 {
        if let Machine::Flat(f) = &mut self.m {
            f.mark_read(a);
        }
        self.mem()[a as usize]
    }

    fn poke(&mut self, a: u16, v: u8) {
        match &mut self.m {
            Machine::Flat(f) => f.write(a, v),
            Machine::Whole(w) => w.now.bus.poke(a, v),
        }
    }

    fn value(&mut self, v: Value) -> u8 {
        match v {
            Value::Number(n) => n,
            Value::At(a) => self.peek(a),
        }
    }

    fn holds(&mut self, c: &Condition) -> bool {
        if let Machine::Flat(f) = &mut self.m {
            f.pc = TRAP;
        }
        c.iter().any(|all| {
            all.iter().all(|t| match *t {
                Test::Compare(a, op, v) => {
                    let (l, r) = (self.peek(a), self.value(v));
                    match op {
                        Op::Eq => l == r,
                        Op::Ne => l != r,
                        Op::Lt => l < r,
                        Op::Le => l <= r,
                        Op::Gt => l > r,
                        Op::Ge => l >= r,
                    }
                }
                Test::Changes(a, n) => {
                    let mut i = 0;
                    // where this test's bytes lie in `before`
                    for &(b, m) in &self.d.watched {
                        if a >= b && a as u32 - (b as u32) < m {
                            i += (a - b) as usize;
                            break;
                        }
                        i += m as usize;
                    }
                    (0..n).any(|k| self.peek((a as u32 + k) as u16) != self.before[i + k as usize])
                }
            })
        })
    }

    /// The registers go in as `acts` leaves them.
    fn call(&mut self, at: u16, regs: [u8; 3], max: u64) -> Result<(), String> {
        let real = self.d.real_chip;
        let Machine::Flat(f) = &mut self.m else { unreachable!() };
        let mut cpu = f.cpu.clone();
        cpu.real_chip = real;
        [cpu.a, cpu.x, cpu.y] = regs;
        cpu.sp = 0xfd;
        f.pc = at;
        f.write(0x1fe, (TRAP - 1) as u8);
        f.write(0x1ff, ((TRAP - 1) >> 8) as u8);
        cpu.pc = at;
        let from = cpu.processor_cycles;
        loop {
            if cpu.pc == TRAP && cpu.sp == 0xff {
                return Ok(());
            }
            f.pc = cpu.pc;
            let op = f.mem[cpu.pc as usize];
            if op == 0 {
                return Err(format!("BRK at ${:04x}", cpu.pc));
            }
            if !real && tables::MNEMONIC[op as usize] == "???" {
                return Err(format!("undocumented opcode ${op:02x} at ${:04x} (add the line: cpu real)", cpu.pc));
            }
            cpu.step(&mut **f);
            if cpu.jammed {
                return Err(format!("the CPU jammed at ${:04x}", f.pc));
            }
            if cpu.processor_cycles - from > max {
                return Err(format!("not back after {max} cycles (at ${:04x})", cpu.pc));
            }
        }
    }

    fn acts(&mut self, acts: &[Act], max: u64) -> Result<[u8; 3], String> {
        let mut regs = [0; 3];
        for a in acts {
            match a {
                Act::Poke { at, bytes, add } => {
                    for (i, &v) in bytes.iter().enumerate() {
                        let a = at.wrapping_add(i as u16);
                        let v = self.value(v);
                        let v = if *add { self.peek(a).wrapping_add(v) } else { v };
                        self.poke(a, v);
                    }
                }
                Act::Copy { from, to, len } => {
                    for i in 0..*len {
                        let v = self.peek((*from as u32 + i) as u16);
                        self.poke((*to as u32 + i) as u16, v);
                    }
                }
                Act::Call(at) => self.call(*at, regs, max)?,
                Act::Register(r, v) => regs[(*r as u8 - if *r == 'a' { b'a' } else { b'w' }) as usize] = self.value(*v),
                Act::Device(d) => {
                    if let Machine::Whole(w) = &mut self.m {
                        d.apply(&mut w.now.bus);
                    }
                }
            }
        }
        Ok(regs)
    }

    /// One step with an input, from where the machine stands.
    fn step(&mut self, input: usize) -> Result<(), String> {
        self.step_with(input, |(shortest, _)| shortest)
    }

    /// The same; `frames` says how long a part is that may last from-to frames. Where the
    /// goal or a loss comes before the last part, the step ends there.
    fn step_with(&mut self, input: usize, mut frames: impl FnMut((u32, u32)) -> u32) -> Result<(), String> {
        let d = self.d;
        if let Machine::Flat(f) = &mut self.m {
            f.next_step();
        }
        self.lasted.clear();
        self.played = 0;
        for (part, lasts) in d.inputs[input].parts.iter().zip(&d.inputs[input].frames) {
            if self.played > 0 && kind(self) != Kind::Going {
                break;
            }
            self.played += 1;
            let regs = self.acts(part, d.cycles)?;
            match &d.stride {
                Stride::Call { at, until, max } => {
                    self.before.clear();
                    for &(a, n) in &d.watched {
                        for k in 0..n {
                            let v = self.peek((a as u32 + k) as u16);
                            self.before.push(v);
                        }
                    }
                    let mut n = 0;
                    loop {
                        self.call(*at, regs, d.cycles)?;
                        n += 1;
                        if until.is_empty() || self.holds(until) {
                            break;
                        }
                        if n == *max {
                            return Err(format!("the step's condition did not come true in {max} calls"));
                        }
                    }
                }
                Stride::To { at, times } => {
                    let Machine::Whole(w) = &mut self.m else { unreachable!() };
                    for _ in 0..*times {
                        w.now.run_to_next(*at, d.cycles)?;
                    }
                }
                Stride::Frames(lo, hi) => {
                    let Machine::Whole(w) = &mut self.m else { unreachable!() };
                    let from = w.now.bus.frame;
                    w.now.run_frames(frames(lasts.unwrap_or((*lo, *hi))) as u64);
                    self.lasted.push((w.now.bus.frame - from) as u32);
                    if w.now.cpu.jammed {
                        return Err(format!("the CPU jammed at ${:04x}", w.now.cpu.pc.wrapping_sub(1)));
                    }
                }
            }
        }
        Ok(())
    }

    /// Take the step back; if it `goes_on` from there, note what it left changed.
    fn back(&mut self, goes_on: bool) {
        match &mut self.m {
            Machine::Flat(f) => {
                let log = std::mem::take(&mut f.log);
                // the last write's value against what stood there first
                for &(a, old) in log.iter().rev() {
                    // (backwards: the first write of an address comes last)
                    f.written[a as usize] = 0;
                    f.log.push((a, f.mem[a as usize]));
                    f.mem[a as usize] = old;
                }
                for &(a, new) in &f.log {
                    if f.written[a as usize] == 0 {
                        f.written[a as usize] = u32::MAX;
                        if goes_on && new != f.mem[a as usize] && !f.changed.has(a) {
                            f.changed.set(a);
                            f.made.push((f.edge, false, a));
                        }
                    }
                }
                f.log.clear();
            }
            Machine::Whole(w) => w.now.clone_from(&w.here),
        }
    }

    /// What makes this a state of its own: the described bytes, and behind them whether it is
    /// the goal or lost. (That can hang on a byte the description leaves out. Without it here
    /// a winning step could look like a state known already, and be overlooked.)
    fn key(&self, kind: Kind, out: &mut Vec<u8>) {
        let mem = self.mem();
        out.clear();
        out.extend(self.d.state.iter().map(|&a| mem[a as usize]));
        out.push(kind as u8);
    }

    /// Go to a state of the search.
    fn enter(&mut self, key: &[u8], saved: Option<&best::Saved>) -> Result<(), String> {
        let bytes = saved.map(|s| self.all_of(s));
        match &mut self.m {
            Machine::Flat(f) => {
                for (&a, &v) in self.d.state.iter().zip(key) {
                    f.mem[a as usize] = v;
                }
            }
            Machine::Whole(w) => {
                w.here = C64::load_state(&bytes.expect("a saved machine"), w.roms.clone())?;
                w.now.clone_from(&w.here);
            }
        }
        Ok(())
    }

    /// None in flat memory: the state's own bytes are enough there.
    fn save(&mut self) -> Option<best::Saved> {
        matches!(self.m, Machine::Whole(_)).then(|| self.keep_it())
    }

    /// Back to the start, for a walk that takes nothing back.
    fn restart(&mut self, start: &World<'d>) {
        match (&mut self.m, &start.m) {
            (Machine::Flat(f), Machine::Flat(s)) => {
                f.mem.copy_from_slice(&*s.mem);
                f.log.clear();
            }
            (Machine::Whole(w), _) => w.now.clone_from(&w.start),
            _ => unreachable!(),
        }
    }
}

impl Description {
    /// The machine as the program starts, or as it was saved, and an input script from there.
    fn power_on(&self, script: &str, roms: &Roms) -> Result<(C64, Script), String> {
        let mut m;
        match &self.load {
            Some(bytes) => {
                m = C64::load_state(bytes, roms.clone()).map_err(|e| format!("load: {e}"))?;
                m.bus.sid.audio = None;
            }
            None => {
                m = C64::new(roms.clone());
                m.autostart_like_vice(&self.programs[0])?;
            }
        }
        Ok((m, Script::parse_with(script, false, &self.labels)?))
    }

    /// Can a step last longer or shorter (`frames N-M`)?
    pub fn has_ranges(&self) -> bool {
        let Stride::Frames(lo, hi) = self.stride else { return false };
        self.inputs.iter().flat_map(|i| &i.frames).any(|f| f.map_or(lo != hi, |(lo, hi)| lo != hi))
    }

    /// The bytes `until changes …` looks at.
    fn watched(&self) -> Vec<(u16, u32)> {
        let c: &[Vec<Test>] = match &self.stride {
            Stride::Call { until, .. } => until,
            _ => &[],
        };
        let changes = |t: &Test| if let Test::Changes(a, n) = *t { Some((a, n)) } else { None };
        let mut all: Vec<(u16, u32)> = c.iter().flatten().filter_map(changes).collect();
        all.sort_unstable();
        let mut v: Vec<(u16, u32)> = vec![];
        for (a, n) in all {
            match v.last_mut() {
                Some((b, m)) if a as u32 <= *b as u32 + *m => *m = (*m).max(a as u32 + n - *b as u32),
                _ => v.push((a, n)),
            }
        }
        v
    }
}

// ---- the states found ---------------------------------------------------------------

/// Every state once: only the bytes that ever differ from the start's are kept.
struct States {
    start: Vec<u8>,
    /// Which of the described bytes have a column, and the other way round.
    columns: Vec<u32>,
    column_of: Vec<u32>,
    width: usize,
    rows: Vec<u8>,
    n: usize,
    /// Open addressing; 0 = free, else state + 1.
    table: Vec<u32>,
}

fn mix(i: usize, v: u8) -> u64 {
    let mut x = ((i as u64) << 8 | v as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ x >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ x >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ x >> 31
}

impl States {
    fn new(start: &[u8]) -> States {
        States {
            start: start.to_vec(),
            columns: vec![],
            column_of: vec![u32::MAX; start.len()],
            width: 8,
            rows: vec![],
            n: 0,
            table: vec![0; 1 << 12],
        }
    }

    /// The same however many columns there are by now.
    fn hash(&self, key: &[u8]) -> u64 {
        let differing = key.iter().zip(&self.start).enumerate().filter(|(_, (k, s))| k != s);
        let h = differing.fold(0u64, |h, (i, (&k, _))| h.wrapping_add(mix(i, k)));
        h ^ h >> 32
    }

    fn row(&self, i: usize) -> &[u8] {
        &self.rows[i * self.width..(i + 1) * self.width]
    }

    fn is(&self, i: usize, key: &[u8]) -> bool {
        let row = self.row(i);
        // (a byte without a column stands at its start value in every row)
        key.iter().zip(&self.start).zip(&self.column_of).all(|((&k, &s), &c)| {
            if c == u32::MAX { k == s } else { row[c as usize] == k }
        })
    }

    fn get(&self, i: usize, key: &mut Vec<u8>) {
        key.clear();
        key.extend_from_slice(&self.start);
        let row = self.row(i);
        for (c, &k) in self.columns.iter().enumerate() {
            key[k as usize] = row[c];
        }
    }

    fn find(&self, key: &[u8]) -> Result<u32, usize> {
        let mask = self.table.len() - 1;
        let mut at = self.hash(key) as usize & mask;
        loop {
            match self.table[at] {
                0 => return Err(at),
                s if self.is(s as usize - 1, key) => return Ok(s - 1),
                _ => at = (at + 1) & mask,
            }
        }
    }

    fn add(&mut self, key: &[u8]) -> u32 {
        if (self.n + 1) * 3 > self.table.len() * 2 {
            let size = self.table.len() * 2;
            self.table.clear();
            self.table.resize(size, 0);
            let mut k = vec![];
            for i in 0..self.n {
                self.get(i, &mut k);
                let mut at = self.hash(&k) as usize & (size - 1);
                while self.table[at] != 0 {
                    at = (at + 1) & (size - 1);
                }
                self.table[at] = i as u32 + 1;
            }
        }
        for (i, &v) in key.iter().enumerate() {
            if v != self.start[i] && self.column_of[i] == u32::MAX {
                let c = self.columns.len();
                if c == self.width {
                    let old = self.width;
                    self.width = old + old.div_ceil(2).max(8);
                    let mut rows = vec![0; self.n * self.width];
                    for (r, o) in rows.chunks_mut(self.width).zip(self.rows.chunks(old)) {
                        r[..old].copy_from_slice(o);
                    }
                    self.rows = rows;
                }
                self.columns.push(i as u32);
                self.column_of[i] = c as u32;
                for r in self.rows.chunks_mut(self.width) {
                    r[c] = self.start[i];
                }
            }
        }
        let at = self.find(key).expect_err("a new state");
        self.rows.extend(self.columns.iter().map(|&k| key[k as usize]));
        self.n += 1;
        self.rows.resize(self.n * self.width, 0);
        self.table[at] = self.n as u32;
        self.n as u32 - 1
    }

    fn bytes(&self) -> usize {
        let lists = self.table.capacity() + self.columns.capacity() + self.column_of.capacity();
        self.rows.capacity() + self.start.capacity() + lists * 4
    }
}

// ---- the search ---------------------------------------------------------------------

/// Where to stop although the search is not over.
#[derive(Clone, Debug)]
pub struct Limits {
    pub states: usize,
    /// Bytes the search keeps (not the machines it works with). Looked at after each state,
    /// so what one state's inputs lead to can go beyond it; and what waits to be taken in
    /// comes on top: an eighth of it, or what one state's inputs lead to.
    pub memory: usize,
    /// Looked at before each state.
    pub seconds: f64,
    /// Stop at the first way to the goal.
    pub first: bool,
    /// Changes only the time (and which of several readers a `Suspect` names).
    pub threads: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { states: 20_000_000, memory: 2 << 30, seconds: f64::INFINITY, first: false, threads: 2 }
    }
}

/// Not a state: not tried yet, not allowed there (`when`), or the step failed.
const OPEN: u32 = u32::MAX;
const CLOSED: u32 = u32::MAX - 1;
const FAILED: u32 = u32::MAX - 2;
const LAST: u32 = FAILED - 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Going,
    Goal,
    Lost,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// Every state the description allows has been seen.
    Complete,
    FirstGoal,
    /// A limit; which.
    NotFinished(String),
}

/// A byte a step read before writing it, although some step had changed it.
#[derive(Clone, Debug)]
pub struct Suspect {
    pub addr: u16,
    /// The first instruction that read it; none: the description's own conditions.
    pub reader: Option<u16>,
    pub ignored: bool,
}

/// What a search found.
pub struct Search<'d> {
    d: &'d Description,
    start: World<'d>,
    states: States,
    parent: Vec<u32>,
    by: Vec<u16>,
    kind: Vec<Kind>,
    edges: Vec<u32>,
    /// States whose inputs have all been tried (the first ones; of the next some may be).
    expanded: usize,
    pub end: End,
    pub steps: u64,
    pub depth: usize,
    pub seconds: f64,
    pub peak_memory: usize,
    pub goals: usize,
    pub lost: usize,
    /// The first state found that is a goal.
    pub goal: Option<u32>,
    /// Steps that failed: how many, and the first (state, input, why).
    pub failed: usize,
    pub failure: Option<(u32, usize, String)>,
    pub suspects: Vec<Suspect>,
    /// Reads of $D000–$DFFF in flat memory, where no chips answer: (address, by whom).
    pub chip_reads: Vec<(u16, Option<u16>)>,
}

enum Found {
    Known(u32),
    New(Vec<u8>, Kind, Option<best::Saved>),
    Failed(String),
    Closed,
    /// The search can't go on here; its worker stopped.
    Error(String),
}

impl Found {
    fn bytes(&self) -> usize {
        size_of::<Found>()
            + match self {
                Found::New(key, _, saved) => key.len() + saved.as_ref().map_or(0, best::Saved::bytes),
                _ => 0,
            }
    }
}

/// Search; `progress` is told now and then: states, steps, depth.
pub fn search<'d>(
    d: &'d Description, limits: &Limits, mut progress: impl FnMut(usize, u64, usize),
) -> Result<Search<'d>, String> {
    if d.state.is_empty() && !d.auto {
        return Err("no state line (only --best does without)".into());
    }
    if d.has_ranges() {
        return Err("a step of N-M frames works with --best only: a complete search needs one length".into());
    }
    let t0 = Instant::now();
    let mut start = World::new(d)?;
    let first = kind(&mut start);
    let mut key = vec![];
    start.key(first, &mut key);
    let inputs = d.inputs.len();
    let mut s = Search {
        d,
        states: States::new(&key),
        start,
        parent: vec![OPEN],
        by: vec![0],
        kind: vec![first],
        edges: vec![OPEN; inputs],
        expanded: 0,
        end: End::Complete,
        steps: 0,
        depth: 0,
        seconds: 0.0,
        peak_memory: 0,
        goals: (first == Kind::Goal) as usize,
        lost: (first == Kind::Lost) as usize,
        goal: (first == Kind::Goal).then_some(0),
        failed: 0,
        failure: None,
        suspects: vec![],
        chip_reads: vec![],
    };
    s.states.add(&key);
    if let Machine::Flat(f) = &mut s.start.m {
        f.made.clear(); // what the start itself read stays marked
    }
    let saved = s.start.save();
    let mut saved_bytes = saved.as_ref().map_or(0, best::Saved::bytes);
    // the machines of the states not yet expanded
    let mut queue = std::collections::VecDeque::from([saved]);
    let threads = limits.threads.max(1);
    let mut workers: Vec<World> = (0..threads).map(|_| s.start.clone()).collect();
    let share = if d.whole_machine { 8 } else { 256 };
    let mut layer_end = 1;
    let mut told = Instant::now();
    let mut largest = 0; // saved machine
    let late = || t0.elapsed().as_secs_f64() >= limits.seconds;
    if first == Kind::Goal && limits.first {
        s.end = End::FirstGoal;
    }
    while s.end == End::Complete && s.expanded < s.states.n {
        if s.expanded == layer_end {
            layer_end = s.states.n;
            s.depth += 1;
        }
        let from = s.expanded;
        // what waits to be taken in should stay small beside the memory allowed
        let one = inputs * (size_of::<Found>() + key.len() + largest);
        let to = layer_end.min(from + (threads * share).min(limits.memory / 8 / one).max(1));
        let known = &s;
        let queued = &queue;
        let per = (to - from).div_ceil(threads);
        let found: Vec<Vec<Found>> = std::thread::scope(|scope| {
            let handles: Vec<_> = workers
                .iter_mut()
                .enumerate()
                .map(|(t, w)| {
                    let mine = (from + t * per).min(to)..(from + (t + 1) * per).min(to);
                    scope.spawn(move || known.expand(w, mine, |i| queued[i - from].as_ref(), late))
                })
                .collect();
            handles.into_iter().map(|h| h.join().expect("a worker")).collect()
        });
        let pending: usize = found.iter().flatten().map(Found::bytes).sum();
        // In the order of the states, whoever worked on them: so nothing hangs on the number
        // of threads. A worker whose time was up leaves states out.
        let mut results = found.into_iter().enumerate().flat_map(|(t, f)| {
            let first = (from + t * per).min(to) * inputs;
            f.into_iter().enumerate().map(move |(k, f)| (first + k, f))
        });
        let mut i = from * inputs;
        while s.end == End::Complete && i < to * inputs {
            let state = i / inputs;
            let end = i + inputs;
            while i < end {
                let Some((_, f)) = results.next().filter(|r| r.0 == i) else {
                    s.end = End::NotFinished(format!("{:.0} seconds", limits.seconds));
                    break;
                };
                let to = match f {
                    Found::Error(why) => return Err(why),
                    Found::Closed => CLOSED,
                    Found::Known(n) => {
                        s.steps += 1;
                        n
                    }
                    Found::Failed(why) => {
                        s.steps += 1;
                        s.failed += 1;
                        s.failure.get_or_insert(((i / inputs) as u32, i % inputs, why));
                        FAILED
                    }
                    Found::New(key, kind, delta) => {
                        s.steps += 1;
                        match s.states.find(&key) {
                            Ok(n) => n, // new to its worker, but found by another meanwhile
                            Err(_) if s.states.n >= limits.states.min(LAST as usize) => {
                                s.end = End::NotFinished(format!("{} states", s.states.n));
                                break;
                            }
                            Err(_) => {
                                let n = s.states.add(&key);
                                s.parent.push((i / inputs) as u32);
                                s.by.push((i % inputs) as u16);
                                s.kind.push(kind);
                                s.edges.resize(s.states.n * inputs, OPEN);
                                s.goals += (kind == Kind::Goal) as usize;
                                s.lost += (kind == Kind::Lost) as usize;
                                if kind == Kind::Goal {
                                    s.goal.get_or_insert(n);
                                }
                                let bytes = delta.as_ref().map_or(0, best::Saved::bytes);
                                saved_bytes += bytes;
                                largest = largest.max(bytes);
                                queue.push_back(delta);
                                if kind == Kind::Goal && limits.first {
                                    s.end = End::FirstGoal;
                                }
                                n
                            }
                        }
                    }
                };
                s.edges[i] = to;
                i += 1;
                if s.end != End::Complete {
                    break;
                }
            }
            if i == end {
                s.expanded = state + 1;
                if let Some(d) = queue.pop_front().flatten() {
                    saved_bytes -= d.bytes();
                }
            }
            let memory =
                s.states.bytes() + s.parent.capacity() * 7 + s.edges.capacity() * 4 + queue.len() * 16 + saved_bytes;
            s.peak_memory = s.peak_memory.max(memory + pending);
            if memory >= limits.memory && s.end == End::Complete && s.expanded < s.states.n {
                s.end = End::NotFinished(format!("{} MB", memory >> 20));
            }
        }
        if i < to * inputs {
            // the reads and changes of the steps taken in, and of no others
            workers.iter_mut().for_each(|w| w.unmark_from(i));
        }
        if told.elapsed().as_secs() >= 5 {
            told = Instant::now();
            progress(s.states.n, s.steps, s.depth);
        }
    }
    s.seconds = t0.elapsed().as_secs_f64();
    s.look_at_reads(&workers);
    Ok(s)
}

/// [`search`], and with `state auto` again with every byte that turned out to matter.
/// Gives the description as completed; `told` hears of each round. The limits hold for all
/// rounds together; where they end it early, a search with what it gives still names what
/// is missing.
pub fn complete(d: &Description, limits: &Limits, mut told: impl FnMut(&[u16])) -> Result<Description, String> {
    let mut d = d.clone();
    // short looks first: a missing byte mostly shows at once
    let mut states = limits.states.min(200);
    let t0 = Instant::now();
    while d.auto {
        let seconds = (limits.seconds - t0.elapsed().as_secs_f64()).max(0.0);
        let look = Limits { states, first: false, seconds, ..limits.clone() };
        let (new, over) = {
            let s = search(&d, &look, |_, _, _| {})?;
            let new: Vec<u16> =
                s.suspects.iter().filter(|s| !s.ignored && !d.without.contains(&s.addr)).map(|s| s.addr).collect();
            // (fewer states than allowed: the time or the memory was up)
            (new, s.end == End::Complete || s.len() < states || states >= limits.states)
        };
        if !new.is_empty() {
            told(&new);
            d.state.extend(new);
        } else if over {
            break;
        } else {
            states = (states * 8).min(limits.states);
        }
    }
    Ok(d)
}

fn kind(w: &mut World) -> Kind {
    let d = w.d;
    if w.holds(&d.goal) {
        Kind::Goal
    } else if w.holds(&d.lose) {
        Kind::Lost
    } else {
        Kind::Going
    }
}

impl<'d> Search<'d> {
    fn expand<'a>(
        &self, w: &mut World<'d>, mine: std::ops::Range<usize>, saved: impl Fn(usize) -> Option<&'a best::Saved>,
        late: impl Fn() -> bool,
    ) -> Vec<Found> {
        let mut out = Vec::with_capacity(mine.len() * self.d.inputs.len());
        let mut key = vec![];
        for i in mine {
            if late() {
                break;
            }
            if self.kind[i] != Kind::Going {
                out.extend(self.d.inputs.iter().map(|_| Found::Closed));
                continue;
            }
            self.states.get(i, &mut key);
            if let Err(why) = w.enter(&key, saved(i)) {
                out.push(Found::Error(why));
                return out;
            }
            for n in 0..self.d.inputs.len() {
                if let Machine::Flat(f) = &mut w.m {
                    f.edge = i * self.d.inputs.len() + n;
                }
                if !w.may(n) {
                    out.push(Found::Closed);
                    continue;
                }
                let mut goes_on = false;
                out.push(match w.step(n) {
                    Err(why) => Found::Failed(why),
                    Ok(()) => {
                        let kind = kind(w);
                        goes_on = kind == Kind::Going;
                        w.key(kind, &mut key);
                        match self.states.find(&key) {
                            Ok(n) => Found::Known(n),
                            Err(_) => Found::New(key.clone(), kind, w.save()),
                        }
                    }
                });
                w.back(goes_on);
            }
        }
        out
    }

    fn look_at_reads(&mut self, workers: &[World]) {
        let (mut read, mut changed) = (Marks::new(), Marks::new());
        let flats = || workers.iter().filter_map(|w| if let Machine::Flat(f) = &w.m { Some(f) } else { None });
        for f in flats() {
            read.add(&f.read);
            changed.add(&f.changed);
        }
        let reader = |a: u16| flats().find(|f| f.read.has(a)).map(|f| f.reader[a as usize]).filter(|&r| r != TRAP);
        let described: std::collections::HashSet<u16> = self.d.state.iter().copied().collect();
        self.suspects = read
            .both(&changed)
            .into_iter()
            .filter(|a| !described.contains(a))
            .map(|addr| Suspect { addr, reader: reader(addr), ignored: self.d.ignored.contains(&addr) })
            .collect();
        self.chip_reads = (0xd000..0xe000).filter(|&a| read.has(a)).map(|a| (a, reader(a))).collect();
    }

    pub fn len(&self) -> usize {
        self.states.n
    }

    pub fn is_empty(&self) -> bool {
        self.states.n == 0
    }

    /// The bytes that make up a state.
    pub fn described(&self) -> &[u16] {
        &self.d.state
    }

    /// The inputs that lead from the start to a state: a shortest way.
    pub fn way(&self, mut state: u32) -> Vec<usize> {
        let mut v = vec![];
        while self.parent[state as usize] != OPEN {
            v.push(self.by[state as usize] as usize);
            state = self.parent[state as usize];
        }
        v.reverse();
        v
    }

    /// Is no way shorter than this one to a state? Not if a step failed that could have been
    /// on a shorter one.
    pub fn is_shortest(&self, state: u32) -> bool {
        self.failure.as_ref().is_none_or(|(from, ..)| self.way(*from).len() + 1 >= self.way(state).len())
    }

    /// After a complete search: for every state, whether a way leads from it to the goal.
    fn alive(&self) -> Vec<bool> {
        let n = self.states.n;
        let inputs = self.d.inputs.len();
        let mut alive: Vec<bool> = self.kind.iter().map(|&k| k == Kind::Goal).collect();
        // steps lead mostly to later states: from the back, until nothing changes
        let mut again = true;
        while again {
            again = false;
            for i in (0..n).rev() {
                if !alive[i] && self.edges[i * inputs..][..inputs].iter().any(|&e| e <= LAST && alive[e as usize]) {
                    alive[i] = true;
                    again = true;
                }
            }
        }
        alive
    }

    /// After a complete search: the states that are not lost yet but from which no way
    /// leads to the goal, how many and the first (its last input was the mistake). Where
    /// steps failed it can't be known: a way might go on behind one.
    pub fn dead_ends(&self) -> (usize, Option<u32>) {
        let alive = self.alive();
        let mut dead = (0..self.states.n).filter(|&i| !alive[i] && self.kind[i] == Kind::Going);
        let first = dead.next();
        (first.is_some() as usize + dead.count(), first.map(|i| i as u32))
    }
}

impl World<'_> {
    /// Take back the marks first made in this edge of the search or a later one.
    fn unmark_from(&mut self, edge: usize) {
        let Machine::Flat(f) = &mut self.m else { return };
        while let Some((_, read, a)) = f.made.pop_if(|m| m.0 >= edge) {
            if read { f.read.clear(a) } else { f.changed.clear(a) }
        }
    }

    fn may(&mut self, input: usize) -> bool {
        let d = self.d;
        let when = &d.inputs[input].when;
        if let Machine::Flat(f) = &mut self.m {
            // what `when` looks at counts as read
            f.next_step();
        }
        when.is_empty() || self.holds(when)
    }
}

// ---- the check by walking -----------------------------------------------------------

/// Two ways to what the description takes for one state, after which the same input led to
/// different ones.
#[derive(Clone, Debug)]
pub struct Miss {
    pub way: Vec<usize>,
    pub other_way: Vec<usize>,
    pub input: usize,
    /// What differed after it: described bytes (address, one, other); empty: goal or lost
    /// differed, or the input failed or was not allowed (`when`) in one of the two.
    pub differs: Vec<(u16, u8, u8)>,
    /// The bytes responsible: with these alone carried over, the second does as the first.
    pub because: Vec<u16>,
    /// If no RAM byte is: what else differed in the machine (r65's names).
    pub outside: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Walked {
    pub walks: usize,
    pub steps: u64,
    /// Of the walks: those that went on from a state reached in two ways.
    pub merges: usize,
    pub miss: Option<Miss>,
}

/// xorshift64*: the same walks every time.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) as u128 * n as u128) >> 64) as usize
    }
}

/// What an input does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Outcome {
    /// `when` does not hold.
    Closed,
    Failed,
    To(Vec<u8>),
}

impl<'d> Search<'d> {
    /// Play the way to a state from the start, without taking anything back, and compare
    /// with the search at each step, also which inputs are allowed there. None: all as in
    /// the search. (What the way comes to: [`Search::play`].)
    pub fn replay(&self, state: u32) -> Result<Option<Miss>, String> {
        let mut w = self.start.clone();
        let (mut at, mut done) = (0, vec![]);
        for input in self.way(state) {
            if let Some(miss) = self.allowed(&mut w, at, &done)? {
                return Ok(Some(miss));
            }
            match self.follow(&mut w, at, input, &mut done)? {
                Ok(to) => at = to,
                Err(miss) => return Ok(Some(miss)),
            }
        }
        Ok(None)
    }

    /// What the search says of an input in a state it has expanded.
    fn expected(&self, at: usize, input: usize) -> Outcome {
        match self.edges[at * self.d.inputs.len() + input] {
            CLOSED => Outcome::Closed,
            to if to > LAST => Outcome::Failed,
            to => {
                let mut key = vec![];
                self.states.get(to as usize, &mut key);
                Outcome::To(key)
            }
        }
    }

    /// A walk stands at a state: is every input allowed or not as the search found it?
    fn allowed(&self, w: &mut World<'d>, at: usize, done: &[usize]) -> Result<Option<Miss>, String> {
        let inputs = self.d.inputs.len();
        let edges = &self.edges[at * inputs..][..inputs];
        for (n, &edge) in edges.iter().enumerate().filter(|e| *e.1 != OPEN) {
            if !self.d.inputs[n].when.is_empty() && w.may(n) != (edge != CLOSED) {
                return Ok(Some(self.explain(w.clone_if_whole(), done, at as u32, n)?));
            }
        }
        Ok(None)
    }

    /// One step of a walk that stands at a state: does this input lead where the search
    /// says? Then that is the new state.
    fn follow(
        &self, w: &mut World<'d>, at: usize, input: usize, done: &mut Vec<usize>,
    ) -> Result<Result<usize, Miss>, String> {
        let before = w.clone_if_whole();
        if w.outcome(input) != self.expected(at, input) {
            return Ok(Err(self.explain(before, done, at as u32, input)?));
        }
        done.push(input);
        Ok(Ok(self.edges[at * self.d.inputs.len() + input] as usize))
    }

    /// Play about `steps` steps of random ways through what the search found, from the
    /// start and without taking anything back, and compare with the graph at each. Ways
    /// that join two paths are preferred: there a byte left out shows.
    pub fn walks(&self, steps: u64) -> Result<Walked, String> {
        let inputs = self.d.inputs.len();
        let mut w = self.start.clone();
        let mut r = Random(0x5eed_1234_5678_9abd);
        let mut out = Walked::default();
        let mut tried = 0; // (a way can turn out to have no step)
        while out.steps < steps && tried < steps && self.expanded > 0 {
            tried += 1;
            // an edge that leads to a state first reached another way
            let mut edge = r.below(self.expanded * inputs);
            let mut merges = false;
            for _ in 0..200 {
                let to = self.edges[edge];
                let from = edge / inputs;
                if to <= LAST
                    && self.kind[to as usize] == Kind::Going
                    && (to as usize) < self.expanded
                    && (self.parent[to as usize], self.by[to as usize] as usize) != (from as u32, edge % inputs)
                {
                    merges = true;
                    break;
                }
                edge = r.below(self.expanded * inputs);
            }
            let mut way = self.way((edge / inputs) as u32);
            way.push(edge % inputs);
            w.restart(&self.start);
            let mut at = 0usize;
            let mut done = vec![];
            let more = way.len() + 8 + r.below(2 * self.depth.max(8));
            for n in 0..more {
                // (before looking for a way on: where the search saw none there may be one)
                if let Some(miss) = self.allowed(&mut w, at, &done)? {
                    out.walks += 1;
                    out.miss = Some(miss);
                    return Ok(out);
                }
                let input = match way.get(n) {
                    Some(&i) => i,
                    None => {
                        let open = |i: &usize| self.edges[at * inputs + i] <= LAST;
                        let can: Vec<usize> = (0..inputs).filter(open).collect();
                        if can.is_empty() {
                            break;
                        }
                        can[r.below(can.len())]
                    }
                };
                let to = self.edges[at * inputs + input];
                if to > LAST {
                    break;
                }
                out.steps += 1;
                match self.follow(&mut w, at, input, &mut done)? {
                    Ok(to) => at = to,
                    Err(miss) => {
                        out.walks += 1;
                        out.miss = Some(miss);
                        return Ok(out);
                    }
                }
                // the first step behind the edge chosen
                out.merges += (merges && n == way.len()) as usize;
                if at >= self.expanded || self.kind[at] != Kind::Going {
                    break;
                }
            }
            out.walks += 1;
        }
        Ok(out)
    }

    /// Which bytes make the difference between the state as walked to and as the search
    /// knows it?
    fn explain(&self, walked: Option<World<'d>>, done: &[usize], at: u32, input: usize) -> Result<Miss, String> {
        let play = |way: &[usize]| {
            let mut w = self.start.clone();
            for &i in way {
                w.may(i); // (as the walk did it)
                w.step(i)?;
            }
            Ok::<_, String>(w)
        };
        let walked = match walked {
            Some(w) => w,
            None => play(done)?,
        };
        let other_way = self.way(at);
        let mut known = match &walked.m {
            Machine::Whole(_) => play(&other_way)?,
            Machine::Flat(_) => {
                let mut w = self.start.clone();
                let mut key = vec![];
                self.states.get(at as usize, &mut key);
                w.enter(&key, None)?;
                w
            }
        };
        let one = walked.clone().outcome(input);
        let other = known.clone().outcome(input);
        let mut miss = Miss {
            way: done.to_vec(),
            other_way,
            input,
            differs: vec![],
            because: vec![],
            outside: vec![],
        };
        if let (Outcome::To(a), Outcome::To(b)) = (&one, &other) {
            miss.differs = self.d.state.iter().zip(a.iter().zip(b)).filter(|(_, (a, b))| a != b)
                .map(|(&s, (&a, &b))| (s, a, b)).collect();
        }
        // bytes to carry over from the walked memory until the second does what the first did;
        // the last of the shortest prefix that is enough is needed, then the same again for
        // those before it
        let from = walked.mem();
        let mut list: Vec<u16> = (0..=0xffffu16).filter(|&a| from[a as usize] != known.mem()[a as usize]).collect();
        let enough = |some: &[u16], fixed: &[u16]| {
            let mut w = known.clone();
            for &a in some.iter().chain(fixed) {
                w.set(a, from[a as usize]);
            }
            w.outcome(input) == one
        };
        if one == other || !enough(&list, &[]) {
            if let (Machine::Whole(a), Machine::Whole(b)) = (&mut known.m, &mut walked.clone().m) {
                miss.outside = a.now.state_diff(&mut b.now).iter().filter(|d| d.name != "ram").map(|d| d.to_string()).collect();
            }
            return Ok(miss);
        }
        while !enough(&[], &miss.because) {
            let (mut no, mut yes) = (0, list.len()); // prefix lengths
            while yes - no > 1 {
                let mid = (no + yes) / 2;
                if enough(&list[..mid], &miss.because) { yes = mid } else { no = mid }
            }
            miss.because.push(list[yes - 1]);
            list.truncate(yes - 1);
        }
        miss.because.sort_unstable();
        Ok(miss)
    }

    /// Play inputs from the start as they come: what stands there afterwards.
    pub fn play(d: &'d Description, way: &[usize]) -> Result<(Kind, usize), String> {
        let mut w = World::new(d)?;
        let mut k = kind(&mut w);
        for (n, &i) in way.iter().enumerate() {
            if k != Kind::Going {
                return Ok((k, n));
            }
            if !w.may(i) {
                return Err(format!("step {}: {} is not allowed there", n + 1, d.inputs[i].name));
            }
            w.step(i).map_err(|e| format!("step {}: {e}", n + 1))?;
            k = kind(&mut w);
        }
        Ok((k, way.len()))
    }
}

impl World<'_> {
    fn clone_if_whole(&self) -> Option<Self> {
        matches!(self.m, Machine::Whole(_)).then(|| self.clone())
    }

    fn set(&mut self, a: u16, v: u8) {
        match &mut self.m {
            Machine::Flat(f) => f.mem[a as usize] = v,
            Machine::Whole(w) => w.now.bus.ram[a as usize] = v,
        }
    }

    fn outcome(&mut self, input: usize) -> Outcome {
        if !self.may(input) {
            return Outcome::Closed;
        }
        if self.step(input).is_err() {
            return Outcome::Failed;
        }
        let kind = kind(self);
        let mut key = vec![];
        self.key(kind, &mut key);
        Outcome::To(key)
    }
}

impl Description {
    /// The way as a script for `c64run --input` (whole machine).
    pub fn script(&self, way: &[usize]) -> Option<String> {
        if self.has_ranges() {
            return None;
        }
        // the last step can reach the goal before its last part: so many were played, each as
        // many frames long as it took (a transfer of the RAM expansion can take longer)
        let mut played = vec![];
        let mut w = World::new(self).ok()?;
        for &i in way {
            w.step(i).ok()?;
            played.extend((0..w.played).map(|p| (i, p, w.lasted.get(p).copied().unwrap_or(0))));
        }
        // a loaded machine: where does it stand?
        let load = self.load.as_ref().and_then(|b| C64::load_state(b, Roms::find().ok()?).ok());
        self.script_of(played.into_iter(), load.is_some_and(|m| self.stands(&m)))
    }

    /// Does a loaded machine begin just where `step to` goes?
    fn stands(&self, start: &C64) -> bool {
        matches!(self.stride, Stride::To { at, .. } if at == start.cpu.pc)
    }

    /// The parts one after the other: input, part, frames it lasts. `standing`: a loaded
    /// machine is just where `step to` goes.
    fn script_of(&self, way: impl Iterator<Item = (usize, usize, u32)>, standing: bool) -> Option<String> {
        let mut s = String::from("# made by explore\n") + &self.start_script;
        let mut head = match (self.start, &self.stride) {
            (_, Stride::Call { .. }) => return None,
            (Some((start, n)), _) => format!("@${start:04x}:{n}"),
            (None, Stride::To { at, .. }) if standing => format!("@${at:04x}:1"),
            (None, _) => "0".to_string(),
        };
        let device = |a: &Act| match a {
            Act::Device(Action::Joy { port, bits }) => {
                let names = ["up", "down", "left", "right", "fire"];
                let held: Vec<&str> = (0..5).filter(|b| bits >> b & 1 != 0).map(|b| names[b]).collect();
                Some(format!("joy{port} {}", if held.is_empty() { "-".into() } else { held.join("+") }))
            }
            Act::Device(Action::Keys(k)) => {
                let name = |k: &String| match k.as_str() {
                    "," => "comma".into(),
                    ";" => "semicolon".into(),
                    k => k.to_string(),
                };
                Some(format!("keys {}", if k.is_empty() { "-".into() } else { k.iter().map(name).collect::<Vec<_>>().join(",") }))
            }
            Act::Device(Action::Type(bytes)) => {
                let letter = |&b: &u8| {
                    let plain = b.is_ascii_alphanumeric() || b == b' ';
                    if plain { (b as char).to_string() } else { format!("{{${b:02x}}}") }
                };
                Some(format!("type \"{}\"", bytes.iter().map(letter).collect::<String>()))
            }
            Act::Poke { at, bytes, add: false } => {
                let v: Option<Vec<String>> =
                    bytes.iter().map(|b| if let Value::Number(n) = b { Some(n.to_string()) } else { None }).collect();
                Some(format!("poke ${at:04x}={}", v?.join(",")))
            }
            _ => None,
        };
        for a in &self.setup {
            s += &format!("{head} {}\n", device(a)?);
            head = "+0".into();
        }
        let mut before = None;
        for (i, p, lasts) in way {
            head = match (before, &self.stride) {
                (Some(_), Stride::To { at, times }) => format!("@${at:04x}:{times}"),
                (Some(n), _) => format!("+{n}"),
                (None, _) => head,
            };
            before = Some(lasts);
            let part = &self.inputs[i].parts[p];
            if part.is_empty() {
                // nothing is done there, but the next part counts from it
                s += &format!("{head} type \"\"\n");
            }
            for a in part {
                s += &format!("{head} {}\n", device(a)?);
                head = "+0".into();
            }
        }
        Some(s)
    }
}
