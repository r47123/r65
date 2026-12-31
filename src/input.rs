//! Input scripts: joysticks, keys and typed text, by frame or when the program is ready
//! for them (`c64run --input`, whose help has the actions).
//!
//! ```no_run
//! use r65::{c64::{Roms, C64, CYCLES_PER_FRAME}, input::Script};
//! let mut m = C64::new(Roms::find()?);
//! m.autostart_like_vice(&std::fs::read("game.prg")?)?;
//! let mut script = Script::parse("
//!     100               joy2 fire      # 100 frames after the script's start
//!     +10               joy2 -         # 10 frames after the line above
//!     @\"PRESS FIRE\"     joy2 fire      # as soon as that is on the screen
//!     +5                joy2 -         # 5 frames after that
//!     @$0810:3          joy2 left      # the CPU's 3rd arrival at $0810 from there on
//!     @read:$dc00:50    joy2 right     # just before its 50th read of $DC00
//! ")?;
//! script.run_until(&mut m, 2000 * CYCLES_PER_FRAME);
//! if let Some(w) = script.waiting() {
//!     println!("never came: {w}");
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Frames count from the script's first step on, and a frame's lines are carried out as it
//! begins. The lines with an `@` wait for each other: each begins to look (and to count)
//! when the one before it has happened, whatever the frame lines do meanwhile.

use std::path::{Path, PathBuf};

use crate::c64::{C64Bus, C64, KEY_NAMES};
use crate::gcr::GcrDisk;
use crate::profile::Labels;
use crate::screen::Pattern;

/// What a line of a script does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Joystick `port` (1, 2) held in the directions `bits` (0 up, 1 down, 2 left, 3 right,
    /// 4 fire; set = pressed).
    Joy { port: u8, bits: u8 },
    /// These keys held (`KEY_NAMES`), all others released.
    Keys(Vec<String>),
    /// PETSCII text for the KERNAL's keyboard buffer (`C64Bus::queue_keys`).
    Type(Vec<u8>),
    /// These bytes written from an address on (`C64Bus::poke`).
    Poke { addr: u16, bytes: Vec<u8> },
    /// The disk of that name put into the drive, None: taken out
    /// ([`C64Bus::change_disk`]).
    Disk(Option<String>),
}

impl Action {
    /// Panics if a disk is wanted that the drive does not have ([`Script::read_disks`]
    /// gives it those a script names).
    pub fn apply(&self, bus: &mut C64Bus) {
        if let Some(log) = &mut bus.input_log {
            log.push(self.clone());
        }
        match self {
            Action::Joy { port: 1, bits } => bus.joy1 = !bits,
            Action::Joy { bits, .. } => bus.joy2 = !bits,
            Action::Keys(keys) => {
                bus.release_keys();
                for k in keys {
                    bus.press(k);
                }
            }
            Action::Type(bytes) => bus.queue_keys(bytes),
            Action::Poke { addr, bytes } => {
                for (i, &v) in bytes.iter().enumerate() {
                    bus.poke(addr.wrapping_add(i as u16), v);
                }
            }
            Action::Disk(name) => bus.change_disk(name.as_deref()).unwrap_or_else(|e| panic!("{e}")),
        }
    }
}

/// What a line waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Event {
    /// A text on the screen, looked for as each frame begins.
    Text(Pattern),
    /// The `n`th time an instruction begins at an address.
    Arrival { pc: u16, n: u64 },
    /// The `n`th read of a chip's register.
    Read { addr: u16, n: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Wait {
    /// As written (`@main_loop:3`).
    head: String,
    event: Event,
    /// Carried out when it happens.
    now: Vec<Action>,
    /// And as the frame begins that lies this many frames later.
    later: Vec<(u64, Action)>,
}

/// Bytes the disks of one machine may take: some 400 of them, and a saved state still
/// holds them all.
const MOST_DISKS: usize = 200 << 20;

/// A wait that is over: its line's `@…`, and when (frames as the script counts them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Happened {
    pub what: String,
    pub frame: u64,
    pub clock: u64,
}

/// An input script and how far it has come. One at a time can wait for a read on a machine.
#[derive(Debug, Clone, Default)]
pub struct Script {
    /// (frame, action), in order; those before `next` are done.
    timed: Vec<(u64, Action)>,
    next: usize,
    waits: Vec<Wait>,
    happened: Vec<Happened>,
    /// The machine's frame when the script began, and the one seen last.
    start: Option<u64>,
    frame: u64,
    /// The current wait: arrivals so far, the machine's `instructions` at the last one.
    seen: u64,
    counted: Option<u64>,
    /// The current wait is for the text the last one was for: it has to go first.
    stale: bool,
}

