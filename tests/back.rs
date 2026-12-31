//! Asking a run backwards (`r65::back`): small programs with one planted mistake each, whose
//! instruction has to be named; answers against a complete log of the run; every part of a
//! picture against what the VIC showed. Needs the C64 ROMs, skips without them.

mod common;

use std::collections::HashMap;

use r65::addressing::AddressParser;
use r65::assembler::Assembler;
use r65::back::{By, Chain, End, Ins, Kind, Layer, Place, Recording, Reg, Role, Session, Thing};
use r65::c64::{C64, PIC_W};
use r65::disassembler::MPU6502;
use r65::input::{parse_poke, Script};
use r65::profile::Labels;

/// Assemble at $1000: `name:` lines, `.byte 1,2` and instructions. Returns the PRG (with a
/// BASIC line that starts it) and the labels.
fn asm(text: &str) -> (Vec<u8>, HashMap<String, u16>) {
    let mut labels: HashMap<String, u16> = HashMap::new();
    let mut code = Vec::new();
    // the assembler takes numbers without $ for hex; here they are decimal
    let lines: Vec<String> = text.lines().map(str::trim).filter(|l| !l.is_empty()).map(|l| match l.split_once('#') {
        Some((a, n)) if !n.starts_with('$') => format!("{a}#${:02x}", n.parse::<u8>().unwrap()),
        _ => l.to_string(),
    }).collect();
    for pass in 0..2 {
        let mut p = AddressParser::new();
        labels.iter().for_each(|(n, a)| p.set_label(n, *a as u64));
        let a = Assembler::with(MPU6502, p);
        code.clear();
        for l in &lines {
            let pc = 0x1000 + code.len() as u16;
            if let Some(n) = l.strip_suffix(':') {
                labels.insert(n.into(), pc);
            } else if let Some(b) = l.strip_prefix(".byte ") {
                code.extend(b.split(',').map(|b| b.trim().parse::<u8>().unwrap()));
            } else {
                // the first pass does not know the labels ahead yet: all are absolute or branches
                let known = |l: &str| a.assemble(l, pc as u32);
                let bytes = known(l).unwrap_or_else(|e| {
                    assert_eq!(pass, 0, "{l}: {e:?}");
                    let word = l.split_whitespace().nth(1).unwrap();
                    let name: String = word.chars().filter(|c| c.is_alphanumeric() || *c == '_').take_while(|c| *c != ',').collect();
                    let name = name.strip_suffix('X').or(name.strip_suffix('Y')).filter(|_| word.contains(',')).unwrap_or(&name).to_string();
                    known(&l.replace(&name, &format!("${pc:04x}"))).unwrap_or_else(|e| panic!("{l}: {e:?}"))
                });
                code.extend(bytes);
            }
        }
    }
    // 10 SYS4096
    let mut prg = vec![0x01, 0x08, 0x0b, 0x08, 10, 0, 0x9e, b'4', b'0', b'9', b'6', 0, 0, 0];
    prg.resize(2 + 0x1000 - 0x0801, 0);
    prg.extend(&code);
    (prg, labels)
}

fn record(text: &str, frames: u64) -> Option<(Recording, HashMap<String, u16>)> {
    let (prg, labels) = asm(text);
    let mut m = C64::new(common::roms()?);
    let loaded = m.autostart(&prg).unwrap();
    let mut r = Recording::new(m, Script::default(), &[], loaded);
    r.run_until(r.frame_clock(frames));
    assert_eq!(r.jammed(), None);
    Some((r, labels))
}

fn writer(r: &mut Recording, at: Place, clock: u64) -> Ins {
    match r.last_write(at, clock).unwrap().unwrap_or_else(|| panic!("{at:?}: nobody")).by {
        By::Ins(i) => i,
        by => panic!("{at:?}: {by:?}"),
    }
}

/// The addresses of the chain's instructions, latest first.
fn pcs(c: &Chain) -> Vec<u16> {
    c.steps.iter().map(|s| if let By::Ins(i) = s.change.by { i.pc } else { 0 }).collect()
}

const SETUP: &str = "
    SEI
    LDA #$7F
    STA $DC0D
    LDA #$20
    LDX #0
clear:
    STA $0400,X
    STA $0500,X
    STA $0600,X
    STA $06E8,X
    INX
    BNE clear
";

// ------------------------------------------------------------ the planted mistakes

/// Bars by polling the raster: the second should start at line 150, but at 130 a stray
/// store gives the background its colour first.
#[test]
fn raster_split() {
    let bars = |stray: &str| {
        format!(
            "{SETUP}
    LDA #0
    STA $D020
loop:
    LDA #100
wait1:
    CMP $D012
    BNE wait1
    LDA #2
red:
    STA $D021
    LDA #130
wait2:
    CMP $D012
    BNE wait2
    LDA #7
stray:
    {stray} $D021
    LDA #150
wait3:
    CMP $D012
    BNE wait3
    LDA #5
green:
    STA $D021
    JMP loop"
        )
    };
    let Some((mut r, l)) = record(&bars("STA"), 20) else { return };
    let end = r.end();
    for (line, color, by) in [(120, 2, "red"), (140, 7, "stray"), (170, 5, "green"), (60, 5, "green")] {
        let p = r.pixel(end, 200, line - 16).unwrap();
        assert_eq!((p.color, p.causes[0].place), (color, Place::chip(0xd021)), "line {line}: {p:?}");
        assert!(p.causes.iter().all(|c| c.fits), "{p:?}");
        assert_eq!(writer(&mut r, p.causes[0].place, p.causes[0].before).pc, l[by], "line {line}");
    }
    // without the mistake that line is another one's: the check can fail
    let Some((mut r, l)) = record(&bars("BIT"), 20) else { return };
    let p = r.pixel(r.end(), 200, 140 - 16).unwrap();
    assert_eq!((p.color, writer(&mut r, p.causes[0].place, p.causes[0].before).pc), (2, l["red"]));
}

