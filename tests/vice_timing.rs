//! r65's C64 against VICE 3.10 (x64sc, PAL, default ROMs with KERNAL 901227-03), cycle for
//! cycle from power-on to a program's first instruction. The numbers are VICE's own:
//!
//!     x64sc -console -default -warp -autostartprgmode 1 +autostart-delay-random \
//!           -moncommands CMDS -monlog -monlogname LOG -limitcycles N -autostart PROBE.prg
//!
//! with `trace exec ADDR` lines in CMDS; the log then has the clock and the raster position
//! of every time the CPU reaches ADDR.
//!
//! What has to be right for them to match: the 6 cycles of reset, the real chip's cycle
//! counts, the VIC stopping the CPU on badlines (not during writes), the timer's start
//! delay, the cycle the interrupt line falls in, the CPU's rule for when it takes an
//! interrupt (also across a stall, after a taken branch, after CLI), the moment VICE
//! puts RUN into the keyboard buffer, sprites stopping the CPU, and badlines that a write
//! to $D011 begins or takes back in the middle of a line, and CIA interrupts against ICR
//! reads on both CIA chips (VICE's `-ciamodel 0` for the 6526), and the SID's envelope as
//! $D41C shows it, and its oscillators as $D41B and the data bus show them, on the 8580
//! (VICE's default) and the 6581 (VICE with a sound device that runs its SID: `-sound
//! -sounddev wav`).
//!
//! Needs the C64 ROMs (VICE installed, or R65_C64_ROMS). Without them the tests say so and
//! pass, unless R65_REQUIRE_ROMS=1; a folder named in R65_C64_ROMS that does not hold them
//! fails (`tests/common`).

mod common;

use r65::c64::{Roms, C64, PIC_H, PIC_W};

/// 10 SYS2061, then: store CIA 1 timer A (low, high), $D012 and $D011 at $0854-$0857,
/// SEI, print them, loop.
const PROBE: [u8; 89] = [
    0x01, 0x08, 0x0b, 0x08, 0x0a, 0x00, 0x9e, 0x32, 0x30, 0x36, 0x31, 0x00, 0x00, 0x00, 0xad, 0x04, 0xdc, 0x8d, 0x54,
    0x08, 0xad, 0x05, 0xdc, 0x8d, 0x55, 0x08, 0xad, 0x12, 0xd0, 0x8d, 0x56, 0x08, 0xad, 0x11, 0xd0, 0x8d, 0x57, 0x08,
    0x78, 0xa2, 0x00, 0xbd, 0x54, 0x08, 0x48, 0x4a, 0x4a, 0x4a, 0x4a, 0x20, 0x4a, 0x08, 0x99, 0x00, 0x04, 0xc8, 0x68,
    0x29, 0x0f, 0x20, 0x4a, 0x08, 0x99, 0x00, 0x04, 0xc8, 0xc8, 0xe8, 0xe0, 0x04, 0xd0, 0xe1, 0x4c, 0x47, 0x08, 0xc9,
    0x0a, 0x90, 0x03, 0xe9, 0x09, 0x60, 0x09, 0x30, 0x60, 0x00, 0x00, 0x00, 0x00,
];

/// The clock at every entry into the KERNAL's interrupt handler ($FF48) up to the program's
/// SEI: the first one follows BASIC's CLI, the others the 60 Hz timer. Number 5 and
/// number 17 arrive while a badline has stopped the CPU.
const IRQ_ENTRIES: [u64; 56] = [
    2060443, 2076843, 2093268, 2109686, 2126123, 2142533, 2158953, 2175375,
    2191798, 2208218, 2224640, 2241065, 2257486, 2273908, 2290329, 2306752,
    2323190, 2339595, 2356016, 2372438, 2388860, 2405283, 2421704, 2438126,
    2454550, 2470973, 2487393, 2503817, 2520252, 2536659, 2553081, 2569502,
    2585926, 2602347, 2618769, 2635192, 2651614, 2668037, 2684456, 2700881,
    2717317, 2733722, 2750144, 2766567, 2782990, 2799411, 2815834, 2832256,
    2848678, 2865100, 2881523, 2897945, 2914381, 2930786, 2947208, 2963632
];

const CYCLES_PER_SECOND: u64 = 985_248;

fn machine() -> Option<C64> {
    let mut m = C64::new(common::roms()?);
    m.cpu.real_chip = true;
    Some(m)
}

/// The clocks at which instructions started at `pc`.
fn at(m: &C64, pc: u16) -> Vec<u64> {
    m.hits.iter().filter(|h| h.pc == pc).map(|h| h.clock).collect()
}

#[test]
fn power_on_to_program_start_is_vice_cycle_for_cycle() {
    let Some(mut m) = machine() else { return };
    m.watch = vec![0xfce2, 0xfd15, 0xe386, 0xff48, 0xe5d6, 0x080d];
    m.autostart_like_vice(&PROBE).unwrap();
    m.run_until(2_980_000);

    let first = |pc: u16| at(&m, pc).first().copied();
    assert_eq!(first(0xfce2), Some(6), "reset: the first instruction");
    assert_eq!(first(0xfd15), Some(2_003_304), "after the RAM test");
    assert_eq!(first(0xe386), Some(2_137_858), "READY");
    assert_eq!(m.hits.iter().find(|h| h.pc == 0xe386).map(|h| (h.line, h.cycle)), Some((238, 16)));
    assert_eq!(at(&m, 0xff48), IRQ_ENTRIES, "interrupt entries");
    assert_eq!(first(0xe5d6), Some(2_955_764), "the KERNAL finds RUN in the keyboard buffer");
    assert_eq!(first(0x080d), Some(2_970_597), "the program's first instruction");
    assert_eq!(m.hits.iter().find(|h| h.pc == 0x080d).map(|h| (h.line, h.cycle)), Some((40, 21)));
    assert_eq!(m.bus.ram[0x0854..0x0858], [0xe3, 0x24, 0x28, 0x1b], "timer A, raster line and $D011 as the program read them");
}

/// After putting the program in, VICE waits for READY. above the cursor before it types
/// RUN: a PRG that overwrites the prompt's R (at $04C8) gets none.
#[test]
fn run_waits_for_ready_after_the_injection() {
    let Some(mut m) = machine() else { return };
    let e = m.autostart_like_vice(&[0xc8, 0x04, 0x01]).unwrap_err();
    assert!(e.contains("no READY."), "{e}");
}

/// VICE's start delay set to 3..16 s (`-autostart-delay`): how long after it the KERNAL
/// finds the keys. At 4 s and 11 s the moment lies in a badline.
#[test]
fn run_is_typed_when_vice_types_it() {
    let after = [20, 55, 17, 27, 27, 17, 22, 19, 53, 24, 24, 21, 21, 24];
    for (n, after) in after.into_iter().enumerate() {
        let Some(mut m) = machine() else { return };
        let delay = (n as u64 + 3) * CYCLES_PER_SECOND;
        m.autostart_at_cycle(&PROBE, delay).unwrap();
        while m.cpu.pc != 0xe5d6 {
            m.step();
            assert!(m.bus.clock < delay + 100_000, "the keys were never found");
        }
        assert_eq!(m.bus.clock - delay, after, "delay {} s", n + 3);
    }
}