impl Script {
    /// Parse a script, one entry a line; errors name the line.
    pub fn parse(text: &str) -> Result<Script, String> {
        Self::parse_with(text, false, &Labels::default())
    }

    /// Parse a script in which `;` separates entries as well.
    pub fn parse_inline(text: &str) -> Result<Script, String> {
        Self::parse_with(text, true, &Labels::default())
    }

    /// Parse a script whose `@` lines may name addresses by label (`@main_loop`).
    pub fn parse_with(text: &str, inline: bool, labels: &Labels) -> Result<Script, String> {
        let mut s = Script::default();
        // what a `+N` line counts from: a frame, or frames after the last wait
        let mut above: Option<(bool, u64)> = None;
        for (n, raw) in split_lines(text, inline) {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            let err = |m: &str| format!("input {} {n}: {m}: {line:?}", if inline { "part" } else { "line" });
            let (head, rest) = line.split_at(head_len(line));
            let action = parse_action(rest, labels).map_err(|e| err(&e));
            if let Some(what) = head.strip_prefix('@') {
                let event = parse_event(what, labels).map_err(|e| err(&e))?;
                s.waits.push(Wait { head: head.to_string(), event, now: vec![action?], later: Vec::new() });
                above = Some((true, 0));
            } else if let Some(n) = head.strip_prefix('+') {
                let n = parse_num(n).ok_or_else(|| err("+ wants a number of frames"))?;
                let (after_wait, from) = above.ok_or_else(|| err("+ counts from the line above, and there is none"))?;
                let at = from.saturating_add(n);
                above = Some((after_wait, at));
                match s.waits.last_mut() {
                    Some(w) if after_wait && at == 0 => w.now.push(action?),
                    Some(w) if after_wait => w.later.push((at, action?)),
                    _ => s.timed.push((at, action?)),
                }
            } else {
                let at = parse_num(head).ok_or_else(|| err("needs a frame number first (or @ and what to wait for, or +frames)"))?;
                above = Some((false, at));
                s.timed.push((at, action?));
            }
        }
        s.timed.sort_by_key(|(f, _)| *f);
        Ok(s)
    }

    /// Add another script's lines: its waits come after this one's. Before the first step.
    pub fn append(&mut self, other: Script) {
        self.timed.extend(other.timed);
        self.timed.sort_by_key(|(f, _)| *f);
        self.waits.extend(other.waits);
    }

    /// Read the disks this script puts in and lay them beside the machine's drive
    /// ([`Drive1541::shelve`](crate::drive1541::Drive1541::shelve)); before the first step.
    /// `first` is the file whose disk is in the drive now, if there is one: a script that
    /// names it means that disk. A file is one disk however it is written (`a.d64`,
    /// `./a.d64`): it keeps the first spelling. A disk that is in the drive or beside it under
    /// that name (a loaded state's) is not read again: it stays as it was left. `read` reads
    /// a file. The files themselves are never written to. Without a drive, a script that
    /// changes disks is an error here.
    pub fn read_disks(
        &mut self,
        m: &mut C64,
        first: Option<&Path>,
        read: impl Fn(&Path) -> Result<Vec<u8>, String>,
    ) -> Result<(), String> {
        if self.changes_disks() && m.bus.drive.is_none() {
            return Err("a script that changes disks needs a drive".into());
        }
        let place = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let actions = self.timed.iter_mut().map(|(_, a)| a);
        let waits = self.waits.iter_mut().flat_map(|w| w.now.iter_mut().chain(w.later.iter_mut().map(|(_, a)| a)));
        let mut names: Vec<&mut String> =
            actions.chain(waits).filter_map(|a| if let Action::Disk(Some(n)) = a { Some(n) } else { None }).collect();
        let Some(drive) = m.bus.drive.as_mut() else { return Ok(()) };
        if let Some(f) = first {
            drive.name_disk(&f.to_string_lossy());
        }
        // the ones it has (a loaded state's too) are not read again
        let mut known: Vec<(PathBuf, String)> =
            drive.disk_list().iter().filter(|(n, _)| !n.is_empty()).map(|(n, _)| (place(Path::new(n)), n.to_string())).collect();
        let mut bytes: usize = drive.disk_list().iter().map(|(_, g)| g.bytes()).sum();
        for n in &mut names {
            let at = place(Path::new(n.as_str()));
            if let Some((_, name)) = known.iter().find(|(p, _)| *p == at) {
                **n = name.clone();
                continue;
            }
            let disk = GcrDisk::from_image(&read(Path::new(n.as_str()))?).map_err(|e| format!("{n}: {e}"))?;
            bytes += disk.bytes();
            if bytes > MOST_DISKS {
                return Err(format!("{n}: too many disks for one machine: they take more than {} MB of memory", MOST_DISKS >> 20));
            }
            drive.shelve(n, disk);
            known.push((at, n.to_string()));
        }
        Ok(())
    }