/// A sprite covers a word: its X comes out of a table with the wrong index.
#[test]
fn sprite_over_text() {
    let program = format!(
        "{SETUP}
    LDX #0
text:
    LDA #1
    STA $0400,X
    LDA #14
    STA $D800,X
    INX
    CPX #40
    BNE text
    LDA #255
    LDX #62
shape:
    STA $2000,X
    DEX
    BPL shape
    LDA #$80
point:
    STA $07FA
    LDA #1
hue:
    STA $D029
    LDY #1
    LDA xpos,Y
where:
    STA $D004
    LDA #48
high:
    STA $D005
    LDA #4
    STA $D015
idle:
    JMP idle
xpos:
    .byte 200,24"
    );
    let Some((mut r, l)) = record(&program, 20) else { return };
    let end = r.end();
    // sprite X 24 is picture X 32, Y 48 begins on line 49
    let p = r.pixel(end, 34, 52 - 16).unwrap();
    assert_eq!((p.color, p.layer), (1, Layer::Sprite { n: 2, pixel: 2 }), "{p:?}");
    let by: Vec<(&str, u16)> = p.causes.iter().map(|c| (c.what, r.last_write(c.place, c.before).unwrap())).filter_map(|(w, c)| {
        if let By::Ins(i) = c?.by { Some((w, i.pc)) } else { None }
    }).collect();
    for want in [("sprite colour", l["hue"]), ("sprite X", l["where"]), ("sprite Y", l["high"]), ("sprite data", l["shape"]), ("sprite pointer", l["point"])] {
        assert!(by.contains(&want), "{want:?} not in {by:?}");
    }
    assert!(p.causes.iter().all(|c| c.fits), "{p:?}");
    // the place's origin: the table's second byte, chosen by Y
    let c = r.chain(Thing::Byte(Place::chip(0xd004)), end).unwrap();
    assert_eq!(c.end, End::Constant);
    let load = c.steps[1].sources.iter().map(|s| (s.role, s.thing, s.value)).collect::<Vec<_>>();
    assert_eq!(load, [(Role::Value, Thing::Byte(Place::ram(l["xpos"] + 1)), 24), (Role::Index, Thing::Reg(Reg::Y), 1)]);
    assert_eq!(pcs(&c)[..2], [l["where"], l["where"] - 3]);
    assert_eq!(pcs(&c)[2], l["where"] - 5, "the LDY");
    // beside it: the text
    let p = r.pixel(end, 34 + 24, 52 - 16).unwrap();
    assert!(matches!(p.layer, Layer::Graphics { mode: 0, column: 3, .. }), "{p:?}");
}

/// A store that walks through memory by changing its own address, one page too far.
#[test]
fn self_modified_store() {
    let program = format!(
        "{SETUP}
    LDY #3
fill:
    LDA #42
store:
    STA $0450
    INC store+1
    BNE same
    INC store+2
same:
    DEY
    BNE fill
idle:
    JMP idle"
    )
    .replace("INC store+1", "INC low")
    .replace("INC store+2", "INC high");
    // labels inside the instruction: its address is SETUP's end + 4
    let (_, l) = asm(&program.replace("INC low", "INC $1000").replace("INC high", "INC $1000"));
    let program = program.replace("INC low", &format!("INC ${:04x}", l["store"] + 1)).replace("INC high", &format!("INC ${:04x}", l["store"] + 2));
    let Some((mut r, l)) = record(&program, 20) else { return };
    let end = r.end();
    for (a, y) in [(0x450, 3), (0x451, 2), (0x452, 1)] {
        let i = writer(&mut r, Place::ram(a), end);
        assert_eq!((i.pc, i.y, i.bytes), (l["store"], y, [0x8d, a as u8, 4]));
    }
    // the value is a constant; what varies is the address, changed by the INC
    let c = r.chain(Thing::Byte(Place::ram(0x452)), end).unwrap();
    assert!(c.steps[0].sources.iter().any(|s| s.role == Role::Operand && s.value == 0x52), "{:?}", c.steps[0]);
    assert_eq!(pcs(&c)[1], l["store"] + 3, "the INC");
    // an address nobody changes is not a source
    let i = writer(&mut r, Place::ram(0x400), end);
    let c = r.chain(Thing::Byte(Place::ram(0x400)), end).unwrap();
    assert_eq!(i.pc, l["clear"]);
    assert!(c.steps[0].sources.iter().all(|s| s.role != Role::Operand));
}

