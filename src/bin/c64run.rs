//! Run a C64 PRG (or a `.sid` tune) headless: boot, load, RUN, run for a while, check, report.
//!
//!     c64run GAME.prg|TUNE.sid|DISK.d64 [--file NAME] [--disk DISK.d64 [--disk-out OUT.d64]]
//!                     [--cycles N | --frames N | --seconds S | --frames-after-start N]
//!                     [--input SCRIPT]
//!                     [--until-text TEXT]... [--expect-text TEXT]... [--expect ADDR=VALUE]...
//!                     [--peek [ram:|io:]ADDR[:COUNT]]... [--disasm ADDR|LABEL[:N]]... [--labels FILE] [--trace ADDR]... [--shot OUT.png]
//!                     [--shots-every FRAMES DIR]
//!                     [--text] [--no-badlines] [--collisions] [--quick-start] [--py65]
//!                     [--ram OUT.bin] [--debugcart] [--old-cia] [--seed N]
//!                     [--profile LABELS [--profile-from FRAME] [--profile-top N]]
//!                     [--sid 6581|8580] [--wav FILE] [--mute VOICES] [--song N]
//!                     [--sid-log FILE] [--expect-sound VOICES [--sound-window FRAMES]]
//!
//! The program is started when VICE would start it (`x64sc -autostartprgmode 1
//! +autostart-delay-random`): one instruction after 3 s. --quick-start starts it as soon as
//! BASIC is READY instead (about 0.8 s earlier, so frames and cycles no longer line up with
//! VICE's).
//!
//! The CPU behaves as the real chip (`Mpu::real_chip`): every bus cycle in the chip's
//! order (dummy reads included), undocumented opcodes, the chip's cycle counts; each
//! access is one cycle of C64 time. A JAM opcode stops the CPU and counts as a failed
//! check; the rest of the machine runs on to the end of the budget, as in VICE run with
//! `-console` (no JAM dialog), so a picture at the end matches VICE's. --py65 runs py65's CPU instead (its instructions, registers and memory accesses
//! exactly; the C64's time then passes per instruction, not per cycle).
//!
//! The machine is VICE's default, a C64C: its CIAs are 8521s and its SID an 8580. --old-cia
//! gives it the 6526 of the older boards, whose timer interrupts come one cycle later;
//! --sid 6581 the older SID (VICE: -sidmodel 0).
//!
//! VICE draws random numbers for a few things: about 520 flipped bits in the RAM at
//! power-on, a jitter of 0-3 cycles on every TOD tick, the leak time of floating port
//! bits. c64run draws the same numbers in the same order as `x64sc -seed N` (but where a
//! CIA 1 and a CIA 2 TOD tick fall into the same cycle VICE takes them in its own order,
//! r65 CIA 1 first); --seed N (default 1) picks N. VICE without -seed seeds itself from the time of day. Put another
//! option between VICE's `-default` and `-seed` (`-default -warp -seed 1`): with `-seed`
//! right after `-default` (or before it) VICE's power-on RAM is a different one.
//!
//! Two clocks. The budget (one of the four) counts from power-on: --cycles N like VICE's
//! -limitcycles (stolen cycles included; default 100 M), --frames N as N frames' cycles.
//! --seconds S and --frames-after-start N count from the program start instead (about
//! 150 frames later). Everything a run reports or acts on per frame counts frames from the program
//! start: --input, --until-text, --shots-every (and the shots' names), --profile-from,
//! --sid-log; the report gives the frame since power-on the program started in.
//!
//! --shot OUT.png saves the picture at the end; --shots-every N DIR one every N frames
//! from the program start, named by that frame (DIR/f000150.png). Missing folders are made.
//! Both are VICE's screenshot size and colours (384x272).
//!
//! Checks (exit status 1 if one fails, 2 for errors):
//! * --until-text TEXT: milestones that must appear on the screen, in the given order
//!   (checked once per frame). The screen's text is read two ways and a milestone counts
//!   in either: in the lower-case set (`screen_text`: codes 1-26 are a-z, 65-90 A-Z,
//!   0.1's only reading, so `ready.`) and in the set the VIC shows ($D018, $DD00: the
//!   KERNAL's upper-case set gives `READY.`). The run stops at the last one, at the
//!   start of the frame it was seen in: the picture (--shot) can be half drawn then; each
//!   reports the frame (counted from the program start) and cycle it appeared at. Each
//!   milestone counts only once its text has been off the screen since the one before
//!   was found (for the first: since the program start), so a text that is already there
//!   (READY., a word of the status line, the same text twice) has to go and come back. A
//!   milestone that fails is followed by the later ones and the frame each was seen at
//!   meanwhile; one that never counted says whether its text was there all along.
//! * --expect-text TEXT: must be on the screen at the end (in either reading).
//!
//! --text prints the screen at the end (as on a failed check) in the set the VIC shows;
//! a set in RAM is read as the ROM set its letters come from.
//! * --expect ADDR=VALUE: the byte the CPU sees at ADDR at the end.
//! * --debugcart: the run stops when the program writes to $D7FF (VICE's "debug
//!   cartridge", used by test programs to report their result); 0 passes. The first write
//!   counts (`INC $D7FF` writes twice), and none after the cycle budget.
//!
//! --peek ADDR[:COUNT] prints memory at the end, as the CPU sees it ($D000-$DFFF is I/O,
//! the character ROM or RAM as $01 says). Numbers: decimal (`30` is 30), $hex or 0xhex.
//! `--peek ram:ADDR[:COUNT]` reads the RAM under the ROMs and I/O, `--peek io:ADDR[:COUNT]`
//! the chips at $D000-$DFFF (VIC, SID, colour RAM, CIAs) whatever $01 says, like
//! `bank ram` and `bank io` in VICE's monitor (the SID's registers as last written).
//! An I/O address reads as the CPU would read it then (the serial lines at $DD00, the
//! VIC's byte in colour RAM's upper bits and at $DE00-$DFFF), its side effects left out;
//! --expect reads the same way.
//!
//! --disasm ADDR[:N] (repeatable) disassembles N instructions (default 16) from ADDR at
//! the end, as the CPU sees memory then; ADDR can be a label. Undocumented opcodes get
//! VICE's monitor names (LAX, NOOP, JAM …); with --py65 py65's `???`, one byte each. Labels name addresses and
//! operands: --labels FILE (the formats of --profile), else --profile's.
//!
//! --trace ADDR (repeatable) prints a line for every time the CPU reaches ADDR, from
//! power-on: the clock, the raster line and the cycle in it at the instruction's start
//! (before a badline or sprite fetch holds up its opcode fetch, as VICE's monitor stamps
//! it) and A, X, Y, SP and P before it, as `trace exec` in VICE's monitor does. tools/vice-trace.sh compares the two. --trace 8:ADDR does the same for the
//! drive's CPU (needs a disk): the C64 clock is the one at which the drive was caught up,
//! which is the clock VICE's monitor prints for `trace exec 8:ADDR`; the drive's own clock
//! follows.
//!
//! --disk DISK.d64 connects a 1541 as unit 8 with the disk in it (`r65::drive1541`: the
//! drive's own CPU and DOS ROM, as VICE's true drive emulation; the ROM comes from the VICE
//! install or $R65_DRIVE_ROM). The program then loads its files through the serial bus.
//! A .d64 given instead of a program is booted as `x64sc -autostart DISK.d64` boots it:
//! LOAD"*",8,1 typed at VICE's moment (READY. above the cursor, from 3 s on), RUN once
//! READY. is back (--quick-start: as soon as BASIC is READY); a program that starts
//! itself (leaves the ROMs for RAM after LOADING) gets no RUN, as in VICE. The LOAD has to
//! finish within the budget (with --seconds or --frames-after-start: within 10 minutes).
//! --file NAME loads NAME instead of the disk's first file (as `-autostart
//! DISK.d64:name`; cut at a $A0, empty is `*`). With --disk
//! and no program the C64 boots to READY and --input types the rest (frames then count
//! from READY). --disk-out OUT.d64 writes the disk as it is at the end (with what the
//! program saved), as VICE writes a .d64 back: each written track decoded sector by
//! sector, with error bytes for the sectors that did not decode (added if the image had
//! none, cleared for the ones written good); tracks beyond the image are not kept.
//!
//! --input SCRIPT feeds the joysticks and keyboard by frame, counted from the program
//! start. SCRIPT is a file (one line per entry, `#` comments to the end of the line;
//! errors name the file's line) or the script itself, with `;` between entries (a value
//! with `;` or a newline is always taken as a script):
//!
//!     # frame  device  value
//!     100  joy2  fire            held until the next joy2 line
//!     130  joy2  up+left+fire    up down left right fire, joined by + or ,
//!     150  joy2  -               released
//!     200  keys  space,lshift    held until the next keys line (names: r65::c64::KEY_NAMES;
//!     210  keys  -                  `comma` and `semicolon` for those two)
//!     300  type  LOAD"$",8\r     through the KERNAL keyboard buffer (BASIC/GETIN only)
//!     400  type  "PRINT#15,A;B "  quoted: kept as written, `;` and `#` included (a quote
//!                                   inside is \"; else the first quote is typed)
//!
//! `type` queues its text as VICE's keyboard buffer does: none before cycle 985,248 (VICE's
//! wait for the KERNAL), then 10 keys when the buffer is empty, the rest whenever the
//! program has read them (checked at each frame start), so a
//! text of any length works and none is lost (VICE's own queue, -keybuf, holds 16,384
//! characters and ends at a zero byte; r65's takes any length and `{$00}`). In it `\r` is RETURN, `{$xx}` any PETSCII
//! code (`{$a0}`, umlauts of a German charset), `{shift-space}`, `{return}`, `{home}`,
//! `{clr}`, `{del}`, `{inst}`, `{up}`, `{down}`, `{left}`, `{right}`, `{rvs-on}`,
//! `{rvs-off}`, `{stop}`, `{f1}`, `{f7}`, `{shift-return}` the keys; quoted also `\"` and `\\`.
//!
//! --profile LABELS prints, after the run, the cycles each routine took per frame: calls,
//! its own cycles ("self") and those of everything it called ("incl"), average and
//! maximum, with the frame of the maximum. LABELS is acme's symbol list (`acme -l`),
//! VICE's label format (`acme --vicelabels`, Oscar64's `.lbl`, cc65's `cl65 -g -Ln FILE`)
//! or `-` for none. Frames
//! are counted from the program start; --profile-from FRAME skips the ones before (a
//! title screen), --profile-top N prints N routines (default 40). How a routine is told
//! apart: `r65::profile`.
//!
//! --wav FILE writes the SID's sound (16-bit mono, 44.1 kHz). r65 renders it itself
//! (`r65::sid::Audio`, `r65::sidsound`: reSID's analogue side as VICE 3.10 runs it). The
//! file is VICE's file sample for sample: it begins where VICE's wav of the autostarted
//! program begins (`sid::VICE_WAV_FIRST`; with --quick-start or a .d64 at the program
//! start, with --disk alone at READY: VICE's start is not pinned there), and
//! VICE has to run with `-seed 1` (`x64sc -console -default -sound -seed 1 -sounddev wav
//! -soundarg OUT.wav -soundrate 44100 -autostartprgmode 1 +autostart-delay-random
//! -limitcycles N -autostart GAME.prg`, not in warp mode). Keep an option between
//! `-default` and `-seed`: right after `-default` VICE powers up with another RAM, and a
//! program that reads uninitialised RAM then sounds different. The file runs to the end
//! of the budget; VICE writes its wav in whole sound fragments (`-soundfragsize`: 32
//! samples by default on macOS, 128 elsewhere) and leaves out the last, unfinished one, so
//! its file is c64run's cut to a whole fragment. The filter's noise comes from the C
//! library's `rand()` in VICE; r65 draws the sequence of macOS's, where it was measured
//! (VICE on another system draws other noise, and its wav differs a little). It clocks
//! the SID every cycle:
//! about 17x real time instead of 93x, plus 0.2-0.5 s for the tables. --mute 1,3 takes
//! voices out of the mix as VICE's voice mask does; --mute d keeps the sound's volume at
//! 15 whatever $D418 says, which silences volume-register digis (and fades). Muting all
//! three voices silences most of them (they are the voices' DC offsets, scaled), but not
//! on a 6581 whose $D418 switches the filter outputs on (their offset, as in reSID).
//!
//! A `.sid` file (PSID/RSID, recognised by its first bytes) is started as VICE's vsid
//! starts it (`r65::psid`): VICE's driver at power-on, INIT with the song (--song N,
//! default the header's; 0 too), PLAY from the raster or CIA interrupt the header asks for. The
//! SID is the header's model unless --sid says otherwise; the wav starts at power-on. vsid
//! runs VICE's older x64 CPU core, so its wav differs from r65's by 1-3% (rms) once the
//! tune plays (the setup up to the driver's volume write is identical); the same tune as a
//! PRG is exact to x64sc. Not supported: MUS, BASIC RSIDs, tunes for two or three SIDs.
//!
//! --sid-log FILE writes every SID register write from the program start on, one per
//! line: clock, frame (from the program start), raster line, cycle in it, register
//! ($D400-$D41F; mirrors folded), value.
//!
//! Sound is not played, but the SID's envelopes run (`r65::sid`), so it is known which
//! voices sound: envelope above zero, a waveform without the test bit, a frequency, the
//! volume up. The report says in how many of the last 50 frames each voice sounded.
//! --expect-sound 1,2,3 fails the run if a listed voice was silent in all of them (the
//! music has stopped or a voice died), and fails a run shorter than the window;
//! --sound-window FRAMES changes the 50.
//!
//! Sprite collisions ($D01E/$D01F and their interrupts) are found line by line from the
//! program's first read of those registers or its first enabling of a collision
//! interrupt on (about 3.5 times slower from then); --collisions does it from the start.
//! A read in the middle of a line sees the pixels drawn up to its cycle, as in VICE.
//! A program that only polls $D019 for the collision bits needs --collisions.
//! Pictures are drawn on demand either way.
use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use r65::c64::{Bank, Roms, C64, CYCLES_PER_FRAME, KEY_NAMES};
use r65::addressing::AddressParser;
use r65::disassembler::{Disassembler, MPU6502, NMOS6502};
use r65::profile::{Labels, Profiler};