/// tests/data/vice/rirq.asm: raster interrupts on lines 0, 20, 51, 52, 100, 110, 250, 280
/// and 311 in turn (51 is a badline), over a main loop of instructions of every length
/// with writes and a taken branch. The second build also switches on all eight sprites at
/// Y 100, the third a different set of sprites every other frame (each one alone, then
/// combinations). Every entry into the interrupt handler, 2808 of them in the first 9 M
/// cycles, must come at VICE's cycle: that needs the cycle the VIC's interrupt line falls
/// in, the badline stalls and the stalls around each sprite's fetch.
#[test]
fn raster_interrupts_come_at_vices_cycle_with_and_without_sprites() {
    let cases: [(&str, &[u8], &str); 3] = [
        ("no sprites", include_bytes!("data/vice/rirq.prg"), include_str!("data/vice/rirq_ff48.txt")),
        ("eight sprites", include_bytes!("data/vice/rirq_spr.prg"), include_str!("data/vice/rirq_spr_ff48.txt")),
        ("sprite sets", include_bytes!("data/vice/rirq_masks.prg"), include_str!("data/vice/rirq_masks_ff48.txt")),
    ];
    for (name, prg, vice) in cases {
        let Some(mut m) = machine() else { return };
        let vice: Vec<u64> = vice.lines().map(|l| l.parse().unwrap()).collect();
        assert_eq!(vice.len(), 2808);
        m.watch = vec![0xff48];
        m.autostart_like_vice(prg).unwrap();
        m.run_until(9_000_000);
        let ours = at(&m, 0xff48);
        if let Some(n) = (0..vice.len().min(ours.len())).find(|&n| vice[n] != ours[n]) {
            panic!("{name}: interrupt {n} at {} (line {}), VICE {}", ours[n], ours[n] % 19656 / 63, vice[n]);
        }
        assert_eq!(ours.len(), vice.len(), "{name}");
    }
}

/// FNV-1a over the picture's colour indices.
fn picture_hash(m: &mut C64) -> u64 {
    m.bus.draw();
    m.bus.picture().iter().fold(0xcbf2_9ce4_8422_2325, |h, &c| (h ^ c as u64).wrapping_mul(0x100_0000_01b3))
}

/// tests/data/vice/d011.asm: an interrupt in line 70 makes the line it is in a badline at
/// a cycle that moves from frame to frame, makes the next line one and takes that back, in
/// time or not. VICE's clock at the interrupt entry and after each of the two steps, and
/// the picture at two moments (compared with VICE's screenshots pixel for pixel when the
/// hashes were taken: tools/vice-compare.sh; the three characters after a late badline
/// show as $FF in the colour of the RAM byte at the CPU's next opcode).
#[test]
fn badlines_begun_and_taken_back_in_mid_line_are_vices() {
    let cases: [(&str, &[u8], &str, [u64; 2]); 2] = [
        ("store", include_bytes!("data/vice/d011.prg"), include_str!("data/vice/d011_trace.txt"), D011_PICTURES),
        ("dec", include_bytes!("data/vice/d011_rmw.prg"), include_str!("data/vice/d011_rmw_trace.txt"), D011_RMW_PICTURES),
    ];
    for (name, prg, vice, pictures) in cases {
        let Some(mut m) = machine() else { return };
        let vice: Vec<(u16, u64)> = vice
            .lines()
            .map(|l| l.split_once(' ').unwrap())
            .map(|(pc, clock)| (u16::from_str_radix(pc, 16).unwrap(), clock.parse().unwrap()))
            .collect();
        assert_eq!(vice.len(), 977);
        m.watch = vec![0xff48, 0x0865, vice.iter().map(|v| v.0).find(|pc| !matches!(pc, 0xff48 | 0x0865)).unwrap()];
        m.autostart_like_vice(prg).unwrap();
        m.run_until(5_300_000);
        let first = picture_hash(&mut m);
        m.run_until(6_111_111);
        let second = picture_hash(&mut m);
        m.run_until(9_000_000);
        let ours: Vec<(u16, u64)> = m.hits.iter().map(|h| (h.pc, h.clock)).collect();
        if let Some(n) = (0..vice.len().min(ours.len())).find(|&n| vice[n] != ours[n]) {
            panic!("{name}: hit {n} is ${:04x} at {}, VICE ${:04x} at {}", ours[n].0, ours[n].1, vice[n].0, vice[n].1);
        }
        assert_eq!(ours.len(), vice.len(), "{name}");
        assert_eq!([first, second], pictures, "{name}: pictures at 5,300,000 and 6,111,111 cycles");
    }
}

const D011_PICTURES: [u64; 2] = [9984246795867371025, 2373696037744851401];
const D011_RMW_PICTURES: [u64; 2] = [822998507137194421, 4552827349608834833];

/// VIC registers written in the middle of lines, at cycles all over the line, drawn as
/// VICE draws them: 1700 writes per frame from tools/vic-stress.py (seed and variant in
/// the file name: `vic-stress.py 5 b`, `3 c` with `d017+sy+d015`, `13 c`) and the bank
/// switches of tests/data/vice/bank.asm, sprite 0 switched on late (late0.asm), a badline
/// begun by a write in BASIC ROM's last bytes (latecol.asm: the three $FF characters take
/// the colour of the RAM under the ROM at the next opcode). The pictures at two moments each were VICE's
/// screenshots pixel for pixel when the hashes were taken (tools/vice-compare.sh): the
/// draw pipeline per cycle, sprite fetches with the bank and $D018 of their own cycle,
/// sprite DMA switched on in the chip's cycle 56 (the CPU stops longer, the first byte is
/// off the bus), the cycle-58 decisions before a later write, sprite crunch, the glue
/// chip's bank 3 between banks 1 and 2.
#[test]
fn registers_written_mid_line_are_drawn_as_vice_draws_them() {
    let cases: [(&str, &[u8], [u64; 2], [u64; 2]); 6] = [
        ("stress_s5b", include_bytes!("data/vice/stress_s5b.prg"), [5_123_457, 8_000_001], [14550473847229956119, 10289976548437453596]),
        ("stress_d3c", include_bytes!("data/vice/stress_d3c.prg"), [5_123_457, 8_000_001], [6938157995607085511, 18154994768510314972]),
        ("stress_w13c", include_bytes!("data/vice/stress_w13c.prg"), [4_444_444, 7_777_777], [1911504244379063738, 17523090951764158395]),
        ("bank", include_bytes!("data/vice/bank.prg"), [4_000_000, 5_555_555], [15275913960061065064, 15275913960061065064]),
        ("late0", include_bytes!("data/vice/late0.prg"), [4_100_000, 6_000_000], [12647578077879736639, 12647578077879736639]),
        ("latecol", include_bytes!("data/vice/latecol.prg"), [5_000_000, 6_222_222], [897734895285680881, 897734895285680881]),
    ];
    let mut got = Vec::new();
    for (name, prg, moments, pictures) in cases {
        let Some(mut m) = machine() else { return };
        m.autostart_like_vice(prg).unwrap();
        let mut ours = [0; 2];
        for (h, &at) in ours.iter_mut().zip(&moments) {
            m.run_until(at);
            *h = picture_hash(&mut m);
        }
        got.push((name, ours, pictures));
    }
    for (name, ours, pictures) in &got {
        assert_eq!(ours, pictures, "{name}: pictures (all: {got:?})");
    }
}

