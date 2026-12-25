//! The screen's text when it is split, the patterns looked for in it, bytes put in from
//! outside, and c64run's options built on them. Needs the C64 ROMs (`Roms::find`).

use r65::c64::{C64, CYCLES_PER_FRAME};
use r65::input::{Action, Script};
use r65::profile::Labels;
use r65::screen::{Pattern, Screen};
use std::path::PathBuf;
use std::process::Command;

mod common;

/// Two screens above each other, at $1000:
///
///             sei
///             ldx #0
///             lda #$20
///     clear   sta $0400,x
///             sta $0500,x
///             sta $0600,x
///             sta $06e8,x
///             sta $0c00,x
///             sta $0d00,x
///             sta $0e00,x
///             sta $0ee8,x
///             inx
///             bne clear
///             ldx #4
///     text    lda upper,x
///             sta $0400+2*40+3,x      ; on the first screen, drawn
///             lda lower,x
///             sta $0c00+20*40+3,x     ; on the second, drawn
///             lda never,x
///             sta $0400+20*40+3,x     ; on the first, below the split
///             dex
///             bpl text
///     loop    lda #$14
///             ldy modes
///             ldx #$f8
///     wait1   cpx $d012
///             bne wait1
///             sta $d018
///             sty $d011
///             lda #$34
///             ldy #$1b
///             ldx #$a1
///     wait2   cpx $d012
///             bne wait2
///             sta $d018
///             sty $d011
///             jmp loop
///     modes   !byte $1b
///     upper   !scr "upper"
///     lower   !scr "lower"
///     never   !scr "never"
const SPLIT: &[u8] = &[
    0x78, 0xa2, 0x00, 0xa9, 0x20, 0x9d, 0x00, 0x04, 0x9d, 0x00, 0x05, 0x9d, 0x00, 0x06, 0x9d, 0xe8,
    0x06, 0x9d, 0x00, 0x0c, 0x9d, 0x00, 0x0d, 0x9d, 0x00, 0x0e, 0x9d, 0xe8, 0x0e, 0xe8, 0xd0, 0xe5,
    0xa2, 0x04, 0xbd, 0x5e, 0x10, 0x9d, 0x53, 0x04, 0xbd, 0x63, 0x10, 0x9d, 0x23, 0x0f, 0xbd, 0x68,
    0x10, 0x9d, 0x23, 0x07, 0xca, 0x10, 0xeb, 0xa9, 0x14, 0xac, 0x5d, 0x10, 0xa2, 0xf8, 0xec, 0x12,
    0xd0, 0xd0, 0xfb, 0x8d, 0x18, 0xd0, 0x8c, 0x11, 0xd0, 0xa9, 0x34, 0xa0, 0x1b, 0xa2, 0xa1, 0xec,
    0x12, 0xd0, 0xd0, 0xfb, 0x8d, 0x18, 0xd0, 0x8c, 0x11, 0xd0, 0x4c, 0x37, 0x10, 0x1b, 0x15, 0x10,
    0x10, 0x05, 0x12, 0x0c, 0x0f, 0x17, 0x05, 0x12, 0x0e, 0x05, 0x16, 0x05, 0x12,
];
/// The table entry `modes`: $D011 of the upper part.
const MODES: usize = 93;