/// The usage: this file's doc comment (`--help`, `-h`).
fn help() -> String {
    include_str!("c64run.rs")
        .lines()
        .take_while(|l| l.starts_with("//!"))
        .map(|l| l.strip_prefix("//! ").unwrap_or(l.trim_start_matches("//!")))
        .collect::<Vec<_>>()
        .join("\n")
}

fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("c64run: {msg}");
    std::process::exit(2)
}

fn parse_num(t: &str) -> Option<u64> {
    let t = t.replace('_', "");
    if let Some(h) = t.strip_prefix('$').or_else(|| t.strip_prefix("0x")) {
        u64::from_str_radix(h, 16).ok()
    } else {
        t.parse().ok()
    }
}

/// An option's value: not missing, not empty, and not the next option (`--shot --text`
/// is a forgotten file name, not a picture named `--text`).
fn value(v: Option<OsString>, flag: &str, what: &str) -> OsString {
    let v = v.filter(|v| !v.is_empty()).unwrap_or_else(|| die(format!("{flag} needs {what}")));
    let t = v.to_string_lossy();
    if t.len() > 2 && t.starts_with("--") && t[2..].chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        die(format!("{flag} needs {what}, not the option {t}"));
    }
    v
}

fn num(v: Option<OsString>, flag: &str) -> u64 {
    let v = value(v, flag, "a number");
    let t = v.to_string_lossy();
    parse_num(&t).unwrap_or_else(|| die(format!("{flag}: not a number: {t}")))
}

