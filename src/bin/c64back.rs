//! Ask a run of a C64 program backwards: who wrote this byte, where did that value come from,
//! what is this pixel made of?
//!
//!     c64back GAME.prg|DISK.d64 [--file NAME] [--disk DISK.d64] -c "COMMAND; COMMAND ..." [--json]
//!             [--cycles N | --frames N | --seconds S | --frames-after-start N]
//!             [--labels FILE] [--input SCRIPT]... [--poke ADDR=VALUE[,VALUE]...]...
//!             [--quick-start] [--old-cia] [--old-vic] [--ntsc | --ntsc-old] [--seed N]
//!             [--reu KB] [--cart FILE.crt | --expansion NAME] [--sid 6581|8580]
//!
//! The options before the questions are c64run's and mean the same: the run is the one
//! c64run makes with them, cycle for cycle, and it ends where c64run's ends (100 million
//! cycles unless told otherwise). Without -c the commands are read from the standard input,
//! one or several (`;`) a line.
//!
//! Examples:
//!
//!     c64back game.prg --labels game.lbl --frames-after-start 300 -c "pixel 100,50"
//!     c64back game.prg --input keys.txt -c "go f120; pixel 100,50; from #1"
//!     c64back game.prg -c "who $d021 5; go #5; trace 10; regs"
//!
//! The commands (`help`):
//!
//!     where am I (the moment looked at; at first the end of the run)
//!       go TIME            f120 (frame 120 after the program's start, its first instruction),
//!                          f120:51 (its raster line 51), +1 or -1 (frames), start, end, a clock,
//!                          #3 (where number 3 of an answer was)
//!       back [N]           N instructions back (1); forward [N]
//!       visit ADDR         back to the last time ADDR ran; next ADDR: on to the next time
//!       regs               registers, the next instruction, the VIC's state
//!       stack [N]          the N topmost bytes on the stack (16), and who put them there
//!       trace [N]          the N instructions before (20)
//!     what did it
//!       who PLACE [N]      who wrote PLACE last (the last N times)
//!       from THING         where its value came from, step by step; THING: a PLACE, a, x, y, carry,
//!                          or #3, a number of an answer
//!       pixel X,Y          what this pixel of the picture is made of, and who wrote each part
//!     look
//!       peek PLACE[:N]     N bytes (16)
//!       disasm [ADDR] [N]  N instructions (10) from ADDR, else from here
//!       text               the text screen
//!       shot FILE.png      the picture
//!       help, quit
//!     PLACE and ADDR: $0400, 1024, a label of --labels; $d000-$dfff is the chips and colour RAM there,
//!     ram:$d000 the RAM below them.
//!
//! A pixel is counted as in the pictures of c64run's --shot; `go f120` is the moment of its
//! --shots-every file f000120.png.
//!
//! `from` follows a value back as long as one thing leads to the next: a copy to what was
//! copied, a sum to its one part that varies, a value out of a table to the index that
//! chose it. Where two or more parts vary it stops, lists them, and `from #n` goes on with
//! one. Constants and bytes as loaded are the ends. What is not followed: which branch was
//! taken (the program's decisions), the flags other than the carry, the stack pointer.
//!
//! --json: one JSON object a line, always with "answer" (its kind) and "text".
//!
//! Exit status: 0 answered, 1 a command failed or the program did not start, 2 wrong options.

use std::ffi::OsString;
use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;

use r65::back::{Line, Recording, Session};
use r65::c64::{Roms, Video, C64};
use r65::cart::Cart;
use r65::input::{self, Script};
use r65::profile::Labels;

/// The usage: this file's doc comment (`--help`, `-h`).
fn help() -> String {
    include_str!("c64back.rs")
        .lines()
        .take_while(|l| l.starts_with("//!"))
        .map(|l| l.strip_prefix("//! ").unwrap_or(l.trim_start_matches("//!")))
        .collect::<Vec<_>>()
        .join("\n")
}