/// A CIA 1 timer interrupt started in every phase (latch 2..17, continuous and one-shot)
/// against plain code, and against three ICR reads around the cycle the line falls
/// (tests/data/vice/ciairq.asm), on the 8521 (VICE's default) and on the old 6526
/// (`-ciamodel 0`). VICE's clock and A, X, Y at every hit of the interrupt entry, the
/// handler, the code after the reads and (with the reads) what they read and what is left
/// in the ICR. What has to be right: the cycle each chip's line falls in, bit 7 of the ICR
/// around it, a read in that cycle (the CPU has already seen the line low; an 8521 read in
/// the underflow cycle delays the line by one), and the one-shot stop.
#[test]
fn cia_interrupts_against_icr_reads_are_vices_on_both_chips() {
    let plain = (include_bytes!("data/vice/ciairq.prg").as_slice(), vec![0xff48, 0x0884, 0x0863]);
    let reads = (include_bytes!("data/vice/ciairq_icr.prg").as_slice(), vec![0xff48, 0x08a7, 0x0875, 0x0886, 0x088a]);
    let cases = [
        ("plain, 8521", &plain, false, include_str!("data/vice/ciairq_trace.txt")),
        ("reads, 8521", &reads, false, include_str!("data/vice/ciairq_icr_trace.txt")),
        ("plain, 6526", &plain, true, include_str!("data/vice/ciairq_old_trace.txt")),
        ("reads, 6526", &reads, true, include_str!("data/vice/ciairq_icr_old_trace.txt")),
    ];
    for (name, (prg, watch), old, vice) in cases {
        let Some(mut m) = machine() else { return };
        m.bus.set_old_cias(old);
        m.watch = watch.clone();
        m.autostart_like_vice(prg).unwrap();
        m.run_until(5_000_000);
        let ours: Vec<String> = m
            .hits
            .iter()
            .filter(|h| h.clock > 2_955_749)
            .map(|h| format!("{:04x} {} {:02x} {:02x} {:02x}", h.pc, h.clock, h.a, h.x, h.y))
            .collect();
        let vice: Vec<&str> = vice.lines().collect();
        if let Some(n) = (0..vice.len().min(ours.len())).find(|&n| vice[n] != ours[n]) {
            panic!("{name}: hit {n} is {}, VICE {}", ours[n], vice[n]);
        }
        assert_eq!(ours.len(), vice.len(), "{name}");
    }
}

/// $D41C (voice 3's envelope) read every 9 or 11 cycles by two probes
/// (tests/data/vice/sidenv.asm, sidenv2.asm): attack, decay, sustain, release, gate
/// writes at every phase of the rate counter, an attack cut short, the hold at zero and
/// the ADSR delay bug. VICE ran its SID through a sound device (`-sound -sounddev wav
/// -soundarg OUT.wav`; with `-sounddev dummy` its SID does not run and $D41C stays 0).
/// Stored: every read whose value differs from the read before (clock, value), and the
/// number of reads. What has to be right: the power-on state and the rate counter's phase
/// from cycle 0, the cycle of reads and writes, the state change delays, the wrap of the
/// rate counter at $7FFF.
#[test]
fn sid_envelope_is_vices_read_for_read() {
    let cases = [
        ("sidenv", include_bytes!("data/vice/sidenv.prg").as_slice(), 0x0866, 3_200_000, include_str!("data/vice/sidenv_env3.txt")),
        ("sidenv2", include_bytes!("data/vice/sidenv2.prg").as_slice(), 0x0878, 3_400_000, include_str!("data/vice/sidenv2_env3.txt")),
    ];
    for (name, prg, probe, cycles, vice) in cases {
        let Some(mut m) = machine() else { return };
        m.watch = vec![probe];
        m.autostart_like_vice(prg).unwrap();
        m.run_until(cycles);
        let reads: Vec<_> = m.hits.iter().filter(|h| h.clock > 2_955_749).collect();
        let mut ours: Vec<String> = Vec::new();
        let mut last = None;
        for h in &reads {
            if last != Some(h.a) {
                ours.push(format!("{} {:02x}", h.clock, h.a));
                last = Some(h.a);
            }
        }
        ours.push(format!("reads {}", reads.len()));
        let vice: Vec<&str> = vice.lines().collect();
        if let Some(n) = (0..vice.len().min(ours.len())).find(|&n| vice[n] != ours[n]) {
            panic!("{name}: change {n} is {}, VICE {}", ours[n], vice[n]);
        }
        assert_eq!(ours.len(), vice.len(), "{name}");
    }
}

/// $D41B (voice 3's waveform, upper 8 bits) read every 11 cycles through noise, sawtooth,
/// triangle with ring modulation, pulse, the test bit, hard sync and no waveform, then a
/// write-only register read until the data bus value fades (tests/data/vice/sidosc.asm),
/// on the 8580 (VICE's default) and the 6581 (`-sidmodel 0`). Stored 64 reads to a line:
/// the first one's clock and address, then the values. What has to be right: the
/// accumulator from power-on, the noise register and its two-cycle delay, the pulse
/// comparison a cycle late, the 8580's triangle/sawtooth a cycle late, ring modulation,
/// sync, the test bit's reset and release, the floating output, the bus's lifetime.
#[test]
fn sid_oscillators_are_vices_read_for_read_on_both_chips() {
    reads_are_vices(
        include_bytes!("data/vice/sidosc.prg"),
        &[0x089b, 0x08a8],
        [include_str!("data/vice/sidosc_8580.txt"), include_str!("data/vice/sidosc_6581.txt")],
    );
}

/// $D41B through every combination of two or three waveforms (reSID's samples of real
/// chips), with ring modulation, and with noise writing the shift register back
/// (tests/data/vice/sidcomb.asm), 7,680 reads on each chip. Recorded from VICE 3.10 the
/// same way as `sidosc`.
#[test]
fn sid_combined_waveforms_are_vices_read_for_read_on_both_chips() {
    reads_are_vices(
        include_bytes!("data/vice/sidcomb.prg"),
        &[0x084f],
        [include_str!("data/vice/sidcomb_8580.txt"), include_str!("data/vice/sidcomb_6581.txt")],
    );
}