fn text(v: Option<OsString>, flag: &str) -> String {
    value(v, flag, "a value").to_string_lossy().into_owned()
}

fn path(v: Option<OsString>, flag: &str) -> PathBuf {
    value(v, flag, "a path").into()
}

/// An input file, read up to the largest c64run takes (a 42-track .d64 with error bytes).
fn read_input(p: &std::path::Path) -> Vec<u8> {
    use std::io::Read;
    const MAX: u64 = 206_114;
    let f = std::fs::File::open(p).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
    let mut v = Vec::new();
    f.take(MAX + 1).read_to_end(&mut v).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
    if v.len() as u64 > MAX {
        die(format!("{}: more than {MAX} bytes, too big for a PRG, .sid or .d64", p.display()));
    }
    v
}

/// The budget without one of the options: 100 M cycles from power-on.
const DEFAULT_CYCLES: u64 = 100_000_000;

/// What ends the run: one of these.
#[derive(Clone, Copy, PartialEq)]
enum Budget {
    /// --cycles N or --frames N: N cycles from power-on.
    Cycles(u64),
    /// --seconds S, from the program start.
    Seconds(f64),
    /// --frames-after-start N.
    FramesAfterStart(u64),
}

/// The screen's text in both readings (`C64::screen_text`, the lower-case set's, and
/// `screen_text_shown`, the set the VIC shows): a milestone counts in either, so `ready.`
/// and `READY.` both find BASIC's prompt.
struct Screen {
    lower: String,
    shown: String,
}

impl Screen {
    fn of(m: &C64) -> Screen {
        Screen { lower: m.screen_text(), shown: m.screen_text_shown() }
    }

    fn contains(&self, t: &str) -> bool {
        self.lower.contains(t) || self.shown.contains(t)
    }
}

/// The flags as VICE's monitor shows them: `NV-BDIZC`, a `.` for each one clear.
fn flags(p: u8) -> String {
    "NV-BDIZC".chars().enumerate().map(|(i, f)| if f == '-' || p & (0x80 >> i) != 0 { f } else { '.' }).collect()
}

/// A label file (`-`: none).
fn read_labels(p: &std::path::Path) -> Labels {
    if p.as_os_str() == "-" {
        return Labels::default();
    }
    let t = std::fs::read(p).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
    Labels::parse(&String::from_utf8_lossy(&t)).unwrap_or_else(|e| die(format!("{}: {e}", p.display())))
}

fn addr(t: &str, flag: &str) -> u16 {
    parse_num(t)
        .filter(|&a| a <= 0xffff)
        .unwrap_or_else(|| die(format!("{flag}: not an address: {t}"))) as u16
}

