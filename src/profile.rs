//! Cycles per routine per frame (`c64run --profile LABELS`).
//!
//! The profiler keeps a shadow call stack beside the CPU's. A routine is entered by a
//! `JSR`, by an IRQ, NMI or BRK entry (the handler is the routine), or by a `JMP` to an
//! address that has a label (a tail call: the KERNAL's `JMP ($0314)` into a game's IRQ
//! handler, a handler's `JMP $EA31` back into the KERNAL). A routine ends as soon as the
//! stack pointer rises above the point where it began: `RTS`, `RTI`, but also `PLA PLA`
//! out of a subroutine or a `TXS` that resets the stack.
//!
//! Every cycle of C64 time, the cycles the VIC stole included, goes to the routine on
//! top of that stack ("self"), and to each routine below it ("incl": the routine and
//! everything it called, counted once when a routine is on the stack twice). While an
//! interrupt handler runs, the routines it interrupted are paused: its time is the
//! handler's alone. An IRQ/NMI entry's seven cycles count for the handler. An
//! instruction counts in the frame it begins in, so a frame can be a few cycles longer
//! than 19,656. Frames are the VIC's: a
//! frame begins when the raster reaches line 0. Only whole frames are counted.
//!
//! Labels: acme's symbol list (`acme -l FILE`: `name = $0810`) or VICE's format (`acme
//! --vicelabels FILE`, Oscar64's `.lbl`, cc65's `cl65 -g -Ln FILE`: `al C:0810 .name`).
//! The first label at an address names it, but a name the compiler made up (cc65's
//! `L0193`, `__HEADER_LAST__`) only when the address has no other; a `JMP` to such a
//! label is a loop, not a tail call. A few KERNAL routines have names built in, used
//! while the KERNAL is banked in.

use crate::c64::{C64, CYCLES_PER_FRAME};
use std::collections::hash_map::Entry;
use std::collections::HashMap;

/// A name a compiler or linker made up: cc65's local labels (`L0193`) and segment
/// symbols (`__HEADER_LAST__`).
fn generated(name: &str) -> bool {
    (name.len() == 5 && name.starts_with('L') && name[1..].bytes().all(|b| b.is_ascii_hexdigit()))
        || (name.len() > 4 && name.starts_with("__") && name.ends_with("__"))
}

/// Label names by address.
#[derive(Default, Clone, Debug)]
pub struct Labels {
    exact: HashMap<u16, String>,
    sorted: Vec<(u16, String)>,
}

/// KERNAL 901227-03 entry points a game's interrupts and calls pass through.
const KERNAL_NAMES: &[(u16, &str)] = &[
    (0xff48, "KERNAL irq entry"),
    (0xfe43, "KERNAL nmi entry"),
    (0xea31, "KERNAL irq"),
    (0xea81, "KERNAL irq exit"),
    (0xea87, "KERNAL SCNKEY"),
    (0xf69b, "KERNAL UDTIM"),
    (0xe544, "KERNAL clear screen"),
    (0xe716, "KERNAL CHROUT screen"),
    (0xf1ca, "KERNAL CHROUT"),
    (0xf13e, "KERNAL GETIN"),
];

impl Labels {
    pub fn parse(text: &str) -> Result<Labels, String> {
        let mut l = Labels::default();
        for (n, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with(';') || line.starts_with('#') || line.starts_with("//") {
                continue;
            }
            let bad = || format!("line {}: not a label: {raw:?}", n + 1);
            let (name, v) = if let Some(rest) = line.strip_prefix("al ") {
                let mut w = rest.split_whitespace();
                let a = w.next().ok_or_else(bad)?;
                let a = a.strip_prefix("C:").unwrap_or(a);
                let v = u32::from_str_radix(a, 16).map_err(|_| bad())?;
                let name = w.next().ok_or_else(bad)?;
                (name.strip_prefix('.').unwrap_or(name).to_string(), v)
            } else if let Some((name, value)) = line.split_once('=') {
                let value = value.split(';').next().unwrap_or("").trim();
                let v = if let Some(h) = value.strip_prefix('$').or_else(|| value.strip_prefix("0x")) {
                    u32::from_str_radix(h, 16)
                } else {
                    value.parse::<u32>()
                };
                match v {
                    Ok(v) => (name.trim().to_string(), v),
                    Err(_) => continue, // a constant that is no number (a float, a string)
                }
            } else {
                return Err(bad());
            };
            if name.is_empty() || name.contains(char::is_whitespace) {
                return Err(bad());
            }
            if v > 0xffff {
                continue; // a constant, not an address
            }
            // a name of the programmer's wins over one the compiler made up
            match l.exact.entry(v as u16) {
                Entry::Occupied(mut e) => {
                    if generated(e.get()) && !generated(&name) {
                        e.insert(name.clone());
                    }
                }
                Entry::Vacant(e) => {
                    e.insert(name.clone());
                }
            }
            l.sorted.push((v as u16, name));
        }
        l.sorted.sort_by_key(|&(a, _)| a); // stable: the first label at an address stays first
        Ok(l)
    }