/// One cell's colour comes from a loop that runs one too far; and a cell of the screen is
/// written twice, the second time by mistake.
#[test]
fn wrong_color_and_overwritten_byte() {
    let program = format!(
        "{SETUP}
    LDX #0
row:
    LDA #160
right:
    STA $0400,X
    LDA #3
    STA $D800,X
    INX
    CPX #40
    BNE row
    LDX #5
bad:
    LDA #10
    STA $D800,X
    DEX
    BPL bad
    LDA #0
    LDX #4
over:
    STA $0403,X
idle:
    JMP idle"
    );
    let Some((mut r, l)) = record(&program, 20) else { return };
    let end = r.end();
    let at = |col: usize| (32 + 8 * col + 3, 51 - 16 + 3);
    for (col, color, by) in [(5, 10, l["bad"] + 2), (6, 3, l["right"] + 5)] {
        let p = r.pixel(end, at(col).0, at(col).1).unwrap();
        assert_eq!((p.color, p.causes[0].what, p.causes[0].place), (color, "colour RAM", Place::chip(0xd800 + col as u16)), "{p:?}");
        assert_eq!(writer(&mut r, p.causes[0].place, p.causes[0].before).pc, by);
    }
    let at7 = Place::ram(0x407);
    let c = r.last_write(at7, end).unwrap().unwrap();
    let w = c.write.unwrap();
    assert_eq!((w.pc, w.old, w.new), (l["over"], 160, 0));
    let before = r.write_before_that(at7, &c).unwrap().unwrap().write.unwrap();
    assert_eq!((before.pc, before.old, before.new), (l["right"], 32, 160));
    let p = r.pixel(end, at(7).0, at(7).1).unwrap();
    let code = p.causes.iter().find(|c| c.what == "character").unwrap();
    assert_eq!((code.place, code.value, code.fits), (at7, 0, true));
}

// ------------------------------------------------------------ chains

#[test]
fn chains_follow_copies_sums_stack_and_loops_and_say_where_they_split() {
    let program = "
    SEI
    LDA $DC04
seed:
    STA $C000
    CLC
    ADC #3
    PHA
    LDA #0
    PLA
    TAX
    STX $C001
    LDY #50
round:
    INC $C001
    DEY
    BNE round
copy:
    LDA $C001
    STA $C002
    LDA $C000
    CLC
    ADC $C002
sum:
    STA $C003
    LDA #9
nine:
    STA $C004
idle:
    JMP idle";
    let Some((mut r, l)) = record(program, 5) else { return };
    let end = r.end();
    let c = r.chain(Thing::Byte(Place::ram(0xc002)), end).unwrap();
    assert_eq!(c.end, End::Constant, "{c:?}");
    assert_eq!(c.steps.iter().map(|s| s.repeated).sum::<usize>(), 49);
    // STA, LDA, INC (50 times), STX, TAX, PLA, PHA, ADC, LDA timer
    let s = l["seed"];
    assert_eq!(pcs(&c), [l["copy"] + 3, l["copy"], l["round"], s + 11, s + 10, s + 9, s + 6, s + 4, s - 3]);
    let last = c.steps.last().unwrap();
    assert_eq!((last.sources[0].thing, last.sources[0].value), (Thing::Byte(Place::chip(0xdc04)), last.value));
    // each step's value is the machine's
    for s in &c.steps {
        if let (Thing::Byte(p), Some(w)) = (s.thing, s.change.write) {
            assert_eq!(s.value, r.machine_at(w.clock + 1).bus.ram[p.addr as usize]);
        }
    }
    // a sum of two things that vary
    let c = r.chain(Thing::Byte(Place::ram(0xc003)), end).unwrap();
    let End::Splits(v) = &c.end else { panic!("{c:?}") };
    assert_eq!(v.iter().map(|s| s.thing).collect::<Vec<_>>(), [Thing::Reg(Reg::A), Thing::Byte(Place::ram(0xc002))]);
    assert_eq!(pcs(&c), [l["sum"], l["sum"] - 3]);
    // a constant, a byte nobody wrote, the file's own
    let c = r.chain(Thing::Byte(Place::ram(0xc004)), end).unwrap();
    assert_eq!((pcs(&c), c.end), (vec![l["nine"], l["nine"] - 2], End::Constant));
    let c = r.chain(Thing::Byte(Place::ram(l["idle"])), end).unwrap();
    assert_eq!((c.steps.len(), c.end), (0, End::Start));
}

#[test]
fn writes_from_outside_are_named_as_such() {
    let Some(roms) = common::roms() else { return };
    let (prg, _) = asm("idle:\n JMP idle");
    let mut m = C64::new(roms);
    let loaded = m.autostart(&prg).unwrap();
    let none = Labels::default();
    let script = Script::parse_inline("3 poke $C000=7; 5 poke $C000=9").unwrap();
    let mut r = Recording::new(m, script, &[parse_poke("$C000=5", &none).unwrap()], loaded);
    r.run_until(r.frame_clock(8));
    let at = Place::ram(0xc000);
    let end = r.end();
    for (frame, value) in [(2, 5), (4, 7), (7, 9)] {
        let clock = r.frame_clock(frame);
        let c = r.last_write(at, clock).unwrap().unwrap();
        assert_eq!((c.by, c.write.unwrap().new), (By::Outside, value), "frame {frame}");
        assert_eq!(r.value_at(at, clock).unwrap(), value);
        assert_eq!(r.machine_at(clock).bus.ram[0xc000], value);
    }
    // all three, one after another, and then nobody
    let mut c = r.last_write(at, end).unwrap();
    let mut seen = Vec::new();
    while let Some((change, w)) = c.and_then(|c| Some((c, c.write?))) {
        seen.push((w.old, w.new));
        c = r.write_before_that(at, &change).unwrap();
    }
    assert_eq!(seen, [(7, 9), (5, 7), (0, 5)].map(|(a, b)| if a == 0 { (seen[2].0, b) } else { (a, b) }));
}