    /// Does it take a disk out or put one in?
    pub fn changes_disks(&self) -> bool {
        let waits = self.waits.iter().flat_map(|w| w.now.iter().chain(w.later.iter().map(|(_, a)| a)));
        self.timed.iter().map(|(_, a)| a).chain(waits).any(|a| matches!(a, Action::Disk(_)))
    }

    /// Wait, after all that is there, for the `n`th arrival at an address; nothing is done then.
    pub(crate) fn wait_for_arrival(&mut self, pc: u16, n: u64) {
        self.waits.push(Wait { head: format!("@${pc:04x}:{n}"), event: Event::Arrival { pc, n }, now: vec![], later: vec![] });
    }

    /// Do what is due before the machine's next instruction. For a loop of one's own;
    /// `run_until` has it built in.
    #[inline]
    pub fn poll(&mut self, m: &mut C64) {
        let due = m.bus.frame != self.frame
            || match self.waits.get(self.happened.len()).map(|w| &w.event) {
                Some(Event::Arrival { pc, .. }) => *pc == m.cpu.pc,
                Some(Event::Read { .. }) => m.bus.read_wait.as_ref().is_none_or(|w| !w.done.is_empty()),
                _ => false,
            }
            || self.start.is_none();
        if due {
            self.work(m);
        }
    }

    #[cold]
    #[inline(never)]
    fn work(&mut self, m: &mut C64) {
        let begins = self.start.is_none() || m.bus.frame != self.frame;
        let start = *self.start.get_or_insert(m.bus.frame);
        self.frame = m.bus.frame;
        let frame = m.bus.frame.saturating_sub(start);
        // a read in the instruction before: what is counted from it can be due already, and
        // before what else is (a transfer of the RAM expansion takes frames)
        self.reads_over(start, m);
        if begins {
            self.timed_up_to(frame, m);
        }
        while let Some(w) = self.waits.get(self.happened.len()) {
            let at = match &w.event {
                Event::Text(t) => {
                    if !begins {
                        return;
                    }
                    let there = m.screen().has(t);
                    self.stale &= there;
                    if !there || self.stale {
                        return;
                    }
                    (m.bus.frame, m.bus.clock)
                }
                Event::Arrival { pc, n } => {
                    // once per instruction, however often it is asked
                    if m.cpu.pc != *pc || m.cpu.jammed || self.counted == Some(m.instructions) {
                        return;
                    }
                    self.counted = Some(m.instructions);
                    self.seen += 1;
                    if self.seen < *n {
                        return;
                    }
                    (m.bus.frame, m.bus.clock)
                }
                Event::Read { .. } => match Self::read_over(m) {
                    Some(at) => at,
                    None if m.bus.read_wait.is_some() => return,
                    None => {
                        // and the waits for reads right behind it
                        let open = self.waits[self.happened.len()..].iter().map_while(|w| match w.event {
                            Event::Read { addr, n } => Some((addr, n, w.now.clone())),
                            _ => None,
                        });
                        m.bus.read_wait = Some(Box::new(crate::c64::ReadWait { open: open.collect(), done: Default::default() }));
                        return;
                    }
                },
            };
            // it has happened
            if !matches!(w.event, Event::Read { .. }) {
                w.now.iter().for_each(|a| a.apply(&mut m.bus));
            }
            self.over(at, start);
            // a read can lie in the frame before: what came due at this one's start
            self.timed_up_to(frame, m);
        }
    }

    /// The next of the waits for a read that is over: when.
    fn read_over(m: &mut C64) -> Option<(u64, u64)> {
        let w = m.bus.read_wait.as_mut()?;
        let at = w.done.pop_front();
        if w.done.is_empty() && w.open.is_empty() {
            m.bus.read_wait = None;
        }
        at
    }

    /// The current wait is over.
    fn over(&mut self, at: (u64, u64), start: u64) {
        let i = self.happened.len();
        let (w, f) = (&self.waits[i], at.0.saturating_sub(start));
        for (n, a) in &w.later {
            let due = f.saturating_add(*n);
            let i = self.next + self.timed[self.next..].partition_point(|(t, _)| *t <= due);
            self.timed.insert(i, (due, a.clone()));
        }
        self.happened.push(Happened { what: w.head.clone(), frame: f, clock: at.1 });
        self.stale = matches!((&w.event, self.waits.get(i + 1).map(|w| &w.event)), (Event::Text(a), Some(Event::Text(b))) if a == b);
        self.seen = 0;
    }

