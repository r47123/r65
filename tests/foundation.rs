//! The pieces other tools stand on: call one routine, run for a length, the write log,
//! states as data, scripts that wait. The machine tests need the C64 ROMs (`Roms::find`)
//! and skip without them, those with a drive its ROM too.

use r65::c64::{Roms, C64, CYCLES_PER_FRAME};
use r65::input::Script;
use r65::{CallError, Mpu};

// ------------------------------------------------------------------ Mpu::call

/// Call `code` at $1000 with `sub` at $2000, in both CPU modes.
fn call(code: &[u8], sub: &[u8], max: u64) -> Vec<(Result<u64, CallError>, Mpu)> {
    [false, true]
        .map(|real| {
            let mut mem = Box::new([0u8; 0x10000]);
            mem[0x1000..0x1000 + code.len()].copy_from_slice(code);
            mem[0x2000..0x2000 + sub.len()].copy_from_slice(sub);
            let mut cpu = Mpu::new(&mut *mem);
            cpu.real_chip = real;
            cpu.pc = 0x4321;
            let r = cpu.call(&mut *mem, 0x1000, max);
            (r, cpu)
        })
        .into()
}

fn both(code: &[u8], sub: &[u8], max: u64, want: Result<u64, CallError>) {
    for (r, cpu) in call(code, sub, max) {
        assert_eq!(r, want, "real_chip {}, code {code:02x?}", cpu.real_chip);
        if r.is_ok() {
            assert_eq!((cpu.pc, cpu.sp), (0x4321, 0xff));
        }
    }
}

#[test]
fn call_counts_a_routine() {
    both(&[0x60], &[], 6, Ok(6));
    both(&[0x60], &[], 5, Err(CallError::Timeout { pc: 0x4321 }));
    // LDX #3; loop DEX; BNE loop; RTS
    both(&[0xa2, 3, 0xca, 0xd0, 0xfd, 0x60], &[], 100, Ok(2 + 3 * 2 + 2 * 3 + 2 + 6));
    // JSR $2000; RTS with an RTS there
    both(&[0x20, 0x00, 0x20, 0x60], &[0x60], 100, Ok(18));
    // recursion: DEX; BEQ +3; JSR $1000; RTS with X = 0 at the start: 256 deep overruns the
    // stack page and never comes home
    assert!(call(&[0xca, 0xf0, 3, 0x20, 0x00, 0x10, 0x60], &[], 100_000).iter().all(|(r, _)| r.is_err()));
    // LDX #20 first, then recursion from $2000: 20 deep, fine
    let deep = call(&[0xa2, 20, 0x20, 0x00, 0x20, 0x60], &[0xca, 0xf0, 3, 0x20, 0x00, 0x20, 0x60], 10_000);
    assert!(deep.iter().all(|(r, _)| r.is_ok()), "{:?}", deep[0].0);
}

#[test]
fn call_tells_a_pulled_return_address() {
    // PLA; PLA; JMP to itself (would hang): the first PLA is named
    let hang = [0x68, 0x68, 0x4c, 0x02, 0x10];
    both(&hang, &[], 1000, Err(CallError::PulledReturn { pc: 0x1000 }));
    // PLA; PLA; RTS: leaves for the caller's caller
    both(&[0x68, 0x68, 0x60], &[], 1000, Err(CallError::PulledReturn { pc: 0x1000 }));
    // PLA; RTS
    both(&[0xea, 0x68, 0x60], &[], 1000, Err(CallError::PulledReturn { pc: 0x1001 }));
    // a nested routine that drops only its own address goes back one level further: fine
    both(&[0x20, 0x00, 0x20, 0x00], &[0x68, 0x68, 0x60], 1000, Ok(6 + 4 + 4 + 6));
    // a nested one that drops both
    both(&[0x20, 0x00, 0x20, 0x60], &[0x68, 0x68, 0x68, 0x68, 0x60], 1000, Err(CallError::PulledReturn { pc: 0x2002 }));
    // PHA; RTS: a wrong address made of its own byte
    both(&[0x48, 0x60], &[], 1000, Err(CallError::PulledReturn { pc: 0x1001 }));
    // RTI instead of RTS
    both(&[0x40], &[], 1000, Err(CallError::PulledReturn { pc: 0x1000 }));
    // TSX; INC $0101,X; RTS: the address changed in place
    both(&[0xba, 0xfe, 0x01, 0x01, 0x60], &[], 1000, Err(CallError::PulledReturn { pc: 0x1004 }));
}

