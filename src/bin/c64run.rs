//! Run a C64 PRG (or a `.sid` tune) headless: boot, load, RUN, run for a while, check, report.
//!
//!     c64run GAME.prg|TUNE.sid|DISK.d64 [--disk DISK.d64 [--disk-out OUT.d64]]
//!                     [--cycles N | --frames N | --seconds S] [--input SCRIPT]
//!                     [--until-text TEXT]... [--expect-text TEXT]... [--expect ADDR=VALUE]...
//!                     [--peek ADDR[:COUNT]]... [--trace ADDR]... [--shot OUT.png]
//!                     [--shots-every FRAMES DIR]
//!                     [--text] [--no-badlines] [--collisions] [--quick-start] [--py65]
//!                     [--ram OUT.bin] [--debugcart] [--old-cia] [--seed N]
//!                     [--profile LABELS [--profile-from FRAME] [--profile-top N]]
//!                     [--sid 6581|8580] [--wav FILE] [--mute VOICES] [--song N]
//!                     [--sid-log FILE] [--expect-sound VOICES [--sound-window FRAMES]]
//!
//! The program is started when VICE would start it (`x64sc -autostartprgmode 1
//! +autostart-delay-random`): one instruction after 3 s. --quick-start starts it as soon as
//! BASIC is READY instead.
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
//! bits. c64run draws the same numbers in the same order as `x64sc -seed N`; --seed N
//! (default 1) picks N. VICE without -seed seeds itself from the time of day.
//!
//! --cycles is the budget, counted like VICE's -limitcycles (from power-on, stolen cycles
//! included); default 100 M. --seconds S runs S seconds of C64 time from the program start.
//!
//! Checks (exit status 1 if one fails, 2 for errors):
//! * --until-text TEXT: milestones that must appear on the screen, in the given order
//!   (checked once per frame, on `screen_text`). The run stops at the last one; each
//!   reports the frame (counted from the program start) and cycle it appeared at. A text
//!   already on the screen when the program starts counts only after it has gone.
//! * --expect-text TEXT: must be on the screen at the end.
//! * --expect ADDR=VALUE: the byte the CPU sees at ADDR at the end.
//! * --debugcart: the run stops when the program writes to $D7FF (VICE's "debug
//!   cartridge", used by test programs to report their result); 0 passes. A write after
//!   the cycle budget does not count.
//!
//! --peek ADDR[:COUNT] prints memory at the end. Numbers: decimal, $hex or 0xhex.
//!
//! --trace ADDR (repeatable) prints a line for every time the CPU reaches ADDR, from
//! power-on: the clock, the raster line and the cycle in it and A, X and Y, as `trace exec` in VICE's
//! monitor does. tools/vice-trace.sh compares the two. --trace 8:ADDR does the same for the
//! drive's CPU (needs a disk): the C64 clock is the one at which the drive was caught up,
//! which is the clock VICE's monitor prints for `trace exec 8:ADDR`; the drive's own clock
//! follows.
//!
//! --disk DISK.d64 connects a 1541 as unit 8 with the disk in it (`r65::drive1541`: the
//! drive's own CPU and DOS ROM, as VICE's true drive emulation; the ROM comes from the VICE
//! install or $R65_DRIVE_ROM). The program then loads its files through the serial bus.
//! A .d64 given instead of a program is booted from: LOAD"*",8,1, then RUN. With --disk
//! and no program the C64 boots to READY and --input types the rest (frames then count
//! from READY). --disk-out OUT.d64 writes the disk as it is at the end (with what the
//! program saved).
//!
//! --input SCRIPT (a file, or the script itself with `;` between lines) feeds the
//! joysticks and keyboard by frame, counted from the program start:
//!
//!     # frame  device  value
//!     100  joy2  fire            held until the next joy2 line
//!     130  joy2  up+left+fire    up down left right fire, joined by +
//!     150  joy2  -               released
//!     200  keys  space,lshift    held until the next keys line (names: r65::c64::KEY_NAMES)
//!     210  keys  -
//!     300  type  LOAD"$",8\r     into the KERNAL keyboard buffer (BASIC/GETIN only)
//!
//! --profile LABELS prints, after the run, the cycles each routine took per frame: calls,
//! its own cycles ("self") and those of everything it called ("incl"), average and
//! maximum, with the frame of the maximum. LABELS is acme's symbol list (`acme -l`),
//! VICE's label format (`acme --vicelabels`, Oscar64's `.lbl`) or `-` for none. Frames
//! are counted from the program start; --profile-from FRAME skips the ones before (a
//! title screen), --profile-top N prints N routines (default 40). How a routine is told
//! apart: `r65::profile`.
//!
//! --wav FILE writes the SID's sound (16-bit mono, 44.1 kHz). r65 renders it itself
//! (`r65::sid::Audio`, `r65::sidsound`: reSID's analogue side as VICE 3.10 runs it). The
//! file is VICE's file sample for sample: it begins where VICE's wav of the autostarted
//! program begins (`sid::VICE_WAV_FIRST`; with --quick-start at the program start), and
//! VICE has to run with `-seed 1` (`x64sc -console -default -seed 1 -sound -sounddev wav
//! -soundarg OUT.wav -soundrate 44100 -autostartprgmode 1 +autostart-delay-random
//! -limitcycles N -autostart GAME.prg`, not in warp mode). It clocks the SID every cycle:
//! about 17x real time instead of 93x, plus 0.2-0.5 s for the tables. --mute 1,3 takes
//! voices out of the mix as VICE's voice mask does; --mute d keeps the sound's volume at
//! 15 whatever $D418 says, which silences volume-register digis (and fades). Muting all
//! three voices silences those digis too: they are the voices' DC offsets, scaled.
//!
//! A `.sid` file (PSID/RSID, recognised by its first bytes) is started as VICE's vsid
//! starts it (`r65::psid`): VICE's driver at power-on, INIT with the song (--song N,
//! default the header's), PLAY from the raster or CIA interrupt the header asks for. The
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
//! music has stopped or a voice died); --sound-window FRAMES changes the 50.
//!
//! Sprite collisions ($D01E/$D01F and their interrupts) are found line by line from the
//! program's first read of those registers or its first enabling of a collision
//! interrupt on (about 3.5 times slower from then); --collisions does it from the start.
//! Pictures are drawn on demand either way.
use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use r65::c64::{Roms, C64, CYCLES_PER_FRAME, KEY_NAMES};
use r65::profile::{Labels, Profiler};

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