// ------------------------------------------------------------ against a complete log

/// A busy program: KERNAL interrupts, code that calls the ROM, pointers, the chips.
const BUSY: &str = "
again:
    LDA #147
    JSR $FFD2
    LDX #0
line:
    TXA
    CLC
    ADC #65
    JSR $FFD2
    STA $FB
    LDA #$C0
    STA $FC
    LDY #0
    TXA
    STA ($FB),Y
    INC $D020
    STX $D021
    ASL $C100,X
    DEC $D800,X
    INX
    CPX #200
    BNE line
    JMP again
";

#[test]
fn answers_agree_with_a_complete_log() {
    let Some(roms) = common::roms() else { return };
    let (prg, _) = asm(BUSY);
    let mut m = C64::new(roms);
    let loaded = m.autostart(&prg).unwrap();
    // the same run with everything kept
    let mut full = m.clone();
    full.cpu.real_chip = true;
    full.log_writes(0, 0x10000);
    let start = m.bus.clock;
    let frames = 1500; // enough for the points to be thinned out twice
    let mut r = Recording::new(m, Script::default(), &[], loaded);
    r.run_until(r.frame_clock(frames));
    let (mut starts, mut writes) = (Vec::new(), Vec::new());
    while full.bus.clock < r.end() {
        starts.push((full.bus.clock, full.cpu.pc, full.cpu.a, full.cpu.x));
        full.step();
        writes.append(&mut full.take_writes());
    }
    assert_eq!((full.bus.clock, full.cpu.pc), (r.end(), r.machine_at(r.end()).cpu.pc));
    let mut rnd = 12345u64;
    let mut next = |n: u64| {
        rnd = rnd.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (rnd >> 33) % n
    };
    let (mut found, mut entries, mut none) = (0, 0, 0);
    for k in 0..400 {
        // a tenth of the clocks close together, so that borders between stretches are met
        let clock = if k % 10 == 0 { r.frame_clock(4 * next(frames / 4)).max(start) + next(3) } else { start + next(r.end() - start) };
        let w = writes[next(writes.len() as u64) as usize];
        let at = if w.io { Place::chip(w.addr) } else { Place::ram(w.addr) };
        let same = |v: &r65::c64::Write| if v.io { Place::chip(v.addr) == at } else { at.kind == Kind::Ram && v.addr == at.addr };
        let want = writes[..writes.partition_point(|v| v.clock < clock)].iter().rfind(|v| same(v));
        let got = r.last_write(at, clock).unwrap();
        assert_eq!(got.and_then(|c| c.write).as_ref(), want, "{at:?} before {clock}");
        match got.map(|c| c.by) {
            Some(By::Ins(i)) => {
                found += 1;
                assert_eq!(i.pc, want.unwrap().pc);
            }
            Some(By::Interrupt(_)) => entries += 1,
            _ => none += 1,
        }
        // and the instruction running there
        let n = starts.partition_point(|s| s.0 < clock);
        let i = r.ins_before(clock).unwrap().map(|i| (i.clock, i.pc, i.a, i.x));
        assert_eq!(i, n.checked_sub(1).map(|n| starts[n]));
        let i = r.ins_from(clock).unwrap().map(|i| (i.clock, i.pc, i.a, i.x));
        assert_eq!(i, starts.get(n).copied());
        if let Some(&(_, pc, ..)) = starts.get(n) {
            let v = r.last_visit(pc, clock).unwrap().map(|i| i.clock);
            assert_eq!(v, starts[..n].iter().rfind(|s| s.1 == pc).map(|s| s.0), "${pc:04x} before {clock}");
            let v = r.next_visit(pc, clock).unwrap().map(|i| i.clock);
            assert_eq!(v, starts[starts.partition_point(|s| s.0 <= clock)..].iter().find(|s| s.1 == pc).map(|s| s.0));
        }
    }
    assert!(found > 100 && entries > 5, "{found} by instructions, {entries} by interrupts, {none} by nobody");
}

/// Every register's setter, found by watching the registers change.
#[test]
fn registers_agree_with_the_machine() {
    let Some((mut r, _)) = record(BUSY, 30) else { return };
    let mut m = r.machine_at(r.frame_clock(20));
    let from = m.bus.clock;
    let mut last: [Option<u64>; 4] = [None; 4];
    let mut checked = 0;
    for _ in 0..3000 {
        let clock = m.bus.clock;
        let was = [m.cpu.a, m.cpu.x, m.cpu.y, m.cpu.p & 1];
        m.step();
        let now = [m.cpu.a, m.cpu.x, m.cpu.y, m.cpu.p & 1];
        for (k, reg) in [Reg::A, Reg::X, Reg::Y, Reg::Carry].into_iter().enumerate() {
            if was[k] != now[k] {
                last[k] = Some(clock);
            }
            // the setter found is this change or a later one that set the same value
            if let Some(l) = last[k].filter(|&l| l > from) {
                let i = r.set_by(reg, m.bus.clock).unwrap().unwrap();
                assert!(i.clock >= l, "{reg:?} at {}: {i:?}, but it changed at {l}", m.bus.clock);
                checked += 1;
            }
        }
    }
    assert!(checked > 5000, "{checked}");
}