#[test]
fn call_allows_what_comes_home() {
    // TAY; TAX as is; PLA; TAX; PLA; TAY; … TYA; PHA; TXA; PHA; RTS: pulled and put back
    both(&[0x68, 0xaa, 0x68, 0xa8, 0x98, 0x48, 0x8a, 0x48, 0x60], &[], 1000, Ok(4 + 2 + 4 + 2 + 2 + 3 + 2 + 3 + 6));
    // the same with a call in between (a routine that reads what stands behind its JSR)
    let r = call(&[0x68, 0xaa, 0x68, 0xa8, 0x20, 0, 0x20, 0x98, 0x48, 0x8a, 0x48, 0x60], &[0x60], 1000);
    assert!(r.iter().all(|(r, _)| *r == Ok(40)), "{:?}", r[0].0);
    // a jump through RTS: LDA #$1f; PHA; LDA #$ff; PHA; RTS to $2000: RTS
    both(&[0xa9, 0x1f, 0x48, 0xa9, 0xff, 0x48, 0x60], &[0x60], 1000, Ok(22));
    // TSX; STX $10; LDX #$40; TXS; JSR $2000; LDX $10; TXS; RTS: another stack for a while
    let own = [0xba, 0x86, 0x10, 0xa2, 0x40, 0x9a, 0x20, 0, 0x20, 0xa6, 0x10, 0x9a, 0x60];
    assert!(call(&own, &[0x60], 1000).iter().all(|(r, _)| r.is_ok()));
    // … and one above the return address (stack pointer at $FF)
    let mut high = own;
    high[4] = 0xff;
    let r = call(&high, &[0x60], 1000);
    assert!(matches!(r[1].0, Err(CallError::PulledReturn { .. } | CallError::Timeout { .. })), "it overwrote its own way home: {:?}", r[1].0);
}

#[test]
fn call_tells_a_jam_and_never_hangs() {
    let r = call(&[0xea, 0x02], &[], 1000);
    assert_eq!(r[1].0, Err(CallError::Jam { pc: 0x1001 }));
    // py65's core takes $02 as a NOP of no cycles, then BRKs for ever through $0000; and a
    // ring of $02s alone would take no time at all
    assert!(r[0].0.is_err());
    let mut mem = Box::new([0x02u8; 0x10000]);
    let mut cpu = Mpu::new(&mut *mem);
    assert!(matches!(cpu.call(&mut *mem, 0x1000, 5000), Err(CallError::Timeout { .. })));
    // a jammed CPU stays jammed
    let (_, mut cpu) = call(&[0x02], &[], 100).pop().unwrap();
    let mut mem = Box::new([0x60u8; 0x10000]);
    assert!(matches!(cpu.call(&mut *mem, 0x1000, 100), Err(CallError::Jam { .. })));
}

// ------------------------------------------------------------------ the machine

fn machine() -> Option<C64> {
    match Roms::find() {
        Ok(r) => Some(C64::new(r)),
        Err(e) => {
            eprintln!("skipped: {e}");
            None
        }
    }
}

/// A PRG at $0801 with `SYS 2064` and `code` at $0810.
fn prg(code: &[u8]) -> Vec<u8> {
    let mut p = vec![0x01, 0x08, 0x0b, 0x08, 0x0a, 0x00, 0x9e, b'2', b'0', b'6', b'4', 0, 0, 0];
    p.resize(2 + 0x0f, 0);
    p.extend_from_slice(code);
    p
}