/// The A register at `watch` from the program start on, 64 reads to a line, against VICE's
/// on the 8580 and the 6581.
fn reads_are_vices(prg: &[u8], watch: &[u16], vice: [&str; 2]) {
    let cases = [(r65::sid::Model::Mos8580, vice[0]), (r65::sid::Model::Mos6581, vice[1])];
    for (model, vice) in cases {
        let Some(mut m) = machine() else { return };
        m.bus.sid.model = model;
        m.watch = watch.to_vec();
        m.autostart_like_vice(prg).unwrap();
        m.run_until(3_300_000);
        let reads: Vec<_> = m.hits.iter().filter(|h| h.clock > 2_955_749).collect();
        let mut ours: Vec<String> = reads
            .chunks(64)
            .map(|c| {
                let values: String = c.iter().map(|h| format!("{:02x}", h.a)).collect();
                format!("{} {:04x} {values}", c[0].clock, c[0].pc)
            })
            .collect();
        ours.push(format!("reads {}", reads.len()));
        let vice: Vec<&str> = vice.lines().collect();
        if let Some(n) = (0..vice.len().min(ours.len())).find(|&n| vice[n] != ours[n]) {
            panic!("{model:?}: line {n} is\n{}\nVICE\n{}", ours[n], vice[n]);
        }
        assert_eq!(ours.len(), vice.len(), "{model:?}");
    }
}

/// The sound: `c64run --wav` against VICE's wav of tests/data/vice/sidsound.asm (every
/// waveform, filter mode and resonance, cutoff sweeps, voice 3 off, volume digis, ring
/// modulation, sync, noise, combined waveforms), sample for sample, on both chips: 91,488
/// samples each. VICE seeds its filter noise from the clock unless given `-seed`; with
/// `-seed 1` it is r65's (`sidsound::noise_table(0)`). Stored as hashes per 4,410 samples.
#[test]
fn sid_sound_is_vices_wav_sample_for_sample_on_both_chips() {
    let cases = [
        (r65::sid::Model::Mos8580, include_str!("data/vice/sidsound_8580.txt")),
        (r65::sid::Model::Mos6581, include_str!("data/vice/sidsound_6581.txt")),
    ];
    for (model, vice) in cases {
        let Some(mut m) = machine() else { return };
        m.bus.sid.model = model;
        m.bus.sid.start_audio(44_100);
        m.autostart_like_vice(include_bytes!("data/vice/sidsound.prg")).unwrap();
        m.run_until(5_000_000);
        let clock = m.bus.clock;
        m.bus.sid.sync(clock);
        let ours = &m.bus.sid.audio.as_ref().unwrap().samples;
        let field = |k: &str| -> usize {
            let l = vice.lines().find(|l| l.starts_with(k)).unwrap();
            l.split_whitespace().nth(1).unwrap().parse().unwrap()
        };
        let (first, n) = (field("first "), field("samples "));
        assert_eq!(first, r65::sid::VICE_WAV_FIRST, "where VICE's wav begins (c64run --wav starts there)");
        assert!(ours.len() >= first + n, "{model:?}: {} samples, VICE's end at {}", ours.len(), first + n);
        // every block, the last (short) one included
        let blocks: Vec<usize> =
            vice.lines().filter(|l| l.starts_with("block ")).map(|l| l.split_whitespace().nth(1).unwrap().parse().unwrap()).collect();
        assert_eq!(blocks, (0..n).step_by(4410).collect::<Vec<_>>(), "{model:?}: the recording's blocks");
        assert_eq!(blocks.len(), 21);
        for l in vice.lines().filter(|l| l.starts_with("block ")) {
            let mut w = l.split_whitespace().skip(1);
            let b: usize = w.next().unwrap().parse().unwrap();
            let want = w.next().unwrap();
            let mut h: u64 = 0xcbf2_9ce4_8422_2325;
            for s in &ours[first + b..first + (b + 4410).min(n)] {
                for byte in s.to_le_bytes() {
                    h = (h ^ byte as u64).wrapping_mul(0x100_0000_01b3);
                }
            }
            assert_eq!(format!("{h:016x}"), want, "{model:?}: samples {b}..{} (from VICE's first)", b + 4410);
        }
    }
}

/// `10 SYS 2061` and `code` at $080D, then `JMP *`.
fn sys_prg(mut code: Vec<u8>) -> Vec<u8> {
    let here = 0x080d + code.len() as u16;
    code.extend([0x4c, here as u8, (here >> 8) as u8]);
    let mut p = vec![0x01, 0x08, 0x0b, 0x08, 0x0a, 0x00, 0x9e];
    p.extend(b"2061");
    p.extend([0, 0, 0]);
    p.extend(code);
    p
}

fn lda(a: u16) -> [u8; 3] {
    [0xad, a as u8, (a >> 8) as u8]
}

fn sta(a: u16) -> [u8; 3] {
    [0x8d, a as u8, (a >> 8) as u8]
}

/// Run a `sys_prg` program for 5 M cycles and return RAM from `at`.
fn ram_after(prg: &[u8], at: usize, n: usize) -> Option<Vec<u8>> {
    let mut m = machine()?;
    m.autostart_like_vice(prg).unwrap();
    m.run_until(5_000_000);
    Some(m.bus.ram[at..at + n].to_vec())
}

/// Bits nothing drives read what the VIC fetched in the first half of that cycle: $DF00
/// (I/O 2, no cartridge) and the upper nibble of colour RAM, 16 reads each, 8 cycles
/// apart, in raster line 100 over text rows of reverse spaces (the VIC fetches $FF there,
/// and between them the sprite pointers and idle bytes: RAM as VICE powers it up, one bit
/// at $07FC flipped at random). Values from the RAM of `x64sc -seed 1` after the run
/// (`-seed 2` gives $FF at the flipped bit's read, as c64run --seed 2 does).
#[test]
fn unconnected_bits_read_the_vics_last_fetch() {
    let mut c = vec![0xa9, 0xa0, 0xa2, 120, 0x9d, 0xc7, 0x04, 0xca, 0xd0, 0xfa]; // reverse spaces, rows 5-7
    c.extend([0x78, 0xad, 0x12, 0xd0, 0xc9, 100, 0xd0, 0xf9]); // SEI, wait for line 100
    for i in 0..16 {
        c.extend(lda(0xdf00));
        c.extend(sta(0xc300 + i));
    }
    for i in 0..16 {
        c.extend(lda(0xd800 + 40 * 12));
        c.extend(sta(0xc310 + i));
    }
    c.push(0x58);
    let Some(ram) = ram_after(&sys_prg(c), 0xc300, 32) else { return };
    let vice = [
        0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0xfe, // $DF00
        0x0e, 0xfe, 0xfe, 0xfe, 0xfe, 0xfe, 0x0e, 0x0e, 0xfe, 0xfe, 0xfe, 0xfe, 0xfe, 0xfe, 0x0e, 0xfe, // $D9E0
    ];
    assert_eq!(ram, vice);
}

