//! Run a C64 PRG (or a `.sid` tune) headless: boot, load, RUN, run for a while, check, report.
//!
//!     c64run GAME.prg|TUNE.sid|DISK.d64 [--file NAME] [--disk DISK.d64 [--disk-out OUT.d64] [--disks-out DIR]]
//!                     [--cycles N | --frames N | --seconds S | --frames-after-start N]
//!                     [--input SCRIPT]... [--input-log FILE] [--poke ADDR=VALUE[,VALUE]...]...
//!                     [--until-text TEXT]... [--expect-text TEXT]... [--expect ADDR=VALUE]...
//!                     [--peek [ram:|io:]ADDR[:COUNT]]... [--disasm ADDR[:N]]... [--labels FILE] [--trace ADDR]...
//!                     [--shot OUT.png] [--shots-every N[:FROM-TO] DIR] [--text-every N[:FROM-TO]]
//!                     [--peek-every N[:FROM-TO] [ram:|io:]ADDR[:COUNT]]... [--dropped ADDR[:N]]...
//!                     [--watch ADDR[:COUNT]]...
//!                     [--text] [--no-badlines] [--collisions] [--quick-start] [--py65]
//!                     [--ram OUT.bin] [--debugcart] [--old-cia] [--old-vic] [--ntsc | --ntsc-old] [--seed N]
//!                     [--reu KB] [--cart FILE.crt | --expansion NAME]
//!                     [--profile LABELS [--profile-from FRAME] [--profile-top N]]
//!                     [--sid 6581|8580] [--wav FILE] [--mute VOICES] [--song N]
//!                     [--sid-log FILE] [--expect-sound VOICES [--sound-window FRAMES]]
//!                     [--save-state FILE]
//!     c64run --load-state FILE [the same options, without those that say what the machine is]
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
//! gives it the 6526 of the older boards, whose timer interrupts come one cycle later,
//! --old-vic their VIC, the 6569 (no grey dots, colours and some modes switch at other pixels);
//! --sid 6581 the older SID (VICE: -sidmodel 0).
//!
//! --ntsc makes it an American machine: 263 lines of 65 cycles, 60 pictures a second, a
//! clock of 1,022,730 Hz (the 8562; with --old-vic the 6567R8); --ntsc-old the first ones,
//! with 262 lines of 64 cycles (the 6567R56A). VICE: -ntsc, -ntscold. Pictures are 384x247
//! then. Frame numbers and --seconds count the machine's own frames and seconds; --profile
//! gives its percentages of a PAL frame.
//!
//! --reu KB plugs in a RAM expansion unit (128, 256, 512 … 16384 KB; VICE: -reu -reusize KB).
//!
//! --cart FILE.crt plugs a cartridge in (plain 8K, 16K and ultimax ones, Action Replay,
//! Atomic Power, Retro and Nordic Replay, EasyFlash, Super Games, Pagefox; no freeze
//! button). Without a program the machine is switched on with it and runs; with one, the
//! program is started as always. What an EasyFlash writes to its flash is not saved.
//! --expansion NAME plugs in a memory expansion instead: georam (512 KB), dqbb (256 KB),
//! ramcart (128 KB), isepic (2 KB), or plus60k, which is built into the machine.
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
//! start: --input, --until-text, the three --…-every (and the shots' names), --profile-from,
//! --sid-log; the report gives the frame since power-on the program started in.
//!
//! --shot OUT.png saves the picture at the end; --shots-every N DIR one every N frames
//! from the program start, named by that frame (DIR/f000150.png). Missing folders are made.
//! Both are VICE's screenshot size and colours (384x272, NTSC 384x247). tools/frame-diff.py finds the
//! first frame at which two such folders part.
//!
//! --text-every N prints the screen's text every N frames, --peek-every N ADDR[:COUNT] the
//! memory there (repeatable, each with its own N). N:FROM-TO, for all three: only in these
//! frames, both included, every N counted from FROM.
//!
//! An ADDR is, in every option and in scripts: a label (--labels FILE, else --profile's),
//! $hex or 0xhex, or bare: four digits that hold a letter or begin with 0 are hex (`c403`,
//! `0810`), other digits decimal (`49152`, `30`; `1000` is 1000, not $1000). A label comes
//! before a bare number.
//!
//! Checks (exit status 1 if one fails, 2 for errors):
//! * --until-text TEXT: milestones that must appear on the screen, in the given order
//!   (checked once per frame). The screen's text is read two ways and a milestone counts
//!   in either: in the lower-case set (`screen_text`: codes 1-26 are a-z, 65-90 A-Z,
//!   so `ready.`) and in the set the VIC shows ($D018, $DD00: the
//!   KERNAL's upper-case set gives `READY.`). The run stops at the last one, at the
//!   start of the frame it was seen in: the picture (--shot) can be half drawn then; each
//!   reports the frame (counted from the program start) and cycle it appeared at. Each
//!   milestone counts only once its text has been off the screen since the one before
//!   was found (for the first: since the program start), so a text that is already there
//!   (READY., a word of the status line, the same text twice) has to go and come back. A
//!   milestone that fails is followed by the later ones and the frame each was seen at
//!   meanwhile; one that never counted says whether its text was there all along.
//! * --expect-text TEXT: must be on the screen at the end (in either reading).
//!   In both, `A & B` are two texts that have to be there in the same frame, anywhere (`\&`
//!   is the character); an umlaut or `ß` stands for any character the program has drawn
//!   itself, `{$xx}` for a screen code (`{$51}`, the ball).
//!   A split screen (a status line from another screen address, text under a picture) is
//!   read row by row from the characters the VIC fetched for the last picture, beside the
//!   screen the registers point at now; the report names the addresses. In bitmap mode there
//!   is no text, and the report says so.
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
//! --watch ADDR[:COUNT] (repeatable; ADDR can be a label) prints a line for every time the
//! CPU writes to one of COUNT addresses, from the program start: the address, `(io)` if the
//! write went to a chip (or the port at $00/$01) and not to RAM, the old and the new byte,
//! the clock, frame, raster line and cycle of the write, and the instruction that did it.
//! RAM under a ROM counts as RAM; a chip's old byte is the one last written to it (for
//! $D019, $D01A and the CIAs what a read shows). `INC` and its like write twice, as the chip
//! does: the old value first. For an interrupt's pushes on the stack the instruction is the
//! one it came before.
//!
//! --poke ADDR=VALUE[,VALUE]… (repeatable) writes bytes just before the program's first
//! instruction (a level, lives, a seed), as the CPU would: below $D000 and above $DFFF to
//! RAM, between them to the chip or RAM as $01 says. What the program sets up itself
//! overwrites it: then use an --input line that waits (`@game_start poke lives=9`).
//!
//! --dropped ADDR[:N] (repeatable) counts dropped frames: ADDR is a place the program
//! comes to once every N frames (default 1). The report gives the frames missed in all and
//! after which frames. Take the instruction right after the program's wait for the frame:
//! arrivals there are a whole number of frames apart. A place before the wait moves with the
//! work done, and small delays then count or do not by chance. Gaps of more than 8 frames
//! too many (loading, a new level) are listed as pauses and not counted.
//!
//! --disk DISK connects a 1541 as unit 8 with the disk in it, a .d64, .g64 or .p64 (`r65::drive1541`: the
//! drive's own CPU and DOS ROM, as VICE's true drive emulation; the ROM comes from the VICE
//! install or $R65_DRIVE_ROM). The program then loads its files through the serial bus.
//! A .d64 given instead of a program is booted as `x64sc -autostart DISK.d64` boots it:
//! LOAD"*",8,1 typed at VICE's moment (READY. above the cursor, from 3 s on), RUN once
//! READY. is back (--quick-start: as soon as BASIC is READY); a program that starts
//! itself (leaves the ROMs for RAM after LOADING) gets no RUN, as in VICE. The LOAD has to
//! finish within the budget (with --seconds or --frames-after-start: within 10 minutes).
//! A LOAD that fails is a failed check: the machine runs on, and --shot, --text and --ram
//! show what came of it.
//! --file NAME loads NAME instead of the disk's first file (as `-autostart
//! DISK.d64:name`; cut at a $A0, empty is `*`). With --disk
//! and no program the C64 boots to READY and --input types the rest (frames then count
//! from READY). --disk-out OUT.d64 writes the disk as it is at the end (with what the
//! program saved), as VICE writes a .d64 back: each written track decoded sector by
//! sector, with error bytes for the sectors that did not decode (added if the image had
//! none, cleared for the ones written good); tracks beyond the image are not kept. A .g64
//! gets its written tracks back as they are; .p64 images are read, not written.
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
//!     500  poke  $c403=9,1       bytes, as --poke writes them
//!     600  disk  side2.d64       another disk into the drive; `disk -` takes it out
//!
//! `disk` changes the disk as VICE does: the old one takes 0.6 s to come out, and after
//! 1.8 s in all the new one can be read (give the program 90 frames before it goes on, or
//! let the script wait: `@"INSERT SIDE 2" disk side2.d64`, `+100 keys space`, `+5 keys -`).
//! What the program wrote on a disk is still there when it comes back later in the run;
//! the files are never written to. --disk-out writes the disk that is in the drive at the end,
//! --disks-out DIR each disk of the run under its file's name (not into the files the disks
//! were read from). A loaded machine knows its disks only by the names they had where it was
//! saved: no result goes over a file of such a name that is there already. All disks of a
//! run together may take 200 MB of memory (some 350 .g64 or .d64).
//! A name with a `;` or `#` goes in quotes.
//! With `disk` lines the drive is there without --disk too, empty at first.
//!
//! `type` fills the keyboard buffer whether the program reads it or not: a program that
//! clears the buffer first, or is still busy, loses the keys. Let it wait for the prompt
//! (`@"NAME?" type ADA\r`).
//!
//! A line can also begin with what it waits for, or count from the line above:
//!
//!     @"PRESS FIRE"   joy2 fire    when the text is on the screen (looked for as each
//!                                  frame begins, in both readings, as --until-text)
//!     @main_loop:3    joy2 left    the CPU's 3rd arrival at an address (`@$0810:3`) or a
//!                                  label (--labels FILE, else --profile's); without `:3`
//!                                  the first
//!     @read:$dc00:50  joy2 right   just before the CPU's 50th read of $DC00, which sees
//!                                  it already (any address at $D000-$DFFF; reads of a
//!                                  RAM expansion's transfer do not count)
//!     +10             joy2 -       10 frames after the line above (in the same --input)
//!
//! The `@` lines come one after the other: each begins to look and to count when the one
//! before it has happened. A text that is on the screen already counts, but not the same
//! text twice in a row: it has to go and come back. The report gives the frame each
//! happened in, and names the one still waited for at the end.
//!
//! --save-state FILE writes the whole machine at the end of the run (after a failed check
//! too): memory, chips, cartridge, the drive in the middle of what it does, all disks of the
//! run with what was written on them. --load-state FILE, in place of a program, goes on from
//! there, exactly as the first run would have: a long way into a game is run once, and many
//! versions of what comes next start from it.
//!
//! * The load counts as the program start: --input, --poke, --until-text, the --…-every,
//!   --seconds and --frames-after-start count from it; without a budget the run has 100 M
//!   cycles from there. --cycles and --frames still count from power-on, so `--cycles N`
//!   ends a run in one go and a run in two parts at the same cycle. (The other limits, too,
//!   end a run after the instruction that passes them: two parts by --frames-after-start can
//!   end a few cycles later than one, after a transfer of the RAM expansion some frames.)
//! * The machine is what it was: --ntsc, --sid, --cart, --reu, --disk, --seed and their
//!   like are refused. Other disks come with `disk` lines (if the first run had a drive); a
//!   name the state knows is that disk as it was left, not the file.
//! * Held keys and joysticks stay held. An --input script is not in the state: what was
//!   left of the first run's is not done.
//! * --wav of a run that goes on begins at the load; if the first run was with --wav too,
//!   its sound goes on sample for sample, with its --mute unless there is a new one, else the
//!   filter starts at rest.
//! * The file fits the r65 that wrote it and the same ROMs. Keep scripts for what is meant
//!   to last. It holds what the program and the disks hold.
//!
//! --input-log FILE writes what was put in and when (instructions done, clock, PC, raster
//! line, cycle); tools/vice-compare.sh --input gives VICE the same from it.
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
//! interrupt on (5 to 15 % slower from then); --collisions does it from the start.
//! A read in the middle of a line sees the pixels drawn up to its cycle, as in VICE.
//! A program that only polls $D019 for the collision bits needs --collisions.
//! Pictures are drawn on demand either way.
use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use r65::cart::Cart;
use r65::c64::{Bank, Roms, Video, C64};
use r65::addressing::AddressParser;
use r65::disassembler::{Disassembler, MPU6502, NMOS6502};
use r65::input::{self, Script};
use r65::profile::{Labels, Profiler};
use r65::screen::Pattern;

