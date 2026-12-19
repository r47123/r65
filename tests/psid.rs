//! `.sid` tunes started with VICE's PSID driver (`r65::psid`): the song number INIT gets,
//! how often PLAY runs (raster: once per PAL frame, CIA: the 60 Hz timer), the memory
//! map ($01) for a tune under the KERNAL, an RSID that installs its own interrupt.
use r65::c64::{C64, Roms};
use r65::psid::Psid;

fn machine() -> Option<C64> {
    match Roms::find() {
        Ok(roms) => {
            let mut m = C64::new(roms);
            m.cpu.real_chip = true;
            Some(m)
        }
        Err(e) if std::env::var_os("R65_REQUIRE_ROMS").is_none() => {
            eprintln!("SKIPPED: {e} (R65_REQUIRE_ROMS=1 makes this fail)");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

fn file(magic: &[u8; 4], load: u16, play: u16, songs: u16, speed: u32, code: &[u8]) -> Vec<u8> {
    let mut h = vec![0u8; 0x7c];
    h[..4].copy_from_slice(magic);
    h[4..6].copy_from_slice(&2u16.to_be_bytes());
    h[6..8].copy_from_slice(&0x7cu16.to_be_bytes());
    h[8..10].copy_from_slice(&load.to_be_bytes());
    h[10..12].copy_from_slice(&load.to_be_bytes());
    h[12..14].copy_from_slice(&play.to_be_bytes());
    h[14..16].copy_from_slice(&songs.to_be_bytes());
    h[16..18].copy_from_slice(&1u16.to_be_bytes());
    h[18..22].copy_from_slice(&speed.to_be_bytes());
    h.extend_from_slice(code);
    h
}

/// INIT (load+0) keeps A, X and $01 in $C000/$C003/$C004; PLAY (load+3) counts its calls
/// in $C001/$C002 and keeps $01 in $C005.
fn counter_tune(load: u16) -> Vec<u8> {
    let init = load + 6;
    let play = init + 12;
    let mut c = vec![0x4c, init as u8, (init >> 8) as u8, 0x4c, play as u8, (play >> 8) as u8];
    c.extend([0x8d, 0x00, 0xc0, 0x8e, 0x03, 0xc0, 0xa5, 0x01, 0x8d, 0x04, 0xc0, 0x60]);
    c.extend([0xee, 0x01, 0xc0, 0xd0, 0x03, 0xee, 0x02, 0xc0, 0xa5, 0x01, 0x8d, 0x05, 0xc0, 0x60]);
    c
}

/// Run a tune for `seconds`; returns (song, X, $01 at INIT, PLAY calls, $01 at PLAY).
fn play(f: &[u8], song: u16, seconds: u64) -> Option<(u8, u8, u8, u32, u8)> {
    let mut m = machine()?;
    let p = Psid::parse(f).unwrap();
    m.bus.ram[0xc000..0xc006].fill(0); // the counters (RAM powers up with VICE's pattern)
    p.install(&mut m.bus.ram, song);
    m.run_until(seconds * 985_248);
    let r = &m.bus.ram;
    Some((r[0xc000], r[0xc003], r[0xc004], u16::from_le_bytes([r[0xc001], r[0xc002]]) as u32, r[0xc005]))
}

#[test]
fn raster_and_cia_speed_song_numbers_and_memory_map() {
    // song 2 has its speed bit set: CIA 1's timer ($4025 + 1 cycles, 59.99 Hz)
    let f = file(b"PSID", 0x1000, 0x1003, 2, 0b10, &counter_tune(0x1000));
    let Some((song, x, map, calls, play_map)) = play(&f, 1, 4) else { return };
    assert_eq!((song, x, map, play_map), (0, 0, 0x37, 0x37), "song 1: A = X = 0, all ROMs in");
    assert!((199..=200).contains(&calls), "raster: 50 Hz, {calls} calls in 4 s");
    let (song, x, _, calls, _) = play(&f, 2, 4).unwrap();
    assert_eq!((song, x), (1, 1));
    assert!((239..=240).contains(&calls), "CIA: 60 Hz, {calls} calls in 4 s");
    // a song beyond the last plays the start song
    assert_eq!(play(&f, 3, 1).unwrap().0, 0);
}

#[test]
fn a_tune_under_the_kernal_runs_with_the_ram_banked_in() {
    let f = file(b"PSID", 0xe000, 0xe003, 1, 0, &counter_tune(0xe000));
    let p = Psid::parse(&f).unwrap();
    assert_eq!(p.driver_address(), 0x0400, "the largest free range starts after page 3");
    let Some((_, _, map, calls, play_map)) = play(&f, 1, 2) else { return };
    assert_eq!((map, play_map), (0x35, 0x35), "$35: RAM at $E000, I/O on");
    assert!((99..=100).contains(&calls), "{calls}");
}

#[test]
fn an_rsid_installs_its_own_interrupt() {
    // INIT puts its handler into $0314 and returns; the driver's CIA timer runs it
    let h = 0x1000 + 11;
    let mut c = vec![0xa9, h as u8, 0x8d, 0x14, 0x03, 0xa9, (h >> 8) as u8, 0x8d, 0x15, 0x03, 0x60];
    c.extend([0xee, 0x01, 0xc0, 0xd0, 0x03, 0xee, 0x02, 0xc0, 0xad, 0x0d, 0xdc, 0x4c, 0x81, 0xea]);
    let f = file(b"RSID", 0x1000, 0, 1, 0, &c);
    let Some((_, _, _, calls, _)) = play(&f, 1, 2) else { return };
    assert!((119..=120).contains(&calls), "60 Hz from CIA 1, {calls} calls in 2 s");
}