/// $D012 sampled every 8 cycles around the end of line 311, 32 frames with the start
/// moved by 0-7 cycles: in line 0's first cycle the counter still reads 311 ($37), as in
/// VICE (the same delay as line 0's raster interrupt).
#[test]
fn line_0_reads_311_in_its_first_cycle() {
    let nop = || vec![0xea];
    let bit = || vec![0x24, 0x02];
    let delays: [Vec<u8>; 8] = [
        vec![],
        [nop(), nop(), nop(), bit()].concat(),
        nop(),
        bit(),
        [nop(), nop()].concat(),
        [nop(), bit()].concat(),
        [nop(), nop(), nop()].concat(),
        [nop(), nop(), bit()].concat(),
    ];
    let mut c = vec![0x78];
    for t in 0..32u16 {
        c.extend([0xad, 0x11, 0xd0, 0x10, 0xfb]); // wait for line >= 256
        c.extend([0xad, 0x12, 0xd0, 0xc9, 0x37, 0xd0, 0xf9]); // line 311
        c.extend(&delays[t as usize % 8]);
        c.extend(vec![0xea; t as usize / 8]);
        for i in 0..8 {
            c.extend(lda(0xd012));
            c.extend(sta(0xc100 + 8 * t + i));
        }
        c.extend([0xad, 0x11, 0xd0, 0x30, 0xfb]); // until line 0 has begun
    }
    c.push(0x58);
    let Some(ram) = ram_after(&sys_prg(c), 0xc100, 256) else { return };
    // VICE 3.10: the bytes that read $00 (line 0); all others read $37
    let zero: [u8; 256] = {
        let rows: [[u8; 16]; 16] = [
            *b"0000001100000011", *b"0000000100000011", *b"0000001100000011", *b"0000000100000011",
            *b"0000000100000011", *b"0000001100000011", *b"0000001100000001", *b"0000001100000111",
            *b"0000001100000111", *b"0000000100000011", *b"0000001100000011", *b"0000011100000111",
            *b"0000000100000111", *b"0000001100000011", *b"0000011100000111", *b"0000001100000011",
        ];
        let mut z = [0u8; 256];
        for (i, b) in rows.iter().flatten().enumerate() {
            z[i] = *b - b'0';
        }
        z
    };
    let vice: Vec<u8> = zero.iter().map(|&z| if z == 1 { 0x00 } else { 0x37 }).collect();
    assert_eq!(ram, vice);
}

/// With no device on the serial bus a line is low exactly when the C64 pulls it: $DD00
/// read after writing nothing, CLK OUT, DATA OUT, both, ATN OUT (VICE with drive 8 off;
/// tests/drive.rs has the same with the drive).
#[test]
fn serial_lines_without_a_drive_follow_the_c64s_own_outputs() {
    let mut c = vec![0xa9, 0x3f];
    c.extend(sta(0xdd02));
    for (i, v) in [0x07u8, 0x17, 0x27, 0x37, 0x0f].into_iter().enumerate() {
        c.extend([0xa9, v]);
        c.extend(sta(0xdd00));
        c.extend([0xea, 0xea]);
        c.extend(lda(0xdd00));
        c.extend(sta(0xc000 + i as u16));
    }
    c.extend([0xa9, 0x07]);
    c.extend(sta(0xdd00));
    let Some(ram) = ram_after(&sys_prg(c), 0xc000, 5) else { return };
    assert_eq!(ram, [0xc7, 0x97, 0x67, 0x37, 0xcf]);
}