/// A main loop of one turn a frame, a PRG with SYS 2061:
///
///             !byte $0b, $08, $0a, $00, $9e, $32, $30, $36, $31, $00, $00, $00   ; 10 SYS2061
///             sei
///             lda $c000               ; a poke at the start is there already
///             sta $c001
///             lda #0
///             sta turns
///     main    lda #$f8
///     wait    cmp $d012
///             bne wait
///     again   cmp $d012
///             beq again
///     turn    inc turns
///             lda turns
///             cmp #40
///             bne not40
///             lda #$51                ; a ball in the first row
///             sta $0400
///     not40   cmp #60
///             bne not60
///             lda #$53                ; a heart in the last row
///             sta $07c0
///     not60   cmp #100                ; this turn takes a frame more
///             bne main
///             jsr frame
///             jsr frame
///             jmp main
///     frame   lda #$80
///     f1      cmp $d012
///             bne f1
///     f2      cmp $d012
///             beq f2
///             rts
///     turns = $c002
const LOOP: &[u8] = &[
    0x01, 0x08, 0x0b, 0x08, 0x0a, 0x00, 0x9e, 0x32, 0x30, 0x36, 0x31, 0x00, 0x00, 0x00, 0x78, 0xad,
    0x00, 0xc0, 0x8d, 0x01, 0xc0, 0xa9, 0x00, 0x8d, 0x02, 0xc0, 0xa9, 0xf8, 0xcd, 0x12, 0xd0, 0xd0,
    0xfb, 0xcd, 0x12, 0xd0, 0xf0, 0xfb, 0xee, 0x02, 0xc0, 0xad, 0x02, 0xc0, 0xc9, 0x28, 0xd0, 0x05,
    0xa9, 0x51, 0x8d, 0x00, 0x04, 0xc9, 0x3c, 0xd0, 0x05, 0xa9, 0x53, 0x8d, 0xc0, 0x07, 0xc9, 0x64,
    0xd0, 0xd8, 0x20, 0x4a, 0x08, 0x20, 0x4a, 0x08, 0x4c, 0x19, 0x08, 0xa9, 0x80, 0xcd, 0x12, 0xd0,
    0xd0, 0xfb, 0xcd, 0x12, 0xd0, 0xf0, 0xfb, 0x60,
];
/// `turn`, right after the wait for the frame.
const LABELS: &str = "main = $0819\nturn = $0825\nturns = $c002\n";

fn has(s: &Screen, p: &str) -> bool {
    s.has(&p.parse::<Pattern>().unwrap())
}

/// The machine with SPLIT running for a while, `$D011` of the upper part as given; the beam
/// is at `line`.
fn split(d011: u8, line: u16) -> Option<C64> {
    let mut m = C64::new(common::roms()?);
    m.boot().unwrap();
    m.bus.ram[0x1000..0x1000 + SPLIT.len()].copy_from_slice(SPLIT);
    m.bus.ram[0x1000 + MODES] = d011;
    m.cpu.pc = 0x1000;
    m.run_for(5 * CYCLES_PER_FRAME);
    while m.bus.line != line {
        m.step();
    }
    Some(m)
}

#[test]
fn a_split_screen_is_read_as_it_was_drawn() {
    // wherever the beam is: the registers name the one or the other screen
    for line in [0, 0x60, 0xa0, 0xc0, 0x130] {
        let Some(m) = split(0x1b, line) else { return };
        let s = m.screen();
        assert!(s.split(), "line {line}");
        assert!(has(&s, "upper") && has(&s, "lower") && has(&s, "upper & lower"), "line {line}\n{s}");
        // one of the two is not where the registers point
        assert!(!(m.screen_has("upper") && m.screen_has("lower")), "line {line}");
        assert_eq!(s.whence(), "split screen, as last drawn: rows 0-13 from $0400, rows 14-24 from $0c00");
        let rows: Vec<String> = s.to_string().lines().map(str::to_string).collect();
        assert_eq!(rows.len(), 25);
        assert_eq!((rows[2].trim(), rows[20].trim()), ("UPPER", "LOWER"));
        assert!(!s.plain());
    }
    // what stands on the first screen below the split is not in the picture; it counts only
    // while the registers point there
    let m = split(0x1b, 0xc0).unwrap();
    assert!(!has(&m.screen(), "never"));
}

#[test]
fn a_bitmap_has_no_text_and_says_so() {
    let Some(m) = split(0x3b, 0xc0) else { return };
    let s = m.screen();
    assert_eq!(
        s.whence(),
        "split screen, as last drawn: rows 0-13 a bitmap (no text; its colours at $0400), rows 14-24 from $0c00"
    );
    assert!(has(&s, "lower") && !has(&s, "upper"), "{s}");
    assert_eq!(s.to_string().lines().filter(|l| l.is_empty()).count(), 14);
    // a bitmap all over
    let mut m = C64::new(common::roms().unwrap());
    m.boot().unwrap();
    assert!(m.screen().plain());
    m.bus.poke(0xd011, 0x3b);
    m.run_for(2 * CYCLES_PER_FRAME);
    let s = m.screen();
    assert!(!s.split() && !s.plain());
    assert_eq!(s.whence(), "the VIC shows a bitmap: this is its colour memory at $0400, not text");
}