#[derive(Debug, Clone, PartialEq)]
enum Action {
    Joy { port: u8, bits: u8 },
    Keys(Vec<String>),
    Type(Vec<u8>),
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

/// Is the line so far `FRAME type ` (so a quote now may open a quoted text)?
fn opens_type_text(cur: &str) -> bool {
    let words: Vec<&str> = cur.split_whitespace().collect();
    words.len() == 2 && words[1] == "type" && cur.ends_with(char::is_whitespace)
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

/// Parse an input script into (frame, action), sorted by frame (stable).
fn parse_input(script: &str, inline: bool) -> Result<Vec<(u64, Action)>, String> {
    let mut out = Vec::new();
    for (n, raw) in split_lines(script, inline) {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let err = |m: &str| format!("input {} {n}: {m}: {line:?}", if inline { "part" } else { "line" });
        // frame and device are words; the value is the rest of the line (any spacing)
        let word = |t: &str| -> (String, String) {
            let t = t.trim_start();
            let end = t.find(char::is_whitespace).unwrap_or(t.len());
            (t[..end].to_string(), t[end..].trim().to_string())
        };
        let (frame, rest) = word(line);
        let frame = parse_num(&frame).ok_or_else(|| err("needs a frame number first"))?;
        let (device, value) = word(&rest);
        let (device, value) = (device.as_str(), value.as_str());
        if device.is_empty() {
            return Err(err("needs a device"));
        }
        if value.is_empty() {
            return Err(err("needs a value"));
        }
        let action = match device {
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
                            _ => return Err(err("joystick values are up down left right fire (joined by + or ,), or -")),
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
                        return Err(err(&format!("no key named {k}")));
                    }
                }
                Action::Keys(keys)
            }
            "type" => {
                // in quotes from start to end: the text inside (else the text as it stands)
                let chars: Vec<char> = value.chars().collect();
                let quoted = chars.first() == Some(&'"') && quoted_end(&chars, 0, false) == Some(chars.len() - 1);
                let text = if quoted { &value[1..value.len() - 1] } else { value };
                Action::Type(type_bytes(text).map_err(|e| err(&e))?)
            }
            _ => return Err(err("devices are joy1, joy2, keys, type")),
        };
        out.push((frame, action));
    }
    out.sort_by_key(|(f, _)| *f);
    Ok(out)
}

fn apply(m: &mut C64, a: &Action) {
    match a {
        Action::Joy { port: 1, bits } => m.bus.joy1 = !bits,
        Action::Joy { bits, .. } => m.bus.joy2 = !bits,
        Action::Keys(keys) => {
            m.bus.release_keys();
            for k in keys {
                m.bus.press(k);
            }
        }
        Action::Type(bytes) => m.bus.queue_keys(bytes),
    }
}