use r65::files::{self, same_file, same_place};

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
    if t == "-h" || t.len() > 2 && t.starts_with("--") && t[2..].chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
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

/// An input file, read up to the largest c64run takes (a full .p64 stays below 4 MB).
/// `disk`: --disk-out may write over it.
fn read_input(p: &std::path::Path, disk: bool) -> Vec<u8> {
    read_up_to(p, 4_000_000, "a PRG, .sid or disk image", if disk { "--disk-out" } else { "" })
}

const NO_P64: &str = "r65 reads .p64 images but does not write them";

/// A loaded machine knows its disks by the names they had where it was saved. A file of that
/// name, there already, may be the disk itself, whatever the name leads to from here.
fn maybe_disk(from_state: bool, disk: &str, to: &std::path::Path) -> bool {
    let disk = std::path::Path::new(disk);
    let named = |to: &std::path::Path| disk.file_name().zip(to.file_name()).is_some_and(|(a, b)| a.eq_ignore_ascii_case(b));
    from_state && disk.is_relative() && to.is_file() && (named(to) || named(&files::target(to)))
}

/// Would writing to `p` give a file in the folder `dir` with one of those names (small letters)?
fn one_of(dir: &std::path::Path, p: &std::path::Path, name: impl Fn(&str) -> bool) -> bool {
    let (p, dir) = (files::target(p), files::target(dir));
    p.parent() == Some(&dir) && p.file_name().is_some_and(|n| name(&n.to_string_lossy().to_lowercase()))
}

/// The name --shots-every gives a frame's picture.
fn picture(f: u64) -> String {
    format!("f{f:06}.png")
}

/// Is that a disk image, by its name?
fn is_disk(p: &std::path::Path) -> bool {
    p.extension().is_some_and(|e| ["d64", "g64", "p64"].iter().any(|k| e.eq_ignore_ascii_case(k)))
}

/// A cartridge: an EasyFlash with all its chips has a little more than 1 MB.
fn read_cart(p: &std::path::Path) -> Cart {
    Cart::from_crt(&read_up_to(p, 1_100_000, "a cartridge", "")).unwrap_or_else(|e| die(format!("{}: {e}", p.display())))
}

