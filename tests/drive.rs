//! The 1541 (`drive1541`): directory, LOAD, SAVE through the emulated drive, and the
//! timing of a whole LOAD pinned to VICE 3.10 (x64sc, its default 1541-II, true drive
//! emulation). The disks are made here (`gcr::format_d64`, `gcr::add_prg`).
//!
//! Needs the C64 ROMs and the 1541-II ROM from a VICE install (`R65_DRIVE_ROM` names
//! another); skipped without them, unless R65_REQUIRE_ROMS=1.
//!
//! The VICE numbers: `R65_DRIVE_TEST_OUT=DIR cargo test --test drive` writes the disk and
//! the loader, then
//! `x64sc -console -default -warp -sounddev dummy -autostartprgmode 1 +autostart-delay-random
//! -8 DIR/test.d64 -moncommands CMDS -monlog -monlogname LOG -limitcycles 2600000 -autostart
//! DIR/loader.prg` with CMDS = `trace exec 080d` / `trace exec 0828` / `trace exec 8:e853` /
//! `trace exec 8:fe67`.

use r65::c64::{Roms, C64};
use r65::drive1541;
use r65::gcr::{self, GcrDisk};

fn machine(disk: &[u8]) -> Option<C64> {
    let found = Roms::find().map_err(|e| e.to_string()).and_then(|r| {
        let rom: Vec<u8> = drive1541::find_rom().map_err(|e| format!("1541 ROM: {e}"))?;
        Ok((r, rom))
    });
    match found {
        Ok((roms, rom)) => {
            let mut m = C64::new(roms);
            m.cpu.real_chip = true;
            m.attach_drive(&rom, Some(GcrDisk::from_d64(disk).unwrap())).unwrap();
            Some(m)
        }
        Err(e) if std::env::var_os("R65_REQUIRE_ROMS").is_none() => {
            eprintln!("SKIPPED: {e} (R65_REQUIRE_ROMS=1 makes this fail)");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

/// 9000 bytes that are not all the same, behind a load address of $3000.
fn data_file() -> Vec<u8> {
    let mut d = vec![0x00, 0x30];
    let mut x: u32 = 12345;
    for _ in 0..9000 {
        x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
        d.push((x >> 16) as u8);
    }
    d
}

/// 10 SYS2061: SETNAM "DATA", SETLFS 1,8,0, LOAD to $3000; then at $0828:
/// INC $D020 / JMP $0828.
const LOADER: [u8; 51] = [
    0x01, 0x08, 0x0b, 0x08, 0x0a, 0x00, 0x9e, 0x32, 0x30, 0x36, 0x31, 0x00, 0x00, 0x00, // BASIC
    0xa9, 0x04, 0xa2, 0x2e, 0xa0, 0x08, 0x20, 0xbd, 0xff, // $080D SETNAM 4, $082E
    0xa9, 0x01, 0xa2, 0x08, 0xa0, 0x00, 0x20, 0xba, 0xff, // SETLFS 1, 8, 0
    0xa9, 0x00, 0xa2, 0x00, 0xa0, 0x30, 0x20, 0xd5, 0xff, // LOAD to $3000
    0xee, 0x20, 0xd0, 0x4c, 0x28, 0x08, // $0828
    b'D', b'A', b'T', b'A',
];

fn test_disk() -> Vec<u8> {
    let mut img = gcr::format_d64(b"TEST DISK", *b"AB");
    gcr::add_prg(&mut img, b"DATA", &data_file()).unwrap();
    gcr::add_prg(&mut img, b"LOADER", &LOADER).unwrap();
    if let Some(dir) = std::env::var_os("R65_DRIVE_TEST_OUT") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::write(dir.join("test.d64"), &img).unwrap();
        std::fs::write(dir.join("loader.prg"), LOADER).unwrap();
    }
    img
}

fn type_and_wait(m: &mut C64, text: &[u8], until: &str, seconds: u64) -> String {
    m.type_text(text).unwrap();
    let limit = m.bus.clock + seconds * 985_248;
    while m.bus.clock < limit {
        for _ in 0..20_000 {
            m.step();
        }
        let t = m.screen_text();
        if t.matches(until).count() > 0 && t.trim_end().ends_with("ready.") {
            return t;
        }
    }
    panic!("no {until:?} within {seconds} s:\n{}", m.screen_text());
}

#[test]
fn directory_lists_the_disk() {
    let Some(mut m) = machine(&test_disk()) else { return };
    m.boot().unwrap();
    m.type_text(b"LOAD\"$\",8\r").unwrap();
    let t = type_and_wait(&mut m, b"LIST\r", "blocks free", 60);
    // 36 + 1 blocks used of 664
    assert!(t.contains("0 \"test disk       \" ab 2a"), "{t}");
    assert!(t.contains("36   \"data\"             prg"), "{t}");
    assert!(t.contains("1    \"loader\"           prg"), "{t}");
    assert!(t.contains("627 blocks free."), "{t}");
}

#[test]
fn load_star_8_1_loads_the_first_file() {
    let Some(mut m) = machine(&test_disk()) else { return };
    let (start, end) = m.autostart_disk().unwrap();
    let data = data_file();
    assert_eq!((start, end), (0x3000, 0x3000 + 9000));
    assert_eq!(&m.bus.ram[0x3000..0x3000 + 9000], &data[2..]);
}

#[test]
fn save_writes_a_file_onto_the_disk() {
    let Some(mut m) = machine(&gcr::format_d64(b"EMPTY", *b"XY")) else { return };
    m.boot().unwrap();
    // a BASIC line to save (entering it prints nothing)
    m.type_text(b"10 PRINT 42\r").unwrap();
    m.run_until(m.bus.clock + 500_000);
    let t = type_and_wait(&mut m, b"SAVE\"PROG\",8\r", "saving", 60);
    assert!(!t.contains('?'), "{t}");
    let program = m.bus.ram[0x0801..0x0801 + 12].to_vec();
    let d = m.bus.drive.as_mut().unwrap();
    let img = d.disk().unwrap().image.clone();
    let file = gcr::read_file(&img, b"PROG").expect("the saved file is in the directory");
    assert_eq!(&file[..2], &[0x01, 0x08]);
    assert_eq!(&file[2..], &program[..file.len() - 2]);
    // and it loads back
    let mut m2 = machine(&img).unwrap();
    m2.boot().unwrap();
    let t = type_and_wait(&mut m2, b"LOAD\"PROG\",8\r", "loading", 60);
    assert!(!t.contains('?'), "{t}");
    type_and_wait(&mut m2, b"LIST\r", "10 print 42", 5);
}

/// The whole LOAD of 36 blocks: when the loader starts, when it is done, and when the
/// drive serves its ATN interrupts and IRQs, against VICE's monitor (the drive's stamps
/// are the C64 clock at which VICE caught the drive up).
#[test]
fn load_matches_vice_cycle_for_cycle() {
    let Some(mut m) = machine(&test_disk()) else { return };
    m.watch = vec![0x080d, 0x0828];
    {
        let d = m.bus.drive.as_mut().unwrap();
        d.watch = vec![0xe853, 0xfe67];
    }
    m.autostart_like_vice(&LOADER).unwrap();
    while m.bus.clock < 30_000_000 && !m.hits.iter().any(|h| h.pc == 0x0828) {
        m.step();
    }
    let started = m.hits.iter().find(|h| h.pc == 0x080d).map(|h| h.clock);
    let done = m.hits.iter().find(|h| h.pc == 0x0828).map(|h| h.clock).expect("the LOAD returns");
    let d = m.bus.drive.as_ref().unwrap();
    let stamps = |pc: u16| -> Vec<u64> {
        d.hits.iter().filter(|h| h.pc == pc && h.main_clock <= done).map(|h| h.main_clock).collect()
    };
    let atn = stamps(0xe853);
    let irqs = stamps(0xfe67);
    assert_eq!(started, Some(2_970_597));
    assert_eq!(atn, [2_971_928, 2_982_098, 2_984_492, 26_775_465, 26_779_031, 26_783_582]);
    assert_eq!((irqs.len(), irqs.last().copied()), (1373, Some(26_782_513)));
    assert_eq!(done, 26_784_898);
    assert_eq!(&m.bus.ram[0x3000..0x3000 + 9000], &data_file()[2..]);
}

/// $DD00 with the drive on the bus, after writing nothing, CLK OUT, DATA OUT, both and
/// ATN OUT: as without a drive (tests/vice_timing.rs), but ATN makes the drive pull DATA
/// (VICE 3.10 with its default drive 8).
#[test]
fn serial_lines_with_a_drive_show_its_atn_acknowledge() {
    let Some(mut m) = machine(&gcr::format_d64(b"BLANK", *b"00")) else { return };
    let mut c: Vec<u8> = vec![0xa9, 0x3f, 0x8d, 0x02, 0xdd];
    for (i, v) in [0x07u8, 0x17, 0x27, 0x37, 0x0f].into_iter().enumerate() {
        c.extend([0xa9, v, 0x8d, 0x00, 0xdd, 0xea, 0xea, 0xad, 0x00, 0xdd, 0x8d, i as u8, 0xc0]);
    }
    c.extend([0xa9, 0x07, 0x8d, 0x00, 0xdd]);
    let here = 0x080d + c.len() as u16;
    c.extend([0x4c, here as u8, (here >> 8) as u8]);
    let mut prg = vec![0x01, 0x08, 0x0b, 0x08, 0x0a, 0x00, 0x9e];
    prg.extend(b"2061");
    prg.extend([0, 0, 0]);
    prg.extend(c);
    m.autostart_like_vice(&prg).unwrap();
    m.run_until(5_000_000);
    assert_eq!(m.bus.ram[0xc000..0xc005], [0xc7, 0x97, 0x67, 0x37, 0x4f]);
}


/// 10 SYS2061: fill $C000-$C7FF, SAVE it as "OUT", then (at $0846) LOAD it back to $4000;
/// then at $0858 INC $D020 / JMP $0858. Assembled with acme.
const SAVE_LOAD: [u8; 98] = [
    0x01, 0x08, 0x0b, 0x08, 0x0a, 0x00, 0x9e, 0x32, 0x30, 0x36, 0x31, 0x00, 0x00, 0x00, // BASIC
    0xa9, 0x00, 0x85, 0xfb, 0xa9, 0xc0, 0x85, 0xfc, 0xa0, 0x00, // $080D: ($FB) = $C000
    0x98, 0x45, 0xfc, 0x91, 0xfb, 0xc8, 0xd0, 0xf8, // TYA, EOR $FC, STA ($FB),Y
    0xe6, 0xfc, 0xa5, 0xfc, 0xc9, 0xc8, 0xd0, 0xf0, // up to $C7FF
    0xa9, 0xc0, 0x85, 0xfc, // ($FB) = $C000
    0xa9, 0x03, 0xa2, 0x5e, 0xa0, 0x08, 0x20, 0xbd, 0xff, // SETNAM 3, $085E
    0xa9, 0x01, 0xa2, 0x08, 0xa0, 0x01, 0x20, 0xba, 0xff, // SETLFS 1, 8, 1
    0xa9, 0xfb, 0xa2, 0x00, 0xa0, 0xc8, 0x20, 0xd8, 0xff, // SAVE ($FB) to $C800
    0xa9, 0x01, 0xa2, 0x08, 0xa0, 0x00, 0x20, 0xba, 0xff, // $0846: SETLFS 1, 8, 0
    0xa9, 0x00, 0xa2, 0x00, 0xa0, 0x40, 0x20, 0xd5, 0xff, // LOAD to $4000
    0xee, 0x20, 0xd0, 0x4c, 0x58, 0x08, // $0858
    b'O', b'U', b'T',
];

/// Writing switches VICE to its 16 MHz read/write circuit simulation for good (the
/// simple model sets `complicated_image_loaded`): a SAVE, then a LOAD of what it wrote,
/// against VICE's monitor, as `load_matches_vice_cycle_for_cycle`.
#[test]
fn after_a_write_the_drive_runs_vices_circuit_cycle_for_cycle() {
    let blank = gcr::format_d64(b"BLANK", *b"00");
    if let Some(dir) = std::env::var_os("R65_DRIVE_TEST_OUT") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::write(dir.join("blank.d64"), &blank).unwrap();
        std::fs::write(dir.join("saveload.prg"), SAVE_LOAD).unwrap();
    }
    let Some(mut m) = machine(&blank) else { return };
    m.watch = vec![0x0846, 0x0858];
    m.bus.drive.as_mut().unwrap().watch = vec![0xe853, 0xfe67];
    m.autostart_like_vice(&SAVE_LOAD).unwrap();
    while m.bus.clock < 60_000_000 && !m.hits.iter().any(|h| h.pc == 0x0858) {
        m.step();
    }
    let at = |pc: u16| m.hits.iter().find(|h| h.pc == pc).map(|h| h.clock);
    let (saved, loaded) = (at(0x0846), at(0x0858).expect("the LOAD returns"));
    let d = m.bus.drive.as_ref().unwrap();
    let stamps = |pc: u16| -> Vec<u64> {
        d.hits.iter().filter(|h| h.pc == pc && h.main_clock <= loaded).map(|h| h.main_clock).collect()
    };
    let (atn, irqs) = (stamps(0xe853), stamps(0xfe67));
    assert_eq!(saved, Some(11_758_588));
    assert_eq!(
        atn,
        [3_007_293, 3_016_108, 3_018_567, 9_852_820, 9_856_467, 9_861_112, 11_759_889, 11_769_037, 11_771_345, 17_279_614, 17_283_105, 17_287_645]
    );
    assert_eq!((irqs.len(), irqs.last().copied()), (710, Some(17_287_645)));
    assert_eq!(loaded, 17_289_082);
    assert_eq!(&m.bus.ram[0x4000..0x4800], &m.bus.ram[0xc000..0xc800]);
}