/// A register set once in 27 frames (so in either half of two stretches made one) of a run so long that its points have been thinned out:
/// the setter must still be found in whichever stretch it was.
#[test]
fn a_register_set_long_ago_is_found_after_thinning() {
    let program = "
    SEI
    LDA #0
    STA $C100
    LDA #27
    STA $C101
    LDY #0
frame:
    LDA #200
high:
    CMP $D012
    BNE high
low:
    CMP $D012
    BEQ low
    INC $C100
    DEC $C101
    BNE frame
    LDA #27
    STA $C101
    LDY $C100
rest:
    JMP frame";
    let Some((mut r, l)) = record(program, 1500) else { return };
    for f in (40..1500).step_by(13) {
        let clock = r.frame_clock(f);
        let i = r.set_by(Reg::Y, clock).unwrap().unwrap();
        let ago = clock - i.clock;
        let y = r.machine_at(clock).cpu.y;
        assert_eq!(i.pc, l["rest"] - 3, "frame {f}");
        assert_eq!(i.val, y, "frame {f}");
        assert!(ago < 28 * 19656, "frame {f}: {ago} cycles ago");
    }
}

// ------------------------------------------------------------ the whole picture

/// Raster bars in the border and the background with moving edges, multicolour text, eight
/// sprites, of which some hide behind it, split modes.
const COLORFUL: &str = "
    SEI
    LDX #0
fill:
    TXA
    STA $0400,X
    STA $0500,X
    STA $0600,X
    STA $06E8,X
    STA $D800,X
    STA $D900,X
    STA $DA00,X
    STA $DAE8,X
    EOR #$5A
    STA $3000,X
    INX
    BNE fill
    LDX #7
sprites:
    LDA #$C0
    STA $07F8,X
    TXA
    CLC
    ADC #3
    STA $D027,X
    DEX
    BPL sprites
    LDX #15
places:
    TXA
    ASL A
    ASL A
    ASL A
    ASL A
    ADC #40
    STA $D000,X
    DEX
    BPL places
    LDA #255
    STA $D015
    LDA #$55
    STA $D01B
    LDA #$0F
    STA $D01C
    STA $D01D
    LDA #$3C
    STA $D017
loop:
    INC $D021
    INC $D020
    LDA $D012
    AND #$10
    ORA #$08
    STA $D016
    INC $D022
    INC $D002
    INC $D008
    LDA $D012
    AND #$40
    LSR A
    ORA #$1B
    STA $D011
    NOP
    JMP loop
";

#[test]
fn every_part_of_a_picture_is_explained() {
    let Some((mut r, _)) = record(COLORFUL, 12) else { return };
    let end = r.end() - 9000; // in the middle of a picture
    let mut m = r.machine_at(end);
    m.bus.draw();
    let pic = m.bus.picture().to_vec();
    let (mut kinds, mut n, mut unfit, mut unchecked) = (HashMap::new(), 0, 0, 0);
    // a grid that meets every column of eight and every line
    for k in (0..pic.len()).step_by(37) {
        let (x, y) = (k % PIC_W, k / PIC_W);
        let p = r.pixel(end, x, y).unwrap();
        assert_eq!(p.color, pic[k] & 15, "{x},{y}: {p:?}");
        n += 1;
        let kind = match p.layer {
            Layer::Border { .. } => 0,
            Layer::Sprite { .. } => 1,
            Layer::Graphics { mode, .. } => 2 + mode,
            Layer::Idle { .. } => 10,
            Layer::Empty => 11,
        };
        *kinds.entry(kind).or_insert(0) += 1;
        // the register found by going back holds the colour shown
        if let Some(c) = p.causes.first().filter(|c| !p.grey && c.place.kind == Kind::Chip && c.place.addr < 0xd800) {
            assert_eq!(c.value, p.color, "{x},{y}: {p:?}");
        }
        for c in &p.causes {
            unfit += !c.fits as u32;
            unchecked += !c.checked as u32;
            assert!(c.fits, "{x},{y}: {c:?} in {p:?}");
        }
    }
    assert_eq!(unfit, 0);
    assert!(unchecked * 20 < n, "{unchecked} of {n}");
    assert!(n > 2800 && kinds.len() >= 5 && kinds.values().all(|&n| n > 0), "{n} pixels: {kinds:?}");
}

// ------------------------------------------------------------ the questions in words