/// SEI; loop: wait for line $80 (LDA $D012; CMP #$80; BNE); INC $D020; INC $0400;
/// LDA $DC00; STA $0401; LDA #$34; STA $01; INC $D020; LDA #$37; STA $01; wait for line
/// $81 …; JMP loop. The loop's top is $0811, the once-per-frame place $0818.
const PROGRAM: &[u8] = &[
    0x78, 0xad, 0x12, 0xd0, 0xc9, 0x80, 0xd0, 0xf9, // $0810 sei, $0811 the wait
    0xee, 0x20, 0xd0, 0xee, 0x00, 0x04, // $0818
    0xad, 0x00, 0xdc, 0x8d, 0x01, 0x04, // $081e
    0xa9, 0x34, 0x85, 0x01, 0xee, 0x20, 0xd0, 0xa9, 0x37, 0x85, 0x01, // $0824
    0xad, 0x12, 0xd0, 0xc9, 0x80, 0xf0, 0xf9, // $082f
    0x4c, 0x11, 0x08, // $0836
];

fn running() -> Option<C64> {
    let mut m = machine()?;
    m.autostart(&prg(PROGRAM)).unwrap();
    m.run_until_pc(0x0810, m.bus.clock + 100 * CYCLES_PER_FRAME).unwrap();
    Some(m)
}

#[test]
fn run_for_and_to_the_next_visit() {
    let Some(mut m) = running() else { return };
    let c = m.bus.clock;
    m.run_for(1000);
    assert!((c + 1000..c + 1010).contains(&m.bus.clock));
    m.run_to_next(0x0818, 2 * CYCLES_PER_FRAME).unwrap();
    for _ in 0..5 {
        let (c, n) = (m.bus.clock, m.bus.ram[0x400]);
        m.run_to_next(0x0818, 2 * CYCLES_PER_FRAME).unwrap();
        assert!(m.bus.clock.abs_diff(c + CYCLES_PER_FRAME) < 20);
        assert_eq!(m.bus.ram[0x400], n.wrapping_add(1));
    }
    assert!(m.run_to_next(0x0818, CYCLES_PER_FRAME / 2).is_err());
}

#[test]
fn the_write_log_tells_chips_from_the_ram_below() {
    let Some(mut m) = running() else { return };
    let mut plain = m.clone();
    m.log_writes(0xd020, 1);
    m.log_writes(0x0400, 2);
    m.bus.ram[0xd020] = 7;
    plain.bus.ram[0xd020] = 7;
    m.run_to_next(0x0824, 2 * CYCLES_PER_FRAME).unwrap();
    m.run_to_next(0x082f, CYCLES_PER_FRAME).unwrap();
    let old = plain.bus.vic[0x20];
    let shown = plain.bus.ram[0x400];
    let w = m.take_writes();
    let got: Vec<_> = w.iter().map(|w| (w.pc, w.addr, w.old, w.new, w.io)).collect();
    // INC writes the old value first, as the chip does ($D020 reads with its upper bits set)
    let up = (old | 0xf0).wrapping_add(1);
    let stored = m.bus.ram[0x401];
    assert_eq!(
        got,
        [
            (0x0818, 0xd020, old, old | 0xf0, true),
            (0x0818, 0xd020, old | 0xf0, up, true),
            (0x081b, 0x0400, shown, shown, false),
            (0x081b, 0x0400, shown, shown.wrapping_add(1), false),
            (0x0821, 0x0401, plain.bus.ram[0x401], stored, false),
            (0x0828, 0xd020, 7, 7, false),
            (0x0828, 0xd020, 7, 8, false),
        ]
    );
    assert!(w.windows(2).all(|w| w[0].clock < w[1].clock));
    assert!(w.iter().all(|w| w.line == 0x80 && (w.frame * CYCLES_PER_FRAME + 0x80 * 63 + w.cycle as u64) == w.clock), "{w:?}");
    assert!(m.take_writes().is_empty());
    // the log changes nothing
    m.run_until(m.bus.clock + 100_000);
    plain.run_until(m.bus.clock);
    assert_eq!(m.state_diff(&mut plain), []);
}