    /// The run is over, or stops for a look: take note of the reads its last instruction made,
    /// so that [`happened`](Self::happened) has them. Nothing is carried out.
    pub fn finish(&mut self, m: &mut C64) {
        self.reads_over(self.start.unwrap_or(m.bus.frame), m);
    }

    fn reads_over(&mut self, start: u64, m: &mut C64) {
        while matches!(self.waits.get(self.happened.len()), Some(Wait { event: Event::Read { .. }, .. }))
            && let Some(at) = Self::read_over(m)
        {
            self.over(at, start);
        }
    }

    /// What a copy of it takes in memory, about.
    pub(crate) fn bytes(&self) -> usize {
        let one = |a: &Action| {
            size_of::<(u64, Action)>()
                + match a {
                    Action::Type(b) | Action::Poke { bytes: b, .. } => b.len(),
                    Action::Keys(k) => k.iter().map(|k| k.len() + size_of::<String>()).sum(),
                    Action::Disk(n) => n.as_ref().map_or(0, String::len),
                    Action::Joy { .. } => 0,
                }
        };
        let waits = self.waits.iter().map(|w| {
            size_of::<Wait>() + w.head.len() + w.now.iter().map(one).sum::<usize>() + w.later.iter().map(|(_, a)| one(a)).sum::<usize>()
        });
        self.timed.iter().map(|(_, a)| one(a)).sum::<usize>() + waits.sum::<usize>()
    }

    fn timed_up_to(&mut self, frame: u64, m: &mut C64) {
        while let Some((_, a)) = self.timed.get(self.next).filter(|(f, _)| *f <= frame) {
            a.apply(&mut m.bus);
            self.next += 1;
        }
    }

    /// `C64::run_until` with this script's input.
    pub fn run_until(&mut self, m: &mut C64, until: u64) {
        while m.bus.clock < until {
            self.poll(m);
            m.step();
        }
        self.finish(m);
    }

    /// The waits that are over, in order.
    pub fn happened(&self) -> &[Happened] {
        &self.happened
    }

    /// What the script is waiting for (`@main_loop:3`, as written); None if every wait is
    /// over.
    pub fn waiting(&self) -> Option<&str> {
        self.waits.get(self.happened.len()).map(|w| w.head.as_str())
    }

    /// Is everything carried out?
    pub fn done(&self) -> bool {
        self.waiting().is_none() && self.next == self.timed.len()
    }
}

fn parse_num(t: &str) -> Option<u64> {
    let t = t.replace('_', "");
    match t.strip_prefix('$').or_else(|| t.strip_prefix("0x")) {
        Some(h) => u64::from_str_radix(h, 16).ok(),
        None if t.starts_with('+') => None,
        None => t.parse().ok(),
    }
}

/// How long a line's first word is: up to a space, but `@"…"` with everything in its quotes.
fn head_len(line: &str) -> usize {
    let from = match line.strip_prefix("@\"") {
        Some(t) => {
            let mut escape = false;
            let end = t.find(|c| {
                let ends = c == '"' && !escape;
                escape = c == '\\' && !escape;
                ends
            });
            end.map_or(line.len(), |e| 2 + e + 1)
        }
        None => 0,
    };
    line[from..].find(char::is_whitespace).map_or(line.len(), |i| from + i)
}

/// What stands behind an `@`: `"TEXT"`, `ADDR[:N]` (or a label), `read:ADDR[:N]`.
fn parse_event(what: &str, labels: &Labels) -> Result<Event, String> {
    if let Some(t) = what.strip_prefix('"') {
        let t = t.strip_suffix('"').ok_or("the text to wait for needs a closing quote, then a space")?;
        // `\&` is the pattern's own escape
        let t = t.replace("\\\"", "\"").replace("\\\\", "\\");
        return Ok(Event::Text(t.parse()?));
    }
    let (read, what) = match what.strip_prefix("read:") {
        Some(w) => (true, w),
        None => (false, what),
    };
    let (at, n) = match what.rsplit_once(':').and_then(|(a, n)| Some((a, parse_num(n)?))) {
        Some(p) => p,
        None => (what, 1),
    };
    if n == 0 {
        return Err("counts from 1".into());
    }
    let addr = labels.address(at).ok_or_else(|| format!("{at} is no address and no label"))?;
    if !read {
        return Ok(Event::Arrival { pc: addr, n });
    }
    if !(0xd000..0xe000).contains(&addr) {
        return Err("a read can be waited for at $D000-$DFFF (the chips)".into());
    }
    Ok(Event::Read { addr, n })
}