#[test]
fn a_session_answers() {
    let program = format!("{SETUP}\n    LDA #2\nred:\n    STA $D021\n    LDX #3\n    LDA #1\nput:\n    STA $0400,X\nidle:\n    JMP idle");
    let Some((r, l)) = record(&program, 30) else { return };
    let text: String = ["red", "put", "idle"].iter().map(|n| format!("{n} = ${:04x}\n", l[*n])).collect();
    let mut s = Session::new(r, Labels::parse(&text).unwrap());
    let mut ask = |c: &str| s.command(c).unwrap().iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("\n");
    assert!(ask("pixel 200,150").contains("is red (2)"));
    assert!(ask("from #1").contains("red  STA $d021"), "{}", ask("from #1"));
    let t = ask("who $0403");
    assert!(t.contains("$20 -> $01 by") && t.contains("put  STA $0400,X") && t.contains("row 0 column 3"), "{t}");
    assert!(ask("visit put").contains("next is $"));
    assert!(ask("forward").contains("idle  JMP idle"));
    assert!(ask("back 2; regs").contains("X=$03"));
    assert!(ask("go start; who $0403").contains("before") || ask("go start; who $0403").contains("not written"));
    assert!(ask("go f29; next idle; trace 3").lines().count() > 3);
    for bad in ["go x", "who", "from #999", "pixel 384,0", "pixel 1", "nonsense", "back 0", "peek", "who $0400 1 2", "go f1:400"] {
        assert!(s.command(bad).is_err(), "{bad}");
    }
    // the JSON lines: the text inside, quotes escaped
    for l in s.command("pixel 40,40; who $d021; regs; disasm put 2; peek $0400:4; text").unwrap() {
        assert!(l.json.starts_with("{\"answer\":\"") && l.json.ends_with('}'), "{}", l.json);
        assert_eq!(l.json.matches('{').count() - l.text.matches('{').count(), 2 - 1, "{}", l.json);
    }
}

/// Who pushed each byte of the stack, and every name of a byte that has two.
#[test]
fn a_session_names_the_stack_and_all_labels() {
    let program = format!("{SETUP}\n    LDX #$FF\n    TXS\n    LDA #$42\npush:\n    PHA\ncall:\n    JSR sub\nsub:\n    STA $C000\nidle:\n    JMP idle");
    let Some((r, l)) = record(&program, 30) else { return };
    let mut text: String = ["push", "call", "idle"].iter().map(|n| format!("{n} = ${:04x}\n", l[*n])).collect();
    text += "one = $c000\ntwo = $c000\n";
    let mut s = Session::new(r, Labels::parse(&text).unwrap());
    let mut ask = |c: &str| s.command(c).unwrap().iter().map(|l| l.text.clone()).collect::<Vec<_>>();
    let t = ask("stack");
    let line = |a: &str| t.iter().find(|x| x.contains(a)).unwrap_or_else(|| panic!("{a}: {t:?}")).clone();
    assert!(line("$01ff").contains("$42") && line("$01ff").contains("push  PHA"), "{t:?}");
    assert!(line("$01fe").contains("call  JSR") && line("$01fd").contains("call  JSR"), "{t:?}");
    let t = ask("who $c000").join("\n");
    assert!(t.contains("one") && t.contains("two") && t.contains("$42"), "{t}");
}

// ------------------------------------------------------------ transfers, refused writes, mode changes

fn record_on(text: &str, frames: u64, set: impl FnOnce(&mut C64), input: &str, pokes: &[&str]) -> Option<(Recording, HashMap<String, u16>)> {
    let (prg, labels) = asm(text);
    let mut m = C64::new(common::roms()?);
    set(&mut m);
    let loaded = m.autostart(&prg).unwrap();
    let pokes: Vec<_> = pokes.iter().map(|p| parse_poke(p, &Labels::default()).unwrap()).collect();
    let mut r = Recording::new(m, Script::parse_inline(input).unwrap(), &pokes, loaded);
    r.run_until(r.frame_clock(frames));
    Some((r, labels))
}

fn ask(r: Recording, c: &str) -> String {
    let mut s = Session::new(r, Labels::default());
    s.command(c).unwrap().iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("\n")
}

/// The RAM expansion writes a byte, and over the instruction that comes next.
#[test]
fn a_transfer_is_no_instruction() {
    let regs = |host: &str, len: u8, go: &str| {
        format!(
            "    LDA #<{host}\n    STA $DF02\n    LDA #>{host}\n    STA $DF03\n    LDA #0\n    STA $DF04\n    STA $DF05\n    STA $DF06\n    STA $DF08
    LDA #{len}\n    STA $DF07\n    LDA {go}\n"
        )
    };
    // (the test's assembler has no < and >)
    let at = |t: String, h: u16, name: &str| t.replace(&format!("#<{name}"), &format!("#${:02x}", h & 255)).replace(&format!("#>{name}"), &format!("#${:02x}", h >> 8));
    let text = |next: u16| {
        format!(
            "    SEI\n    LDA #$E8\n    STA $C100\n    LDX #5\n{}    STA $DF01\n{}get:\n    STA $DF01\n    LDA $C000\n    STA $C001\n{}    LDX #7\nover:\n    STA $DF01\nnext:\n    NOP\nidle:\n    JMP idle",
            at(regs("a", 1, "#$90"), 0xc100, "a"),
            at(regs("b", 1, "#$91"), 0xc000, "b"),
            at(regs("c", 1, "#$91"), next, "c"),
        )
    };
    let next = asm(&text(0x1000)).1["next"];
    let Some((mut r, l)) = record_on(&text(next), 5, |m| m.bus.set_reu(512).unwrap(), "", &[]) else { return };
    let end = r.end();
    let c = r.last_write(Place::ram(0xc000), end).unwrap().unwrap();
    assert!(matches!(c.by, By::Transfer(i) if i.pc == l["get"]), "{c:?}");
    assert_eq!(c.write.unwrap().new, 0xe8);
    assert!(matches!(r.chain(Thing::Byte(Place::ram(0xc000)), end).unwrap().end, End::Own(_)));
    // the load right after it got the new byte
    let c = r.chain(Thing::Byte(Place::ram(0xc001)), end).unwrap();
    assert!(c.steps.len() == 3 && matches!(c.steps[2].change.by, By::Transfer(_)), "{c:?}");
    // the NOP was an INX by the time the CPU read it
    let x = r.set_by(Reg::X, end).unwrap().unwrap();
    assert_eq!((x.pc, x.bytes[0], x.x), (l["next"], 0xe8, 7));
    assert!(ask(r, "who $c000").contains("a transfer of the RAM expansion, started by $"));
}

