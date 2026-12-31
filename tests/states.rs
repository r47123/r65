//! `c64run --save-state` and `--load-state`: a run in one go and the same run cut in two are
//! the same, in the saved bytes, the picture, the sound and the disks. The programs, disks
//! and cartridge are made here. Needs the C64 ROMs, the disk test the 1541's too.

use std::path::{Path, PathBuf};
use std::process::Command;

mod common;

fn folder(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// c64run's exit status and what it printed.
fn c64run(d: &Path, args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_c64run")).current_dir(d).args(args).output().unwrap();
    (out.status.code().unwrap(), String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr))
}

fn ok(d: &Path, args: &[&str]) -> String {
    let (code, out) = c64run(d, args);
    assert_eq!(code, 0, "{args:?}: {out}");
    out
}

/// 10 SYS2061, and the code at $080D.
fn program(code: &[u8]) -> Vec<u8> {
    let mut p = vec![1, 8, 0x0b, 8, 0x0a, 0, 0x9e, 0x32, 0x30, 0x36, 0x31, 0, 0, 0];
    p.extend(code);
    p
}

/// A sawtooth through the filter, both changing all the time, its oscillator and envelope,
/// the joystick and the keys on the screen, the border flickering.
fn noisy() -> Vec<u8> {
    program(&[
        0xa9, 0x1f, 0x8d, 0x18, 0xd4, 0xa9, 0xf1, 0x8d, 0x17, 0xd4, // volume, low pass, voice 1 filtered
        0xa9, 0x88, 0x8d, 0x05, 0xd4, 0x8d, 0x06, 0xd4, 0xa9, 0x21, 0x8d, 0x04, 0xd4, // gate, sawtooth
        0xa9, 0x00, 0x8d, 0x00, 0xdc, // $0824: all keys
        0xee, 0x20, 0xd0, 0xe6, 0xfb, 0xa5, 0xfb, 0x8d, 0x16, 0xd4, 0x4a, 0x4a, 0x8d, 0x01, 0xd4, // $0829
        0xad, 0x1b, 0xd4, 0x9d, 0x00, 0x04, 0xad, 0x01, 0xdc, 0x9d, 0x00, 0x05, 0xad, 0x1c, 0xd4, 0x9d, 0x00, 0x06, 0xe8,
        0x4c, 0x29, 0x08,
    ])
}

/// A WAV file's samples.
fn samples(p: PathBuf) -> Vec<u8> {
    let w = std::fs::read(p).unwrap();
    assert_eq!(&w[..4], b"RIFF");
    w[44..].to_vec()
}

fn same(d: &Path, a: &str, b: &str, what: &str) {
    let read = |n: &str| std::fs::read(d.join(n)).unwrap_or_else(|e| panic!("{n}: {e}"));
    assert!(read(a) == read(b), "{what}: {a} and {b} differ");
}

const END: &str = "3600000";

/// The noisy program with these options for the machine, in one go and cut at each of `cuts`.
/// The keys are held over the cut.
fn cut(name: &str, machine: &[&str], cuts: &[&str]) {
    if common::roms().is_none() {
        return;
    }
    let d = folder(name);
    std::fs::write(d.join("p.prg"), noisy()).unwrap();
    let first = [&["p.prg", "--quick-start", "--input", "2 keys a"], machine].concat();
    let out = ok(&d, &[&first[..], &["--cycles", END, "--save-state", "one", "--shot", "one.png", "--wav", "one.wav", "--ram", "one.ram"]].concat());
    assert!(out.contains("state: one ("), "{out}");
    let straight = samples(d.join("one.wav"));
    for at in cuts {
        let what = format!("{name}, cut at {at}");
        ok(&d, &[&first[..], &["--cycles", at, "--save-state", "half", "--wav", "a.wav"]].concat());
        let more = ["--cycles", END, "--save-state", "two", "--shot", "two.png", "--wav", "b.wav", "--ram", "two.ram"];
        let out = ok(&d, &[&["--load-state", "half"], &more[..]].concat());
        assert!(out.contains("half: went on at cycle"), "{out}");
        same(&d, "one", "two", &what);
        same(&d, "one.png", "two.png", &what);
        same(&d, "one.ram", "two.ram", &what);
        let two = [samples(d.join("a.wav")), samples(d.join("b.wav"))].concat();
        assert!(straight.len() > 40_000 && two == straight, "{what}: the sound");
    }
}

#[test]
fn a_run_cut_in_two_is_the_same_run() {
    cut("states_c64c", &[], &["2700001", "3599000"]);
}

