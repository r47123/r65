//! Shared by the integration tests.

/// Say that a test is skipped, where `cargo test` shows it. libtest keeps back what a
/// passing test prints with `eprintln!`; a write to the stderr handle itself gets through.
pub fn skipped(why: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "SKIPPED: {why}");
}

/// The C64 ROMs, or None (the test is skipped) when none were found and none were asked
/// for. A folder named in `R65_C64_ROMS` that does not hold them fails the test, as does
/// any failure with `R65_REQUIRE_ROMS` set.
#[allow(dead_code)]
pub fn roms() -> Option<r65::c64::Roms> {
    found(r65::c64::Roms::find(), "R65_C64_ROMS")
}

/// The 1541 ROM, by the same rule (`R65_DRIVE_ROM`, or the C64 ROMs' folder).
#[allow(dead_code)]
pub fn drive_rom() -> Option<Vec<u8>> {
    let r = r65::drive1541::find_rom();
    if std::env::var_os("R65_DRIVE_ROM").is_some() {
        return Some(r.expect("R65_DRIVE_ROM"));
    }
    found(r, "R65_C64_ROMS")
}

fn found<T>(r: std::io::Result<T>, var: &str) -> Option<T> {
    match r {
        Ok(v) => Some(v),
        Err(e) if std::env::var_os(var).is_none() && std::env::var_os("R65_REQUIRE_ROMS").is_none() => {
            skipped(&format!("{e} (R65_REQUIRE_ROMS=1 makes this fail)"));
            None
        }
        Err(e) => panic!("{e}"),
    }
}

/// 10 SYS2061: LOAD "DATA" to $3000 (or SAVE "NEW" from there), JSR $0900, wait `ticks`
/// jiffies, LOAD "DATA", the carry and ST to $0930/$0931, JSR $0903; the disk is changed
/// at $0900.
#[allow(dead_code)]
pub fn swapper(save: bool, ticks: u8) -> Vec<u8> {
    let load = [
        0xa9, 4, 0xa2, 0x20, 0xa0, 0x09, 0x20, 0xbd, 0xff, 0xa9, 1, 0xa2, 8, 0xa0, 0, 0x20, 0xba, 0xff, // names
        0xa9, 0, 0xa2, 0, 0xa0, 0x30, 0x20, 0xd5, 0xff,
    ];
    let store = [
        0xa9, 3, 0xa2, 0x24, 0xa0, 0x09, 0x20, 0xbd, 0xff, 0xa9, 1, 0xa2, 8, 0xa0, 0, 0x20, 0xba, 0xff, // names
        0xa9, 0, 0x85, 0xfb, 0xa9, 0x30, 0x85, 0xfc, 0xa9, 0xfb, 0xa2, 0, 0xa0, 0x36, 0x20, 0xd8, 0xff,
    ];
    let mut p = vec![1, 8, 0x0b, 8, 0x0a, 0, 0x9e, 0x32, 0x30, 0x36, 0x31, 0, 0, 0];
    p.extend(if save { &store[..] } else { &load[..] });
    p.extend([0x20, 0x00, 0x09, 0xa9, 0, 0x85, 0xa2, 0xa5, 0xa2, 0xc9, ticks, 0xd0, 0xfa]);
    p.extend(load);
    p.extend([0x08, 0x68, 0x8d, 0x30, 0x09, 0xa5, 0x90, 0x8d, 0x31, 0x09, 0x20, 0x03, 0x09, 0xee, 0x20, 0xd0]);
    let at = 0x0801 + p.len() as u16 - 2 - 3;
    p.push(0x4c);
    p.extend(at.to_le_bytes());
    p.resize(0x0900 - 0x0801 + 2, 0);
    p.extend([0x60, 0, 0, 0x60]);
    p.resize(0x0920 - 0x0801 + 2, 0);
    p.extend(b"DATANEW");
    p
}

/// A disk with 3000 bytes DATA that begin with `first`.
#[allow(dead_code)]
pub fn data_disk(name: &[u8], first: u8) -> Vec<u8> {
    let mut img = r65::gcr::format_d64(name, *b"AB");
    let data: Vec<u8> = [0, 0x30].into_iter().chain((0..3000u32).map(|i| (first as u32 + i * 7) as u8)).collect();
    r65::gcr::add_prg(&mut img, b"DATA", &data).unwrap();
    img
}