fn die(msg: impl std::fmt::Display) -> ! {
    eprintln!("c64back: {msg}");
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

/// An input file, read up to the largest it takes (a full .p64 stays below 4 MB).
fn read_input(p: &std::path::Path) -> Vec<u8> {
    read_up_to(p, 4_000_000, "a PRG or disk image")
}

/// Is that a disk image, by its name?
fn is_disk(p: &std::path::Path) -> bool {
    p.extension().is_some_and(|e| ["d64", "g64", "p64"].iter().any(|k| e.eq_ignore_ascii_case(k)))
}

/// A cartridge: an EasyFlash with all its chips has a little more than 1 MB.
fn read_cart(p: &std::path::Path) -> Cart {
    Cart::from_crt(&read_up_to(p, 1_100_000, "a cartridge")).unwrap_or_else(|e| die(format!("{}: {e}", p.display())))
}

fn read_up_to(p: &std::path::Path, max: u64, what: &str) -> Vec<u8> {
    use std::io::Read;
    let f = std::fs::File::open(p).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
    let mut v = Vec::new();
    f.take(max + 1).read_to_end(&mut v).unwrap_or_else(|e| die(format!("{}: {e}", p.display())));
    if v.len() as u64 > max {
        die(format!("{}: more than {max} bytes, too big for {what}", p.display()));
    }
    v
}

/// A label file (`-`: none).
fn read_labels(p: &std::path::Path) -> Labels {
    if p.as_os_str() == "-" {
        return Labels::default();
    }
    let t = read_up_to(p, 16_000_000, "a label file");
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
    let read = std::fs::File::open(v).and_then(|f| {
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

/// How long the run is, as c64run counts it.
enum Budget {
    Cycles(u64),
    Frames(u64),
    Seconds(f64),
    AfterStart(u64),
}

/// Print the answers; false when nobody reads them any more.
fn print(lines: &[Line], json: bool) -> bool {
    let mut w = std::io::stdout().lock();
    lines.iter().all(|l| writeln!(w, "{}", if json { &l.json } else { &l.text }).is_ok()) && w.flush().is_ok()
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let mut prg: Option<PathBuf> = None;
    let mut budget: Option<Budget> = None;
    let (mut commands, mut inputs, mut pokes) = (Vec::new(), Vec::new(), Vec::new());
    let (mut disk, mut cart, mut labels): (Option<PathBuf>, Option<PathBuf>, Option<PathBuf>) = (None, None, None);
    let (mut file, mut expansion): (Option<String>, Option<String>) = (None, None);
    let (mut json, mut quick, mut old_cia, mut old_vic) = (false, false, false, false);
    let (mut video, mut reu, mut seed, mut model) = (None, 0, 1, r65::sid::Model::Mos8580);
    while let Some(arg) = args.next() {
        let a = arg.to_string_lossy().into_owned();
        let mut set = |b| {
            if budget.replace(b).is_some() {
                die(format!("{a}: one budget only"));
            }
        };
        match a.as_str() {
            "--help" | "-h" => {
                println!("{}", help());
                return;
            }
            "-c" => commands.push(text(args.next(), "-c")),
            "--json" => json = true,
            "--cycles" => set(Budget::Cycles(num(args.next(), &a))),
            "--frames" => set(Budget::Frames(num(args.next(), &a))),
            "--frames-after-start" => set(Budget::AfterStart(num(args.next(), &a))),
            "--seconds" => {
                let v = text(args.next(), &a);
                let s = v.parse::<f64>().ok().filter(|s| *s > 0.0 && *s < 1e6);
                set(Budget::Seconds(s.unwrap_or_else(|| die(format!("--seconds: not a duration: {v}")))))
            }
            "--labels" => labels = Some(path(args.next(), &a)),
            "--input" => inputs.push(text(args.next(), &a)),
            "--poke" => pokes.push(text(args.next(), &a)),
            "--file" => file = Some(text(args.next(), &a)),
            "--disk" => disk = Some(path(args.next(), &a)),
            "--cart" => cart = Some(path(args.next(), &a)),
            "--expansion" => expansion = Some(text(args.next(), &a)),
            "--quick-start" => quick = true,
            "--old-cia" => old_cia = true,
            "--old-vic" => old_vic = true,
            "--ntsc" | "--ntsc-old" => {
                let v = if a == "--ntsc" { Video::Ntsc } else { Video::OldNtsc };
                if video.replace(v).is_some_and(|w| w != v) {
                    die("--ntsc and --ntsc-old: one of them only");
                }
            }
            "--reu" => reu = num(args.next(), &a) as usize,
            "--seed" => seed = num(args.next(), &a),
            "--sid" => {
                model = match text(args.next(), &a).as_str() {
                    "6581" => r65::sid::Model::Mos6581,
                    "8580" => r65::sid::Model::Mos8580,
                    v => die(format!("--sid wants 6581 or 8580: {v}")),
                }
            }
            _ if prg.is_none() && !a.starts_with('-') => prg = Some(PathBuf::from(&arg)),
            _ => die(format!("unknown argument {a} (c64back --help lists them)")),
        }
    }
    let video = video.unwrap_or(Video::Pal);
    let too_many = |o: &str| -> ! { die(format!("{o}: too many")) };
    let frames = |n: u64, o: &str| n.checked_mul(video.cycles_per_frame()).unwrap_or_else(|| too_many(o));
    let labels = labels.map(|p| read_labels(&p)).unwrap_or_default();
    let pokes: Vec<input::Action> =
        pokes.iter().map(|v| input::parse_poke(v, &labels).unwrap_or_else(|e| die(format!("--poke: {e}")))).collect();
    let mut script = Script::default();
    let mut room = MAX_SCRIPT;
    for v in &inputs {
        script.append(read_script(v, &labels, &mut room).unwrap_or_else(|e| die(e)));
    }

    // the machine, set up as c64run does
    let mut m = C64::with_seed(Roms::find().unwrap_or_else(|e| die(e)), seed);
    m.cpu.real_chip = true;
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
    m.bus.sid.model = model;
    let boot_disk = prg.as_ref().is_some_and(|p| is_disk(p));
    if boot_disk && disk.is_some() {
        die("a disk image to start from and --disk: one disk only");
    }
    if file.is_some() && !boot_disk {
        die("--file names the file to boot from a disk image given as the program");
    }
    let first = if boot_disk { &prg } else { &disk };
    if first.is_some() || script.changes_disks() {
        let g = first.as_ref().map(|d| {
            r65::gcr::GcrDisk::from_image(&read_input(d)).unwrap_or_else(|e| die(format!("{}: {e}", d.display())))
        });
        let rom = r65::drive1541::find_rom().unwrap_or_else(|e| die(e));
        m.attach_drive(&rom, g).unwrap_or_else(|e| die(e));
        script.read_disks(&mut m, first.as_deref(), |p| Ok(read_input(p))).unwrap_or_else(|e| die(e));
    }
    let hz = video.clock_hz();
    let started = match &prg {
        Some(_) if boot_disk => {
            let name = file.as_deref().map(str::as_bytes);
            let deadline = match budget {
                None => 100_000_000,
                Some(Budget::Cycles(n)) => n,
                Some(Budget::Frames(n)) => frames(n, "--frames"),
                _ => 603 * hz,
            };
            if quick { m.autostart_disk_file(name, deadline) } else { m.autostart_disk_like_vice(name, deadline) }
        }
        Some(p) => {
            let data = read_input(p);
            if data.starts_with(b"PSID") || data.starts_with(b"RSID") {
                die("a .sid tune has nothing to look at: c64run plays it");
            }
            if quick { m.autostart(&data) } else { m.autostart_like_vice(&data) }
        }
        None if cart.is_some() => Ok((0, 0)),
        None if disk.is_some() => m.boot().map(|_| (0, 0)),
        None => die("usage: c64back GAME.prg [options] -c \"COMMANDS\"; c64back --help tells more"),
    };
    let loaded = started.unwrap_or_else(|e| {
        eprintln!("c64back: the program did not start: {e}");
        std::process::exit(1)
    });
    let booted = m.bus.clock;
    let until = match budget {
        None => 100_000_000,
        Some(Budget::Cycles(n)) => n,
        Some(Budget::Frames(n)) => frames(n, "--frames"),
        Some(Budget::Seconds(s)) => booted.saturating_add((s * hz as f64).round() as u64),
        Some(Budget::AfterStart(n)) => booted.checked_add(frames(n, "--frames-after-start")).unwrap_or_else(|| too_many("--frames-after-start")),
    };
    if booted >= until {
        die(format!("the budget ({until} cycles) ran out before the program started ({booted} cycles)"));
    }
    let mut rec = Recording::new(m, script, &pokes, loaded);
    rec.run_until(until);
    if let Some(pc) = rec.jammed() {
        eprintln!("c64back: the CPU jammed at ${pc:04x}; the recording ends there");
    }

    let mut s = Session::new(rec, labels);
    let mut failed = false;
    // false: it says quit
    let mut run = |c: &str| {
        // each command prints before the next one runs
        for c in c.split(';') {
            if matches!(c.trim(), "quit" | "q" | "exit") {
                return false;
            }
            match s.command(c) {
                Ok(lines) if !print(&lines, json) => std::process::exit(141),
                Ok(_) => {}
                Err(e) => {
                    eprintln!("c64back: {e}");
                    failed = true;
                    return true;
                }
            }
        }
        true
    };
    let mut unread = false;
    if commands.is_empty() {
        let asks = std::io::stdin().is_terminal() && !json;
        if asks {
            println!("Recorded. `help` lists the questions, `quit` ends.");
        }
        loop {
            if asks {
                print!("> ");
                let _ = std::io::stdout().flush();
            }
            let mut l = String::new();
            match std::io::stdin().lock().read_line(&mut l) {
                Ok(0) => break,
                Ok(_) if !run(&l) => break,
                Ok(_) => {}
                Err(e) => {
                    eprintln!("c64back: the commands: {e}");
                    unread = true;
                    break;
                }
            }
        }
    } else {
        commands.iter().all(|c| run(c));
    }
    std::process::exit((failed || unread) as i32);
}

#[test]
fn the_help_lists_the_commands() {
    let h = help();
    for l in r65::back::HELP.lines() {
        assert!(h.contains(l), "--help lacks: {l}");
    }
}