fn word(t: &str) -> (&str, &str) {
    let t = t.trim_start();
    let end = t.find(char::is_whitespace).unwrap_or(t.len());
    (&t[..end], t[end..].trim())
}

/// `ADDR=VALUE[,VALUE...]`: the address or a label, and the bytes from there on (c64run's
/// `--poke`, a script's `poke`).
pub fn parse_poke(text: &str, labels: &Labels) -> Result<Action, String> {
    let (at, values) = text.split_once('=').ok_or_else(|| format!("a poke is ADDR=VALUE[,VALUE...]: {text}"))?;
    let addr = labels.address(at.trim()).ok_or_else(|| format!("{at} is no address and no label"))?;
    let byte = |v: &str| parse_num(v.trim()).and_then(|v| u8::try_from(v).ok()).ok_or_else(|| format!("{v} is no byte"));
    let bytes = values.split(',').map(byte).collect::<Result<Vec<u8>, String>>()?;
    Ok(Action::Poke { addr, bytes })
}

/// `DEVICE VALUE`.
pub(crate) fn parse_action(rest: &str, labels: &Labels) -> Result<Action, String> {
    let (device, value) = word(rest);
    if device.is_empty() {
        return Err("needs a device".into());
    }
    if value.is_empty() {
        return Err("needs a value".into());
    }
    Ok(match device {
        "joy1" | "joy2" => {
            let mut bits = 0u8;
            if value != "-" {
                for d in value.split(['+', ',']) {
                    bits |= match d.trim() {
                        "up" => 1,
                        "down" => 2,
                        "left" => 4,
                        "right" => 8,
                        "fire" => 16,
                        _ => return Err("joystick values are up down left right fire (joined by + or ,), or -".into()),
                    };
                }
            }
            Action::Joy { port: if device == "joy1" { 1 } else { 2 }, bits }
        }
        "keys" => {
            let keys: Vec<String> = if value == "-" {
                vec![]
            } else {
                value
                    .split(',')
                    .map(|k| match k.trim().to_lowercase().as_str() {
                        "comma" => ",".to_string(),
                        "semicolon" => ";".to_string(),
                        k => k.to_string(),
                    })
                    .collect()
            };
            for k in &keys {
                if !KEY_NAMES.iter().flatten().any(|&name| name == k) {
                    return Err(format!("no key named {k}"));
                }
            }
            Action::Keys(keys)
        }
        "type" => {
            // in quotes from start to end: the text inside (else the text as it stands)
            let chars: Vec<char> = value.chars().collect();
            let quoted = chars.first() == Some(&'"') && quoted_end(&chars, 0, false) == Some(chars.len() - 1);
            let text = if quoted { &value[1..value.len() - 1] } else { value };
            Action::Type(type_bytes(text)?)
        }
        "poke" => parse_poke(value, labels)?,
        "disk" if value == "-" => Action::Disk(None),
        "disk" => {
            // a name with a `;` or `#` in it is written in quotes
            let quoted = value.len() > 2 && value.starts_with('"') && value.ends_with('"');
            Action::Disk(Some(if quoted { &value[1..value.len() - 1] } else { value }.to_string()))
        }
        _ => return Err("devices are joy1, joy2, keys, type, poke, disk".into()),
    })
}

/// Split an input script into its lines: (number, text without its comment). A file
/// (`inline` false) splits on newlines only and numbers its lines; a script given on the
/// command line splits on `;` as well and counts the pieces. `#` starts a comment that runs
/// to the end of the line. A `type` text in quotes (`quoted_end`) keeps everything up to
/// its closing quote.
fn split_lines(script: &str, inline: bool) -> Vec<(usize, String)> {
    let chars: Vec<char> = script.chars().collect();
    let (mut lines, mut cur) = (Vec::new(), String::new());
    let (mut comment, mut no, mut i) = (false, 1, 0);
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' || (inline && c == ';') {
            lines.push((no, std::mem::take(&mut cur)));
            comment = false;
            no += 1;
        } else if comment {
        } else if c == '#' {
            comment = true;
        } else if c == '"' && cur.trim_start() == "@" {
            // the text a line waits for: all of it, up to its closing quote (if it has one)
            let rest: String = chars[i..].iter().take_while(|&&c| c != '\n').collect();
            let n = head_len(&format!("@{rest}")) - 1;
            let text = if rest[..n].ends_with('"') && n > 1 { &rest[..n] } else { "\"" };
            cur.push_str(text);
            i += text.chars().count() - 1;
        } else if let Some(end) = (c == '"' && opens_type_text(&cur)).then(|| quoted_end(&chars, i, inline)).flatten() {
            cur.extend(&chars[i..=end]);
            i = end;
        } else {
            cur.push(c);
        }
        i += 1;
    }
    lines.push((no, cur));
    lines
}