#[test]
fn an_old_c64_cut_in_two() {
    cut("states_old", &["--sid", "6581", "--old-vic", "--old-cia"], &["3121987"]);
}

#[test]
fn an_american_one_cut_in_two() {
    cut("states_ntsc", &["--ntsc", "--seed", "7"], &["3121987"]);
}

#[test]
fn a_py65_one_cut_in_two() {
    cut("states_py65", &["--py65", "--reu", "128"], &["3121987"]);
}

/// A state without a recording: the machine is the same, only the sound starts at rest.
#[test]
fn a_recording_can_begin_at_the_load() {
    if common::roms().is_none() {
        return;
    }
    let d = folder("states_mute");
    std::fs::write(d.join("p.prg"), noisy()).unwrap();
    ok(&d, &["p.prg", "--cycles", "3300000", "--save-state", "mute"]);
    ok(&d, &["--load-state", "mute", "--cycles", END, "--wav", "c.wav"]);
    ok(&d, &["--load-state", "mute", "--cycles", END, "--save-state", "e"]);
    ok(&d, &["p.prg", "--cycles", END, "--save-state", "f"]);
    same(&d, "e", "f", "without sound");
    assert!(samples(d.join("c.wav")).iter().any(|&b| b != 0));
}

/// Input, frames and budgets count from the load.
#[test]
fn the_load_is_the_start() {
    if common::roms().is_none() {
        return;
    }
    let d = folder("states_start");
    std::fs::write(d.join("p.prg"), noisy()).unwrap();
    std::fs::write(d.join("labels"), "loop = $0829\n").unwrap();
    ok(&d, &["p.prg", "--frames-after-start", "20", "--save-state", "deep/s"]);
    let base = ["--load-state", "deep/s", "--labels", "labels"];
    let run = |more: &[&str]| ok(&d, &[&base[..], more].concat());
    let out = run(&["--frames-after-start", "12", "--input", "5 poke $c000=7;@loop:3 poke $c001=8;+2 poke $c002=9", "--shots-every", "10", "pics", "--expect", "$c000=7", "--expect", "$c001=8", "--expect", "$c002=9"]);
    assert!(out.contains("input @loop:3: frame 0 "), "{out}");
    assert!(d.join("pics/f000010.png").exists());
    let (code, out) = c64run(&d, &[&base[..], &["--frames-after-start", "4", "--input", "5 poke $c000=7", "--expect", "$c000=7"]].concat());
    assert_eq!(code, 1, "{out}");
    run(&["--seconds", "0.1", "--poke", "$c005=3", "--expect", "$c005=3"]);
    // the state itself is only read, and can be written over
    run(&["--frames-after-start", "2", "--save-state", "deep/s"]);
    // an old result in $D7FF is not this run's
    std::fs::write(d.join("done.prg"), program(&[0xa9, 0, 0x8d, 0xff, 0xd7, 0x4c, 0x12, 0x08])).unwrap();
    ok(&d, &["done.prg", "--frames-after-start", "3", "--debugcart", "--save-state", "done"]);
    let (code, out) = c64run(&d, &["--load-state", "done", "--frames-after-start", "3", "--debugcart"]);
    assert!(code == 1 && out.contains("wrote nothing to $D7FF"), "{out}");
}

#[test]
fn what_does_not_fit_is_said() {
    if common::roms().is_none() {
        return;
    }
    let d = folder("states_refused");
    std::fs::write(d.join("p.prg"), noisy()).unwrap();
    ok(&d, &["p.prg", "--frames-after-start", "2", "--save-state", "s"]);
    let good = std::fs::read(d.join("s")).unwrap();
    let mut old = good.clone();
    old[8] = 4;
    std::fs::write(d.join("old"), old).unwrap();
    std::fs::write(d.join("cut"), &good[..good.len() / 2]).unwrap();
    std::fs::write(d.join("empty"), b"").unwrap();
    let says = |args: &[&str], what: &str| {
        let (code, out) = c64run(&d, args);
        assert!(code == 2 && out.contains(what) && !out.contains("panicked"), "{args:?}: {code} {out}");
    };
    says(&["--load-state", "old"], "old: a state of another r65 (format 4, this one reads 6)");
    says(&["--load-state", "cut"], "cut: the state is damaged");
    says(&["--load-state", "empty"], "empty: not a state");
    says(&["--load-state", "p.prg"], "p.prg: not a state");
    says(&["--load-state", "none"], "none: ");
    says(&["--load-state", "s", "p.prg"], "takes the place of the program");
    for o in [&["--ntsc"][..], &["--sid", "6581"], &["--cart", "x.crt"], &["--disk", "x.d64"], &["--seed", "3"], &["--reu", "128"]] {
        says(&[&["--load-state", "s"], o].concat(), &format!("{} and --load-state", o[0]));
    }
    says(&["--load-state", "s", "--cycles", "1000"], "nothing is left of a budget of 1000 cycles");
    says(&["--load-state", "s", "--frames", "3"], "nothing is left");
    says(&["--load-state", "s", "--input", "3 disk p.prg"], "has no drive");
    says(&["--load-state", "s", "--disks-out", "x"], "need a drive");
    says(&["p.prg", "--disk-out", "x.d64"], "need a drive");
}