fn read_up_to(p: &std::path::Path, max: u64, what: &str, but: &'static str) -> Vec<u8> {
    let v = files::read(p, max, but).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
    if v.len() as u64 > max {
        die(format!("{}: more than {max} bytes, too big for {what}", p.display()));
    }
    v
}

/// The budget without one of the options: 100 M cycles from power-on.
const DEFAULT_CYCLES: u64 = 100_000_000;

const MACHINE_OPTIONS: [&str; 16] = [
    "--disk", "--file", "--cart", "--expansion", "--reu", "--ntsc", "--ntsc-old", "--old-cia", "--old-vic", "--sid",
    "--seed", "--py65", "--no-badlines", "--collisions", "--quick-start", "--song",
];

/// The machine of --load-state. (On its own: inside `main` it cost the run 1 % of its speed.)
#[cold]
#[inline(never)]
fn load_machine(p: &std::path::Path) -> C64 {
    let bytes = read_up_to(p, r65::state::MAX_BYTES, "a saved state", "--save-state");
    C64::load_state(&bytes, Roms::find().unwrap_or_else(|e| die(e))).unwrap_or_else(|e| die(format!("{}: {e}", p.display())))
}

/// --save-state: the file, and the report's line about it.
#[cold]
#[inline(never)]
fn save_machine(m: &mut C64, p: &std::path::Path) -> String {
    let bytes = m.save_state();
    if bytes.len() as u64 > r65::state::MAX_BYTES {
        die(format!("--save-state: {} bytes, more than --load-state takes ({}): fewer disks, please", bytes.len(), r65::state::MAX_BYTES));
    }
    files::write(p, "--save-state", &bytes).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
    format!("state: {} ({} bytes, at cycle {}, frame {} since power-on)", p.display(), bytes.len(), m.bus.clock, m.bus.frame)
}

/// What ends the run: one of these.
#[derive(Clone, Copy, PartialEq)]
enum Budget {
    /// --cycles N: N cycles from power-on.
    Cycles(u64),
    /// --frames N, from power-on.
    Frames(u64),
    /// --seconds S, from the program start.
    Seconds(f64),
    /// --frames-after-start N.
    FramesAfterStart(u64),
}

/// A milestone or an expected text.
fn pattern(t: &str, flag: &str) -> Pattern {
    t.parse().unwrap_or_else(|e| die(format!("{flag}: {e}")))
}

/// `N` or `N:FROM-TO`: every N frames, counted from the program start (the first after N),
/// or only the frames FROM, FROM+N, ... up to TO.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Every {
    n: u64,
    /// The frame it is due next.
    next: u64,
    to: u64,
}

impl Every {
    fn parse(t: &str) -> Option<Every> {
        let (n, range) = match t.split_once(':') {
            Some((n, r)) => (n, Some(r)),
            None => (t, None),
        };
        let n = parse_num(n).filter(|&n| n > 0)?;
        let Some(range) = range else { return Some(Every { n, next: n, to: u64::MAX }) };
        let (from, to) = range.split_once('-')?;
        let (from, to) = (parse_num(from)?, if to.is_empty() { u64::MAX } else { parse_num(to)? });
        (from <= to).then_some(Every { n, next: from, to })
    }

    fn arg(v: Option<OsString>, flag: &str) -> Every {
        let t = text(v, flag);
        Every::parse(&t).unwrap_or_else(|| die(format!("{flag} wants N or N:FROM-TO, in frames: {t}")))
    }

    /// Will it be due then? Asked before the run.
    /// (A transfer of the RAM expansion can take the machine past it, to a later one: then
    /// `files::create` sees it.)
    fn has(&self, f: u64) -> bool {
        (self.next..=self.to).contains(&f) && (f - self.next).is_multiple_of(self.n)
    }

    /// Is it due at the start of frame `f` (asked at every frame's)?
    fn due(&mut self, f: u64) -> bool {
        if f < self.next || f > self.to {
            return false;
        }
        while self.next <= f {
            self.next = self.next.saturating_add(self.n);
            if self.next == u64::MAX {
                break;
            }
        }
        true
    }
}

/// `[ram:|io:]ADDR[:COUNT]`.
fn peek_range(v: &str, labels: &Labels, flag: &str) -> (Bank, u16, u16) {
    let (bank, v) = match v.split_once(':') {
        Some(("ram", rest)) => (Bank::Ram, rest),
        Some(("io", rest)) => (Bank::Io, rest),
        Some(("cpu", rest)) => (Bank::Cpu, rest),
        _ => (Bank::Cpu, v),
    };
    let (a, n) = range(v, 1, labels, flag);
    (bank, a, (n - 1) as u16)
}

/// `ADDR[:COUNT]`.
fn range(v: &str, default: u32, labels: &Labels, flag: &str) -> (u16, u32) {
    match v.rsplit_once(':') {
        Some((a, n)) => {
            let n = parse_num(n).filter(|&n| (1..=0x10000).contains(&n)).unwrap_or_else(|| die(format!("{flag}: bad count {n}")));
            (addr(a, labels, flag), n as u32)
        }
        None => (addr(v, labels, flag), default),
    }
}

/// The rows of a `--peek`: 16 bytes each.
fn peek_rows(m: &mut C64, (bank, a, extra): (Bank, u16, u16)) -> Vec<String> {
    let bytes: Vec<String> =
        (0..=extra as u32).map(|i| format!("{:02x}", m.bus.read_copy_bank(bank, a.wrapping_add(i as u16)))).collect();
    bytes.chunks(16).enumerate().map(|(row, c)| format!("peek ${:04x}: {}", a.wrapping_add(row as u16 * 16), c.join(" "))).collect()
}

/// `--dropped ADDR[:N]`: how far apart the CPU's arrivals at a place are that it should
/// reach every N frames.
struct Dropped {
    name: String,
    pc: u16,
    n: u64,
    /// Cycles per frame.
    per_frame: u64,
    arrivals: u64,
    /// Clock and frame of the first arrival and the last.
    first: (u64, u64),
    last: (u64, u64),
    /// (frame it came late from, frames too many).
    late: Vec<(u64, u64)>,
    /// (from frame, to frame).
    pauses: Vec<(u64, u64)>,
    /// Arrivals sooner than N frames after the one before.
    early: u64,
}

impl Dropped {
    /// A gap of more frames too many than this is a pause (loading, a new level), not a
    /// slow turn of the loop.
    const PAUSE: u64 = 8;

    fn arrive(&mut self, clock: u64, frame: u64) {
        self.arrivals += 1;
        if self.arrivals == 1 {
            self.first = (clock, frame);
        } else {
            let frames = (clock - self.last.0 + self.per_frame / 2) / self.per_frame;
            match frames.checked_sub(self.n) {
                None => self.early += 1,
                Some(0) => {}
                Some(k) if k > Self::PAUSE => self.pauses.push((self.last.1, frame)),
                Some(k) => self.late.push((self.last.1, k)),
            }
        }
        self.last = (clock, frame);
    }