/// The old value of a write is what the chip held, also where a read would show something
/// else (the SID's registers cannot be read, a CIA latch is not its counter).
#[test]
fn the_write_log_knows_what_the_chips_held() {
    let Some(mut m) = running() else { return };
    // SEI; LDA #$0F; STA $D418; LDA #$0A; STA $D418; LDA #$7F; STA $DC02; LDA #$FF; STA $DC02;
    // LDA #$36; STA $01; LDA #$37; STA $01; JMP *
    let code = [
        0x78, 0xa9, 0x0f, 0x8d, 0x18, 0xd4, 0xa9, 0x0a, 0x8d, 0x18, 0xd4, 0xa9, 0x7f, 0x8d, 0x02, 0xdc, 0xa9, 0xff,
        0x8d, 0x02, 0xdc, 0xa9, 0x36, 0x85, 0x01, 0xa9, 0x37, 0x85, 0x01, 0x4c, 0x1d, 0xc0,
    ];
    m.bus.ram[0xc000..0xc000 + code.len()].copy_from_slice(&code);
    m.cpu.pc = 0xc000;
    for a in [0x0001, 0xd418, 0xdc02] {
        m.log_writes(a, 1);
    }
    m.run_to_next(0xc01d, CYCLES_PER_FRAME).unwrap();
    let got: Vec<_> = m.take_writes().iter().map(|w| (w.pc, w.addr, w.old, w.new, w.io)).collect();
    assert_eq!(got[1..], [
        (0xc008, 0xd418, 0x0f, 0x0a, true),
        (0xc00d, 0xdc02, 0xff, 0x7f, true),
        (0xc012, 0xdc02, 0x7f, 0xff, true),
        (0xc017, 0x0001, 0x37, 0x36, true),
        (0xc01b, 0x0001, 0x36, 0x37, true),
    ]);
}

// ------------------------------------------------------------------ states

/// The two seen from outside, not through the list of fields that `state_diff` and
/// `save_state` share: the lines drawn right after the start, a frame of sound, the RAM.
fn looks_and_sounds_the_same(mut m: C64, mut n: C64, what: &str) {
    m.bus.sid.start_audio(48_000);
    n.bus.sid.start_audio(48_000);
    let from = m.bus.clock;
    for after in [70, 300, 1_000, 4_000, 10_000, 21_000] {
        for x in [&mut m, &mut n] {
            x.run_until(from + after);
            x.bus.draw();
        }
        assert_eq!((m.cpu.pc, m.bus.clock), (n.cpu.pc, n.bus.clock), "{what} + {after}");
        assert!(m.bus.picture() == n.bus.picture(), "{what} + {after}: the picture");
        assert!(m.bus.ram == n.bus.ram, "{what} + {after}: the RAM");
    }
    m.state_hash(); // brings the SID up to the clock
    n.state_hash();
    let (a, b) = (m.bus.sid.audio.unwrap().samples, n.bus.sid.audio.unwrap().samples);
    assert!(a.len() > 1_000 && a == b, "{what}: the sound");
}

/// Save `m`, load it, and run both on for `cycles`: equal at the start, at a few points and
/// at the end, down to the saved bytes.
fn runs_on_the_same(m: &mut C64, cycles: u64, what: &str) {
    let bytes = m.save_state();
    let mut n = C64::load_state(&bytes, Roms::find().unwrap()).unwrap();
    assert!(n.save_state() == bytes, "{what}: saved again it is the same");
    looks_and_sounds_the_same(m.clone(), n.clone(), what);
    let mut m = m.clone();
    for k in 1..=4 {
        let at = m.bus.clock + cycles / 4;
        m.run_until(at);
        n.run_until(at);
        assert_eq!(m.state_diff(&mut n), [], "{what}: part {k}");
        assert_eq!(m.state_hash(), n.state_hash(), "{what}");
        assert!(m.save_state() == n.save_state(), "{what}: also what only tools count");
        m.bus.draw();
        n.bus.draw();
        assert!(m.bus.picture() == n.bus.picture(), "{what}: the picture");
    }
}