/// A script started the transfer: no instruction did.
#[test]
fn a_transfer_of_the_scripts() {
    let input = "0 poke $DF02=0,192,0,0,0,1,0; 0 poke $DF01=145";
    let Some((mut r, _)) = record_on("    NOP\nidle:\n    JMP idle", 3, |m| m.bus.set_reu(512).unwrap(), input, &["$C000=5"]) else { return };
    let end = r.end();
    let c = r.last_write(Place::ram(0xc000), end).unwrap().unwrap();
    assert!(c.by == By::Outside && c.write.unwrap().dma, "{c:?}");
    let c = r.write_before_that(Place::ram(0xc000), &c).unwrap().unwrap();
    assert_eq!(c.write.unwrap().new, 5);
}

/// What a comparison read from a chip is what it compared with.
#[test]
fn a_chip_is_read_when_it_is_read() {
    let program = format!("{SETUP}\nloop:\n    LDA $D012\n    AND #$FC\nask:\n    CMP $D012\nthen:\n    INC $C000\n    LDA $DC04\nask2:\n    CMP $DC04\nthen2:\n    JMP loop");
    let Some((mut r, l)) = record(&program, 6) else { return };
    let (mut n, mut lines) = (0, 0);
    for name in ["ask", "ask2"] {
        let mut t = r.start();
        while let Some(i) = r.next_visit(l[name], t).unwrap() {
            let Some(after) = r.ins_from(i.clock + 1).unwrap() else { break };
            assert_eq!((after.p & 1 != 0, after.p & 2 != 0), (i.a >= i.val, i.a == i.val), "{i:?}");
            lines += (r.when(i.clock).1 != r.when(after.clock).1) as u32;
            n += 1;
            t = i.clock;
        }
    }
    assert!(n > 1000 && lines > 20, "{n} {lines}");
}

/// One moment: what the script does before an instruction is there for every question.
#[test]
fn a_moment_has_its_input() {
    let Some((mut r, _)) = record_on("idle:\n    JMP idle", 3, |_| (), "0 poke $C000=7; 0 poke $C000=8", &["$C000=5", "$C000=6"]) else { return };
    let start = r.start();
    assert_eq!(r.machine_at(start).bus.ram[0xc000], 8);
    assert_eq!(r.value_at(Place::ram(0xc000), start).unwrap(), 8);
    let mut c = r.last_write(Place::ram(0xc000), start).unwrap();
    let mut seen = vec![];
    while let Some(x) = c {
        seen.push(x.write.unwrap().new);
        c = r.write_before_that(Place::ram(0xc000), &x).unwrap();
    }
    assert_eq!(seen, [8, 7, 6, 5]); // all in one cycle
    let mut s = Session::new(r, Labels::default());
    assert_eq!(s.command("who $C000 4").unwrap().len(), 4);
    for (n, v) in [(1, 8), (2, 7), (3, 6), (4, 5)] {
        assert!(s.command(&format!("from #{n}")).unwrap()[0].text.contains(&format!("${v:02x}")), "#{n}");
    }
}

/// A memory expansion takes a write: the C64's RAM stays, and so does its history.
#[test]
fn a_write_that_never_arrived_is_not_in_the_history() {
    // (below $1000, where the expansion's memory doesn't hide the program)
    let program = "    SEI\n    LDX #0\ncopy:\n    LDA low,X\n    STA $0340,X\n    INX\n    CPX #$30\n    BNE copy\n    JMP $0340\nlow:\n    LDA #5\n    STA $4000\n    LDA #$80\n    STA $D100\n    LDA #6\n    STA $4000\n    LDA #0\n    STA $D100\nidle:\n    BEQ idle";
    let set = |m: &mut C64| m.set_cart(r65::cart::Cart::expansion("plus60k").unwrap());
    let Some((mut r, _)) = record_on(program, 5, set, "", &[]) else { return };
    let end = r.end();
    let m = r.machine_at(end);
    assert_eq!((m.bus.ram[0x4000], m.cpu.pc), (5, 0x0354), "the second write was made and refused");
    assert_eq!(writer(&mut r, Place::ram(0x4000), end).pc, 0x0342);
    assert_eq!(r.value_at(Place::ram(0x4000), end).unwrap(), 5);
    // its switch lies where the VIC has mirrors, but the VIC doesn't get it
    let program = "    SEI\n    LDA #2\n    STA $D020\n    LDA #3\n    STA $D120\nidle:\n    JMP idle";
    let (mut r, _) = record_on(program, 5, set, "", &[]).unwrap();
    let end = r.end();
    assert_eq!((r.value_at(Place::chip(0xd020), end).unwrap(), r.machine_at(end).bus.vic[0x20] & 15), (2, 2));
}