    fn report(&self) {
        let every = if self.n == 1 { "every frame".to_string() } else { format!("every {} frames", self.n) };
        if self.arrivals < 2 {
            println!("dropped: {} was reached {} (nothing to measure)", self.name, if self.arrivals == 0 { "never" } else { "once" });
            return;
        }
        let list = |v: Vec<String>| {
            let more = v.len().saturating_sub(12);
            v.into_iter().take(12).collect::<Vec<_>>().join(", ") + &if more > 0 { format!(" and {more} more") } else { String::new() }
        };
        let sum: u64 = self.late.iter().map(|l| l.1).sum();
        print!(
            "dropped: {sum} frame{} of {} at {} ({every}; {} arrivals, frames {}-{})",
            if sum == 1 { "" } else { "s" },
            self.last.1 - self.first.1,
            self.name,
            self.arrivals,
            self.first.1,
            self.last.1
        );
        if sum > 0 {
            print!(": after frame {}", list(self.late.iter().map(|(f, k)| if *k == 1 { f.to_string() } else { format!("{f} ({k})") }).collect()));
        }
        println!();
        if !self.pauses.is_empty() {
            let v = self.pauses.iter().map(|(a, b)| format!("frames {a}-{b}")).collect();
            println!("         not counted, longer than {} frames: {}", Self::PAUSE, list(v));
        }
        if self.early > 0 {
            println!("         {} arrivals came sooner than {every}: is it the right place?", self.early);
        }
    }
}

/// --input-log: the actions carried out, for `tools/vice-input.py`.
struct InputLog {
    out: std::io::BufWriter<std::fs::File>,
    path: PathBuf,
}

impl InputLog {
    fn create(p: &std::path::Path) -> InputLog {
        let f = files::create(p, "--input-log").unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
        let mut l = InputLog { out: std::io::BufWriter::new(f), path: p.to_path_buf() };
        l.line("# r65 input: instructions done before it, clock, pc, raster line, cycle in it, what");
        l
    }

    fn line(&mut self, t: &str) {
        writeln!(self.out, "{t}").unwrap_or_else(|e| die(format!("{}: {e}", self.path.display())));
    }

    /// What was done since the last call, before the instruction that began at `at`.
    fn note(&mut self, m: &mut C64, at: (u64, u64, u16, u16, u8)) {
        let Some(log) = m.bus.input_log.as_mut().filter(|l| !l.is_empty()) else { return };
        for a in std::mem::take(log) {
            let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
            let what = match a {
                input::Action::Joy { port, bits } => format!("joy{port} {bits:02x}"),
                input::Action::Keys(k) => format!("keys {}", hex(&matrix(&k))),
                input::Action::Type(b) => format!("type {}", hex(&b)),
                input::Action::Poke { addr, bytes } => format!("poke {addr:04x} {}", hex(&bytes)),
                input::Action::Disk(d) => format!("disk {}", d.as_deref().unwrap_or("-")),
            };
            self.line(&format!("{} {} {:04x} {} {} {what}", at.0, at.1, at.2, at.3, at.4));
        }
    }

    fn place(m: &C64) -> (u64, u64, u16, u16, u8) {
        (m.instructions, m.bus.clock, m.cpu.pc, m.bus.line, m.bus.cycle())
    }
}

/// `C64Bus::keys` with these held (a script holds no others).
fn matrix(held: &[String]) -> [u8; 8] {
    let mut keys = [0xff; 8];
    for (names, column) in r65::c64::KEY_NAMES.iter().zip(&mut keys) {
        for (r, _) in names.iter().enumerate().filter(|(_, n)| held.iter().any(|h| h == *n)) {
            *column &= !(1 << r);
        }
    }
    keys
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
    let t = read_up_to(p, 16_000_000, "a label file", "");
    Labels::parse(&String::from_utf8_lossy(&t)).unwrap_or_else(|e| die(format!("{}: {e}", p.display())))
}

/// A run's input scripts have at most so many bytes together.
const MAX_SCRIPT: u64 = 16_000_000;

/// --input: a file, or the script itself. A value with `;` or a newline always is one;
/// another is one when no file of that name can be read and it parses. `room`: so many bytes
/// may the files still have.
fn read_script(v: &str, labels: &Labels, room: &mut u64) -> Result<Script, String> {
    if v.contains([';', '\n']) {
        return Script::parse_with(v, true, labels);
    }
    // (a file longer than any script is read no further, and is no script then)
    let read = files::open(v.as_ref(), "").and_then(|f| {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::Read::take(f, *room + 1), &mut s).map(|_| s)
    });
    match read {
        Ok(s) if s.len() as u64 > *room => Err(format!("{v}: more than {MAX_SCRIPT} bytes, too big for an input script")),
        Ok(s) => {
            *room -= s.len() as u64;
            Script::parse_with(&s, false, labels).map_err(|e| format!("{v}: {e}"))
        }
        // a value that starts as a script does is one: its own error
        Err(e) => Script::parse_with(v, true, labels).map_err(|pe| {
            if v.trim_start().starts_with(|c: char| c.is_ascii_digit() || c == '@' || c == '+') {
                pe
            } else {
                format!("--input {v}: {e}")
            }
        }),
    }
}