#[test]
fn a_loaded_state_runs_on_the_same_from_anywhere_in_a_frame() {
    let Some(mut m) = running() else { return };
    // sprites, a badline mode, collisions, an open timer and a sounding voice
    m.bus.ram[0x07f8..0x0800].fill(0x0d);
    m.bus.ram[0x0340..0x0380].fill(0xa5);
    use r65::Bus;
    for (a, v) in [(0xd015, 0xff), (0xd000, 100), (0xd001, 130), (0xd002, 104), (0xd003, 131), (0xd01a, 0x06), (0xdc05, 0x02)] {
        m.bus.write(a, v);
    }
    for (a, v) in [(0xdc0e, 0x01), (0xd418, 0x0f), (0xd401, 0x10), (0xd405, 0x88), (0xd406, 0xa8), (0xd404, 0x81)] {
        m.bus.write(a, v);
    }
    // no two neighbouring cells alike on the screen
    for i in 0..1000 {
        m.bus.ram[0x0400 + i] = (i * 7 + i / 40) as u8;
    }
    // 0, 1009, 2018 … cycles on: all over the frame, and at any place of an instruction row
    for k in 0..25 {
        let what = format!("start {k}, line {}", m.bus.line);
        if k % 2 == 1 {
            m.state_hash(); // the SID, which runs behind until somebody looks, up to the clock
        }
        runs_on_the_same(&mut m, 3 * CYCLES_PER_FRAME, &what);
        m.run_for(1009);
    }
}

/// A formatted disk with the file A (1500 bytes to $4000).
fn disk() -> r65::gcr::GcrDisk {
    let mut img = r65::gcr::format_d64(b"test", *b"65");
    let mut file = vec![0x00, 0x40];
    file.extend((0..1500).map(|i| (i * 7 + i / 254) as u8));
    r65::gcr::add_prg(&mut img, b"A", &file).unwrap();
    r65::gcr::GcrDisk::from_d64(&img).unwrap()
}

#[test]
fn a_loaded_state_runs_on_the_same_with_the_drive_busy() {
    let Some(mut m) = machine() else { return };
    let Ok(rom) = r65::drive1541::find_rom() else {
        eprintln!("skipped: no 1541 ROM");
        return;
    };
    m.attach_drive(&rom, Some(disk())).unwrap();
    m.boot().unwrap();
    m.type_text(b"LOAD\"A\",8,1\r").unwrap();
    let from = m.bus.clock;
    let mut led = 0;
    for _ in 0..12 {
        led += m.bus.drive.as_ref().unwrap().bus.m.led as u32;
        let what = format!("LOAD + {}", m.bus.clock - from);
        runs_on_the_same(&mut m, 200_000, &what);
        m.run_for(611_113);
    }
    assert!(led > 0);
    assert_eq!(m.bus.ram[0x4000 + 300], (300 * 7 + 1) as u8, "the LOAD came to its second sector");
    // and through a SAVE, the head writing
    m.run_until(from + 12_000_000);
    m.type_text(b"SAVE\"B\",8\r").unwrap();
    let mut wrote = false;
    for k in 0..12 {
        runs_on_the_same(&mut m, 200_000, &format!("SAVE {k}"));
        m.run_for(250_007);
        // looked at in a copy: `disk` decodes the written tracks
        wrote |= m.clone().bus.drive.as_mut().unwrap().disk().unwrap().image != disk().image;
    }
    assert!(wrote, "the SAVE wrote");
    let bytes = m.save_state();
    assert!(C64::load_state_with(&bytes, Roms::find().unwrap(), &[0; 0x4000]).is_err_and(|e| e.contains("1541 ROM")));
}