fn main() {
    // `c64run … | head`: when the reader has gone, stop quietly (exit 141, as a program
    // the pipe's signal ends) instead of a panic about printing
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let p = info.payload();
        let msg = p.downcast_ref::<String>().map(String::as_str).or_else(|| p.downcast_ref::<&str>().copied());
        if msg.is_some_and(|m| m.starts_with("failed printing to std") && m.contains("Broken pipe")) {
            std::process::exit(141);
        }
        report(info);
    }));
    let mut args = std::env::args_os().skip(1);
    let mut prg = None;
    let mut budget: Option<(Budget, String)> = None;
    let mut set_budget = |b: Budget, flag: &str| {
        if let Some((_, was)) = &budget {
            die(format!("{flag} and {was}: one budget only"));
        }
        budget = Some((b, flag.to_string()));
    };
    let mut shot: Option<PathBuf> = None;
    let mut every: Option<(u64, PathBuf)> = None;
    let mut show_text = false;
    let mut badlines = true;
    let mut collisions = false;
    let mut quick = false;
    let mut file: Option<String> = None;
    let mut debugcart = false;
    let mut old_cia = false;
    let mut py65 = false;
    let mut seed = 1u64;
    let mut ram_out: Option<PathBuf> = None;
    let mut input: Vec<(u64, Action)> = Vec::new();
    let mut until: Vec<String> = Vec::new();
    let mut expect_text: Vec<String> = Vec::new();
    let mut expect: Vec<(u16, u8)> = Vec::new();
    let mut peeks: Vec<(Bank, u16, u16)> = Vec::new();
    let mut trace: Vec<u16> = Vec::new();
    let mut profile: Option<PathBuf> = None;
    let mut labels_file: Option<PathBuf> = None;
    let mut disasm: Vec<(String, u32)> = Vec::new();
    let mut profile_from: u64 = 0;
    let mut profile_top: usize = 40;
    let mut sid_log: Option<PathBuf> = None;
    let mut expect_sound: Vec<usize> = Vec::new();
    let mut sound_window: usize = 50;
    let mut sid_model: Option<r65::sid::Model> = None;
    let mut song: u16 = 0;
    let mut wav: Option<PathBuf> = None;
    let mut mute: u8 = 0;
    let mut mute_digis = false;
    let mut disk: Option<PathBuf> = None;
    let mut trace8: Vec<u16> = Vec::new();
    let mut disk_out: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        let a = arg.to_string_lossy();
        match a.as_ref() {
            "--help" | "-h" => {
                println!("{}", help());
                return;
            }
            "--cycles" => set_budget(Budget::Cycles(num(args.next(), "--cycles")), "--cycles"),
            "--frames" => {
                let n = num(args.next(), "--frames").checked_mul(CYCLES_PER_FRAME).unwrap_or_else(|| die("--frames: too many"));
                set_budget(Budget::Cycles(n), "--frames")
            }
            "--frames-after-start" => set_budget(Budget::FramesAfterStart(num(args.next(), "--frames-after-start")), "--frames-after-start"),
            "--shot" => shot = Some(path(args.next(), "--shot")),
            "--shots-every" => {
                let n = num(args.next(), "--shots-every");
                if n == 0 {
                    die("--shots-every: frame count must be at least 1");
                }
                every = Some((n, path(args.next(), "--shots-every")))
            }
            "--input" => {
                // a file, or the script itself: a value with `;` or a newline always is one;
                // another is one when no file of that name can be read and it parses
                let v = text(args.next(), "--input");
                let parsed = if v.contains([';', '\n']) {
                    parse_input(&v, true)
                } else {
                    match std::fs::read_to_string(&v) {
                        Ok(s) => parse_input(&s, false).map_err(|e| format!("{v}: {e}")),
                        // a value that starts with a frame number is a script: its own error
                        Err(e) => parse_input(&v, true).map_err(|pe| {
                            if v.trim_start().starts_with(|c: char| c.is_ascii_digit()) { pe } else { format!("--input {v}: {e}") }
                        }),
                    }
                };
                input.extend(parsed.unwrap_or_else(|e| die(e)));
                input.sort_by_key(|(f, _)| *f);
            }
            "--until-text" => until.push(text(args.next(), "--until-text")),
            "--expect-text" => expect_text.push(text(args.next(), "--expect-text")),
            "--expect" => {
                let v = text(args.next(), "--expect");
                let (a, b) = v.split_once('=').unwrap_or_else(|| die(format!("--expect wants ADDR=VALUE: {v}")));
                let val = parse_num(b)
                    .filter(|&x| x <= 0xff)
                    .unwrap_or_else(|| die(format!("--expect: not a byte: {b}")));
                expect.push((addr(a, "--expect"), val as u8));
            }
            "--peek" => {
                let v = text(args.next(), "--peek");
                let (bank, v) = match v.split_once(':') {
                    Some(("ram", rest)) => (Bank::Ram, rest),
                    Some(("io", rest)) => (Bank::Io, rest),
                    Some(("cpu", rest)) => (Bank::Cpu, rest),
                    _ => (Bank::Cpu, v.as_str()),
                };
                let (a, n) = v.split_once(':').unwrap_or((v, "1"));
                let n = parse_num(n)
                    .filter(|&n| (1..=0x10000).contains(&n))
                    .unwrap_or_else(|| die(format!("--peek: bad count {n}")));
                peeks.push((bank, addr(a, "--peek"), (n - 1) as u16));
            }
            "--trace" => {
                let v = text(args.next(), "--trace");
                match v.strip_prefix("8:") {
                    Some(a) => trace8.push(addr(a, "--trace")),
                    None => trace.push(addr(&v, "--trace")),
                }
            }
            "--profile" => profile = Some(path(args.next(), "--profile")),
            "--labels" => labels_file = Some(path(args.next(), "--labels")),
            "--disasm" => {
                let v = text(args.next(), "--disasm");
                let (at, n) = v.split_once(':').unwrap_or((&v, "16"));
                let n = parse_num(n)
                    .filter(|&n| (1..=0x10000).contains(&n))
                    .unwrap_or_else(|| die(format!("--disasm: bad count {n}")));
                disasm.push((at.to_string(), n as u32));
            }
            "--profile-from" => profile_from = num(args.next(), "--profile-from"),
            "--profile-top" => profile_top = num(args.next(), "--profile-top") as usize,
            "--sid" => {
                sid_model = Some(match text(args.next(), "--sid").as_str() {
                    "6581" => r65::sid::Model::Mos6581,
                    "8580" => r65::sid::Model::Mos8580,
                    v => die(format!("--sid wants 6581 or 8580: {v}")),
                })
            }
            "--song" => {
                song = num(args.next(), "--song").try_into().unwrap_or_else(|_| die("--song: 0 (the header's) or 1-65535"))
            }
            "--wav" => wav = Some(path(args.next(), "--wav")),
            "--seconds" => {
                let v = text(args.next(), "--seconds");
                let s = v.parse::<f64>().ok().filter(|s| *s > 0.0 && *s < 1e6).unwrap_or_else(|| die(format!("--seconds: not a duration: {v}")));
                set_budget(Budget::Seconds(s), "--seconds")
            }
            "--mute" => {
                let v = text(args.next(), "--mute");
                for c in v.chars().filter(|c| *c != ',') {
                    match c {
                        '1'..='3' => mute |= 1 << (c as u8 - b'1'),
                        'd' => mute_digis = true,
                        _ => die(format!("--mute wants voices 1-3 and d for the digis (\"1,3\", \"d\"): {v}")),
                    }
                }
                if !v.contains(['1', '2', '3', 'd']) {
                    die(format!("--mute wants voices 1-3 and d for the digis (\"1,3\", \"d\"): {v}"));
                }
            }
            "--sid-log" => sid_log = Some(path(args.next(), "--sid-log")),
            "--expect-sound" => {
                let v = text(args.next(), "--expect-sound");
                for c in v.chars().filter(|c| *c != ',') {
                    match c {
                        '1'..='3' => expect_sound.push(c as usize - '1' as usize),
                        _ => die(format!("--expect-sound wants voices 1-3 (\"1,2,3\"): {v}")),
                    }
                }
                if !v.contains(['1', '2', '3']) {
                    die(format!("--expect-sound wants voices 1-3 (\"1,2,3\"): {v}"));
                }
            }
            "--sound-window" => {
                sound_window = num(args.next(), "--sound-window") as usize;
                if sound_window == 0 {
                    die("--sound-window: at least 1 frame");
                }
            }
            "--text" => show_text = true,
            "--no-badlines" => badlines = false,
            "--collisions" => collisions = true,
            "--quick-start" => quick = true,
            "--debugcart" => debugcart = true,
            "--old-cia" => old_cia = true,
            "--py65" => py65 = true,
            "--seed" => seed = num(args.next(), "--seed"),
            "--ram" => ram_out = Some(path(args.next(), "--ram")),
            "--disk" => disk = Some(path(args.next(), "--disk")),
            "--disk-out" => disk_out = Some(path(args.next(), "--disk-out")),
            "--file" => file = Some(args.next().and_then(|a| a.into_string().ok()).unwrap_or_else(|| die("--file wants a file name"))),
            _ if prg.is_none() && !a.starts_with("--") => prg = Some(PathBuf::from(&arg)),
            _ => die(format!("unknown argument {a} (c64run --help lists them)")),
        }
    }
    let labels = profile.as_ref().map(|p| read_labels(p));
    // --disasm names addresses with --labels, else with --profile's labels
    let disasm_labels = labels_file.as_ref().or(profile.as_ref()).map(|p| read_labels(p)).unwrap_or_default();
    let disasm: Vec<(u16, u32)> = disasm
        .iter()
        .map(|(at, n)| {
            let a = parse_num(at).filter(|&a| a <= 0xffff).map(|a| a as u16).or_else(|| disasm_labels.addr(at));
            (a.unwrap_or_else(|| die(format!("--disasm: {at} is no address and no label (--labels FILE)"))), *n)
        })
        .collect();
    // --disk without a program: boot to READY, the rest is up to --input
    let only_boot = prg.is_none() && disk.is_some();
    let prg = prg
        .or_else(|| disk.clone())
        .unwrap_or_else(|| die("usage: c64run GAME.prg [options]; c64run --help tells more"));
    let data = read_input(&prg);
    // a .d64 as the program: into the drive, and LOAD"*",8,1 from it
    let boot_disk = !only_boot && prg.extension().is_some_and(|e| e.eq_ignore_ascii_case("d64"));
    if boot_disk && let Err(e) = r65::gcr::GcrDisk::from_d64(&data) {
        die(format!("{}: {e}", prg.display()));
    }
    if boot_disk {
        if disk.is_some() {
            die("a .d64 to start from and --disk: one disk only");
        }
        disk = Some(prg.clone());
    }
    if file.is_some() && !boot_disk {
        die("--file names the file to boot from a .d64 given as the program");
    }
    // a disk is a disk whatever its first bytes are
    let tune = (!boot_disk && !only_boot && (data.starts_with(b"PSID") || data.starts_with(b"RSID")))
        .then(|| r65::psid::Psid::parse(&data).unwrap_or_else(|e| die(format!("{}: {e}", prg.display()))));
    let sid_model = sid_model.or(tune.as_ref().and_then(|t| t.model())).unwrap_or(r65::sid::Model::Mos8580);
    let roms = Roms::find().unwrap_or_else(|e| die(e));

    let t0 = Instant::now();
    let mut m = C64::with_seed(roms, seed);
    m.bus.badlines = badlines;
    m.bus.collisions = collisions;
    m.cpu.real_chip = !py65;
    m.bus.set_old_cias(old_cia);
    m.bus.sid.model = sid_model;
    if wav.is_some() {
        m.bus.sid.start_audio(44_100);
        m.bus.sid.audio.as_mut().unwrap().mute(mute);
        if mute_digis {
            m.bus.sid.audio.as_mut().unwrap().fix_volume(15);
        }
    }
    m.watch = trace;
    if let Some(d) = &disk {
        let img = read_input(d);
        let g = r65::gcr::GcrDisk::from_d64(&img).unwrap_or_else(|e| die(format!("{}: {e}", d.display())));
        let rom = r65::drive1541::find_rom().unwrap_or_else(|e| die(e));
        m.attach_drive(&rom, Some(g)).unwrap_or_else(|e| die(e));
        m.bus.drive.as_mut().unwrap().watch = trace8.clone();
    } else if !trace8.is_empty() {
        die("--trace 8:ADDR needs a drive (--disk)");
    }
    let mut tune_line = String::new();
    let (load, end) = match &tune {
        Some(t) => {
            let n = t.install(&mut m.bus.ram, song);
            tune_line = format!(
                "{}: {} \"{}\" by {} ({}), song {n} of {}, {} interrupt{}; SID {}; driver ${:04x}, init ${:04x}, play ${:04x}",
                prg.display(),
                if t.rsid { "RSID" } else { "PSID" },
                t.name,
                t.author,
                t.released,
                t.songs,
                if t.play == 0 { "its own" } else if t.cia_speed(n) { "CIA 1 timer" } else { "raster" },
                if t.ntsc() { " (an NTSC tune, played on this PAL C64)" } else { "" },
                if sid_model == r65::sid::Model::Mos6581 { "6581" } else { "8580" },
                t.driver_address(),
                t.init,
                t.play,
            );
            (t.load, t.load as u32 + t.data.len() as u32)
        }
        None if boot_disk => {
            let name = file.as_deref().map(str::as_bytes);
            // the LOAD has to finish within the budget (with one counted from the start:
            // within 10 minutes of C64 time)
            let deadline = match budget.as_ref().map(|(b, _)| *b) {
                None => DEFAULT_CYCLES,
                Some(Budget::Cycles(n)) => n,
                _ => r65::c64::VICE_AUTOSTART_DELAY + 600 * 985_248,
            };
            let started = if quick { m.autostart_disk_file(name, deadline) } else { m.autostart_disk_like_vice(name, deadline) };
            started.unwrap_or_else(|e| die(format!("{}: {e}", prg.display())))
        }
        None if only_boot => {
            m.boot().unwrap_or_else(|e| die(e));
            (0, 0)
        }
        None => {
            let started = if quick { m.autostart(&data) } else { m.autostart_like_vice(&data) };
            started.unwrap_or_else(|e| die(e))
        }
    };
    let booted = m.bus.clock;
    let cycles = match budget.as_ref().map(|(b, _)| *b) {
        None => DEFAULT_CYCLES,
        Some(Budget::Cycles(n)) => n,
        Some(Budget::Seconds(s)) => booted + (s * 985_248.0).round() as u64,
        Some(Budget::FramesAfterStart(n)) => n
            .checked_mul(CYCLES_PER_FRAME)
            .and_then(|c| c.checked_add(booted))
            .unwrap_or_else(|| die("--frames-after-start: too many")),
    };
    if booted >= cycles {
        die(format!("the cycle budget ({cycles}) ran out before the program started ({booted} cycles)"));
    }
    if wav.is_some() && (cycles as f64 / 985_248.0 * 44_100.0) as usize > r65::sid::Audio::WAV_MAX_SAMPLES {
        die("--wav: more sound than a WAV file holds (6.7 hours)");
    }
    if let Some((_, dir)) = &every {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| die(format!("{}: {e}", dir.display())));
    }

    // Run frame by frame: inputs, screenshots and milestones at each frame start.
    let start_frame = m.bus.frame;
    let mut profiler = labels.map(|l| Profiler::new(l, &m, profile_from));
    let mut log_out = sid_log.as_ref().map(|p| {
        let f = std::fs::File::create(p).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
        let mut w = std::io::BufWriter::new(f);
        writeln!(w, "# r65 SID writes: clock, frame (from the program start), raster line, cycle in it, register, value")
            .unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
        m.bus.sid_log = Some(Vec::new());
        w
    });
    // which voices sounded in each of the last `sound_window` frames
    let mut heard: std::collections::VecDeque<[bool; 3]> = std::collections::VecDeque::new();
    m.bus.sid.sync(m.bus.clock);
    m.bus.sid.take_heard();
    // the wav starts where VICE's of an autostarted PRG starts; a quick start or a disk (for
    // which that is not pinned) at the program start, --disk alone at READY
    let wav_first = match &m.bus.sid.audio {
        Some(a) if tune.is_none() && !quick && !boot_disk && !only_boot && a.rate == 44_100 => r65::sid::VICE_WAV_FIRST,
        Some(a) => a.samples.len(),
        None => 0,
    };
    let mut next_input = 0;
    let mut next_shot = every.as_ref().and_then(|(n, _)| start_frame.checked_add(*n));
    let mut found: Vec<(u64, u64)> = Vec::new(); // (frame since start, cycle) per milestone
    // The milestone waited for counts only once its text has been off the screen since
    // the one before it was found (or since the program start): a text already on the
    // screen (BASIC's READY., a word of the status line, the same text twice in a row) has
    // to go and come back.
    let mut armed = false;
    // the milestone waited for was on the screen before it was armed (frame since start)
    let mut there_before: Option<u64> = None;
    // the later milestones' texts seen while waiting for the current one: (frame, cycle)
    let mut seen: Vec<Option<(u64, u64)>> = vec![None; until.len()];
    let mut last_frame = u64::MAX;
    let mut jam_at: Option<(u16, u8, u64, u64)> = None; // (address, opcode, frame since start, cycle)
    while m.bus.clock < cycles {
        if m.bus.frame != last_frame {
            if last_frame != u64::MAX {
                m.bus.sid.sync(m.bus.clock);
                heard.push_back(m.bus.sid.take_heard());
                if heard.len() > sound_window {
                    heard.pop_front();
                }
            }
            if let Some(w) = log_out.as_mut() {
                write_sid_log(&mut m, w, start_frame, sid_log.as_ref().unwrap());
            }
            last_frame = m.bus.frame;
            let f = m.bus.frame - start_frame;
            while next_input < input.len() && input[next_input].0 <= f {
                apply(&mut m, &input[next_input].1);
                next_input += 1;
            }
            if let (Some(at), Some((n, dir))) = (next_shot, &every)
                && m.bus.frame >= at
            {
                let p = dir.join(format!("f{f:06}.png"));
                m.save_png(&p).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
                next_shot = at.checked_add(*n);
            }
            if found.len() < until.len() {
                let text = Screen::of(&m);
                let k = found.len();
                if !text.contains(until[k].as_str()) {
                    armed = true;
                } else if armed {
                    found.push((f, m.bus.clock));
                    if found.len() == until.len() {
                        break;
                    }
                    armed = !text.contains(until[k + 1].as_str());
                    there_before = None;
                    seen.iter_mut().for_each(|s| *s = None);
                } else {
                    there_before.get_or_insert(f);
                }
                for (j, t) in until.iter().enumerate().skip(found.len() + 1) {
                    if seen[j].is_none() && text.contains(t.as_str()) {
                        seen[j] = Some((f, m.bus.clock));
                    }
                }
            }
        }
        match profiler.as_mut() {
            Some(p) => p.step(&mut m),
            None => m.step(),
        }
        if m.cpu.jammed && jam_at.is_none() {
            let at = m.cpu.pc.wrapping_sub(1);
            jam_at = Some((at, m.bus.peek(at), m.bus.frame - start_frame, m.bus.clock));
        }
        if debugcart && m.bus.debug_exit.is_some() {
            break;
        }
    }
    // a run that stopped right at a frame's end: that frame counts
    if m.bus.frame != last_frame && last_frame != u64::MAX {
        m.bus.sid.sync(m.bus.clock);
        heard.push_back(m.bus.sid.take_heard());
        if heard.len() > sound_window {
            heard.pop_front();
        }
    }
    if let Some(p) = profiler.as_mut() {
        p.finish(&m);
    }
    if let Some(w) = log_out.as_mut() {
        write_sid_log(&mut m, w, start_frame, sid_log.as_ref().unwrap());
        w.flush().unwrap_or_else(|e| die(format!("{}: {e}", sid_log.as_ref().unwrap().display())));
    }
    // a result written after the budget ran out does not count
    if m.bus.debug_exit_at >= cycles {
        m.bus.debug_exit = None;
    }
    let dt = t0.elapsed().as_secs_f64();

    if tune.is_some() {
        println!("{tune_line}");
    }
    if only_boot {
        println!("{}: booted to READY after {booted} cycles", prg.display());
    } else {
        println!(
            "{}: loaded ${load:04x}-${:04x}, started after {booted} cycles (in frame {start_frame} since power-on; inputs, milestones and shots count frames from here)",
            prg.display(),
            end - 1
        );
    }
    println!(
        "ran {} cycles ({} frames since power-on, {:.1} s of C64 time) in {:.3} s = {:.0}x real time; {} instructions, {} stolen by badlines, {} SID writes",
        m.bus.clock,
        m.bus.frame,
        m.bus.clock as f64 / 985_248.0,
        dt,
        m.bus.clock as f64 / 985_248.0 / dt,
        m.instructions,
        m.bus.stolen,
        m.bus.sid_writes
    );
    let c = &m.cpu;
    println!("cpu: pc ${:04x} a ${:02x} x ${:02x} y ${:02x} sp ${:02x} p ${:02x} {}", c.pc, c.a, c.x, c.y, c.sp, c.p, flags(c.p));
    let undoc: Vec<String> = (0..256)
        .filter(|&o| m.undocumented[o] > 0)
        .map(|o| format!("${o:02x}x{}", m.undocumented[o]))
        .collect();
    if undoc.is_empty() {
        println!("undocumented opcodes: none executed");
    } else {
        let how = if py65 { "UNDOCUMENTED OPCODES executed (py65 treats them as 2-byte NOPs!)" } else { "undocumented opcodes executed" };
        println!("{how}: {}", undoc.join(" "));
    }

    for h in &m.hits {
        println!(
            "trace ${:04x} clock {} line {} cycle {} a {:02x} x {:02x} y {:02x} sp {:02x} p {:02x}",
            h.pc, h.clock, h.line, h.cycle, h.a, h.x, h.y, h.sp, h.p
        );
    }
    if let Some(d) = &m.bus.drive {
        for h in &d.hits {
            println!(
                "trace 8:${:04x} clock {} drive {} a {:02x} x {:02x} y {:02x} sp {:02x} p {:02x}",
                h.pc, h.main_clock, h.clock, h.a, h.x, h.y, h.sp, h.p
            );
        }
    }

    if let Some(p) = &profiler {
        print!("{}", p.report(profile_top));
    }

    let frames_heard = |v: usize| heard.iter().filter(|h| h[v]).count();
    println!(
        "sound: in the last {} frames voice 1 sounded in {}, voice 2 in {}, voice 3 in {} (volume {})",
        heard.len(),
        frames_heard(0),
        frames_heard(1),
        frames_heard(2),
        m.bus.sid.regs[0x18] & 15
    );

    let mut failed = false;
    for &v in &expect_sound {
        if heard.len() < sound_window {
            println!("FAIL expect-sound: the run had {} frames, fewer than the window ({sound_window})", heard.len());
            failed = true;
            break;
        }
        if frames_heard(v) > 0 {
            println!("ok   expect-sound voice {}", v + 1);
        } else {
            println!("FAIL expect-sound voice {}: silent in the last {sound_window} frames", v + 1);
            failed = true;
        }
    }
    if let Some((at, op, frame, clock)) = jam_at {
        println!("FAIL the CPU jammed at ${at:04x} (opcode ${op:02x}) in frame {frame} (cycle {clock})");
        failed = true;
    }
    if debugcart {
        match m.bus.debug_exit {
            Some(0) => println!("ok   the program reported success ($D7FF = 0)"),
            Some(v) => {
                println!("FAIL the program reported ${v:02x} in $D7FF");
                failed = true;
            }
            None => {
                println!("FAIL the program wrote nothing to $D7FF within {cycles} cycles");
                failed = true;
            }
        }
    }
    for (i, t) in until.iter().enumerate() {
        match found.get(i) {
            Some((f, c)) => println!("ok   until {t:?}: frame {f} (cycle {c})"),
            None => {
                match (there_before, armed) {
                    (Some(f), false) => println!(
                        "FAIL until {t:?}: on the screen since frame {f} and never gone (a milestone counts when it appears)"
                    ),
                    (Some(f), true) => println!("FAIL until {t:?}: on the screen at frame {f}, then gone and not back within {cycles} cycles"),
                    _ => println!("FAIL until {t:?}: not on the screen within {cycles} cycles"),
                }
                // what came of the later milestones meanwhile (since the last one found)
                for (j, later) in until.iter().enumerate().skip(i + 1) {
                    match seen[j] {
                        Some((f, c)) => println!("     but {later:?} was: frame {f} (cycle {c})"),
                        None => println!("     nor {later:?}"),
                    }
                }
                failed = true;
                break;
            }
        }
    }
    let screen = Screen::of(&m);
    for t in &expect_text {
        if screen.contains(t.as_str()) {
            println!("ok   expect-text {t:?}");
        } else {
            println!("FAIL expect-text {t:?}: not on the screen");
            failed = true;
        }
    }
    for &(a, v) in &expect {
        let got = m.bus.read_copy(a);
        if got == v {
            println!("ok   expect ${a:04x}=${v:02x}");
        } else {
            println!("FAIL expect ${a:04x}=${v:02x}: is ${got:02x}");
            failed = true;
        }
    }
    for &(bank, a, extra) in &peeks {
        let bytes: Vec<String> =
            (0..=extra as u32)
                .map(|i| {
                    let at = a.wrapping_add(i as u16);
                    format!("{:02x}", m.bus.read_copy_bank(bank, at))
                })
                .collect();
        for (row, chunk) in bytes.chunks(16).enumerate() {
            println!("peek ${:04x}: {}", a.wrapping_add(row as u16 * 16), chunk.join(" "));
        }
    }
    if !disasm.is_empty() {
        let mut parser = AddressParser::new();
        for (a, n) in disasm_labels.names() {
            parser.set_label(n, a as u64);
        }
        let d = Disassembler::with(if py65 { MPU6502 } else { NMOS6502 }, parser);
        for &(start, n) in &disasm {
            let mut pc = start;
            for _ in 0..n {
                if let Some(name) = disasm_labels.at(pc) {
                    println!("{name}:");
                }
                let (len, text) = d.instruction_at(|a| m.bus.peek(a), pc);
                let bytes: Vec<String> = (0..len).map(|i| format!("{:02x}", m.bus.peek(pc.wrapping_add(i)))).collect();
                println!("  ${pc:04x}  {:<8}  {text}", bytes.join(" "));
                pc = pc.wrapping_add(len);
            }
        }
    }
    if show_text || failed {
        print!("{}", screen.shown);
    }
    if let Some(p) = shot {
        if let Some(dir) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).unwrap_or_else(|e| die(format!("{}: {e}", dir.display())));
        }
        m.save_png(&p).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
        println!("picture: {}", p.display());
    }
    if let Some(p) = &wav {
        m.bus.sid.sync(m.bus.clock);
        let a = m.bus.sid.audio.as_ref().unwrap();
        std::fs::write(p, a.wav_from(wav_first)).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
        println!("sound: {} ({:.1} s)", p.display(), a.samples.len().saturating_sub(wav_first) as f64 / a.rate as f64);
    }
    if let Some(p) = disk_out {
        let img = m.bus.drive.as_mut().and_then(|d| d.disk().map(|g| g.image.clone()));
        let img = img.unwrap_or_else(|| die("--disk-out: no disk in the drive"));
        std::fs::write(&p, img).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
    }
    if let Some(p) = ram_out {
        std::fs::write(&p, &m.bus.ram[..]).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
    }
    if failed {
        std::process::exit(1);
    }
}

/// Append the SID writes collected so far to the log.
fn write_sid_log(m: &mut C64, w: &mut impl Write, start_frame: u64, p: &std::path::Path) {
    let Some(log) = m.bus.sid_log.as_mut() else { return };
    for e in log.drain(..) {
        writeln!(w, "{} {} {} {} d4{:02x} {:02x}", e.clock, e.frame - start_frame, e.line, e.cycle, e.reg, e.value)
            .unwrap_or_else(|err| die(format!("{}: {err}", p.display())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn numbers_parse() {
        assert_eq!(parse_num("$ff"), Some(255));
        assert_eq!(parse_num("0x10"), Some(16));
        assert_eq!(parse_num("1_000"), Some(1000));
    }
}
