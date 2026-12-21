//! Wolfgang Lorenz's C64 emulator test suite (public domain), in the copy VICE maintains:
//! 262 programs that each check one detail of the machine on itself. Every opcode in every
//! addressing mode with all operand and flag combinations (the undocumented ones too),
//! what happens at page and memory-map boundaries, the CPU port, interrupts arriving in
//! every cycle of every kind of instruction, and the CIA timers in detail.
//!
//! Nine of the programs exist in two versions, for the two CIA chips. Both sets are run,
//! each on its chip: the 8521 (VICE's default machine, and r65's) and the older 6526.
//!
//! Each program reports through $D7FF (VICE's "debug cartridge"): 0 = passed. They are run
//! one by one from a fresh machine, in real-chip mode, on all CPU cores.
//!
//! `tools/fetch-testdata.sh lorenz` fetches the two disk images at a pinned revision
//! (SHA-256 checked) and unpacks them with c1541. Without either set the test says so and
//! passes, unless R65_REQUIRE_LORENZ=1 or R65_LORENZ_DIR names a folder; one set without
//! the other, or a set short of 262, fails. Needs the C64 ROMs too.

mod common;

use r65::c64::{Roms, C64};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// The longest program needs 25 M cycles (25 s of C64 time).
const BUDGET: u64 = 200_000_000;

fn run(roms: &Roms, prg: &[u8], old_cia: bool) -> Result<(), String> {
    let mut m = C64::new(roms.clone());
    m.cpu.real_chip = true;
    m.bus.set_old_cias(old_cia);
    m.autostart(prg)?;
    while m.bus.debug_exit.is_none() && !m.cpu.jammed && m.bus.clock < BUDGET {
        m.step();
    }
    if m.bus.debug_exit_at >= BUDGET {
        m.bus.debug_exit = None; // written after the budget ran out
    }
    match m.bus.debug_exit {
        Some(0) => Ok(()),
        Some(v) => Err(format!("reported ${v:02x}\n{}", m.screen_text().trim_end())),
        None if m.cpu.jammed => Err(format!("the CPU jammed at ${:04x}", m.cpu.pc.wrapping_sub(1))),
        None => Err(format!("no result within {BUDGET} cycles\n{}", m.screen_text().trim_end())),
    }
}

#[test]
fn all_262_programs_pass_on_both_cia_chips() {
    let named = std::env::var_os("R65_LORENZ_DIR");
    let dir = named
        .clone()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/lorenz"));
    // skipped only when neither set is there and no folder was named; half a set fails
    let must = named.is_some() || std::env::var_os("R65_REQUIRE_LORENZ").is_some();
    if !must && !dir.join("new").exists() && !dir.join("old").exists() {
        return common::skipped(&format!(
            "no {}/new or old; run tools/fetch-testdata.sh lorenz (R65_REQUIRE_LORENZ=1 makes this fail)",
            dir.display()
        ));
    }
    // (chip, name, program)
    let mut programs: Vec<(&str, String, Vec<u8>)> = Vec::new();
    for chip in ["new", "old"] {
        let entries = std::fs::read_dir(dir.join(chip)).unwrap_or_else(|e| panic!("{}: {e}", dir.join(chip).display()));
        let before = programs.len();
        for e in entries {
            let e = e.unwrap();
            programs.push((chip, e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap()));
        }
        assert_eq!(programs.len() - before, 262, "{}", dir.join(chip).display());
    }
    let Some(roms) = common::roms() else { return };
    programs.sort();

    let next = AtomicUsize::new(0);
    let failures = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            s.spawn(|| {
                while let Some((chip, name, prg)) = programs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if let Err(e) = run(&roms, prg, *chip == "old") {
                        failures.lock().unwrap().push(format!("{name} ({chip} CIA): {e}"));
                    }
                }
            });
        }
    });
    let mut failures = failures.into_inner().unwrap();
    failures.sort();
    assert!(failures.is_empty(), "{} of {} fail:\n\n{}", failures.len(), programs.len(), failures.join("\n\n"));
}