/// A SAVE to disk A, disk B in, a LOAD from it: cut while the drive writes, while the disk
/// is changed, and while it reads.
#[test]
fn a_run_with_disks_can_be_cut() {
    if common::roms().is_none() || common::drive_rom().is_none() {
        return;
    }
    let d = folder("states_disks");
    let (a, b) = (common::data_disk(b"DISK A", 0x41), common::data_disk(b"DISK B", 0x42));
    std::fs::write(d.join("a.d64"), &a).unwrap();
    std::fs::write(d.join("b.d64"), &b).unwrap();
    std::fs::write(d.join("p.prg"), common::swapper(true, 110)).unwrap();
    let end = ["--cycles", "26000000"];
    let first = ["p.prg", "--disk", "a.d64"];
    let script = ["--input", "@$0900 disk b.d64"];
    let one = ok(&d, &[&first[..], &script, &end, &["--save-state", "one", "--shot", "one.png", "--disks-out", "one_disks"]].concat());
    assert_eq!(std::fs::read(d.join("one_disks/b.d64")).unwrap(), b);
    assert_ne!(std::fs::read(d.join("one_disks/a.d64")).unwrap(), a, "the SAVE is on disk A");
    let at = one.lines().find(|l| l.contains("input @$0900")).unwrap();
    let change: u64 = at.split("(cycle ").nth(1).unwrap().trim_end_matches(')').parse().unwrap();
    // before the change (the script goes on in the second part), in it, after it
    for (cut, again) in [
        (change - 7_000_000, true),
        (change - 5_000_000, true),
        (change - 1_234_567, true),
        (change + 300_000, false),
        (change + 900_000, false),
        (change + 1_500_000, false),
        (change + 4_000_000, false),
    ] {
        let at = cut.to_string();
        ok(&d, &[&first[..], &script, &["--cycles", &at, "--save-state", "half"]].concat());
        let rest: &[&str] = if again { &script } else { &[] };
        // a new folder each time: a file of a disk's name could be the disk itself
        let _ = std::fs::remove_dir_all(d.join("two_disks"));
        let more = ["--save-state", "two", "--shot", "two.png", "--disks-out", "two_disks"];
        ok(&d, &[&["--load-state", "half"], rest, &end, &more].concat());
        let what = format!("cut {} from the change", cut as i64 - change as i64);
        same(&d, "one", "two", &what);
        same(&d, "one.png", "two.png", &what);
        same(&d, "one_disks/a.d64", "two_disks/a.d64", &what);
        same(&d, "one_disks/b.d64", "two_disks/b.d64", &what);
    }
    // a disk the state knows is the one that was written on, though its file is gone
    std::fs::rename(d.join("a.d64"), d.join("was_a.d64")).unwrap();
    ok(&d, &["--load-state", "one", "--input", "1 disk a.d64", "--frames-after-start", "100", "--disk-out", "back.d64"]);
    same(&d, "back.d64", "one_disks/a.d64", "disk A back in the drive");
    std::fs::rename(d.join("was_a.d64"), d.join("a.d64")).unwrap();
    // the files are never written to, and not by mistake either
    let says = |args: &[&str], what: &str| {
        let (code, out) = c64run(&d, args);
        assert!(code == 2 && out.contains(what) && !out.contains("panicked"), "{args:?}: {code} {out}");
    };
    says(&["--load-state", "one", "--disks-out", "two_disks"], "it could be the disk itself");
    says(&["--load-state", "one", "--disks-out", "."], "is one of the run's disks itself");
    says(&["--load-state", "one", "--disk-out", "a.d64"], "one of the run's disks itself");
    #[cfg(unix)]
    {
        // links to them count as they do
        for (dir, name, file) in [("soft", "a.d64", "a.d64"), ("other_disk", "b.d64", "a.d64")] {
            std::fs::create_dir_all(d.join(dir)).unwrap();
            std::os::unix::fs::symlink(d.join(file), d.join(dir).join(name)).unwrap();
            says(&["--load-state", "one", "--disks-out", dir], "is one of the run's disks itself");
        }
        std::fs::create_dir_all(d.join("hard")).unwrap();
        std::fs::hard_link(d.join("b.d64"), d.join("hard/a.d64")).unwrap();
        says(&["--load-state", "one", "--disks-out", "hard"], "is one of the run's disks itself");
        says(&["--load-state", "one", "--disk-out", "hard/a.d64"], "one of the run's disks itself");
        // a folder that is only made during the run
        let odd = ["p.prg", "--disk", "a.d64", "--input", "0 disk b.d64", "--frames-after-start", "2"];
        says(&[&odd[..], &["--disk-out", "later/../a.d64", "--disks-out", "later"]].concat(), "would be written over a.d64, which the run reads");
        std::fs::create_dir_all(d.join("twins")).unwrap();
        std::fs::write(d.join("twins/a.d64"), b"").unwrap();
        std::fs::hard_link(d.join("twins/a.d64"), d.join("twins/b.d64")).unwrap();
        says(&[&odd[..], &["--disks-out", "twins"]].concat(), "two disks would both be written");
    }
    says(&["--load-state", "one", "--input", "1 disk none.d64"], "none.d64: ");
    says(&["--load-state", "one", "--input", "1 disk p.prg"], "p.prg: ");
    std::fs::create_dir_all(d.join("other")).unwrap();
    std::fs::write(d.join("other/A.d64"), &b).unwrap();
    says(&["--load-state", "one", "--input", "1 disk other/A.d64", "--disks-out", "x"], "two disks would both become");
    assert!(std::fs::read(d.join("a.d64")).unwrap() == a && std::fs::read(d.join("b.d64")).unwrap() == b);
}