/// The TOD program (acme): power-on values of both clocks to $C000; CIA 1 at 50 Hz set
/// to 11:59:58.0 AM and started (with CIA 2, at 60 Hz, from 01:00:00.0); alarm at
/// 12:00:00.5 PM; then for 30 tenths: the latched time (hours first), ICR, CIA 2's
/// tenths, 8 bytes each from $C100. `changed` ($089C) is where a new tenth is seen.
const TOD_PRG: [u8; 210] = [
    0x01, 0x08, 0x0b, 0x08, 0x0a, 0x00, 0x9e, 0x32, 0x30, 0x36, 0x31, 0x00, 0x00, 0x00, 0x78, 0xa9,
    0x7f, 0x8d, 0x0d, 0xdc, 0xad, 0x0d, 0xdc, 0xad, 0x0b, 0xdc, 0x8d, 0x00, 0xc0, 0xad, 0x0a, 0xdc,
    0x8d, 0x01, 0xc0, 0xad, 0x09, 0xdc, 0x8d, 0x02, 0xc0, 0xad, 0x08, 0xdc, 0x8d, 0x03, 0xc0, 0xad,
    0x0b, 0xdd, 0x8d, 0x04, 0xc0, 0xad, 0x0a, 0xdd, 0x8d, 0x05, 0xc0, 0xad, 0x09, 0xdd, 0x8d, 0x06,
    0xc0, 0xad, 0x08, 0xdd, 0x8d, 0x07, 0xc0, 0xad, 0x0e, 0xdc, 0x09, 0x80, 0x8d, 0x0e, 0xdc, 0xad,
    0x0f, 0xdc, 0x29, 0x7f, 0x8d, 0x0f, 0xdc, 0xa9, 0x11, 0x8d, 0x0b, 0xdc, 0xa9, 0x59, 0x8d, 0x0a,
    0xdc, 0xa9, 0x58, 0x8d, 0x09, 0xdc, 0xa9, 0x00, 0x8d, 0x08, 0xdc, 0x8d, 0x08, 0xdd, 0xad, 0x0f,
    0xdc, 0x09, 0x80, 0x8d, 0x0f, 0xdc, 0xa9, 0x92, 0x8d, 0x0b, 0xdc, 0xa9, 0x00, 0x8d, 0x0a, 0xdc,
    0x8d, 0x09, 0xdc, 0xa9, 0x05, 0x8d, 0x08, 0xdc, 0xad, 0x0f, 0xdc, 0x29, 0x7f, 0x8d, 0x0f, 0xdc,
    0xa9, 0x00, 0x85, 0xfb, 0xa0, 0x00, 0xad, 0x08, 0xdc, 0xc5, 0xfb, 0xf0, 0xf9, 0x85, 0xfb, 0xad,
    0x0b, 0xdc, 0x99, 0x00, 0xc1, 0xad, 0x0a, 0xdc, 0x99, 0x01, 0xc1, 0xad, 0x09, 0xdc, 0x99, 0x02,
    0xc1, 0xad, 0x08, 0xdc, 0x99, 0x03, 0xc1, 0xad, 0x0d, 0xdc, 0x99, 0x04, 0xc1, 0xad, 0x08, 0xdd,
    0x99, 0x05, 0xc1, 0x98, 0x18, 0x69, 0x08, 0xa8, 0xc0, 0xf0, 0xd0, 0xca, 0xee, 0x20, 0xd0, 0x4c,
    0xcb, 0x08,
];
/// VICE 3.10: hours, minutes, seconds, tenths, ICR, CIA 2 tenths for each of the 30.
const TOD_RECORDS: [u8; 180] = [
    0x11, 0x59, 0x58, 0x01, 0x01, 0x00,
    0x11, 0x59, 0x58, 0x02, 0x01, 0x01,
    0x11, 0x59, 0x58, 0x03, 0x01, 0x02,
    0x11, 0x59, 0x58, 0x04, 0x01, 0x03,
    0x11, 0x59, 0x58, 0x05, 0x01, 0x04,
    0x11, 0x59, 0x58, 0x06, 0x01, 0x05,
    0x11, 0x59, 0x58, 0x07, 0x01, 0x05,
    0x11, 0x59, 0x58, 0x08, 0x01, 0x06,
    0x11, 0x59, 0x58, 0x09, 0x01, 0x07,
    0x11, 0x59, 0x59, 0x00, 0x01, 0x08,
    0x11, 0x59, 0x59, 0x01, 0x01, 0x09,
    0x11, 0x59, 0x59, 0x02, 0x01, 0x00,
    0x11, 0x59, 0x59, 0x03, 0x01, 0x00,
    0x11, 0x59, 0x59, 0x04, 0x01, 0x01,
    0x11, 0x59, 0x59, 0x05, 0x01, 0x02,
    0x11, 0x59, 0x59, 0x06, 0x01, 0x03,
    0x11, 0x59, 0x59, 0x07, 0x01, 0x04,
    0x11, 0x59, 0x59, 0x08, 0x01, 0x05,
    0x11, 0x59, 0x59, 0x09, 0x01, 0x05,
    0x92, 0x00, 0x00, 0x00, 0x01, 0x06,
    0x92, 0x00, 0x00, 0x01, 0x01, 0x07,
    0x92, 0x00, 0x00, 0x02, 0x01, 0x08,
    0x92, 0x00, 0x00, 0x03, 0x01, 0x09,
    0x92, 0x00, 0x00, 0x04, 0x01, 0x00,
    0x92, 0x00, 0x00, 0x05, 0x05, 0x00,
    0x92, 0x00, 0x00, 0x06, 0x01, 0x01,
    0x92, 0x00, 0x00, 0x07, 0x01, 0x02,
    0x92, 0x00, 0x00, 0x08, 0x01, 0x03,
    0x92, 0x00, 0x00, 0x09, 0x01, 0x04,
    0x92, 0x00, 0x01, 0x00, 0x01, 0x05,
];

/// The time-of-day clocks as VICE 3.10 runs them: powered up stopped at 01:00:00.0, a
/// tenth every 5 mains ticks (CRA bit 7) or 6, 11:59:59.9 AM to 12:00:00.0 PM, the
/// latch, the alarm (ICR bit 2 at 12:00:00.5), all as VICE's RAM after the run. The
/// tenths come within one poll loop (10 cycles) of `x64sc -seed 1`: VICE jitters every
/// mains tick by 0-3 cycles from its random numbers, which r65 draws as VICE does, but
/// where CIA 1 and CIA 2 tick in the same cycle (once a second at least) VICE takes them
/// in the order of its alarm table, which r65 does not keep (CIA 1 first). VICE -seed 1:
/// first tenth seen at 3,054,376, the last at 5,911,813; 23 of the 30 at the same cycle.
#[test]
fn tod_clocks_count_latch_and_alarm_as_vices() {
    let Some(mut m) = machine() else { return };
    m.watch = vec![0x089c];
    m.autostart_like_vice(&TOD_PRG).unwrap();
    m.run_until(7_000_000);
    assert_eq!(m.bus.ram[0xc000..0xc008], [0x01, 0, 0, 0, 0x01, 0, 0, 0], "power-on");
    let recs: Vec<u8> = (0..30).flat_map(|k| m.bus.ram[0xc100 + 8 * k..0xc106 + 8 * k].to_vec()).collect();
    assert_eq!(recs, TOD_RECORDS);
    let seen: Vec<u64> = m.hits.iter().map(|h| h.clock).collect();
    assert_eq!(seen.len(), 30);
    // VICE -seed 1 (tools/vice-trace.sh ... 7000000 089c), and r65: the same but for the
    // seven tenths where the two CIAs tick in one cycle
    const VICE: [u64; 30] = [
        3054376, 3152923, 3251447, 3349984, 3448508, 3547045, 3645569, 3744106, 3842640, 3941176, 4039700, 4138237,
        4236771, 4335308, 4433832, 4532368, 4630892, 4729429, 4827963, 4926500, 5025024, 5123560, 5222084, 5320631,
        5419155, 5517692, 5616216, 5714752, 5813276, 5911813,
    ];
    const R65: [u64; 30] = [
        3054386, 3152923, 3251447, 3349984, 3448508, 3547045, 3645569, 3744116, 3842640, 3941176, 4039700, 4138247,
        4236771, 4335308, 4433832, 4532368, 4630892, 4729439, 4827963, 4926500, 5025024, 5123560, 5222084, 5320621,
        5419145, 5517682, 5616216, 5714752, 5813276, 5911813,
    ];
    assert_eq!(seen, R65);
    assert_eq!(VICE.iter().zip(&R65).filter(|(v, r)| v == r).count(), 23);
    assert!(VICE.iter().zip(&R65).all(|(&v, &r)| v.abs_diff(r) <= 10));
}

/// The RAM at power-on as VICE 3.10 makes it (`ram_init`): `00 00 FF FF FF FF 00 00`,
/// inverted every 16 KB, with about one bit in a thousand flipped at random. With the
/// same seed r65 draws VICE's random numbers in VICE's order, so the RAM is byte for byte
/// that of `x64sc -seed N` (dumped at clock 10, before the KERNAL writes anything).
#[test]
fn ram_powers_up_as_vices_for_the_same_seed() {
    let fnv = |d: &[u8]| d.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    let roms = || Roms::new(&[0; 8192], &[0; 8192], &[0; 4096]).unwrap();
    for (seed, vice) in [(1, 0x8aa9_6df2_d356_7fefu64), (12345, 0x4c17_d3c9_c675_eeb8)] {
        let m = C64::with_seed(roms(), seed);
        assert_eq!(fnv(&m.bus.ram[..]), vice, "seed {seed}");
    }
    assert_eq!(C64::new(roms()).bus.ram, C64::with_seed(roms(), 1).bus.ram);
}