#[test]
fn umlauts_and_screen_codes_are_found() {
    let Some(roms) = common::roms() else { return };
    let mut m = C64::new(roms);
    m.boot().unwrap();
    // "GRÜN" with the umlaut at `]` ($1d), a set of the program's own at $3000
    for (i, c) in [7, 18, 0x1d, 14].into_iter().enumerate() {
        m.bus.ram[0x0400 + i] = c;
        m.bus.ram[0x0450 + i] = c | 0x80;
    }
    assert!(has(&m.screen(), "gr]n") && !has(&m.screen(), "grün"), "the ROM's ] is no umlaut");
    m.bus.poke(1, 0x33); // the character ROM at $D000
    for i in 0..0x800 {
        m.bus.ram[0x3000 + i as usize] = m.bus.read_copy(0xd000 + i);
    }
    m.bus.poke(1, 0x37);
    m.bus.poke(0xd018, 0x1c);
    assert!(!has(&m.screen(), "grün"), "a copy of the ROM's set");
    m.bus.ram[0x3000 + 0x1d * 8] ^= 0x24;
    let s = m.screen();
    assert!(has(&s, "grün") && has(&s, "GRÜN") && has(&s, "gr]n"));
    assert!(!has(&s, "gräün") && !has(&s, "üGR") && !has(&s, "gün"));
    // a screen code, reversed or not
    assert!(has(&s, "gr{$1d}n") && has(&s, "{$87}r{$9d}n") && !has(&s, "{$87}r{$1d}n") && !has(&s, "{$08}r"));
}

#[test]
fn patterns_say_what_is_wrong() {
    let p = |t: &str| t.parse::<Pattern>();
    assert_eq!(p("A & B").unwrap().as_str(), "A & B");
    for bad in ["", "a&", "&", "a & & b", "{$zz}", "{$1", "é", &"x".repeat(41)] {
        assert!(p(bad).is_err(), "{bad:?}");
    }
    assert!(p(&"x".repeat(40)).is_ok());
    // spaces inside a text and of a single one count, those around & do not
    assert_ne!(p("a").unwrap(), p(" a").unwrap());
    let Some(roms) = common::roms() else { return };
    let mut m = C64::new(roms);
    m.boot().unwrap();
    let s = m.screen();
    assert!(has(&s, "READY. & BASIC V2") && has(&s, "READY.&BASIC") && !has(&s, "READY. & NOPE"));
    m.bus.ram[0x400] = b'&';
    assert!(has(&m.screen(), "\\&") && !has(&s, "\\&"));
}

#[test]
fn a_script_pokes_ram_and_chips() {
    let Some(mut m) = split(0x1b, 0) else { return };
    let labels = Labels::parse("lives = $c100").unwrap();
    let mut s = Script::parse_with("0 poke lives=3,$ff; +0 poke $d020=2", true, &labels).unwrap();
    m.bus.input_log = Some(vec![]);
    s.poll(&mut m);
    assert_eq!(m.bus.ram[0xc100..0xc102], [3, 0xff]);
    assert_eq!(m.bus.read_copy(0xd020) & 15, 2);
    assert_eq!(
        m.bus.input_log,
        Some(vec![Action::Poke { addr: 0xc100, bytes: vec![3, 255] }, Action::Poke { addr: 0xd020, bytes: vec![2] }])
    );
    for bad in ["0 poke 1", "0 poke $400=256", "0 poke nowhere=1", "0 poke $400=", "0 poke $400=1,,2"] {
        assert!(Script::parse_with(bad, true, &labels).is_err(), "{bad}");
    }
}

// ------------------------------------------------------------------ c64run