/// `LDA ($FB),Y` through a mirror of the VIC: the pointer holds what it holds.
#[test]
fn a_pointer_to_a_mirror() {
    let program = "    SEI\n    LDA #$60\n    STA $FB\n    LDA #$D0\n    STA $FC\n    LDY #0\n    LDA ($FB),Y\n    STA $C000\nidle:\n    JMP idle";
    let Some((mut r, _)) = record(program, 5) else { return };
    let end = r.end();
    let c = r.chain(Thing::Reg(Reg::A), end).unwrap();
    let ptr: Vec<u8> = c.steps[0].sources.iter().filter(|s| s.role == Role::Pointer).map(|s| s.value).collect();
    assert_eq!(ptr, [0x60, 0xd0], "{c:?}");
    assert!(c.steps[0].sources.iter().any(|s| s.thing == Thing::Byte(Place::chip(0xd020))));
}

/// A carry that varies went into the sum like the byte that varies.
#[test]
fn a_carry_that_varies_is_offered() {
    let program = "    SEI\n    LDA $DC04\n    CMP #$80\n    LDA $DC05\n    ADC #0\n    STA $C000\nidle:\n    JMP idle";
    let Some((mut r, _)) = record(program, 5) else { return };
    let end = r.end();
    let c = r.chain(Thing::Byte(Place::ram(0xc000)), end).unwrap();
    let End::Splits(v) = &c.end else { panic!("{c:?}") };
    assert_eq!(v.iter().map(|s| s.thing).collect::<Vec<_>>(), [Thing::Reg(Reg::A), Thing::Reg(Reg::Carry)]);
}

/// $DD00 selects the VIC's bank only through lines that are outputs.
#[test]
fn the_bank_as_the_vic_sees_it() {
    let program = "    SEI\n    LDA #0\n    STA $DD00\n    STA $DD02\n    LDA #$14\n    STA $D018\nidle:\n    JMP idle";
    let Some((mut r, _)) = record(program, 5) else { return };
    let end = r.end();
    let p = r.pixel(end, 100, 100).unwrap();
    assert!(p.causes.iter().any(|c| c.place.addr == 0xdd02) && p.causes.iter().all(|c| c.fits), "{p:?}");
    let t = ask(r, "regs; who $0400");
    assert!(t.contains("screen $0400") && t.contains("screen, row 0"), "{t}");
}

/// $D016 written in line 52's cycle 16: the multicolour mode is there from the fifth pixel
/// of the next cycle's draw on. Every cycle around it, on both VICs.
#[test]
fn a_mode_switched_in_mid_line() {
    for old in [false, true] {
        for (reg, on, off, bit) in [("$D016", 0x18, 0x08, 1), ("$D011", 0x5b, 0x1b, 4), ("$D011", 0x3b, 0x1b, 2)] {
            let nops = "    NOP\n".repeat(6);
            let program = format!(
                "{SETUP}    LDX #{on}\n    LDY #{off}\nloop:\n    LDA #60\nwait:\n    CMP $D012\n    BNE wait\n{nops}    STX {reg}\n{nops}    STY {reg}\n    JMP loop"
            );
            let Some((mut r, _)) = record_on(&program, 6, |m| m.bus.set_old_vic(old), "", &[]) else { return };
            let end = r.end();
            let (mut modes, mut mixed) = ([0, 0], 0);
            for y in 60 - 16..63 - 16 {
                for x in 32..352 {
                    let p = r.pixel(end, x, y).unwrap();
                    if let Layer::Graphics { mode, .. } = p.layer {
                        modes[(mode & bit != 0) as usize] += 1;
                    }
                    let c = p.causes.iter().filter(|c| c.what.starts_with("mode"));
                    c.for_each(|c| assert!(c.fits && c.checked, "old {old} {x},{y}: {c:?} in {p:?}"));
                    assert!(p.causes.iter().all(|c| c.fits), "old {old} {x},{y}: {p:?}");
                    let open = p.causes.iter().any(|c| c.what == "where bitmap and characters are" && !c.checked);
                    mixed += open as u32;
                }
            }
            assert!(modes[0] > 20 && modes[1] > 20, "{modes:?}");
            assert!(if bit == 2 { (8..100).contains(&mixed) } else { mixed == 0 }, "old {old} {reg}: {mixed}");
        }
    }
}

#[test]
fn a_list_has_an_end() {
    let Some((r, _)) = record("idle:\n    JMP idle", 2) else { return };
    let mut s = Session::new(r, Labels::default());
    for c in ["disasm $0000 18446744073709551615", "trace 65537", "who $0400 99999", "who ram:$01"] {
        assert!(s.command(c).is_err(), "{c}");
    }
    assert_eq!(s.command("disasm $0000 65536").unwrap().len(), 65536);
}
