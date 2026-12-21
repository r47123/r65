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