    pub fn len(&self) -> usize {
        self.exact.len()
    }

    /// The address of a label.
    pub fn addr(&self, name: &str) -> Option<u16> {
        self.sorted.iter().find(|(_, n)| n == name).map(|&(a, _)| a)
    }

    /// An address as c64run and the input scripts take it: `$c403` or `0xc403`; else a
    /// label; else digits only are decimal (`49152`), but with a leading zero or a letter
    /// four hex digits (`0810`, `c403`).
    pub fn address(&self, text: &str) -> Option<u16> {
        let hex = |h: &str| h.bytes().all(|b| b.is_ascii_hexdigit()).then(|| u16::from_str_radix(h, 16).ok()).flatten();
        let plain = text.replace('_', "");
        if let Some(h) = plain.strip_prefix('$').or_else(|| plain.strip_prefix("0x")) {
            return hex(h);
        }
        if let Some(a) = self.addr(text) {
            return Some(a);
        }
        if !plain.is_empty() && plain.bytes().all(|b| b.is_ascii_digit()) && !(plain.len() == 4 && plain.starts_with('0')) {
            return plain.parse().ok();
        }
        if plain.len() == 4 { hex(&plain) } else { None }
    }

    /// The name of an address: its first label, but one the compiler made up (cc65's
    /// `L0193`, `__HEADER_LAST__`) only when it has no other.
    pub fn at(&self, addr: u16) -> Option<&str> {
        self.exact.get(&addr).map(String::as_str)
    }

    /// Every name of an address, in the order of the label file.
    pub fn all_at(&self, addr: u16) -> impl Iterator<Item = &str> {
        let from = self.sorted.partition_point(|&(a, _)| a < addr);
        self.sorted[from..].iter().take_while(move |&&(a, _)| a == addr).map(|(_, n)| n.as_str())
    }

    /// Every labelled address with its name (as `at` gives it), in address order.
    pub fn names(&self) -> impl Iterator<Item = (u16, &str)> {
        let mut v: Vec<(u16, &str)> = self.exact.iter().map(|(&a, n)| (a, n.as_str())).collect();
        v.sort_unstable_by_key(|&(a, _)| a);
        v.into_iter()
    }

    pub fn is_empty(&self) -> bool {
        self.exact.is_empty()
    }

    fn exact(&self, addr: u16, rom: bool) -> Option<&str> {
        if rom {
            KERNAL_NAMES.iter().find(|&&(a, _)| a == addr).map(|&(_, n)| n)
        } else {
            self.exact.get(&addr).map(String::as_str)
        }
    }

    /// The label at `addr`, else the nearest one below it (within a page) plus the
    /// offset, else the address.
    pub(crate) fn name(&self, addr: u16, rom: bool) -> String {
        if let Some(n) = self.exact(addr, rom) {
            return n.to_string();
        }
        if !rom {
            let i = self.sorted.partition_point(|&(a, _)| a <= addr);
            if i > 0 {
                let (a, n) = &self.sorted[i - 1];
                // the first label at that address
                let n = self.exact.get(a).unwrap_or(n);
                if addr - a < 0x100 {
                    return format!("{n}+${:x}", addr - a);
                }
            }
        }
        format!("${addr:04x}{}", if rom { " (ROM)" } else { "" })
    }
}

#[derive(Default, Clone, Debug)]
struct Routine {
    addr: u16,
    rom: bool,
    // this frame
    calls_now: u64,
    self_now: u64,
    incl_now: u64,
    touched: bool,
    // over the counted frames
    calls: u64,
    self_total: u64,
    incl_total: u64,
    self_max: u64,
    incl_max: u64,
    incl_max_frame: u64,
}