/// A folder of the test's own, with LOOP and its labels in it.
fn folder(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("loop.prg"), LOOP).unwrap();
    std::fs::write(d.join("labels"), LABELS).unwrap();
    d
}

/// c64run's exit status and what it printed.
fn c64run(d: &PathBuf, args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_c64run")).current_dir(d).arg("loop.prg").args(args).output().unwrap();
    (out.status.code().unwrap(), String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr))
}

fn lines<'a>(out: &'a str, with: &str) -> Vec<&'a str> {
    out.lines().filter(|l| l.contains(with)).collect()
}

#[test]
fn c64run_pokes_before_the_program_runs() {
    if common::roms().is_none() {
        return;
    }
    let d = folder("poke");
    let (code, out) = c64run(&d, &["--frames-after-start", "20", "--poke", "$c000=$5a", "--expect", "$c001=$5a"]);
    assert_eq!(code, 0, "{out}");
    // the program copies it once: without the poke it finds something else
    let (code, _) = c64run(&d, &["--frames-after-start", "20", "--expect", "$c001=$5a"]);
    assert_eq!(code, 1);
    let (code, out) = c64run(&d, &["--poke", "$c000"]);
    assert_eq!(code, 2, "{out}");
}

#[test]
fn c64run_takes_addresses_by_every_name() {
    if common::roms().is_none() {
        return;
    }
    let d = folder("names");
    let run = |a: &str| {
        c64run(&d, &["--frames-after-start", "20", "--labels", "labels", "--peek", a, "--trace", a, "--disasm", &format!("{a}:1"), "--expect", &format!("{a}=$ee")])
    };
    let want = run("$0825");
    assert_eq!(want.0, 0, "{}", want.1);
    assert_eq!(lines(&want.1, "peek $0825: ee").len(), 1);
    assert!(lines(&want.1, "trace $0825").len() > 10);
    let clean = |s: &str| s.lines().filter(|l| !l.starts_with("ran ")).collect::<Vec<_>>().join("\n");
    for a in ["turn", "0825", "0x0825", "2085"] {
        let got = run(a);
        assert_eq!((got.0, clean(&got.1)), (0, clean(&want.1)), "{a}");
    }
    let (code, out) = run("nowhere");
    assert!(code == 2 && out.contains("nowhere is no address and no label"), "{out}");
}

#[test]
fn c64run_counts_dropped_frames() {
    if common::roms().is_none() {
        return;
    }
    let d = folder("dropped");
    let run = |n: &str, at: &str| c64run(&d, &["--frames-after-start", n, "--labels", "labels", "--dropped", at]).1;
    let out = run("90", "turn");
    assert!(out.contains("dropped: 0 frames of ") && out.contains(" at turn ($0825) (every frame; "), "{out}");
    let out = run("150", "turn");
    let line = lines(&out, "dropped: 1 frame of ");
    assert!(line.len() == 1 && line[0].contains(": after frame "), "{out}");
    // the turns are a frame apart, not two
    assert!(run("90", "turn:2").contains("arrivals came sooner than every 2 frames"));
    assert!(run("90", "$c000").contains("was reached never"));
}

#[test]
fn c64run_shows_the_run_over_time() {
    if common::roms().is_none() {
        return;
    }
    let d = folder("over_time");
    let args = [
        "--frames-after-start", "100", "--labels", "labels", "--text-every", "20:0-60", "--peek-every", "10:30-50", "turns",
        "--shots-every", "4:11-20", "shots", "--peek-every", "50", "ram:$0400:2",
    ];
    let (code, out) = c64run(&d, &args);
    assert_eq!(code, 0, "{out}");
    let turns: Vec<(&str, u8)> = lines(&out, "peek $c002")
        .iter()
        .map(|l| (l.split(' ').nth(1).unwrap(), u8::from_str_radix(l.rsplit(' ').next().unwrap(), 16).unwrap()))
        .collect();
    assert_eq!(turns.iter().map(|t| t.0).collect::<Vec<_>>(), ["30", "40", "50"], "{out}");
    assert!(turns[1].1 == turns[0].1 + 10 && turns[2].1 == turns[1].1 + 10, "{turns:?}");
    assert_eq!(lines(&out, "peek $0400: ").len(), 2, "{out}"); // frames 50 and 100
    assert_eq!(lines(&out, " text").iter().map(|l| l.split(' ').nth(1).unwrap()).collect::<Vec<_>>(), ["0", "20", "40", "60"], "{out}");
    let mut shots: Vec<_> = std::fs::read_dir(d.join("shots")).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
    shots.sort();
    assert_eq!(shots, ["f000011.png", "f000015.png", "f000019.png"]);
    for bad in ["0", "x", "5:9-3", "5:9"] {
        assert_eq!(c64run(&d, &["--text-every", bad]).0, 2, "{bad}");
    }
}