/// Is the line so far `FRAME type ` or `FRAME disk ` (so a quote now may open a quoted text)?
fn opens_type_text(cur: &str) -> bool {
    let cur = cur.trim_start();
    matches!(cur[head_len(cur)..].trim(), "type" | "disk") && cur.ends_with(char::is_whitespace)
}

/// The closing quote of a quoted `type` text opened at `open`: the next quote (not after a
/// backslash), if it ends the entry, followed only by spaces up to the end of the line, a `#`
/// comment or (inline) a `;`. None: the opening quote is part of the text (`type ",8\r"`,
/// the end of a LOAD typed in pieces); a quote inside a quoted text is written `\"`.
fn quoted_end(chars: &[char], open: usize, inline: bool) -> Option<usize> {
    let mut escape = false;
    for i in open + 1..chars.len() {
        let c = chars[i];
        if c == '\n' {
            return None;
        }
        if escape {
            escape = false;
        } else if c == '\\' {
            escape = true;
        } else if c == '"' {
            // only this quote can close the text: a later one belongs to another entry
            let rest = chars[i + 1..].iter().find(|c| **c != ' ' && **c != '\t');
            let ends = matches!(rest, None | Some('\n' | '#' | '\r')) || (inline && rest == Some(&';'));
            return ends.then_some(i);
        }
    }
    None
}

/// A `type` text as PETSCII bytes: `\r` is RETURN, `{$xx}` any byte, `{name}` a control
/// key (`TYPE_NAMES`); in a quoted text also `\"` and `\\`.
fn type_bytes(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('r') => out.push(13),
                Some(c @ ('"' | '\\')) => out.push(c as u8),
                Some(c) if c.is_ascii() => out.extend_from_slice(&[b'\\', c as u8]),
                Some(c) => return Err(format!("{c:?} is not ASCII: write it as {{$xx}}")),
                None => out.push(b'\\'),
            },
            '{' => {
                let rest = chars.as_str();
                let Some(end) = rest.find('}') else {
                    return Err(format!("{{{rest} has no closing }}"));
                };
                let name = rest[..end].to_string();
                chars = rest[end + 1..].chars();
                let byte = match name.strip_prefix('$') {
                    Some(h) => u8::from_str_radix(h, 16).ok(),
                    None => TYPE_NAMES.iter().find(|(n, _)| *n == name.to_lowercase()).map(|&(_, b)| b),
                };
                out.push(byte.ok_or_else(|| format!("{{{name}}} is no PETSCII escape ({{$xx}} or a name: {})", type_names()))?);
            }
            c if c.is_ascii() => out.push(c as u8),
            c => return Err(format!("{c:?} is not ASCII: write it as {{$xx}}")),
        }
    }
    Ok(out)
}

/// Names for `{name}` in `type` texts and their PETSCII codes.
const TYPE_NAMES: [(&str, u8); 16] = [
    ("return", 13),
    ("shift-return", 141),
    ("shift-space", 160),
    ("home", 19),
    ("clr", 147),
    ("del", 20),
    ("inst", 148),
    ("up", 145),
    ("down", 17),
    ("left", 157),
    ("right", 29),
    ("rvs-on", 18),
    ("rvs-off", 146),
    ("stop", 3),
    ("f1", 133),
    ("f7", 136),
];