#[derive(Clone, Copy, Debug)]
struct Frame {
    r: usize,
    /// SP right after the entry, unwrapped (`Profiler::lsp`); the routine has ended once
    /// SP is above it. The bottom frame's never ends.
    sp: i64,
    /// Since when its inclusive time is not yet counted.
    since: u64,
    /// Entered by an interrupt: the frames below it are paused while it runs.
    irq: bool,
}

/// One routine's figures, per frame over the counted frames.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: String,
    pub calls: f64,
    pub self_avg: f64,
    pub self_max: u64,
    pub incl_avg: f64,
    pub incl_max: u64,
    /// Frame (counted from the program start) with the highest `incl`.
    pub incl_max_frame: u64,
}

pub struct Profiler {
    labels: Labels,
    routines: Vec<Routine>,
    index: HashMap<u32, usize>,
    stack: Vec<Frame>,
    /// Frames counted from here on (the frame number when the profiler was made is 0).
    start_frame: u64,
    from: u64,
    frame: u64,
    counting: bool,
    touched: Vec<usize>,
    pub frames: u64,
    first: Option<u64>,
    /// The CPU's SP unwrapped: it moves by what each instruction pushes or pulls, so a
    /// call that wraps SP from $00 to $FF still nests (TXS sets it within its page).
    lsp: i64,
}

impl Profiler {
    /// Profile `m` from now on; frames are counted from now, and those before frame
    /// `from` only build up the call stack.
    pub fn new(labels: Labels, m: &C64, from: u64) -> Profiler {
        Profiler {
            labels,
            routines: vec![Routine::default()],
            index: HashMap::new(),
            stack: vec![Frame { r: 0, sp: i64::MAX, since: m.bus.clock, irq: false }],
            start_frame: m.bus.frame,
            from,
            frame: m.bus.frame,
            counting: false,
            touched: Vec::new(),
            frames: 0,
            first: None,
            lsp: m.cpu.sp as i64,
        }
    }

    fn routine(&mut self, addr: u16, rom: bool) -> usize {
        let key = addr as u32 | (rom as u32) << 16;
        if let Some(&r) = self.index.get(&key) {
            return r;
        }
        self.routines.push(Routine { addr, rom, ..Default::default() });
        self.index.insert(key, self.routines.len() - 1);
        self.routines.len() - 1
    }

    fn touch(&mut self, r: usize) {
        if !self.routines[r].touched {
            self.routines[r].touched = true;
            self.touched.push(r);
        }
    }

    /// Where the run of frames that `i` belongs to begins: at the interrupt frame at or
    /// below it, or at the bottom. Only the topmost run is running.
    fn segment(&self, i: usize) -> usize {
        (0..=i).rev().find(|&j| self.stack[j].irq).unwrap_or(0)
    }

    /// Count frame `i`'s time since `since` up to `now`, unless the same routine is
    /// already lower down in the same run (recursion counts once).
    fn accrue(&mut self, i: usize, now: u64) {
        let f = self.stack[i];
        let lower = (self.segment(i)..i).any(|j| self.stack[j].r == f.r);
        if self.counting && !lower {
            self.routines[f.r].incl_now += now - f.since;
            self.touch(f.r);
        }
        self.stack[i].since = now;
    }

    /// The running frames' time up to `now`.
    fn accrue_running(&mut self, now: u64) {
        let top = self.stack.len() - 1;
        for i in self.segment(top)..=top {
            self.accrue(i, now);
        }
    }

    fn enter(&mut self, addr: u16, rom: bool, sp: i64, now: u64, irq: bool) {
        if irq {
            self.accrue_running(now); // they pause
        }
        let r = self.routine(addr, rom);
        if self.counting {
            self.routines[r].calls_now += 1;
            self.touch(r);
        }
        self.stack.push(Frame { r, sp, since: now, irq });
    }

    fn leave(&mut self, now: u64) {
        let top = self.stack.len() - 1;
        self.accrue(top, now);
        let f = self.stack.pop().expect("the bottom frame is never left");
        if f.irq {
            let top = self.stack.len() - 1;
            for i in self.segment(top)..=top {
                self.stack[i].since = now; // they run again
            }
        }
    }