fn addr(t: &str, labels: &Labels, flag: &str) -> u16 {
    labels.address(t).unwrap_or_else(|| die(format!("{flag}: {t} is no address and no label (--labels FILE)")))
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
    let mut every: Option<(Every, PathBuf)> = None;
    let mut text_every: Option<Every> = None;
    let mut peek_every: Vec<(Every, String)> = Vec::new();
    let mut pokes: Vec<String> = Vec::new();
    let mut dropped: Vec<String> = Vec::new();
    let mut input_log: Option<PathBuf> = None;
    let mut show_text = false;
    let mut badlines = true;
    let mut collisions = false;
    let mut quick = false;
    let mut file: Option<String> = None;
    let mut debugcart = false;
    let mut old_cia = false;
    let mut old_vic = false;
    let mut video = None;
    let mut reu = 0;
    let mut cart: Option<PathBuf> = None;
    let mut expansion: Option<String> = None;
    let mut py65 = false;
    let mut seed = 1u64;
    let mut ram_out: Option<PathBuf> = None;
    let mut inputs: Vec<String> = Vec::new();
    let mut watch: Vec<String> = Vec::new();
    let mut until: Vec<Pattern> = Vec::new();
    let mut expect_text: Vec<Pattern> = Vec::new();
    let mut expect: Vec<(String, u8)> = Vec::new();
    let mut peeks: Vec<String> = Vec::new();
    let mut trace: Vec<String> = Vec::new();
    let mut profile: Option<PathBuf> = None;
    let mut labels_file: Option<PathBuf> = None;
    let mut disasm: Vec<String> = Vec::new();
    let mut profile_from: u64 = 0;
    let mut profile_top: usize = 40;
    let mut sid_log: Option<PathBuf> = None;
    let mut expect_sound: Vec<usize> = Vec::new();
    let mut sound_window: usize = 50;
    let mut sid_model: Option<r65::sid::Model> = None;
    let mut song: u16 = 0;
    let mut wav: Option<PathBuf> = None;
    let mut mute: Option<u8> = None;
    let mut mute_digis = false;
    let mut disk: Option<PathBuf> = None;
    let mut trace8: Vec<String> = Vec::new();
    let mut disk_out: Option<PathBuf> = None;
    let mut disks_out: Option<PathBuf> = None;
    let mut save_state: Option<PathBuf> = None;
    let mut load_state: Option<PathBuf> = None;
    // the options that say what the machine is: a loaded one is what it was
    let mut machine_options: Vec<String> = Vec::new();
    while let Some(arg) = args.next() {
        let a = arg.to_string_lossy();
        if MACHINE_OPTIONS.contains(&a.as_ref()) {
            machine_options.push(a.to_string());
        }
        match a.as_ref() {
            "--help" | "-h" => {
                println!("{}", help());
                return;
            }
            "--cycles" => set_budget(Budget::Cycles(num(args.next(), "--cycles")), "--cycles"),
            "--frames" => {
                let n = num(args.next(), "--frames");
                set_budget(Budget::Frames(n), "--frames")
            }
            "--frames-after-start" => set_budget(Budget::FramesAfterStart(num(args.next(), "--frames-after-start")), "--frames-after-start"),
            "--shot" => shot = Some(path(args.next(), "--shot")),
            "--shots-every" => {
                let e = Every::arg(args.next(), "--shots-every");
                every = Some((e, path(args.next(), "--shots-every")))
            }
            "--text-every" => text_every = Some(Every::arg(args.next(), "--text-every")),
            "--peek-every" => {
                let e = Every::arg(args.next(), "--peek-every");
                peek_every.push((e, text(args.next(), "--peek-every")))
            }
            "--poke" => pokes.push(text(args.next(), "--poke")),
            "--dropped" => dropped.push(text(args.next(), "--dropped")),
            "--input-log" => input_log = Some(path(args.next(), "--input-log")),
            "--input" => inputs.push(text(args.next(), "--input")),
            "--until-text" => until.push(pattern(&text(args.next(), "--until-text"), "--until-text")),
            "--expect-text" => expect_text.push(pattern(&text(args.next(), "--expect-text"), "--expect-text")),
            "--expect" => {
                let v = text(args.next(), "--expect");
                let (a, b) = v.split_once('=').unwrap_or_else(|| die(format!("--expect wants ADDR=VALUE: {v}")));
                let val = parse_num(b)
                    .filter(|&x| x <= 0xff)
                    .unwrap_or_else(|| die(format!("--expect: not a byte: {b}")));
                expect.push((a.to_string(), val as u8));
            }
            "--peek" => peeks.push(text(args.next(), "--peek")),
            "--trace" => {
                let v = text(args.next(), "--trace");
                match v.strip_prefix("8:") {
                    Some(a) => trace8.push(a.to_string()),
                    None => trace.push(v),
                }
            }
            "--watch" => watch.push(text(args.next(), "--watch")),
            "--profile" => profile = Some(path(args.next(), "--profile")),
            "--labels" => labels_file = Some(path(args.next(), "--labels")),
            "--disasm" => disasm.push(text(args.next(), "--disasm")),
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
                let mute = mute.get_or_insert(0);
                for c in v.chars().filter(|c| *c != ',') {
                    match c {
                        '1'..='3' => *mute |= 1 << (c as u8 - b'1'),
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
            "--old-vic" => old_vic = true,
            "--ntsc" | "--ntsc-old" => {
                let v = if a == "--ntsc" { Video::Ntsc } else { Video::OldNtsc };
                if video.replace(v).is_some_and(|w| w != v) {
                    die("--ntsc and --ntsc-old: one of them only");
                }
            }
            "--reu" => reu = num(args.next(), "--reu") as usize,
            "--cart" => cart = Some(path(args.next(), "--cart")),
            "--expansion" => {
                expansion = Some(args.next().and_then(|a| a.into_string().ok()).unwrap_or_else(|| die("--expansion wants a name")))
            }
            "--py65" => py65 = true,
            "--seed" => seed = num(args.next(), "--seed"),
            "--ram" => ram_out = Some(path(args.next(), "--ram")),
            "--disk" => disk = Some(path(args.next(), "--disk")),
            "--disk-out" => disk_out = Some(path(args.next(), "--disk-out")),
            "--disks-out" => disks_out = Some(path(args.next(), "--disks-out")),
            "--save-state" => save_state = Some(path(args.next(), "--save-state")),
            "--load-state" => load_state = Some(path(args.next(), "--load-state")),
            "--file" => file = Some(args.next().and_then(|a| a.into_string().ok()).unwrap_or_else(|| die("--file wants a file name"))),
            _ if prg.is_none() && !a.starts_with("--") => prg = Some(PathBuf::from(&arg)),
            _ => die(format!("unknown argument {a} (c64run --help lists them)")),
        }
    }
    let mut loaded = load_state.as_ref().map(|p| {
        if let Some(prg) = &prg {
            die(format!("--load-state takes the place of the program: {} cannot be started as well", prg.display()));
        }
        if let Some(o) = machine_options.first() {
            die(format!("{o} and --load-state: a saved machine is what it was, with its model, its cartridge and its disks (other disks: `disk` lines in --input)"));
        }
        load_machine(p)
    });
    let mut video = video.unwrap_or(Video::Pal);
    if let Some(m) = &loaded {
        video = m.bus.video();
        py65 = !m.cpu.real_chip;
    }
    let labels = profile.as_ref().map(|p| read_labels(p));
    // every address can be a label of --labels, else of --profile's
    let named = labels_file.as_ref().map(|p| read_labels(p)).or_else(|| labels.clone()).unwrap_or_default();
    let disasm: Vec<(u16, u32)> = disasm.iter().map(|v| range(v, 16, &named, "--disasm")).collect();
    let watch: Vec<(u16, u32)> = watch.iter().map(|v| range(v, 1, &named, "--watch")).collect();
    let trace: Vec<u16> = trace.iter().map(|v| addr(v, &named, "--trace")).collect();
    // the drive's memory has none of the program's labels
    let trace8: Vec<u16> = trace8.iter().map(|v| addr(v, &Labels::default(), "--trace 8:")).collect();
    let peeks: Vec<(Bank, u16, u16)> = peeks.iter().map(|v| peek_range(v, &named, "--peek")).collect();
    let mut peek_every: Vec<(Every, (Bank, u16, u16))> =
        peek_every.iter().map(|(e, v)| (*e, peek_range(v, &named, "--peek-every"))).collect();
    let expect: Vec<(u16, u8)> = expect.iter().map(|(a, v)| (addr(a, &named, "--expect"), *v)).collect();
    let pokes: Vec<input::Action> =
        pokes.iter().map(|v| input::parse_poke(v, &named).unwrap_or_else(|e| die(format!("--poke: {e}")))).collect();
    let mut dropped: Vec<Dropped> = dropped
        .iter()
        .map(|v| {
            let (pc, n) = range(v, 1, &named, "--dropped");
            let name = named.at(pc).map_or(format!("${pc:04x}"), |l| format!("{l} (${pc:04x})"));
            Dropped { name, pc, n: n as u64, per_frame: video.cycles_per_frame(), arrivals: 0, first: (0, 0), last: (0, 0), late: vec![], pauses: vec![], early: 0 }
        })
        .collect();
    let hz = video.clock_hz() as f64;
    // from power-on on, frames are cycles
    let budget = budget.map(|(b, _)| match b {
        Budget::Frames(n) => {
            Budget::Cycles(n.checked_mul(video.cycles_per_frame()).unwrap_or_else(|| die("--frames: too many")))
        }
        b => b,
    });
    let mut script = Script::default();
    let mut room = MAX_SCRIPT;
    for v in &inputs {
        script.append(read_script(v, &named, &mut room).unwrap_or_else(|e| die(e)));
    }
    // --disk without a program: boot to READY, the rest is up to --input
    // --cart without a program: the machine is switched on with it and runs
    let only_cart = prg.is_none() && cart.is_some();
    let only_boot = prg.is_none() && disk.is_some() && !only_cart;
    let from_state = loaded.is_some();
    let prg = prg
        .or(load_state)
        .or_else(|| cart.clone())
        .or_else(|| disk.clone())
        .unwrap_or_else(|| die("usage: c64run GAME.prg [options]; c64run --help tells more"));
    let data = if only_cart || only_boot || from_state { Vec::new() } else { read_input(&prg, is_disk(&prg)) };
    // a .d64 as the program: into the drive, and LOAD"*",8,1 from it
    let boot_disk = !only_boot && !only_cart && !from_state && is_disk(&prg);
    if boot_disk && let Err(e) = r65::gcr::GcrDisk::from_image(&data) {
        die(format!("{}: {e}", prg.display()));
    }
    if boot_disk {
        if disk.is_some() {
            die("a disk image to start from and --disk: one disk only");
        }
        disk = Some(prg.clone());
    }
    if file.is_some() && !boot_disk {
        die("--file names the file to boot from a disk image given as the program");
    }
    // a disk is a disk whatever its first bytes are
    let tune = (!boot_disk && !only_boot && !only_cart && (data.starts_with(b"PSID") || data.starts_with(b"RSID")))
        .then(|| r65::psid::Psid::parse(&data).unwrap_or_else(|e| die(format!("{}: {e}", prg.display()))));
    let sid_model = sid_model.or(tune.as_ref().and_then(|t| t.model())).unwrap_or(r65::sid::Model::Mos8580);

    let t0 = Instant::now();
    let mut m = loaded.take().unwrap_or_else(|| {
        let mut m = C64::with_seed(Roms::find().unwrap_or_else(|e| die(e)), seed);
        m.bus.badlines = badlines;
        m.bus.collisions = collisions;
        m.cpu.real_chip = !py65;
        m.bus.set_old_cias(old_cia);
        m.bus.set_old_vic(old_vic);
        m.bus.set_video(video).unwrap_or_else(|e| die(e));
        m.bus.set_reu(reu).unwrap_or_else(|e| die(e));
        match (&cart, &expansion) {
            (Some(_), Some(_)) => die("--cart and --expansion: one thing in the port only"),
            (Some(f), _) => m.set_cart(read_cart(f)),
            (_, Some(name)) => m.set_cart(Cart::expansion(name).unwrap_or_else(|e| die(e))),
            _ => {}
        }
        m.bus.sid.model = sid_model;
        m
    });
    if wav.is_some() {
        // (a state saved in a run with --wav: that recording goes on)
        if m.bus.sid.audio.is_none() {
            m.bus.sid.start_audio(44_100);
        }
        let a = m.bus.sid.audio.as_mut().unwrap();
        // (without --mute it goes on as that one was, too)
        if let Some(v) = mute {
            a.mute(v);
            if mute_digis { a.fix_volume(15) } else { a.free_volume() }
        }
    } else {
        m.bus.sid.audio = None;
    }
    if debugcart {
        m.bus.debug_exit = None; // a loaded machine's result is of the run before
    }
    m.watch = trace;
    if !from_state && (disk.is_some() || script.changes_disks()) {
        let g = disk.as_ref().map(|d| {
            r65::gcr::GcrDisk::from_image(&read_input(d, true)).unwrap_or_else(|e| die(format!("{}: {e}", d.display())))
        });
        let rom = r65::drive1541::find_rom().unwrap_or_else(|e| die(e));
        m.attach_drive(&rom, g).unwrap_or_else(|e| die(e));
    }
    if m.bus.drive.is_some() {
        script.read_disks(&mut m, disk.as_deref(), |p| Ok(read_input(p, true))).unwrap_or_else(|e| die(e));
        let drive = m.bus.drive.as_mut().unwrap();
        drive.watch = trace8.clone();
        // before the run: can the disks be written at the end?
        let list = drive.disk_list();
        if list.len() > 1 {
            files::no_exception("--disk-out");
        }
        if from_state {
            let but = if list.len() == 1 { "--disk-out" } else { "" };
            list.iter().for_each(|(n, _)| files::perhaps(n, but));
        }
        // (--disk-out writes only the one in the drive at the end: looked at there again)
        let p64 = |g: &r65::gcr::GcrDisk| g.kind == r65::gcr::Kind::P64;
        if disks_out.is_some() && let Some((n, _)) = list.iter().find(|(_, g)| p64(g)) {
            die(format!("--disks-out: {n}: {NO_P64}"));
        }
        if disk_out.is_some() && !list.is_empty() && list.iter().all(|(_, g)| p64(g)) {
            die(format!("--disk-out: {}: {NO_P64}", list[0].0));
        }
        if let Some(to) = &disk_out
            && list.len() > 1
            && let Some((n, _)) = list.iter().find(|(n, _)| {
                let p = std::path::Path::new(n);
                same_file(p, to) || maybe_disk(from_state, n, to)
            })
        {
            die(format!("--disk-out: {n} is one of the run's disks itself, and another may be in the drive at the end; another file, please"));
        }
        if let Some(dir) = &disks_out {
            // no file is written twice (`A.d64` and `a.d64` are one file on many systems),
            // and none a disk was read from
            let mut files: Vec<String> = Vec::new();
            let mut made: Vec<PathBuf> = Vec::new();
            for (n, _) in &list {
                let to = disk_copy(dir, n);
                if list.iter().any(|(n, _)| same_file(std::path::Path::new(n), &to)) {
                    die(format!("--disks-out: {} is one of the run's disks itself; another folder, please", to.display()));
                }
                if maybe_disk(from_state, n, &to) {
                    die(format!(
                        "--disks-out: {} is there already, and it could be the disk itself: a saved machine knows it only as {n}, from the folder it was saved in; another folder, please",
                        to.display()
                    ));
                }
                // (a link that is there already)
                if to.exists() && made.iter().any(|m| same_file(m, &to)) {
                    die(format!("--disks-out: two disks would both be written to the file {}", to.display()));
                }
                made.push(to.clone());
                let name = to.to_string_lossy().to_lowercase();
                if files.contains(&name) {
                    die(format!("--disks-out: two disks would both become {}", to.display()));
                }
                files.push(name);
            }
            std::fs::create_dir_all(dir).unwrap_or_else(|e| die(format!("{}: {e}", dir.display())));
        }
    } else if from_state && script.changes_disks() {
        die(format!("{}: the saved machine has no drive for the `disk` lines (a run with --disk or with `disk` lines has one)", prg.display()));
    } else if !trace8.is_empty() {
        die("--trace 8:ADDR needs a drive (--disk)");
    } else if disk_out.is_some() || disks_out.is_some() {
        die("--disk-out and --disks-out need a drive (--disk, or `disk` lines in --input)");
    }
    // no two results into one file, and none over a file that is read
    let disks: Vec<String> = m.bus.drive.iter().flat_map(|d| d.disk_list()).map(|(n, _)| n.to_string()).filter(|n| !n.is_empty()).collect();
    let copies: Vec<PathBuf> = disks_out.iter().flat_map(|dir| disks.iter().map(|n| disk_copy(dir, n))).collect();
    let results: Vec<(&str, &PathBuf)> = [
        ("--save-state", &save_state), ("--disk-out", &disk_out), ("--shot", &shot), ("--wav", &wav), ("--ram", &ram_out),
        ("--sid-log", &sid_log), ("--input-log", &input_log),
    ].into_iter().filter_map(|(o, p)| Some((o, p.as_ref()?))).chain(copies.iter().map(|p| ("--disks-out", p))).collect();
    for (i, (o, p)) in results.iter().enumerate() {
        if let Some((other, _)) = results[..i].iter().find(|(_, q)| same_place(p, q)) {
            die(format!("{other} and {o} would both be written to the file {}", p.display()));
        }
        if let Some((e, dir)) = &every
            && one_of(dir, p, |n| {
                let f = n.strip_prefix('f').and_then(|n| n.strip_suffix(".png")).and_then(|n| n.parse().ok());
                f.is_some_and(|f| n == picture(f) && e.has(f))
            })
        {
            die(format!("{o} {}: the pictures of --shots-every have such names", p.display()));
        }
        // the disks: looked at above for those two
        if !o.starts_with("--disk")
            && let Some(n) = disks.iter().find(|n| same_place(p, n.as_ref()) || maybe_disk(from_state, n, p))
        {
            die(format!("{o} {}: that is a disk of the run ({n}), or could be", p.display()));
        }
        // (a loaded state may be written over by the one that follows it, the disk by --disk-out;
        // `files::create` looks once more as it is written)
        if let Some(f) = files::used(p, o) {
            die(format!("{o} would be written over {}, which the run reads", f.display()));
        }
        files::reserve(p, o);
    }
    if let Some(d) = save_state.as_ref().and_then(|p| p.parent()).filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d).unwrap_or_else(|e| die(format!("{}: {e}", d.display())));
    }
    // a start that failed (?LOAD ERROR, ?FILE NOT FOUND): the machine runs on as VICE's does, so
    // that picture, text and RAM show what happened; the exit status is 1
    let mut no_start: Option<String> = None;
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
                if t.ntsc() && video == Video::Pal { " (an NTSC tune, played on this PAL C64)" } else { "" },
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
            let deadline = match budget {
                None => DEFAULT_CYCLES,
                Some(Budget::Cycles(n)) => n,
                _ => 603 * video.clock_hz(),
            };
            let started = if quick { m.autostart_disk_file(name, deadline) } else { m.autostart_disk_like_vice(name, deadline) };
            started.unwrap_or_else(|e| {
                no_start = Some(e);
                (0, 0)
            })
        }
        None if only_cart || from_state => (0, 0),
        None if only_boot => {
            m.boot().unwrap_or_else(|e| die(e));
            (0, 0)
        }
        None => {
            let started = if quick { m.autostart(&data) } else { m.autostart_like_vice(&data) };
            started.unwrap_or_else(|e| {
                no_start = Some(e);
                (0, 0)
            })
        }
    };
    let booted = m.bus.clock;
    let before = if from_state { booted } else { 0 }; // cycles this run did not do
    let cycles = match budget {
        None => before + DEFAULT_CYCLES,
        Some(Budget::Cycles(n)) => n,
        Some(Budget::Frames(_)) => unreachable!("cycles by now"),
        Some(Budget::Seconds(s)) => booted + (s * hz).round() as u64,
        Some(Budget::FramesAfterStart(n)) => n
            .checked_mul(video.cycles_per_frame())
            .and_then(|c| c.checked_add(booted))
            .unwrap_or_else(|| die("--frames-after-start: too many")),
    };
    if from_state && booted >= cycles {
        die(format!(
            "{}: saved at cycle {booted} (frame {}), so nothing is left of a budget of {cycles} cycles from power-on; --frames-after-start and --seconds count from the state",
            prg.display(),
            m.bus.frame
        ));
    }
    if booted >= cycles && no_start.is_none() {
        die(format!("the cycle budget ({cycles}) ran out before the program started ({booted} cycles)"));
    }
    if wav.is_some() && ((cycles - before) as f64 / hz * 44_100.0) as usize > r65::sid::Audio::WAV_MAX_SAMPLES {
        die("--wav: more sound than a WAV file holds (6.7 hours)");
    }
    if let Some((_, dir)) = &every {
        std::fs::create_dir_all(dir).unwrap_or_else(|e| die(format!("{}: {e}", dir.display())));
    }

    // Run frame by frame: inputs, screenshots and milestones at each frame start.
    let start_frame = m.bus.frame;
    for &(a, n) in &watch {
        m.log_writes(a, n);
    }
    let mut profiler = labels.map(|l| Profiler::new(l, &m, profile_from));
    let mut log_out = sid_log.as_ref().map(|p| {
        let f = files::create(p, "--sid-log").unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
        let mut w = std::io::BufWriter::new(f);
        writeln!(w, "# r65 SID writes: clock, frame (from the program start), raster line, cycle in it, register, value")
            .unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
        m.bus.sid_log = Some(Vec::new());
        w
    });
    // which voices sounded in each of the last `sound_window` frames
    let mut heard: std::collections::VecDeque<[bool; 3]> = std::collections::VecDeque::new();
    m.bus.sid.sync(m.bus.clock);
    if !from_state {
        m.bus.sid.take_heard(); // (a loaded machine goes on with its frame)
    }
    // the wav starts where VICE's of an autostarted PRG starts; a quick start or a disk (for
    // which that is not pinned) at the program start, --disk alone at READY
    let wav_first = match &m.bus.sid.audio {
        Some(a) if !from_state && tune.is_none() && !quick && !boot_disk && !only_boot && !only_cart && a.rate == 44_100 => r65::sid::VICE_WAV_FIRST,
        Some(a) => a.samples.len(),
        None => 0,
    };
    let mut last_text = String::new();
    let mut input_log = input_log.map(|p| {
        m.bus.input_log = Some(Vec::new());
        InputLog::create(&p)
    });
    pokes.iter().for_each(|p| p.apply(&mut m.bus));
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
            script.poll(&mut m);
            if let Some((e, dir)) = &mut every
                && e.due(f)
            {
                let p = dir.join(picture(f));
                files::write_no_link(&p, "--shots-every", &m.png()).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
            }
            for (e, what) in &mut peek_every {
                if e.due(f) {
                    for row in peek_rows(&mut m, *what) {
                        println!("frame {f} {row}");
                    }
                }
            }
            if let Some(e) = &mut text_every
                && e.due(f)
            {
                let now = screen_report(&m.screen());
                println!("frame {f} text{}", if now == last_text { " as before" } else { ":" });
                if now != last_text {
                    print!("{now}");
                    last_text = now;
                }
            }
            if found.len() < until.len() {
                let text = m.screen();
                let k = found.len();
                if !text.has(&until[k]) {
                    armed = true;
                } else if armed {
                    found.push((f, m.bus.clock));
                    if found.len() == until.len() {
                        break;
                    }
                    armed = !text.has(&until[k + 1]);
                    there_before = None;
                    seen.iter_mut().for_each(|s| *s = None);
                } else {
                    there_before.get_or_insert(f);
                }
                for (j, t) in until.iter().enumerate().skip(found.len() + 1) {
                    if seen[j].is_none() && text.has(t) {
                        seen[j] = Some((f, m.bus.clock));
                    }
                }
            }
        }
        // its frame lines came with the frame above
        if script.waiting().is_some() {
            script.poll(&mut m);
        }
        for d in &mut dropped {
            if d.pc == m.cpu.pc && !m.cpu.jammed {
                d.arrive(m.bus.clock, m.bus.frame - start_frame);
            }
        }
        let began = input_log.as_mut().map(|l| {
            let at = InputLog::place(&m);
            l.note(&mut m, at);
            at
        });
        match profiler.as_mut() {
            Some(p) => p.step(&mut m),
            None => m.step(),
        }
        if let (Some(l), Some(at)) = (&mut input_log, began) {
            l.note(&mut m, at); // what a wait for a read did in the middle of it
        }
        if m.cpu.jammed && jam_at.is_none() {
            let at = m.cpu.pc.wrapping_sub(1);
            jam_at = Some((at, m.bus.peek(at), m.bus.frame - start_frame, m.bus.clock));
        }
        if debugcart && m.bus.debug_exit.is_some() {
            break;
        }
    }
    script.finish(&mut m);
    // what was done before the instruction that did not run any more (the last milestone)
    if let Some(l) = &mut input_log {
        let at = InputLog::place(&m);
        l.note(&mut m, at);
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
    // before anything below looks at the machine or its disks
    let saved = save_state.map(|p| save_machine(&mut m, &p));
    // a result written after the budget ran out does not count
    if m.bus.debug_exit_at >= cycles {
        m.bus.debug_exit = None;
    }
    let dt = t0.elapsed().as_secs_f64();

    if tune.is_some() {
        println!("{tune_line}");
    }
    if no_start.is_some() {
        println!("{}: not started; inputs, milestones and shots count frames from cycle {booted}", prg.display());
    } else if from_state {
        println!(
            "{}: went on at cycle {booted} (in frame {start_frame} since power-on; inputs, milestones and shots count frames from here)",
            prg.display()
        );
    } else if only_cart {
        println!("{}: in the cartridge port from power-on", prg.display());
    } else if only_boot {
        println!("{}: booted to READY after {booted} cycles", prg.display());
    } else {
        println!(
            "{}: loaded ${load:04x}-${:04x}, started after {booted} cycles (in frame {start_frame} since power-on; inputs, milestones and shots count frames from here)",
            prg.display(),
            end - 1
        );
    }
    println!(
        "ran {} cycles ({}{} frames since power-on, {:.1} s of C64 time) in {:.3} s = {:.0}x real time; {} instructions, {} stolen by badlines, {} SID writes",
        m.bus.clock - before,
        if from_state { "now " } else { "" },
        m.bus.frame,
        (m.bus.clock - before) as f64 / hz,
        dt,
        (m.bus.clock - before) as f64 / hz / dt,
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

    for w in m.take_writes() {
        println!(
            "write ${:04x}{} {:02x} -> {:02x} clock {} frame {} line {} cycle {} pc ${:04x}{}",
            w.addr,
            if w.io { " (io)" } else { "" },
            w.old,
            w.new,
            w.clock,
            w.frame - start_frame,
            w.line,
            w.cycle,
            w.pc,
            match (w.dma, w.stored) {
                (true, true) => " (held up by a transfer of the RAM expansion, which wrote)",
                (true, false) => " (held up by a transfer of the RAM expansion, which wrote) (not stored: the cartridge or expansion took it)",
                (_, false) => " (not stored: the cartridge or expansion took it)",
                _ => "",
            }
        );
    }
    for h in script.happened() {
        println!("input {}: frame {} (cycle {})", h.what, h.frame, h.clock);
    }
    if let Some(w) = script.waiting() {
        println!("input {w}: did not happen; its line and the @ lines after it were not carried out");
    }

    dropped.iter().for_each(Dropped::report);
    if let Some(l) = &mut input_log {
        l.out.flush().unwrap_or_else(|e| die(format!("{}: {e}", l.path.display())));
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
    if let Some(e) = &no_start {
        println!("FAIL the program did not start: {e}");
        failed = true;
    }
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
    let until: Vec<&str> = until.iter().map(Pattern::as_str).collect();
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
    let screen = m.screen();
    for t in &expect_text {
        if screen.has(t) {
            println!("ok   expect-text {:?}", t.as_str());
        } else {
            println!("FAIL expect-text {:?}: not on the screen", t.as_str());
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
    for &p in &peeks {
        for row in peek_rows(&mut m, p) {
            println!("{row}");
        }
    }
    if !disasm.is_empty() {
        let mut parser = AddressParser::new();
        for (a, n) in named.names() {
            parser.set_label(n, a as u64);
        }
        let d = Disassembler::with(if py65 { MPU6502 } else { NMOS6502 }, parser);
        for &(start, n) in &disasm {
            let mut pc = start;
            for _ in 0..n {
                if let Some(name) = named.at(pc) {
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
        print!("{}", screen_report(&screen));
    }
    if let Some(p) = shot {
        if let Some(dir) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir).unwrap_or_else(|e| die(format!("{}: {e}", dir.display())));
        }
        files::write(&p, "--shot", &m.png()).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
        println!("picture: {}", p.display());
    }
    if let Some(s) = &saved {
        println!("{s}");
    }
    if let Some(p) = &wav {
        m.bus.sid.sync(m.bus.clock);
        let a = m.bus.sid.audio.as_ref().unwrap();
        files::write(p, "--wav", &a.wav_from(wav_first)).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
        println!("sound: {} ({:.1} s)", p.display(), a.samples.len().saturating_sub(wav_first) as f64 / a.rate as f64);
    }
    if (disk_out.is_some() || disks_out.is_some())
        && let Some(d) = &mut m.bus.drive
    {
        d.finish(m.bus.clock);
        // looked at before the run, but folders made since can lead elsewhere
        let list = d.disk_list();
        for p in disk_out.iter().cloned().chain(disks_out.iter().flat_map(|dir| list.iter().map(|(n, _)| disk_copy(dir, n)))) {
            // (--disk-out may write over the only disk)
            if (list.len() > 1 || Some(&p) != disk_out.as_ref())
                && let Some((n, _)) = list.iter().find(|(n, _)| same_file(std::path::Path::new(n), &p))
            {
                die(format!("{}: that is {n}, one of the run's disks itself: no disk written", p.display()));
            }
        }
    }
    if let Some(p) = disk_out {
        let disk = m.bus.drive.as_mut().and_then(|d| d.disk().map(|g| (g.image.clone(), g.not_kept(), g.kind)));
        let (img, lost, kind) = disk.unwrap_or_else(|| die("--disk-out: no disk in the drive"));
        if kind == r65::gcr::Kind::P64 {
            die(format!("--disk-out: the disk in the drive at the end: {NO_P64}"));
        }
        no_room("--disk-out", &lost);
        files::write(&p, "--disk-out", &img).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
    }
    if let Some(dir) = disks_out {
        let drive = m.bus.drive.as_mut().unwrap(); // looked for before the run
        for (name, g) in drive.disks() {
            let to = disk_copy(&dir, name);
            no_room(name, &g.not_kept());
            files::write(&to, "--disks-out", &g.image).unwrap_or_else(|e| die(format!("{}: {e}", to.display())));
            println!("disk: {}", to.display());
        }
    }
    if let Some(p) = ram_out {
        files::write(&p, "--ram", &m.bus.ram[..]).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
    }
    if failed {
        std::process::exit(1);
    }
}

/// Where --disks-out puts the disk read from `name`.
fn disk_copy(dir: &std::path::Path, name: &str) -> PathBuf {
    let file = std::path::Path::new(name).file_name();
    dir.join(file.unwrap_or_else(|| die(format!("--disks-out: {name}: no file name"))))
}

/// Say which tracks (half-track numbers) were written to for nothing.
fn no_room(what: &str, lost: &[usize]) {
    if !lost.is_empty() {
        let v: Vec<String> = lost.iter().map(|&h| format!("{}{}", h / 2, if h % 2 == 0 { "" } else { ".5" })).collect();
        eprintln!("{what}: written to, but the image has no room for it: track {}", v.join(", "));
    }
}

/// The screen's rows; before them where they were read, unless that is BASIC's screen.
fn screen_report(s: &r65::screen::Screen) -> String {
    if s.plain() { s.to_string() } else { format!("screen: {}\n{s}", s.whence()) }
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
    fn numbers_parse() {
        assert_eq!(parse_num("$ff"), Some(255));
        assert_eq!(parse_num("0x10"), Some(16));
        assert_eq!(parse_num("1_000"), Some(1000));
    }
}