fn num(v: Option<OsString>, flag: &str) -> u64 {
    let v = v.unwrap_or_else(|| die(format!("{flag} needs a number")));
    let t = v.to_string_lossy();
    parse_num(&t).unwrap_or_else(|| die(format!("{flag}: not a number: {t}")))
}

fn text(v: Option<OsString>, flag: &str) -> String {
    v.unwrap_or_else(|| die(format!("{flag} needs a value"))).to_string_lossy().into_owned()
}

fn path(v: Option<OsString>, flag: &str) -> PathBuf {
    v.unwrap_or_else(|| die(format!("{flag} needs a path"))).into()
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

/// Parse an input script into (frame, action), sorted by frame (stable).
fn parse_input(script: &str) -> Result<Vec<(u64, Action)>, String> {
    let mut out = Vec::new();
    for (n, raw) in script.split(['\n', ';']).enumerate() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let err = |m: &str| format!("input line {}: {m}: {raw:?}", n + 1);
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
                    for d in value.split('+') {
                        bits |= match d {
                            "up" => 1,
                            "down" => 2,
                            "left" => 4,
                            "right" => 8,
                            "fire" => 16,
                            _ => return Err(err("joystick values are up down left right fire, or -")),
                        };
                    }
                }
                Action::Joy { port: if device == "joy1" { 1 } else { 2 }, bits }
            }
            "keys" => {
                let keys: Vec<String> =
                    if value == "-" { vec![] } else { value.split(',').map(|k| k.trim().to_lowercase()).collect() };
                for k in &keys {
                    if !KEY_NAMES.iter().flatten().any(|&name| name == k) {
                        return Err(err(&format!("no key named {k}")));
                    }
                }
                Action::Keys(keys)
            }
            "type" => {
                let bytes: Vec<u8> = value.replace("\\r", "\r").bytes().collect();
                if bytes.len() > 10 {
                    return Err(err("at most 10 characters fit into the keyboard buffer"));
                }
                Action::Type(bytes)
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
        Action::Type(bytes) => m.type_petscii(bytes),
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let mut prg = None;
    let mut cycles: u64 = 100_000_000;
    let mut shot: Option<PathBuf> = None;
    let mut every: Option<(u64, PathBuf)> = None;
    let mut show_text = false;
    let mut badlines = true;
    let mut collisions = false;
    let mut quick = false;
    let mut debugcart = false;
    let mut old_cia = false;
    let mut py65 = false;
    let mut seed = 1u64;
    let mut ram_out: Option<PathBuf> = None;
    let mut input: Vec<(u64, Action)> = Vec::new();
    let mut until: Vec<String> = Vec::new();
    let mut expect_text: Vec<String> = Vec::new();
    let mut expect: Vec<(u16, u8)> = Vec::new();
    let mut peeks: Vec<(u16, u16)> = Vec::new();
    let mut trace: Vec<u16> = Vec::new();
    let mut profile: Option<PathBuf> = None;
    let mut profile_from: u64 = 0;
    let mut profile_top: usize = 40;
    let mut sid_log: Option<PathBuf> = None;
    let mut expect_sound: Vec<usize> = Vec::new();
    let mut sound_window: usize = 50;
    let mut sid_model: Option<r65::sid::Model> = None;
    let mut song: u16 = 0;
    let mut wav: Option<PathBuf> = None;
    let mut seconds: Option<f64> = None;
    let mut mute: u8 = 0;
    let mut mute_digis = false;
    let mut disk: Option<PathBuf> = None;
    let mut trace8: Vec<u16> = Vec::new();
    let mut disk_out: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        let a = arg.to_string_lossy();
        match a.as_ref() {
            "--cycles" => cycles = num(args.next(), "--cycles"),
            "--frames" => {
                cycles = num(args.next(), "--frames")
                    .checked_mul(CYCLES_PER_FRAME)
                    .unwrap_or_else(|| die("--frames: too many"))
            }
            "--shot" => shot = Some(path(args.next(), "--shot")),
            "--shots-every" => {
                let n = num(args.next(), "--shots-every");
                if n == 0 {
                    die("--shots-every: frame count must be at least 1");
                }
                every = Some((n, path(args.next(), "--shots-every")))
            }
            "--input" => {
                let v = text(args.next(), "--input");
                let script = match std::fs::read_to_string(&v) {
                    Ok(s) => s,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => v,
                    Err(e) => die(format!("--input {v}: {e}")),
                };
                input.extend(parse_input(&script).unwrap_or_else(|e| die(e)));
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
                let (a, n) = v.split_once(':').unwrap_or((&v, "1"));
                let n = parse_num(n)
                    .filter(|&n| (1..=0x10000).contains(&n))
                    .unwrap_or_else(|| die(format!("--peek: bad count {n}")));
                peeks.push((addr(a, "--peek"), (n - 1) as u16));
            }
            "--trace" => {
                let v = text(args.next(), "--trace");
                match v.strip_prefix("8:") {
                    Some(a) => trace8.push(addr(a, "--trace")),
                    None => trace.push(addr(&v, "--trace")),
                }
            }
            "--profile" => profile = Some(path(args.next(), "--profile")),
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
                song = num(args.next(), "--song").try_into().ok().filter(|&n: &u16| n >= 1).unwrap_or_else(|| die("--song: 1-65535"))
            }
            "--wav" => wav = Some(path(args.next(), "--wav")),
            "--seconds" => {
                let v = text(args.next(), "--seconds");
                seconds = Some(v.parse::<f64>().ok().filter(|s| *s > 0.0 && *s < 1e6).unwrap_or_else(|| die(format!("--seconds: not a duration: {v}"))))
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
            _ if prg.is_none() && !a.starts_with("--") => prg = Some(PathBuf::from(&arg)),
            _ => die(format!("unknown argument {a}")),
        }
    }
    let labels = profile.as_ref().map(|p| {
        if p.as_os_str() == "-" {
            return Labels::default();
        }
        let t = std::fs::read(p).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
        Labels::parse(&String::from_utf8_lossy(&t)).unwrap_or_else(|e| die(format!("{}: {e}", p.display())))
    });
    // --disk without a program: boot to READY, the rest is up to --input
    let only_boot = prg.is_none() && disk.is_some();
    let prg = prg
        .or_else(|| disk.clone())
        .unwrap_or_else(|| die("usage: c64run GAME.prg [options]; see the top of src/bin/c64run.rs"));
    let data = std::fs::read(&prg).unwrap_or_else(|e| die(format!("{}: {e}", prg.display())));
    // a .d64 as the program: into the drive, and LOAD"*",8,1 from it
    let boot_disk = !only_boot
        && r65::gcr::GcrDisk::from_d64(&data).is_ok()
        && prg.extension().is_some_and(|e| e.eq_ignore_ascii_case("d64"));
    if boot_disk {
        if disk.is_some() {
            die("a .d64 to start from and --disk: one disk only");
        }
        disk = Some(prg.clone());
    }
    let tune = (data.starts_with(b"PSID") || data.starts_with(b"RSID"))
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
        let img = std::fs::read(d).unwrap_or_else(|e| die(format!("{}: {e}", d.display())));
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
        None if boot_disk => m.autostart_disk().unwrap_or_else(|e| die(format!("{}: {e}", prg.display()))),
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
    if let Some(s) = seconds {
        cycles = booted + (s * 985_248.0).round() as u64;
    }
    if booted >= cycles {
        die(format!("the cycle budget ({cycles}) ran out before the program started ({booted} cycles)"));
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
    // the wav starts where VICE's starts (a quick start has no VICE twin: the program start)
    let wav_first = match &m.bus.sid.audio {
        Some(a) if tune.is_none() && !quick && a.rate == 44_100 => r65::sid::VICE_WAV_FIRST,
        Some(a) => a.samples.len(),
        None => 0,
    };
    let mut next_input = 0;
    let mut next_shot = every.as_ref().and_then(|(n, _)| start_frame.checked_add(*n));
    let mut found: Vec<(u64, u64)> = Vec::new(); // (frame since start, cycle) per milestone
    // a milestone already on the screen at the start (BASIC's READY.) counts only once it
    // has gone and come back
    let at_start = m.screen_text();
    let mut armed: Vec<bool> = until.iter().map(|t| !at_start.contains(t.as_str())).collect();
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
                let p = dir.join(format!("f{:06}.png", m.bus.frame));
                m.save_png(&p).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
                next_shot = at.checked_add(*n);
            }
            if found.len() < until.len() {
                let text = m.screen_text();
                for (k, t) in until.iter().enumerate().skip(found.len()) {
                    armed[k] |= !text.contains(t.as_str());
                }
                let k = found.len();
                if armed[k] && text.contains(until[k].as_str()) {
                    found.push((f, m.bus.clock));
                    if found.len() == until.len() {
                        break;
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
        println!("{}: loaded ${load:04x}-${:04x}, started after {booted} cycles", prg.display(), end - 1);
    }
    println!(
        "ran {} cycles ({} frames, {:.1} s of C64 time) in {:.3} s = {:.0}x real time; {} instructions, {} stolen by badlines, {} SID writes",
        m.bus.clock,
        m.bus.frame,
        m.bus.clock as f64 / 985_248.0,
        dt,
        m.bus.clock as f64 / 985_248.0 / dt,
        m.instructions,
        m.bus.stolen,
        m.bus.sid_writes
    );
    println!("cpu: {:?}", m.cpu);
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
            "trace ${:04x} clock {} line {} cycle {} a {:02x} x {:02x} y {:02x}",
            h.pc, h.clock, h.line, h.cycle, h.a, h.x, h.y
        );
    }
    if let Some(d) = &m.bus.drive {
        for h in &d.hits {
            println!(
                "trace 8:${:04x} clock {} drive {} a {:02x} x {:02x} y {:02x}",
                h.pc, h.main_clock, h.clock, h.a, h.x, h.y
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
                println!("FAIL until {t:?}: not on the screen within {cycles} cycles");
                failed = true;
                break;
            }
        }
    }
    let screen = m.screen_text();
    for t in &expect_text {
        if screen.contains(t.as_str()) {
            println!("ok   expect-text {t:?}");
        } else {
            println!("FAIL expect-text {t:?}: not on the screen");
            failed = true;
        }
    }
    for &(a, v) in &expect {
        let got = m.bus.peek(a);
        if got == v {
            println!("ok   expect ${a:04x}=${v:02x}");
        } else {
            println!("FAIL expect ${a:04x}=${v:02x}: is ${got:02x}");
            failed = true;
        }
    }
    for &(a, extra) in &peeks {
        let bytes: Vec<String> = (0..=extra as u32).map(|i| format!("{:02x}", m.bus.peek(a.wrapping_add(i as u16)))).collect();
        for (row, chunk) in bytes.chunks(16).enumerate() {
            println!("peek ${:04x}: {}", a.wrapping_add(row as u16 * 16), chunk.join(" "));
        }
    }
    if show_text || failed {
        print!("{screen}");
    }
    if let Some(p) = shot {
        m.save_png(&p).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
        println!("picture: {}", p.display());
    }
    if let Some(p) = &wav {
        m.bus.sid.sync(m.bus.clock);
        let a = m.bus.sid.audio.as_ref().unwrap();
        std::fs::write(p, a.wav_from(wav_first)).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
        println!("sound: {} ({:.1} s)", p.display(), (a.samples.len() - wav_first) as f64 / a.rate as f64);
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
        let p = parse_input(s).unwrap();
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
        assert_eq!(parse_input("100  joy2  fire").unwrap(), vec![(100, Action::Joy { port: 2, bits: 0x10 })]);
        assert_eq!(parse_input("\t5\tkeys\t a , b ").unwrap()[0].0, 5);
        assert!(parse_input("10 joy2").is_err());
        assert!(parse_input("10 joy2 jump").is_err());
        assert!(parse_input("10 keys enter").is_err());
        assert!(parse_input("x joy2 up").is_err());
        assert!(parse_input("10 type 12345678901").is_err());
        assert_eq!(parse_num("$ff"), Some(255));
        assert_eq!(parse_num("0x10"), Some(16));
        assert_eq!(parse_num("1_000"), Some(1000));
    }
}