    /// A tail call: the routine on top becomes `addr` (the bottom one too: a program's
    /// start, or a main loop jumping to its next stage). An interrupt frame stays one.
    fn replace_top(&mut self, addr: u16, rom: bool, now: u64) {
        let top = self.stack.len() - 1;
        self.accrue(top, now);
        let r = self.routine(addr, rom);
        if self.counting {
            self.routines[r].calls_now += 1;
            self.touch(r);
        }
        self.stack[top].r = r;
    }

    fn spend(&mut self, n: u64) {
        if self.counting {
            let r = self.stack.last().unwrap().r;
            self.routines[r].self_now += n;
            self.touch(r);
        }
    }

    /// Frame `self.frame` has ended at `now`; `next` begins.
    fn frame_ended(&mut self, now: u64, next: u64) {
        if self.counting {
            self.accrue_running(now);
            let f = self.frame - self.start_frame;
            for &r in &self.touched {
                let r = &mut self.routines[r];
                r.calls += r.calls_now;
                r.self_total += r.self_now;
                r.incl_total += r.incl_now;
                r.self_max = r.self_max.max(r.self_now);
                if r.incl_now > r.incl_max {
                    r.incl_max = r.incl_now;
                    r.incl_max_frame = f;
                }
                r.calls_now = 0;
                r.self_now = 0;
                r.incl_now = 0;
                r.touched = false;
            }
            self.touched.clear();
            self.frames += 1;
        }
        let f = next - self.start_frame;
        self.counting = f >= self.from;
        if self.counting {
            self.first.get_or_insert(f);
            for fr in &mut self.stack {
                fr.since = now; // nothing before the first counted frame
            }
        }
    }

    /// Close the frame that has ended, if the machine is in a new one: before `report`,
    /// so a run that stops right at a frame's end counts that frame.
    pub fn finish(&mut self, m: &C64) {
        if m.bus.frame != self.frame {
            self.frame_ended(m.bus.clock, m.bus.frame);
            self.frame = m.bus.frame;
        }
    }

    /// Run one `C64::step` and account for it.
    pub fn step(&mut self, m: &mut C64) {
        self.finish(m);
        let jammed = m.cpu.jammed;
        let (pc0, sp0) = (m.cpu.pc, m.cpu.sp);
        // SP moved by at most three bytes either way (or TXS): unwrap it
        let moved = |lsp: i64, to: u8| lsp + to.wrapping_sub(sp0) as i8 as i64;
        let op = m.bus.peek(pc0);
        let operand = m.bus.peek(pc0.wrapping_add(1)) as u16 | (m.bus.peek(pc0.wrapping_add(2)) as u16) << 8;
        let t0 = m.bus.clock;
        m.step();
        let t1 = m.bus.clock;
        if jammed || m.cpu.jammed {
            self.lsp = moved(self.lsp, m.cpu.sp);
            self.spend(t1 - t0);
            return;
        }
        let entered = m.entry_at != u64::MAX;
        let t_ins = if entered { m.entry_at } else { t1 };
        let (pc1, sp1) = (m.cpu.pc, m.cpu.sp);
        if op == 0x00 {
            // BRK is an interrupt entry: its cycles are the handler's
            self.lsp = moved(self.lsp, sp1);
            self.enter(pc1, m.bus.in_rom(pc1), self.lsp, t0, true);
            self.spend(t1 - t0);
            return;
        }
        self.spend(t_ins - t0);
        // SP after the instruction, before an interrupt entry's three pushes
        let sp_ins = if entered { sp1.wrapping_add(3) } else { sp1 };
        let sp = if op == 0x9a { self.lsp.div_euclid(0x100) * 0x100 + sp_ins as i64 } else { moved(self.lsp, sp_ins) };
        self.lsp = if entered { sp - 3 } else { sp };
        while self.stack.last().unwrap().sp < sp {
            self.leave(t_ins);
        }
        match op {
            0x20 => {
                // where the CPU went: JSR reads its high byte after its pushes, which can
                // change it (a JSR at $01FD)
                let target = if entered { operand & 0xff | (m.bus.peek(pc0.wrapping_add(2)) as u16) << 8 } else { pc1 };
                self.enter(target, m.bus.in_rom(target), sp, t_ins, false)
            }
            0x4c | 0x6c => {
                let target = if !entered {
                    pc1
                } else if op == 0x4c {
                    operand
                } else {
                    let hi = (operand & 0xff00) | (operand.wrapping_add(1) & 0xff);
                    m.bus.peek(operand) as u16 | (m.bus.peek(hi) as u16) << 8
                };
                let rom = m.bus.in_rom(target);
                let top = &self.routines[self.stack.last().unwrap().r];
                let same = top.addr == target && top.rom == rom && self.stack.last().unwrap().r != 0;
                // a jump to a made-up label is a loop or a branch inside the routine
                if !same && self.labels.exact(target, rom).is_some_and(|n| !generated(n)) {
                    // the jump's own cycles were the caller's
                    self.replace_top(target, rom, t_ins);
                }
            }
            _ => {}
        }
        if entered {
            self.enter(pc1, m.bus.in_rom(pc1), self.lsp, t_ins, true);
            self.spend(t1 - t_ins);
        }
    }