/// Where `-seed` stands on VICE's command line matters: right after `-default` (or before
/// it) VICE powers up with another RAM than with any option in between, although the seed is
/// the same. r65's `--seed 1` is `x64sc -default -warp -seed 1` (or `-sound -seed 1`; any
/// option between), so recipes put one there. Both RAMs recorded at VICE's first instruction.
#[test]
fn ram_at_power_on_is_vices_with_an_option_between_default_and_seed() {
    let ram = |text: &str| -> Vec<u8> {
        // the fill pattern, then the bytes the file lists
        let mut ram = vec![0u8; 0x10000];
        for (a, b) in ram.iter_mut().enumerate() {
            let v = if ((a + 2) / 4) & 1 != 0 { 0xff } else { 0 };
            *b = if (a / 16384) & 1 != 0 { v ^ 0xff } else { v };
        }
        for l in text.lines().filter(|l| !l.starts_with('#')) {
            let (a, v) = l.split_once(' ').unwrap();
            ram[usize::from_str_radix(a, 16).unwrap()] = u8::from_str_radix(v, 16).unwrap();
        }
        ram
    };
    let roms = Roms::new(&[0; 8192], &[0; 8192], &[0; 4096]).unwrap();
    let ours = C64::with_seed(roms, 1).bus.ram.to_vec();
    let good = ram(include_str!("data/vice/poweron_seed1.txt"));
    let after_default = ram(include_str!("data/vice/poweron_seed1_after_default.txt"));
    if let Some(a) = (0..0x10000).find(|&a| ours[a] != good[a]) {
        panic!("${a:04x}: r65 {:02x}, x64sc -default -warp -seed 1 {:02x}", ours[a], good[a]);
    }
    let differ = (0..0x10000).filter(|&a| ours[a] != after_default[a]).count();
    assert!(differ > 900, "x64sc -default -seed 1 differs in {differ} bytes only");
}

/// Port bits 6 and 7 hold their level as a charge once they are inputs, and VICE lets it
/// leak away after 350,000 cycles plus a random fifth more. The program charges both
/// (written 1 as outputs), makes them inputs and counts 17-cycle polls until the first
/// bit reads 0, then 15-cycle polls until the second does. With seed 3 c64run's draws
/// match `x64sc -seed 3` up to that moment: the counts and which bit leaks first are
/// VICE's. (With seeds 1 and 2 they are not: by then each CIA has drawn for some 150
/// TOD ticks, and where both tick in the same cycle VICE takes them in the order of its
/// alarm table, which r65 does not keep.)
const PORT_PRG: [u8; 100] = [
    0x01, 0x08, 0x0b, 0x08, 0x0a, 0x00, 0x9e, 0x32, 0x30, 0x36, 0x31, 0x00, 0x00, 0x00, 0x78, 0xa9, 0xf7, 0x85, 0x01,
    0xa9, 0xef, 0x85, 0x00, 0xa9, 0xf7, 0x85, 0x01, 0xa9, 0x2f, 0x85, 0x00, 0xa9, 0x00, 0x85, 0xfb, 0x85, 0xfc, 0x85,
    0xfd, 0x85, 0xfe, 0xa5, 0x01, 0x29, 0xc0, 0xc9, 0xc0, 0xd0, 0x09, 0xe6, 0xfb, 0xd0, 0xf4, 0xe6, 0xfc, 0x4c, 0x28,
    0x08, 0x8d, 0x02, 0xc0, 0xa5, 0x01, 0x29, 0xc0, 0xf0, 0x09, 0xe6, 0xfd, 0xd0, 0xf6, 0xe6, 0xfe, 0x4c, 0x3c, 0x08,
    0xa5, 0xfb, 0x8d, 0x00, 0xc0, 0xa5, 0xfc, 0x8d, 0x01, 0xc0, 0xa5, 0xfd, 0x8d, 0x03, 0xc0, 0xa5, 0xfe, 0x8d, 0x04,
    0xc0, 0x58, 0x4c, 0x60, 0x08,
];

#[test]
fn floating_port_bits_leak_as_vices_for_the_same_seed() {
    let Some(roms) = common::roms() else { return };
    let mut m = C64::with_seed(roms, 3);
    m.cpu.real_chip = true;
    m.autostart_like_vice(&PORT_PRG).unwrap();
    m.run_until(6_000_000);
    // 19,674 polls with both charged, then bit 6 has leaked; bit 7 lasts 1,290 polls more
    assert_eq!(m.bus.ram[0xc000..0xc005], [0xda, 0x4c, 0x80, 0x0a, 0x05]);
}

/// A JAM stops the CPU, not the machine: VICE with `-console` shows no JAM dialog and runs
/// on to `-limitcycles`, the VIC drawing frames. The program waits for raster line 100,
/// turns the border red and jams in that line; 125,628 cycles later (six frames) the
/// whole border is red in VICE's `-exitscreenshot` (compared pixel for pixel with
/// tools/vice-compare.sh when this was written: 0 pixels differ). c64run once stopped at
/// the JAM and showed the frame half drawn.
#[test]
fn a_jammed_cpu_leaves_the_vic_running() {
    let Some(mut m) = machine() else { return };
    let mut prg = sys_prg(vec![]);
    prg.truncate(prg.len() - 3); // no endless loop: the JAM ends the program
    prg.extend([0x78, 0xad, 0x12, 0xd0, 0xc9, 100, 0xd0, 0xf9, 0xa9, 2, 0x8d, 0x20, 0xd0, 0x02]);
    m.autostart_like_vice(&prg).unwrap();
    while !m.cpu.jammed && m.bus.clock < 4_000_000 {
        m.step();
    }
    assert_eq!((m.bus.clock, m.bus.line), (2_974_372, 100));
    m.run_until(3_100_000);
    m.bus.draw();
    let pic = m.bus.picture();
    let border = |y: usize| pic[y * PIC_W..(y + 1) * PIC_W].iter().all(|&c| c & 15 == 2);
    assert!(border(0) && border(PIC_H - 1), "the border is red from top to bottom");
    assert_eq!(picture_hash(&mut m), 0x7268_6639_9250_2095);
}