#[test]
fn c64run_waits_for_two_texts_at_once() {
    if common::roms().is_none() {
        return;
    }
    let d = folder("both");
    // the ball appears 20 frames before the heart
    let frame = |t: &str| {
        let (code, out) = c64run(&d, &["--frames-after-start", "90", "--until-text", t]);
        assert_eq!(code, 0, "{out}");
        let l = lines(&out, "ok   until")[0].to_string();
        l.split("frame ").nth(1).unwrap().split(' ').next().unwrap().parse::<u64>().unwrap()
    };
    let (ball, heart, both) = (frame("{$51}"), frame("{$53}"), frame("{$51} & {$53}"));
    assert_eq!((heart - ball, both), (20, heart));
}

#[test]
fn c64run_logs_what_it_put_in() {
    if common::roms().is_none() {
        return;
    }
    let d = folder("log");
    let script = "10 joy2 up+fire; 20 keys a; @turn:30 joy1 left; +1 type A\\r; @read:$d012:5 poke $0500=1,2";
    let args = ["--frames-after-start", "60", "--labels", "labels", "--poke", "$c000=7", "--input", script, "--input-log", "log"];
    let (code, out) = c64run(&d, &args);
    assert_eq!(code, 0, "{out}");
    let log = std::fs::read_to_string(d.join("log")).unwrap();
    let rows: Vec<Vec<&str>> = log.lines().filter(|l| !l.starts_with('#')).map(|l| l.splitn(6, ' ').collect()).collect();
    let what: Vec<&str> = rows.iter().map(|r| r[5]).collect();
    // key A: port A line 1, port B line 2
    assert_eq!(what, ["poke c000 07", "joy2 11", "keys ff fb ff ff ff ff ff ff", "joy1 04", "poke 0500 01 02", "type 41 0d"], "{log}");
    assert_eq!(rows[3][2], "0825", "an arrival acts before the instruction there");
    assert!(rows.windows(2).all(|w| w[0][0].parse::<u64>().unwrap() <= w[1][0].parse::<u64>().unwrap()));
    // each is stamped with the place of the instruction it came before
    for r in &rows[1..] {
        let (_, t) = c64run(&d, &["--frames-after-start", "60", "--labels", "labels", "--poke", "$c000=7", "--input", script, "--trace", &format!("${}", r[2])]);
        let at = format!("trace ${} clock {} line {} cycle {} ", r[2], r[1], r[3], r[4]);
        assert!(t.contains(&at), "{at}\n{log}");
    }
}