    /// How many routines are on the shadow stack now.
    pub fn depth(&self) -> usize {
        self.stack.len()
    }

    fn name(&self, r: usize) -> String {
        if r == 0 {
            "(top level)".to_string()
        } else {
            self.labels.name(self.routines[r].addr, self.routines[r].rom)
        }
    }

    /// The routines that ran in the counted frames, most inclusive time first.
    pub fn rows(&self) -> Vec<Row> {
        let n = self.frames.max(1) as f64;
        let mut rows: Vec<Row> = (0..self.routines.len())
            .filter(|&r| self.routines[r].incl_total > 0 || self.routines[r].calls > 0)
            .map(|r| {
                let x = &self.routines[r];
                Row {
                    name: self.name(r),
                    calls: x.calls as f64 / n,
                    self_avg: x.self_total as f64 / n,
                    self_max: x.self_max,
                    incl_avg: x.incl_total as f64 / n,
                    incl_max: x.incl_max,
                    incl_max_frame: x.incl_max_frame,
                }
            })
            .collect();
        rows.sort_by(|a, b| b.incl_avg.total_cmp(&a.incl_avg).then(b.self_avg.total_cmp(&a.self_avg)));
        rows
    }

    /// Cycles counted as "self" over all counted frames (all the time there was).
    pub fn self_total(&self) -> u64 {
        self.routines.iter().map(|r| r.self_total).sum()
    }