fn type_names() -> String {
    TYPE_NAMES.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_input(script: &str, inline: bool) -> Result<Vec<(u64, Action)>, String> {
        Script::parse_with(script, inline, &Labels::default()).map(|s| s.timed)
    }

    #[test]
    fn input_scripts_parse() {
        let s = "# comment\n100 joy2 up+fire\n50 keys space, A ; 60 keys -\n200 type RUN\\r\n120 joy1 -";
        let p = parse_input(s, true).unwrap();
        assert_eq!(
            p,
            vec![
                (50, Action::Keys(vec!["space".into(), "a".into()])),
                (60, Action::Keys(vec![])),
                (100, Action::Joy { port: 2, bits: 0x11 }),
                (120, Action::Joy { port: 1, bits: 0 }),
                (200, Action::Type(b"RUN\r".to_vec())),
            ]
        );
        assert_eq!(parse_input("100  joy2  fire", true).unwrap(), vec![(100, Action::Joy { port: 2, bits: 0x10 })]);
        assert_eq!(parse_input("\t5\tkeys\t a , b ", true).unwrap()[0].0, 5);
        assert!(parse_input("10 joy2", true).is_err());
        assert!(parse_input("10 joy2 jump", true).is_err());
        assert!(parse_input("10 keys enter", true).is_err());
        assert!(parse_input("x joy2 up", true).is_err());
        // longer texts are queued (as VICE's kbdbuf), not cut
        assert_eq!(parse_input("10 type 12345678901", true).unwrap()[0].1, Action::Type(b"12345678901".to_vec()));
    }

    #[test]
    fn input_files_split_on_newlines_only() {
        // a `;` in a comment or a quoted text does not split a file; errors name file lines
        let f = "# start; then fire\n10 joy2 fire # hold; it\n20 type \"PRINT#15,A;B \"\n\n30 joy2 up,left\n";
        assert_eq!(
            parse_input(f, false).unwrap(),
            vec![
                (10, Action::Joy { port: 2, bits: 0x10 }),
                (20, Action::Type(b"PRINT#15,A;B ".to_vec())),
                (30, Action::Joy { port: 2, bits: 0x05 }),
            ]
        );
        let e = parse_input("10 joy2 fire\n# x; y\n\n40 joy2 jump\n", false).unwrap_err();
        assert!(e.starts_with("input line 4:"), "{e}");
        // inline, `;` still separates, but not inside a quoted text
        assert_eq!(
            parse_input("5 type \"A;B\";6 keys comma,semicolon", true).unwrap(),
            vec![(5, Action::Type(b"A;B".to_vec())), (6, Action::Keys(vec![",".into(), ";".into()]))]
        );
        // a quote that does not close the entry is typed (a LOAD"…" typed in pieces)
        assert_eq!(
            parse_input("30 type \",8\\r;40 type \"AB\" x;50 type NEW\\r", true).unwrap(),
            vec![
                (30, Action::Type(b"\",8\r".to_vec())),
                (40, Action::Type(b"\"AB\" x".to_vec())),
                (50, Action::Type(b"NEW\r".to_vec())),
            ]
        );
        assert_eq!(parse_input("10 type LOAD\"SEQUE\n30 type \",8\\r # end", false).unwrap()[1].1, Action::Type(b"\",8\r".to_vec()));
        // only the next quote can close a quoted text: a later entry's quotes stay its own
        assert_eq!(
            parse_input("1 type \",8\\r;2 type \"HELLO\"", true).unwrap(),
            vec![(1, Action::Type(b"\",8\r".to_vec())), (2, Action::Type(b"HELLO".to_vec()))]
        );
        assert_eq!(parse_input("3 type \"SAY \\\"HI\\\"\"", true).unwrap()[0].1, Action::Type(b"SAY \"HI\"".to_vec()));
    }

    #[test]
    fn type_texts_take_petscii_escapes() {
        assert_eq!(type_bytes("{$a0}SONG{return}").unwrap(), b"\xa0SONG\r");
        assert_eq!(type_bytes("{shift-space}{CLR}\\\"x").unwrap(), b"\xa0\x93\"x");
        assert_eq!(type_bytes("LOAD\"GIGA").unwrap(), b"LOAD\"GIGA"); // unquoted, as before
        assert!(type_bytes("{nope}").is_err());
        assert!(type_bytes("ä").is_err());
        assert!(type_bytes("\\ä").is_err());
        assert!(type_bytes("{return").is_err());
        assert_eq!(type_bytes("a\\b").unwrap(), b"a\\b");
    }

    #[test]
    fn waits_parse() {
        let labels = Labels::parse("main_loop = $0810\nread = $0900\nmain::go = $0a00").unwrap();
        let p = |s: &str| Script::parse_with(s, true, &labels);
        let event = |s: &str| p(&format!("{s} joy2 fire")).map(|s| s.waits[0].event.clone());
        assert_eq!(event("@main_loop"), Ok(Event::Arrival { pc: 0x810, n: 1 }));
        assert_eq!(event("@main_loop:3"), Ok(Event::Arrival { pc: 0x810, n: 3 }));
        assert_eq!(event("@$0810:3"), Ok(Event::Arrival { pc: 0x810, n: 3 }));
        assert_eq!(event("@main::go"), Ok(Event::Arrival { pc: 0xa00, n: 1 }));
        assert_eq!(event("@read"), Ok(Event::Arrival { pc: 0x900, n: 1 }));
        assert_eq!(event("@read:$dc00:50"), Ok(Event::Read { addr: 0xdc00, n: 50 }));
        assert_eq!(event("@read:$dc01"), Ok(Event::Read { addr: 0xdc01, n: 1 }));
        // a text keeps its spaces, `;`, `#` and escaped quotes
        assert_eq!(event("@\"A; B # \\\"C\\\\\""), Ok(Event::Text("A; B # \"C\\".parse().unwrap())));
        // and a quoted text to type after it works as ever
        let s = p("@\"READY.\" type \"A;B\";+3 keys a").unwrap();
        assert_eq!(s.waits[0].now, [Action::Type(b"A;B".to_vec())]);
        assert_eq!(s.waits[0].later, [(3, Action::Keys(vec!["a".into()]))]);
        for bad in ["@", "@nowhere", "@$10000", "@main_loop:0", "@read:$0400", "@read:$dc00:0", "@\"\"", "@\"open", "+3", "+x"] {
            assert!(event(bad).is_err(), "{bad}");
        }
        assert!(p("@main_loop").is_err(), "no action");
        let e = Script::parse("1 joy2 -\n@\"A\"joy2 fire\n").unwrap_err();
        assert!(e.starts_with("input line 2:"), "{e}");
    }

    #[test]
    fn plus_counts_from_the_line_above() {
        let s = Script::parse("100 joy2 fire\n+10 joy2 -\n+5 joy2 up\n50 keys a\n+1 keys -").unwrap();
        assert_eq!(s.timed.iter().map(|t| t.0).collect::<Vec<_>>(), [50, 51, 100, 110, 115]);
        let s = Script::parse("@$0810 joy2 fire\n+0 keys a\n+10 joy2 -\n+5 joy2 up\n").unwrap();
        assert_eq!((s.waits[0].now.len(), s.waits[0].later.iter().map(|l| l.0).collect::<Vec<_>>()), (2, vec![10, 15]));
    }

    #[test]
    fn disk_lines_parse() {
        let disk = |s: &str| Action::Disk(Some(s.to_string()));
        assert_eq!(parse_input("5 disk b.d64;6 disk -", true).unwrap(), [(5, disk("b.d64")), (6, Action::Disk(None))]);
        assert_eq!(parse_input("5 disk my games/side 2.d64 # note", false).unwrap(), [(5, disk("my games/side 2.d64"))]);
        // `;` and `#` in a name need quotes
        assert_eq!(
            parse_input("5 disk \"a;b #2.d64\";6 disk c.d64", true).unwrap(),
            [(5, disk("a;b #2.d64")), (6, disk("c.d64"))]
        );
        assert!(parse_input("5 disk", true).is_err());
        assert!(!Script::parse("5 joy2 fire").unwrap().changes_disks());
        for s in ["5 disk -", "@$0810 disk b.d64", "@$0810 keys a\n+5 disk b.d64"] {
            assert!(Script::parse(s).unwrap().changes_disks(), "{s}");
        }
    }

    /// One file is one disk, however its name is written, and is read once.
    #[test]
    fn a_disk_file_is_one_disk() {
        let Ok(roms) = crate::c64::Roms::find() else { return };
        let dir = std::env::temp_dir().join(format!("r65-disks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["a.d64", "b.d64"] {
            std::fs::write(dir.join(n), crate::gcr::format_d64(n.as_bytes(), *b"XY")).unwrap();
        }
        let at = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let text = format!("1 disk {}\n2 disk {}\n@$0810 disk {}\n+5 disk {}\n", at("b.d64"), at("./a.d64"), at("./b.d64"), at("a.d64"));
        let mut s = Script::parse(&text).unwrap();
        let mut m = C64::new(roms);
        let read = std::cell::RefCell::new(Vec::new());
        let reader = |p: &Path| {
            read.borrow_mut().push(p.to_path_buf());
            std::fs::read(p).map_err(|e| e.to_string())
        };
        let a = GcrDisk::from_image(&std::fs::read(dir.join("a.d64")).unwrap()).unwrap();
        assert!(s.read_disks(&mut m, None, reader).unwrap_err().contains("needs a drive"));
        m.attach_drive(&[0; 0x4000], Some(a)).unwrap();
        s.read_disks(&mut m, Some(&dir.join("a.d64")), reader).unwrap();
        assert_eq!(*read.borrow(), [dir.join("b.d64")]);
        let named = |n: &str| Action::Disk(Some(at(n)));
        assert_eq!(s.timed.iter().map(|t| t.1.clone()).collect::<Vec<_>>(), [named("b.d64"), named("a.d64")]);
        assert_eq!((&s.waits[0].now[0], &s.waits[0].later[0].1), (&named("b.d64"), &named("a.d64")));
        let missing = Script::parse(&format!("1 disk {}", at("c.d64"))).unwrap().read_disks(&mut m, None, reader);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(missing.is_err());
    }
}