/// A cartridge of four 16 KB banks (Super Games) whose program goes round them.
fn cartridge() -> Vec<u8> {
    let mut f = b"C64 CARTRIDGE   \0\0\0\x40\x01\0\0\x08\0\0".to_vec();
    f.resize(0x40, 0);
    // at $1000, in RAM: a bank, its byte at $9000 to the screen, the next
    let ram = [0xa5, 0xfb, 0x29, 3, 0x8d, 0, 0xdf, 0xad, 0, 0x90, 0x9d, 0, 4, 0x8d, 0x20, 0xd0, 0xe8, 0xe6, 0xfb, 0x4c, 0, 0x10];
    for bank in 0..4u8 {
        let mut rom = vec![0x10 + bank; 0x4000];
        rom[..9].copy_from_slice(&[9, 0x80, 9, 0x80, 0xc3, 0xc2, 0xcd, 0x38, 0x30]);
        let boot = [
            0x78, 0xa2, 0xff, 0x9a, 0xa9, 0x37, 0x85, 1, 0xa9, 0x2f, 0x85, 0, 0xa9, 0x1b, 0x8d, 0x11, 0xd0, // SEI, stack, port
            0xa0, ram.len() as u8, 0xb9, 0xff, 0x80, 0x99, 0xff, 0x0f, 0x88, 0xd0, 0xf7, 0x4c, 0, 0x10, // to $1000
        ];
        rom[9..9 + boot.len()].copy_from_slice(&boot);
        rom[0x100..0x100 + ram.len()].copy_from_slice(&ram);
        f.extend(b"CHIP\0\0\x40\x10\0\0\0");
        f.extend([bank, 0x80, 0, 0x40, 0]);
        f.extend(rom);
    }
    f
}

#[test]
fn a_run_with_a_cartridge_can_be_cut() {
    if common::roms().is_none() {
        return;
    }
    let d = folder("states_cart");
    std::fs::write(d.join("c.crt"), cartridge()).unwrap();
    ok(&d, &["--cart", "c.crt", "--cycles", "900000", "--save-state", "one", "--shot", "one.png"]);
    for cut in ["400001", "612345", "899990"] {
        ok(&d, &["--cart", "c.crt", "--cycles", cut, "--save-state", "half"]);
        std::fs::rename(d.join("c.crt"), d.join("gone.crt")).unwrap();
        let out = ok(&d, &["--load-state", "half", "--cycles", "900000", "--save-state", "two", "--shot", "two.png", "--peek", "$0400:4"]);
        std::fs::rename(d.join("gone.crt"), d.join("c.crt")).unwrap();
        // all four banks were there
        assert!(["10 11 12 13", "11 12 13 10", "12 13 10 11", "13 10 11 12"].iter().any(|r| out.contains(r)), "{out}");
        same(&d, "one", "two", cut);
        same(&d, "one.png", "two.png", cut);
    }
}