#[test]
fn differences_are_named() {
    let Some(mut m) = running() else { return };
    let mut n = m.clone();
    assert_eq!(m.state_diff(&mut n), []);
    let h = m.state_hash();
    n.bus.ram[0x400] ^= 0x21;
    n.bus.ram[0x401] ^= 0x01;
    n.bus.color[2] ^= 1;
    n.cpu.a ^= 1;
    n.bus.joy2 = 0xef;
    assert_ne!(n.state_hash(), h);
    let d: Vec<String> = m.state_diff(&mut n).iter().map(|d| d.to_string()).collect();
    let (a, b) = (m.bus.ram[0x400], m.bus.ram[0x401]);
    assert_eq!(d.len(), 4, "{d:?}");
    assert_eq!(d[0], format!("cpu.a: {} -> {}", m.cpu.a, n.cpu.a));
    assert_eq!(d[1], format!("ram $0400: {a:02x} {b:02x} -> {:02x} {:02x}", a ^ 0x21, b ^ 1));
    assert!(d[2].starts_with("color $d802:"));
    assert_eq!(d[3], "joy2: 255 -> 239");
    // what tools count is no difference
    let mut n = m.clone();
    n.instructions += 1;
    n.bus.sid.take_heard();
    assert_eq!((n.state_hash(), m.state_diff(&mut n)), (h, vec![]));
}

/// Other ROMs make another machine, though all it holds is the same.
#[test]
fn the_roms_belong_to_the_state() {
    let with = |op: u8| {
        let mut kernal = vec![0u8; 0x2000];
        (kernal[0], kernal[0x1ffc], kernal[0x1ffd]) = (op, 0x00, 0xe0);
        C64::new(Roms::new(&kernal, &[0; 0x2000], &[0; 0x1000]).unwrap())
    };
    let (mut a, mut b) = (with(0xea), with(0xe8));
    assert_ne!(a.state_hash(), b.state_hash());
    let d = a.state_diff(&mut b);
    assert!(d.len() == 1 && d[0].name == "roms", "{d:?}");
    assert_eq!(a.state_diff(&mut with(0xea)), []);
}

/// A script that takes the disk out needs a drive as much as one that puts one in.
#[test]
fn no_disk_change_without_a_drive() {
    let mut m = C64::new(Roms::new(&[0; 0x2000], &[0; 0x2000], &[0; 0x1000]).unwrap());
    for t in ["0 disk -", "0 disk x.d64"] {
        let e = Script::parse(t).unwrap().read_disks(&mut m, None, |_| Ok(Vec::new()));
        assert!(e.is_err_and(|e| e.contains("needs a drive")));
    }
}

/// A tool that looks at the sound now and then must not make two equal machines different.
#[test]
fn looking_at_the_sid_changes_no_hash() {
    let Some(mut m) = running() else { return };
    use r65::Bus;
    for (a, v) in [(0xd418, 0x0f), (0xd401, 0x10), (0xd405, 0x88), (0xd406, 0xa8), (0xd404, 0x81), (0xd40b, 0x15), (0xd412, 0x43)] {
        m.bus.write(a, v);
    }
    let mut n = m.clone();
    for _ in 0..200 {
        n.run_for(977);
        n.bus.sid.sync(n.bus.clock);
        n.bus.sid.take_heard();
    }
    m.run_until(n.bus.clock);
    assert_eq!(m.state_diff(&mut n), []);
    assert_eq!(m.state_hash(), n.state_hash());
}

#[test]
fn damaged_states_are_refused() {
    let Some(mut m) = machine() else { return };
    let good = m.save_state();
    let load = |b: &[u8]| C64::load_state(b, Roms::find().unwrap());
    assert!(load(&good).is_ok());
    for i in [0, 9, 13, 30, 50, 5000, 70_000, good.len() - 1] {
        let mut b = good.clone();
        b[i] ^= 1;
        assert!(load(&b).is_err(), "byte {i}");
    }
    for n in [0, 7, 40, 60, good.len() - 1] {
        assert!(load(&good[..n]).is_err(), "cut to {n}");
    }
}

// ------------------------------------------------------------------ scripts that wait