#[test]
fn frame_diff_names_the_first_different_frame() {
    if common::roms().is_none() {
        return;
    }
    let d = folder("frame_diff");
    // a character on the screen: `a` and `b` get the same one, `c` another
    for (dir, input) in [("a", "30 poke $0500=1"), ("b", "30 poke $0500=1"), ("c", "30 poke $0500=2")] {
        let (code, out) = c64run(&d, &["--frames-after-start", "41", "--shots-every", "5:10-40", dir, "--input", input]);
        assert_eq!(code, 0, "{out}");
    }
    let tool = concat!(env!("CARGO_MANIFEST_DIR"), "/tools/frame-diff.py");
    let diff = |x: &str, y: &str| match Command::new("python3").args(["-I", tool, x, y]).current_dir(&d).output() {
        Ok(o) => Some((o.status.code().unwrap(), String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            common::skipped("python3 not found");
            None
        }
        Err(e) => panic!("python3: {e}"),
    };
    let Some((code, out)) = diff("a", "b") else { return };
    assert_eq!(code, 0, "{out}");
    let (code, out) = diff("a", "c").unwrap();
    assert!(code == 1 && (out.contains("frame 30") || out.contains("frame 35")), "{out}");
    std::fs::remove_file(d.join("b/f000025.png")).unwrap();
    let (code, out) = diff("a", "b").unwrap();
    assert!(code == 1 && out.contains("25"), "{out}");
    assert_eq!(diff("a", "nowhere").unwrap().0, 2);
}

// ------------------------------------------------------------------ against VICE itself

/// `10 poke1024,peek(56320):poke1025,peek(56321):geta$:printa$;:goto10`: joysticks, held
/// keys and typed ones, all on the screen.
fn show_input() -> Vec<u8> {
    let (poke, peek) = (b"\x97", b"\xc2");
    let line = [poke, &b"1024,"[..], peek, b"(56320):", poke, b"1025,", peek, b"(56321):\xa1A$:\x99A$;:\x8910\0"].concat();
    let next = 0x0801 + 4 + line.len() as u16;
    [&[1, 8, next as u8, (next >> 8) as u8, 10, 0][..], &line, &[0, 0]].concat()
}

fn tool(d: &PathBuf, program: &str, args: &[&str]) -> (i32, String) {
    let out = Command::new(program).args(args).current_dir(d).output().unwrap();
    (out.status.code().unwrap(), String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr))
}

#[test]
#[ignore = "needs VICE 3.10 and ImageMagick: cargo test --release --test screen -- --ignored"]
fn vice_gets_the_same_input_and_its_own_disk() {
    let d = folder("vice_compare");
    let disk = r65::gcr::format_d64(b"TEST", *b"01");
    std::fs::write(d.join("show.prg"), show_input()).unwrap();
    std::fs::write(d.join("disk.d64"), &disk).unwrap();
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tools/vice-compare.sh");
    let run = |input: &str, cycles: &str| tool(&d, script, &["--disk", "disk.d64", "--input", input, "show.prg", cycles, "out"]);
    for input in ["60 type AB; 90 joy2 up+fire", "60 joy1 left; 80 keys a; 90 joy2 down", "70 poke $0500=1,2,3; 70 poke $d021=5"] {
        let (code, out) = run(input, "5500000");
        assert_eq!(code, 0, "{input}: {out}");
    }
    assert_eq!(std::fs::read(d.join("disk.d64")).unwrap(), disk);
}

#[test]
#[ignore = "needs VICE 3.10: cargo test --release --test screen -- --ignored"]
fn vice_diff_sees_the_picture() {
    let d = folder("vice_diff");
    std::fs::write(d.join("show.prg"), show_input()).unwrap();
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tools/vice-diff.py");
    let run = |more: &[&str]| tool(&d, "python3", &[&["-I", script, "show.prg", "--at", "1500000"], more].concat());
    let (code, out) = run(&[]);
    assert!(code == 0 && out.contains("identical"), "{out}");
    let (code, out) = run(&["--c64run-args=--poke $d021=2"]);
    assert!(code == 1 && out.contains("picture: ") && out.contains("pixels differ"), "{out}");
}

#[test]
fn c64run_shows_a_load_that_failed() {
    if common::roms().is_none() || r65::drive1541::find_rom().is_err() {
        return;
    }
    let d = folder("failed_load");
    std::fs::write(d.join("empty.d64"), r65::gcr::format_d64(b"EMPTY", *b"AB")).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_c64run"))
        .current_dir(&d)
        .args(["empty.d64", "--cycles", "12000000", "--text", "--shot", "a.png", "--ram", "a.ram"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{text}");
    assert!(text.contains("FAIL the program did not start"), "{text}");
    assert!(text.to_uppercase().contains("?FILE NOT FOUND"), "{text}");
    assert!(d.join("a.png").exists());
    assert_eq!(std::fs::metadata(d.join("a.ram")).unwrap().len(), 0x10000);
}