    /// The table c64run prints: up to `top` routines.
    pub fn report(&self, top: usize) -> String {
        let mut s = String::new();
        let Some(first) = self.first.filter(|_| self.frames > 0) else {
            return format!("profile: no whole frame from frame {} on\n", self.from);
        };
        let per = self.self_total() as f64 / self.frames as f64;
        s += &format!(
            "profile: {} frames ({}-{} after the program start), {:.0} cycles each on average (VIC stalls included; a PAL frame has {CYCLES_PER_FRAME})\n",
            self.frames,
            first,
            first + self.frames - 1,
            per
        );
        s += &format!(
            "{:<30} {:>7} {:>8} {:>7} {:>8} {:>7} {:>7} {:>6}\n",
            "routine", "calls/f", "self avg", "max", "incl avg", "max", "frame", "% incl"
        );
        let rows = self.rows();
        for r in rows.iter().take(top) {
            let mut name = r.name.clone();
            if name.chars().count() > 30 {
                name = name.chars().take(29).collect::<String>() + "…";
            }
            s += &format!(
                "{:<30} {:>7.2} {:>8.0} {:>7} {:>8.0} {:>7} {:>7} {:>5.1}%\n",
                name,
                r.calls,
                r.self_avg,
                r.self_max,
                r.incl_avg,
                r.incl_max,
                r.incl_max_frame,
                100.0 * r.incl_avg / CYCLES_PER_FRAME as f64
            );
        }
        if rows.len() > top {
            s += &format!("… and {} more routines\n", rows.len() - top);
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::c64::Roms;
    use crate::{Bus, INTERRUPT};

    /// A C64 with RAM everywhere but I/O, no badlines, the CPU at $1000.
    fn machine(code: &[(u16, &[u8])], labels: &str) -> (C64, Profiler) {
        let mut m = C64::new(Roms::new(&[0; 8192], &[0; 8192], &[0; 4096]).unwrap());
        m.bus.write(0x0001, 0x35);
        m.bus.write(0x0000, 0x2f);
        m.bus.badlines = false;
        for &(at, bytes) in code {
            m.bus.ram[at as usize..at as usize + bytes.len()].copy_from_slice(bytes);
        }
        m.cpu.pc = 0x1000;
        m.cpu.sp = 0xff;
        m.cpu.real_chip = true;
        let p = Profiler::new(Labels::parse(labels).unwrap(), &m, 0);
        (m, p)
    }

    #[test]
    fn addresses_by_every_name() {
        let l = Labels::parse("main = $1000\nc0de = $2000\n").unwrap();
        for (text, want) in [
            ("main", 0x1000),
            ("c0de", 0x2000), // the label, not the number
            ("$c0de", 0xc0de),
            ("0xc403", 0xc403),
            ("c403", 0xc403),
            ("0810", 0x0810),
            ("2064", 2064),
            ("49_152", 49152),
            ("30", 30),
        ] {
            assert_eq!(l.address(text), Some(want), "{text}");
        }
        for bad in ["", "$", "65536", "$12345", "nix", "c40", "$+12", "+5", "abcde"] {
            assert_eq!(l.address(bad), None, "{bad}");
        }
    }

    fn run(m: &mut C64, p: &mut Profiler, frames: u64) {
        while p.frames < frames {
            p.step(m);
        }
    }

    /// Totals over the counted frames: (calls, self, incl).
    fn totals(p: &Profiler, name: &str) -> (u64, u64, u64) {
        let r = p.rows().into_iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no row {name}"));
        let n = p.frames as f64;
        ((r.calls * n).round() as u64, (r.self_avg * n).round() as u64, (r.incl_avg * n).round() as u64)
    }

    fn near(a: u64, b: u64, slack: u64) -> bool {
        a.abs_diff(b) <= slack
    }

    #[test]
    fn every_name_of_an_address() {
        let l = Labels::parse("main = $1000\nstart = $1000\nL1000 = $1000\nsub = $1010\n").unwrap().clone();
        let all: Vec<&str> = l.all_at(0x1000).collect();
        assert_eq!(all, ["main", "start", "L1000"]);
        assert_eq!(l.all_at(0x1010).collect::<Vec<_>>(), ["sub"]);
        assert_eq!(l.all_at(0x1001).count(), 0);
    }

    #[test]
    fn made_up_names_give_way_and_jumps_to_them_are_no_calls() {
        let labels = "main = $1000\nL1012 = $1012\nsub = $1010\nloop = $1012\n__HEADER_LAST__ = $1100\n";
        let l = Labels::parse(labels).unwrap();
        assert_eq!(l.at(0x1012), Some("loop"));
        assert_eq!(l.at(0x1100), Some("__HEADER_LAST__"));
        assert_eq!((l.addr("L1012"), l.addr("sub"), l.addr("nope")), (Some(0x1012), Some(0x1010), None));
        // main: JSR sub; JMP main
        // sub:  LDX #3; L1012: DEX; BEQ +3; JMP L1012; RTS
        let labels = "main = $1000\nsub = $1010\nL1012 = $1012\n";
        let (mut m, mut p) = machine(
            &[(0x1000, &[0x20, 0x10, 0x10, 0x4c, 0x00, 0x10]), (0x1010, &[0xa2, 0x03, 0xca, 0xf0, 0x03, 0x4c, 0x12, 0x10, 0x60])],
            labels,
        );
        run(&mut m, &mut p, 3);
        let names: Vec<String> = p.rows().into_iter().map(|r| r.name).collect();
        assert!(names.contains(&"sub".to_string()) && !names.contains(&"L1012".to_string()), "{names:?}");
    }

    #[test]
    fn calls_nest_across_the_stack_pointers_wrap() {
        // main at $1000 with SP $01: JSR sub (SP wraps to $FF); sub: RTS; JMP main
        let (mut m, mut p) = machine(&[(0x1000, &[0x20, 0x00, 0x20, 0x4c, 0x00, 0x10]), (0x2000, &[0x60])], "main = $1000\nsub = $2000\n");
        m.cpu.sp = 0x01;
        p.lsp = 0x01;
        for _ in 0..30 {
            p.step(&mut m);
            assert!(p.depth() <= 2, "depth {} at ${:04x}", p.depth(), m.cpu.pc);
        }
        // TXS starts over within the page: frames above the new SP end
        let (mut m, mut p) = machine(&[(0x1000, &[0x20, 0x00, 0x20]), (0x2000, &[0xa2, 0xff, 0x9a, 0x4c, 0x05, 0x20])], "main = $1000\nsub = $2000\n");
        for _ in 0..4 {
            p.step(&mut m);
        }
        assert_eq!((p.depth(), m.cpu.sp), (1, 0xff));
    }

    #[test]
    fn a_call_goes_where_the_cpu_went() {
        // JSR $2000 at $01FD with SP $FF: its pushes overwrite its high byte ($01FF) with
        // $01, the return address' high byte, so the CPU goes to $0100
        let (mut m, mut p) = machine(&[(0x01fd, &[0x20, 0x00, 0x20]), (0x0100, &[0x4c, 0x00, 0x01])], "here = $0100\nthere = $2000\n");
        m.cpu.pc = 0x01fd;
        p.step(&mut m);
        assert_eq!(m.cpu.pc, 0x0100);
        run(&mut m, &mut p, 2);
        let names: Vec<String> = p.rows().into_iter().map(|r| r.name).collect();
        assert!(names.contains(&"here".to_string()) && !names.contains(&"there".to_string()), "{names:?}");
    }

    #[test]
    fn calls_split_into_self_and_incl() {
        // main: JSR sub; JMP main       (6 + 3 own cycles)
        // sub:  LDX #10; DEX; BNE *-1; JSR leaf; RTS   (2 + 20 + 29 + 6 + 6 = 63)
        // leaf: NOP; RTS                (8)
        let (mut m, mut p) = machine(
            &[
                (0x1000, &[0x20, 0x00, 0x20, 0x4c, 0x00, 0x10]),
                (0x2000, &[0xa2, 10, 0xca, 0xd0, 0xfd, 0x20, 0x00, 0x21, 0x60]),
                (0x2100, &[0xea, 0x60]),
            ],
            "main = $1000\nsub = $2000\nleaf = $2100\n",
        );
        m.cpu.p |= INTERRUPT;
        run(&mut m, &mut p, 20);
        assert_eq!(p.frames, 20);
        let all = 20 * CYCLES_PER_FRAME;
        assert!(near(p.self_total(), all, 6), "{}", p.self_total());
        let (calls, own, incl) = totals(&p, "sub");
        assert!(near(calls, all / 80, 1), "{calls}");
        assert!(near(own, 63 * calls, 63) && near(incl, 71 * calls, 71), "{own} {incl}");
        let (lc, lown, lincl) = totals(&p, "leaf");
        assert!(near(lc, calls, 1) && near(lown, 8 * lc, 8) && lown == lincl);
        let (_, mown, mincl) = totals(&p, "main");
        assert!(near(mown, 9 * calls, 9), "{mown}");
        assert!(near(mincl, all, 6), "{mincl}"); // main is at the bottom all the time
        assert_eq!(p.self_total(), mown + own + lown);
        assert!(p.depth() <= 3);
        let rows = p.rows();
        assert_eq!(rows[0].name, "main");
        assert!(rows[0].incl_max <= CYCLES_PER_FRAME + 6);
    }

    #[test]
    fn interrupt_handlers_are_routines_with_their_entry() {
        // main: JSR sub; JMP main
        // sub:  INC $3000; RTS          (12)
        // CIA 1 timer A every 1000 cycles; the handler (LDA $DC0D; RTI = 10 cycles) gets
        // the entry's 7 as well. Over 393 interrupts some land right after the JSR, some
        // right after the RTS.
        let (mut m, mut p) = machine(
            &[
                (0x1000, &[0x20, 0x00, 0x11, 0x4c, 0x00, 0x10]),
                (0x1100, &[0xee, 0x00, 0x30, 0x60]),
                (0x2000, &[0xad, 0x0d, 0xdc, 0x40]),
            ],
            "main = $1000\nsub = $1100\nirq = $2000\n",
        );
        m.bus.ram[0xfffe..=0xffff].copy_from_slice(&[0x00, 0x20]);
        m.cpu.p &= !INTERRUPT;
        m.bus.write(0xdc04, 0xe7); // latch 999: every 1000 cycles
        m.bus.write(0xdc05, 0x03);
        m.bus.write(0xdc0d, 0x81);
        m.bus.write(0xdc0e, 0x11);
        run(&mut m, &mut p, 20);
        let all = 20 * CYCLES_PER_FRAME;
        let (calls, own, incl) = totals(&p, "irq");
        assert!(near(calls, all / 1000, 1), "{calls}");
        assert!(near(own, 17 * calls, 17) && own == incl, "{own} {incl}");
        let (sc, sown, sincl) = totals(&p, "sub");
        assert!(near(sown, 12 * sc, 12), "{sown} {sc}");
        assert_eq!(sown, sincl); // the handler's time is not sub's
        let (_, mown, mincl) = totals(&p, "main");
        assert_eq!(p.self_total(), own + sown + mown);
        assert!(near(mincl + incl, all, 9), "{mincl}"); // main pauses while the handler runs
        assert!(p.depth() <= 3);
    }

    #[test]
    fn recursion_counts_once() {
        // main: LDX #3; JSR rec; JMP main
        // rec:  DEX; BEQ +3; JSR rec; RTS        (three deep per round)
        let (mut m, mut p) = machine(
            &[(0x1000, &[0xa2, 3, 0x20, 0x00, 0x20, 0x4c, 0x00, 0x10]), (0x2000, &[0xca, 0xf0, 0x03, 0x20, 0x00, 0x20, 0x60])],
            "main = $1000\nrec = $2000\n",
        );
        m.cpu.p |= INTERRUPT;
        run(&mut m, &mut p, 5);
        let (rc, rown, rincl) = totals(&p, "rec");
        let (mc, mown, mincl) = totals(&p, "main");
        assert!(rc > 3000 && mc <= 1);
        assert_eq!(rown, rincl); // rec calls only itself
        assert_eq!(mown + rown, p.self_total());
        assert!(near(mincl, 5 * CYCLES_PER_FRAME, 6));
        assert!(p.depth() <= 4);
    }

    #[test]
    fn tail_calls_and_abandoned_frames() {
        // main: JSR a; JMP main
        // a:    JMP b                   (a tail call: b takes a's place)
        // b:    JSR c; RTS
        // c:    PLA; PLA; RTS           (drops its return address: c has ended with the
        //                                first PLA, the second PLA and the RTS are b's)
        let (mut m, mut p) = machine(
            &[
                (0x1000, &[0x20, 0x00, 0x20, 0x4c, 0x00, 0x10]),
                (0x2000, &[0x4c, 0x00, 0x21]),
                (0x2100, &[0x20, 0x00, 0x22, 0x60]),
                (0x2200, &[0x68, 0x68, 0x60]),
            ],
            "main = $1000\na = $2000\nb = $2100\nc = $2200\n",
        );
        m.cpu.p |= INTERRUPT;
        run(&mut m, &mut p, 5);
        let (ac, aown, aincl) = totals(&p, "a");
        let (bc, bown, bincl) = totals(&p, "b");
        let (cc, cown, _) = totals(&p, "c");
        assert!(near(ac, bc, 1) && near(bc, cc, 1));
        assert!(near(aown, 3 * ac, 3) && aown == aincl, "a: {aown} {aincl}"); // the JMP only
        assert!(near(bown, 16 * bc, 16), "b: {bown}"); // JSR, the second PLA, the RTS
        assert!(near(cown, 4 * cc, 4), "c: {cown}"); // the first PLA
        assert!(near(bincl, 20 * bc, 20), "{bincl}");
        assert!(p.depth() <= 3, "{}", p.depth());
    }

    #[test]
    fn labels_from_acme_and_vice() {
        let l = Labels::parse(
            "\tmain\t= $0810\t; ?\n  loop = $0815\nCOUNT = 12\nBIG = $12345\nalias = $0810\n; comment\nNAME = \"x\"\n\
             al C:c000 .irq\nal 0900 .player\n\n",
        )
        .unwrap();
        assert_eq!(l.name(0x0810, false), "main"); // the first label at an address
        assert_eq!(l.name(0x0815, false), "loop");
        assert_eq!(l.name(0x0817, false), "loop+$2");
        assert_eq!(l.name(0xc000, false), "irq");
        assert_eq!(l.name(0x0900, false), "player");
        assert_eq!(l.name(0x0a10, false), "$0a10"); // more than a page from a label
        assert_eq!(l.name(0x000c, false), "COUNT");
        assert_eq!(l.name(0xea31, true), "KERNAL irq");
        assert_eq!(l.name(0xc000, true), "$c000 (ROM)"); // user labels are for RAM
        assert!(l.exact(0x0815, false).is_some() && l.exact(0x0816, false).is_none());
        assert!(Labels::parse("hello world\n").is_err());
        assert!(Labels::parse("al zz .x\n").is_err());
    }
}