#[test]
fn a_script_waits_for_a_read_and_an_arrival() {
    let Some(m) = running() else { return };
    // the program reads $DC00 once a frame and shows it at $0401
    let mut a = m.clone();
    let mut s = Script::parse("@read:$dc00:3 joy2 fire\n+2 joy2 -\n@$0818:4 joy2 up").unwrap();
    let mut seen = Vec::new();
    for _ in 0..12 {
        let next = a.bus.clock;
        // to the instruction after STA $0401, with the script in between
        while a.cpu.pc != 0x0824 || a.bus.clock == next {
            s.poll(&mut a);
            a.step();
        }
        seen.push(a.bus.ram[0x401] & 0x1f);
    }
    // 3rd read: fire, seen by that very read; two frames on released; the 4th arrival after
    // the read (the 7th in all): up
    assert_eq!(seen, [31, 31, 15, 15, 31, 31, 30, 30, 30, 30, 30, 30]);
    assert!(s.done());
    let h = s.happened();
    assert_eq!((h[0].what.as_str(), h[1].what.as_str()), ("@read:$dc00:3", "@$0818:4"));
    assert_eq!(h[1].frame - h[0].frame, 4);
    // asked twice before an instruction, an arrival counts once
    let mut b = m.clone();
    let mut s = Script::parse("@$0818:2 joy2 fire").unwrap();
    b.run_to_next(0x0818, 3 * CYCLES_PER_FRAME).unwrap();
    for _ in 0..5 {
        s.poll(&mut b);
    }
    assert_eq!(s.waiting(), Some("@$0818:2"));
    b.step();
    b.run_to_next(0x0818, 3 * CYCLES_PER_FRAME).unwrap();
    s.poll(&mut b);
    assert!(s.done() && b.bus.joy2 == 0xef);
}

/// `run_until` stops right after the read: it has happened, and in pieces the run is the same.
#[test]
fn a_script_stops_for_a_look() {
    let Some(m) = running() else { return };
    let text = "@read:$dc00:3 joy2 fire\n+0 poke $c000=7\n+1 joy2 up\n@read:$dc00:2 poke $c001=8\n+0 poke $c002=9";
    let end = m.bus.clock + 8 * CYCLES_PER_FRAME;
    let mut a = m.clone();
    let mut s = Script::parse(text).unwrap();
    s.run_until(&mut a, end);
    assert!(s.done());
    let mut b = m.clone();
    let mut t = Script::parse(text).unwrap();
    while b.bus.clock < end {
        let (now, then) = (b.bus.clock + 1, b.bus.joy2);
        t.run_until(&mut b, now);
        if then == 0xff && b.bus.joy2 != 0xff {
            assert_eq!((t.happened().len(), t.waiting()), (1, Some("@read:$dc00:2")));
        }
    }
    assert!(t.done() && b.state_hash() == a.state_hash());
    assert_eq!(a.bus.ram[0xc000..0xc003], [7, 8, 9]);
    let of = |s: &Script| s.happened().iter().map(|h| (h.what.clone(), h.frame, h.clock)).collect::<Vec<_>>();
    assert_eq!(of(&s), of(&t));
}

#[test]
fn a_script_waits_for_a_text() {
    let Some(mut m) = machine() else { return };
    let mut s = Script::parse(
        "@\"READY.\" type PRINT CHR$(147)\"HELLO\"\\r\n@\"HELLO\" type PRINT CHR$(147)\\r\n@\"HELLO\" joy2 fire\n",
    )
    .unwrap();
    s.run_until(&mut m, 300 * CYCLES_PER_FRAME);
    // HELLO came once: the same text has to go and come back
    assert_eq!((s.happened().len(), s.waiting()), (2, Some("@\"HELLO\"")));
    assert!(!m.screen_has("HELLO") && m.screen_has("READY."));
    m.type_petscii(b"?\"HELLO\"\r");
    s.run_until(&mut m, 400 * CYCLES_PER_FRAME);
    assert!(s.done() && m.bus.joy2 == 0xef);
}