/// tests/data/vice/collide.asm: two one-pixel sprites collide with each other and the
/// foreground in the draw of one cycle; $D01F (collide_sb) or $D01E (collide_ss) is read on
/// that line one cycle later each frame, then the other register, then the first again
/// (A at the three stores: VICE's monitor, recorded). VICE sets the bits as it draws the
/// pixels and clears a register after the next cycle's draw.
#[test]
fn collisions_show_as_the_pixels_are_drawn_as_in_vice() {
    let cases: [(&str, &[u8], &str); 2] = [
        ("$D01F", include_bytes!("data/vice/collide_sb.prg"), include_str!("data/vice/collide_sb_trace.txt")),
        ("$D01E", include_bytes!("data/vice/collide_ss.prg"), include_str!("data/vice/collide_ss_trace.txt")),
    ];
    for (name, prg, vice) in cases {
        let Some(mut m) = machine() else { return };
        // pc, clock, raster line, cycle, A
        type Row = (u16, u64, u16, u8, u8);
        let vice: Vec<Row> = vice
            .lines()
            .map(|l| l.split(' ').collect::<Vec<_>>())
            .map(|f| {
                let hex = |s: &str| u16::from_str_radix(s, 16).unwrap();
                (hex(f[0]), f[1].parse().unwrap(), f[2].parse().unwrap(), f[3].parse().unwrap(), hex(f[4]) as u8)
            })
            .collect();
        m.watch = vec![0x0a45, 0x0a8c, 0x0ad3];
        m.autostart_like_vice(prg).unwrap();
        m.run_until(8_000_000);
        let ours: Vec<Row> = m.hits.iter().map(|h| (h.pc, h.clock, h.line, h.cycle, h.a)).collect();
        if let Some(n) = (0..vice.len().min(ours.len())).find(|&n| vice[n] != ours[n]) {
            panic!("{name}: hit {n} is {:?}, VICE {:?} (pc, clock, line, cycle, A)", ours[n], vice[n]);
        }
        assert_eq!(ours.len(), vice.len(), "{name}");
        // the sweep has to cover a read that sees the collision before the line ends, and
        // one in the cycle before its draw, which loses it
        let frames: Vec<&[Row]> = ours.chunks(3).collect();
        let lines: Vec<_> = m.hits.chunks(3).map(|f| f[0].line).collect();
        assert!(frames.iter().zip(&lines).any(|(f, &l)| l == 137 && f[0].4 != 0), "{name}: no read sees it mid-line");
        assert!(frames.iter().any(|f| f.len() == 3 && f[0].4 == 0 && f[2].4 == 0), "{name}: no read loses it");
    }
}

/// tests/data/vice/rasteredge.asm: the compare is an edge (VICE's `raster_irq_triggered`).
/// A compare that matched up to a write of the next line's number in the line's last
/// cycle gives no interrupt on that next line (part 1, swept over the cycles); one that
/// stops matching for a cycle and matches again gives a second one (part 2). Every
/// entry to both handlers at VICE's clock (x64sc `trace exec`).
#[test]
fn raster_compare_is_an_edge_as_in_vice() {
    let Some(mut m) = machine() else { return };
    let vice: Vec<(u16, u64)> = include_str!("data/vice/rasteredge_trace.txt")
        .lines()
        .map(|l| l.split_once(' ').unwrap())
        .map(|(pc, clock)| (u16::from_str_radix(pc, 16).unwrap(), clock.parse().unwrap()))
        .collect();
    m.watch = vec![0x0ad2, 0x0ada];
    m.autostart_like_vice(include_bytes!("data/vice/rasteredge.prg")).unwrap();
    m.run_until(4_500_000);
    let ours: Vec<(u16, u64)> = m.hits.iter().map(|h| (h.pc, h.clock)).collect();
    assert_eq!(ours, vice);
    // part 1 missed one frame (the write in the last cycle), part 2 none
    let count = |pc| vice.iter().filter(|h| h.0 == pc).count();
    assert_eq!((count(0x0ad2), count(0x0ada)), (76, 77));
}

/// tests/data/vice/rastercmp.asm: $D012 is written with the line the beam is on, one
/// cycle later each frame across 64 cycles, interrupts on; then a pending compare is
/// acknowledged at a sweeping cycle. rastercmp311.asm does the first part on line 311.
/// VICE compares once per cycle from the cycle after the write: a write in a line's last
/// cycle meets the next line and triggers nothing, except on line 311, whose next cycle
/// (line 0's first) still reads 311. Every entry to the write, the IRQ handler and the
/// acknowledge's handler at VICE's clock (x64sc, recorded with `trace exec`).
#[test]
fn raster_compare_written_for_the_current_line_triggers_as_in_vice() {
    let cases: [(&str, &[u8], &str); 2] = [
        ("lines 68 and 73", include_bytes!("data/vice/rastercmp.prg"), include_str!("data/vice/rastercmp_trace.txt")),
        ("line 311", include_bytes!("data/vice/rastercmp311.prg"), include_str!("data/vice/rastercmp311_trace.txt")),
    ];
    for (name, prg, vice) in cases {
        let Some(mut m) = machine() else { return };
        let vice: Vec<(u16, u64)> = vice
            .lines()
            .map(|l| l.split_once(' ').unwrap())
            .map(|(pc, clock)| (u16::from_str_radix(pc, 16).unwrap(), clock.parse().unwrap()))
            .collect();
        m.watch = vec![0x0a54, 0x0a8d, 0x0b6a];
        m.autostart_like_vice(prg).unwrap();
        m.run_until(6_000_000);
        let ours: Vec<(u16, u64)> = m.hits.iter().map(|h| (h.pc, h.clock)).collect();
        if let Some(n) = (0..vice.len().min(ours.len())).find(|&n| vice[n] != ours[n]) {
            panic!("{name}: hit {n} is ${:04x} at {}, VICE ${:04x} at {}", ours[n].0, ours[n].1, vice[n].0, vice[n].1);
        }
        assert_eq!(ours.len(), vice.len(), "{name}");
        // the sweep has to cover the cycle in question
        let writes_in_last_cycle = m.hits.iter().filter(|h| h.pc == 0x0a54 && h.cycle == 59).count();
        assert!(writes_in_last_cycle >= 1, "{name}: no write in the line's last cycle");
    }
}

/// tests/data/vice/two_irqs_stall.asm: a timer's and a raster interrupt that begin in the same
/// stall of the CPU. VICE notes the timer's only after the stall, so the raster's later start
/// counts. The clock, the PC and the sum of the interrupted addresses ($04-$05) after
/// 2,600,000 instructions, from VICE's monitor, for three places of the timer.
#[test]
fn two_interrupts_in_one_stall() {
    for (place, clock, pc, sum) in [(5, 7_980_016, 0x087d, 0x7eab), (7, 7_980_023, 0x087f, 0x7e10), (8, 7_980_045, 0x0881, 0x7e0a)] {
        let Some(mut m) = machine() else { return };
        let mut prg = include_bytes!("data/vice/two_irqs_stall.prg").to_vec();
        assert_eq!(prg[104..106], [0xa2, 7]); // LDX #7
        prg[105] = place;
        m.autostart_like_vice(&prg).unwrap();
        while m.instructions < 2_600_000 {
            m.step();
        }
        let got = m.bus.ram[4] as u32 | (m.bus.ram[5] as u32) << 8;
        assert_eq!((m.bus.clock, m.cpu.pc, got), (clock, pc, sum), "place {place}");
    }
}
