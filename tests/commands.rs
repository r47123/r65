//! The three programs as they are called: answers of `c64back` on programs of a few bytes,
//! `explore` on small descriptions, and what `c64run` takes and refuses. Needs the C64 ROMs,
//! the disk tests the 1541's too.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

mod common;

const RUN: &str = env!("CARGO_BIN_EXE_c64run");
const BACK: &str = env!("CARGO_BIN_EXE_c64back");
const EXPLORE: &str = env!("CARGO_BIN_EXE_explore");

fn folder(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A program's exit status and all it said.
fn call(program: &str, d: &Path, args: &[&str], input: &[u8]) -> (i32, String) {
    use std::io::Write;
    let mut c = Command::new(program).current_dir(d).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let _ = c.stdin.take().unwrap().write_all(input); // (it may not read all of it)
    let o = c.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr);
    assert!(!text.contains("panicked"), "{args:?}: {text}");
    (o.status.code().unwrap(), text)
}

/// It ends with `code`, and says each of `parts` one after the other.
#[track_caller]
fn says(program: &str, d: &Path, args: &[&str], code: i32, parts: &[&str]) -> String {
    let (c, text) = call(program, d, args, b"");
    in_order(&text, parts);
    assert_eq!(c, code, "{args:?}: {text}");
    text
}

#[track_caller]
fn in_order(text: &str, parts: &[&str]) {
    let mut at = 0;
    for p in parts {
        match text[at..].find(p) {
            Some(i) => at += i + p.len(),
            None => panic!("no {p:?} from {at} in: {text}"),
        }
    }
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

/// 10 SYS2061, and the code at $080D.
fn program(code: &str) -> Vec<u8> {
    hex(&format!("01080b080a009e32303631000000{code}"))
}

fn lock() -> String {
    format!("{}/examples/explore/lock.prg", env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn c64back_answers() {
    if common::roms().is_none() {
        return;
    }
    let d = folder("commands_back");
    let reu = ["--reu", "512", "--poke", "$df02=20,8,0,0,0,1,0"];
    let cases: &[(&str, &str, &[&str], &[&str])] = &[
        // a write of the script right after the one asked about, two in one moment
        ("78a9128d00c0ad00c04c1608", "who $c000 2; from #2", &["--input", "@$0813 poke $c000=52"],
            &["#1 $c000: $12 -> $34 by no instruction", "#2 $c000: $ff -> $12 by $0810", "#3 $c000 = $12, set by $0810"]),
        ("78ad00c04c1108", "who $c000 2; from #2; from #3", &["--input", "0 poke $c000=5; 0 poke $c000=6"],
            &["#1 $c000: $05 -> $06", "#2 $c000: $ff -> $05", "#3 $c000 = $05", "#4 $c000 = $05"]),
        // a store over the operand of an instruction in the zero page; the chips' own answers
        ("78a9a985f0a90285f1a96085f2ad00dc85f120f0004c2208", "who $f1 2; from a", &["--input", "0 joy2 fire"],
            &["$02 -> $6f by $081d", "$87 -> $02 by $0814", "A = $6f, set by $00f0  LDA #$6f", "from $00f1 = $6f", "set by $081d", "joystick 2"]),
        ("78a9568d00d4a9458d01d4ad00d44c1b08", "from a", &[], &["A = $45", "$d400 (SID) = $45", "the byte last on the SID's bus"]),
        // transfers of the RAM expansion: over an operand, and started by the script
        ("78a9918d01dfa9004c1508", "who $814; from a", &reu,
            &["$0814: $00 -> $ff by a transfer of the RAM expansion, started by $0810", "from $0814 = $ff", "set by a transfer of the RAM expansion"]),
        ("78ad01dfad00c04c1408", "who $c000; from a", &["--reu", "512", "--poke", "$c000=66", "--input", "@$0811 poke $df02=0,192,0,0,0,1,0; +0 poke $df01=145"],
            &["$c000: $42 -> $ff by no instruction", "from $c000 = $ff", "set by no instruction"]),
        // the processor's port
        ("78a5008d00c0a5018d01c04c1808", "who $0; peek $0:2; peek $c000:2; from $c001", &[],
            &["$0000 (processor port) = $2f: not written", "$0000  2f 37", "$c000  2f 37", "$0001 (processor port) = $37, set by $ea79 (ROM)"]),
        ("78a9308501a9008500a5014c1808", "from a; who $0; regs", &[], &["$0001 (processor port) = $17, read from the chip", "$2f -> $00 by $0814", "port $01=$17"]),
        // below a ROM, and a counting instruction on a register: one write
        ("78a9448d00a0ee00a04c1608", "who $a000 2", &[], &["$a000: $44 -> $95 by $0813  INC", "$a000: $55 -> $44 by $0810  STA"]),
        ("78a9028d20d0ee20d04c1608", "who $d020 2", &[], &["$02 -> $f3 by $0813  INC", "$0e -> $02 by $0810  STA"]),
        // pictures: multicolour text, sprites of several kinds, behind the text, the bank changed in the frame, no row
        ("78a9188d18d0a9188d16d0a9018d0004a9408d0820a90d8d00d8a9028d22d04c2c08", "pixel 32,35", &[], &["is red (2): multicolour text", "$d022 (background colour 1) = $02, written by $0829"]),
        ("78a9c08df807a9408d0030a9188d00d0a9328d01d0a9018d15d0a9018d1cd0a9028d25d04c3108", "pixel 32,35", &[],
            &["is red (2): sprite 0", "$d025", "written by $082e", "where the pointers are", "sprite multicolour: $d01c", "written by $0829"]),
        ("78a9c08df807a9808d0030a9188d00d0a9328d01d0a9018d15d0a9018d1dd0a9018d17d0a9028d27d04c3608", "pixel 33,36", &[],
            &["is red (2): sprite 0", "double height: $d017", "written by $082e", "double width: $d01d", "written by $0829"]),
        ("78a9a08d0004a9058d00d8a9c08df807a9808d0030a9188d00d0a9328d01d0a9018d15d0a9018d1bd0a9028d27d04c3b08", "pixel 32,35", &[],
            &["is green (5): text", "not seen: sprite 0", "behind the picture: $d01b", "written by $0833"]),
        ("78a9028d00dda9188d18d0a9018d0044a9808d0a20a9058d00d8a934cd12d0d0fba9038d00dd4c3308", "go f2; pixel 32,37", &[],
            &["is green (5): text", "VIC bank: $dd00", "= $03, written by $0830", "VIC bank (screen): $dd00", "= $02, written by $0810"]),
        ("78a9ff8dff3fa9068d21d0a9028d20d0a9f9cd12d0d0fba9138d11d0a9fccd12d0d0fba91b8d11d0a95b8d11d0a9008dff394c3f08", "go f2:80; pixel 32,8", &[],
            &["is blue (6): no row of characters", "idle byte: $39ff = $00, written by $083c"]),
        // what else goes into A; a mirror of a register; the stack round its end
        ("78a910a2108b104c1408", "from a", &[], &["ANE #$10", "from A = $10", "from X = $10", "a constant"]),
        ("78a9918d21dfa9004c1508", "who $df01; who $df21; who $814", &reu, &["$df01 (chip): $10 -> $91 by $0810", "$df01 (chip): $10 -> $91 by $0810", "started by $0810  STA $df21"]),
        ("78a2009aa911484c1408", "stack 1; who $100", &[], &["$0100 (stack): $33 -> $11 by $0813  PHA", "SP=$ff: 1 byte on the stack, round the end", "$33 -> $11"]),
        // an operand put there first, and changed after the opcode: by an indexed store too
        ("78a200a90295f1a02088d0fda9a995f0a96095f2ad00dc95f120f0004c2908", "who $f1 2; from a", &["--input", "0 joy2 fire"],
            &["$02 -> $6f by $0824", "$87 -> $02 by", "from $00f1 = $6f", "set by $0824", "joystick 2"]),
        // the script starts the transfer, after an instruction that stored in the same register
        ("78a9108d01dfad00c04c1608", "who $df01 2; who $c000; from a", &["--reu", "512", "--poke", "$c000=66", "--input", "@$0813 poke $df02=0,192,0,0,0,1,0;+0 poke $df01=145"],
            &["$10 -> $91 by no instruction", "$10 by $0810", "$c000: $42 -> $ff by no instruction", "from $c000 = $ff", "set by no instruction"]),
        // other registers in the expansion port are none of the RAM expansion's
        ("78a9128d10dfa9348d30dfad10df4c1b08", "who df10; who df30; from a", &["--expansion", "ramcart", "--reu", "128"],
            &["$df10", "$12 by $0810", "$df30", "$34 by $0815", "from $df10", "= $12"]),
        // the stack: pulled again and set anew; round the end twice, by an interrupt's push; pulled there
        ("78a2009aa9114868a2ff9aa922484c1b08", "stack 3", &[], &["SP=$fe: 1 byte on the stack"]),
        ("78a2009aa91148a2ff9aa922484c1a08", "stack 3", &[], &["SP=$fe: 1 byte on the stack"]),
        ("78a2019aa9114848484c1608", "stack 4", &[], &["SP=$fe: 3 bytes on the stack, round the end"]),
        ("78a2019aa911484848684c1708", "stack 4", &[], &["SP=$ff: 2 bytes on the stack, round the end"]),
        // all the way round and pulled again; an interrupt right after TXS
        ("78a2009aa91148a922a0ff4888d0fca0ff6888d0fc02", "stack 4", &[], &["$0100 (stack): ", "-> $11", "SP=$ff: 1 byte on the stack, round the end"]),
        ("78a9018d1ad0a92b8d12d0a200a0ff88d0fda92b8d1403a9088d1503589a02", "visit ff48; stack 4", &[], &["$01fe", "$01ff", "$0100", "SP=$fd: 3 bytes on the stack, round the end"]),
        // a loop copies code to where something else stood a little before; so does a transfer of the script's
        ("78a9118d01c0a02088d0fda200bd29089d00c0e8e003d0f52000c002a94260", "who c001 2; from a", &[],
            &["$11 -> $42 by $081d", "-> $11 by $0810", "A = $42", "in the code as it was put there"]),
        ("78a9908d01dfa9108d01df2000c002", "who c001; from a",
            &["--reu", "128", "--poke", "0900=169,66,96", "--poke", "df02=0,9,0,0,0,3,0", "--input", "@0818 poke df02=0,192,0,0,0,3,0;+0 poke df01=145"],
            &["-> $42 by no instruction", "A = $42", "in the code as it was put there"]),
        // whatever stood there before; a copy that moves its pointers instead of an index
        ("78a9908d01dfa9108d01df2000c002", "who c001 2; from a",
            &["--reu", "128", "--poke", "0900=169,66,96", "--poke", "df02=0,9,0,0,0,3,0", "--input", "@0815 poke c001=17;@0818 poke df02=0,192,0,0,0,3,0;+0 poke df01=145"],
            &["-> $42 by no instruction", "-> $11 by no instruction", "A = $42", "in the code as it was put there"]),
        ("78a9118d01c0a90085fb85fda90985fca9c085fea000b1fb91fde6fbe6fda5fbc903d0f22000c002", "who c001 2; from a", &["--poke", "0900=169,66,96"],
            &["$11 -> $42 by $0825", "A = $42", "in the code as it was put there"]),
        // two passes of two stores: the byte of the first pass was put there with the first pass's opcode
        ("78a002a200bd00099d00c0bd01099d01c088d0f12000c002", "who c001 2; from a", &["--poke", "0900=169,66", "--poke", "c002=96"],
            &["-> $42 by $081b", "A = $42", "in the code as it was put there"]),
        // one store puts opcode and operand there and then changes the operand
        ("78a200a9a9202508e8a902202508ad00dc2025082000c0029d00c060", "from a", &["--poke", "c002=96", "--input", "0 joy2 fire"],
            &["from $c001 = $6f", "joystick 2"]),
        // cartridges that answer no read there leave the RAM expansion its mirrors
        ("78a9558d22dfad02df4c1608", "who df02; who df22; from a", &["--reu", "128", "--expansion", "plus60k"], &["$55 by $0810", "$55 by $0810", "from $df02 (chip) = $55"]),
        // the program readies the next transfer while the script's is still to come
        ("78a202a9819dffdead00c002", "who c000; from a",
            &["--reu", "128", "--poke", "c000=66", "--poke", "df02=0,192,0,0,0,1,0", "--input", "@read:de01 poke df01=145"],
            &["$c000: $42 -> $ff by no instruction", "set by no instruction"]),
        // the RAM below the port
        ("4c0d08", "peek ffff:3; peek ram:ffff:3; peek ram:0:2", &[], &["$ffff  ff 2f 37", "$ffff  ff 00 00", "$0000  00 00"]),
        // bytes on both sides of a boundary
        ("4c0d08", "peek cfff:2; peek d3ff:2; quit; nonsense", &["--poke", "d000=9", "--poke", "d400=11", "--labels", "-"], &["$cfff  ff 09", "$d3ff  ff 0b"]),
    ];
    for (i, (code, question, more, parts)) in cases.iter().enumerate() {
        let p = format!("{i}.prg");
        std::fs::write(d.join(&p), program(code)).unwrap();
        says(BACK, &d, &[&[&p, "--frames-after-start", "5"], *more, &["-c", question]].concat(), 0, parts);
    }
    // what it is called with
    let max = u64::MAX.to_string();
    std::fs::write(d.join("jam.prg"), program("02")).unwrap();
    says(BACK, &d, &["jam.prg", "--frames-after-start", "60000000000000", "-c", "regs"], 0, &["A=$"]);
    says(BACK, &d, &["0.prg", "--labels", "-h"], 2, &["c64back: --labels"]);
    for bad in [["--frames", &max], ["--frames-after-start", &max], ["--ntsc", "--ntsc-old"]] {
        says(BACK, &d, &[&["0.prg"], &bad[..], &["-c", "regs"]].concat(), 2, &["c64back: --"]);
    }
    let (code, text) = call(BACK, &d, &["0.prg", "--frames-after-start", "5"], b"regs\n\xff\nregs\n");
    assert!(code == 1 && text.matches("A=$").count() == 1, "{code} {text}");
}

/// A description on five bytes of program at $0800.
fn best(d: &Path, code: &str, rest: &str, args: &[&str], code_: i32, parts: &[&str]) -> String {
    std::fs::write(d.join("p.prg"), hex(&format!("0008{code}"))).unwrap();
    std::fs::write(d.join("d.txt"), format!("program p.prg\nmachine flat\nstep call $800\n{rest}\n")).unwrap();
    says(EXPLORE, d, &[&["d.txt", "--best"], args].concat(), code_, parts)
}

#[test]
fn explore_best_answers() {
    let d = folder("commands_best");
    let one = ["--versions", "1"];
    // lost, or won, before the last part of an input
    let two = "input go: poke $21=1 / poke $21=2\nscore [$20]\n";
    best(&d, "e62060", &format!("{two}goal $20=2\nlose $20=1"), &one, 3, &["1 × $20=1", "NOT REACHED"]);
    best(&d, "e62060", &format!("{two}goal $20=1"), &one, 0, &["score 1, 1 step", "at all 2 moments"]);
    // the time runs out in the only version: what it had is kept
    let text = best(&d, "a200cad0fde62060", "input go:\ngoal $21=3\nscore [$20]", &["--seconds", "1", "--threads", "1", "--length", "1000000", "--versions", "1"], 3, &["the time was up", "NOT REACHED when the time"]);
    assert!(!text.contains("the best moment: score 0"), "{text}");
    // the keys of the moments count to the memory too
    let keys = format!("input go:\ngoal $22=1\nscore word($20)\nkeep {}", vec!["word($20)"; 500].join(","));
    let text = best(&d, "e620d002e62160", &keys, &["--versions", "160", "--length", "200", "--memory", "1", "--threads", "1"], 3, &["kept"]);
    let kept: usize = text.split(", ").find_map(|p| p.split(" moments kept").next().filter(|_| p.contains(" moments kept"))).unwrap().parse().unwrap();
    assert!((20..250).contains(&kept), "{text}");
    // limits, and sums past the end
    let plain = "input go:\ngoal $20=1\nscore [$20]";
    best(&d, "e62060", plain, &["--versions", "0"], 2, &["--versions: at least 1"]);
    best(&d, "e62060", plain, &["--length", "0"], 2, &["--length: at least 1"]);
    best(&d, "e62060", "input go:\ngoal $20=3\nscore 4294967295 * 4294967295 - 4294967295 * 4294967294 + [$20]", &one, 2, &["past what 64 bits hold"]);
    let many = format!("input go:\ngoal $20=2\nscore [$20]\n{}", "keep [$20]\n".repeat(120_000));
    best(&d, "e62060", &many, &["--memory", "1"], 2, &["keep: ", "too much for this memory limit"]);
    // a version after the winner that goes wrong is none, however many work at once
    let calls = "; call $801".repeat(16);
    let late = format!("input bad: poke $20=2\ninput good: poke $20=1{calls}\ngoal $20=1\nscore 4294967295 * 4294967295 when $20=2\n");
    for t in ["1", "2", "3", "2", "3"] {
        best(&d, "60a230a00088d0fdcad0f860", &late, &["--seed", "1", "--length", "1", "--versions", "2", "--threads", t], 0, &["score 0, 1 step"]);
    }
    // registers without spaces
    best(&d, "85208621842260", "input go: a=3; x=5; y=9\ngoal $20=3\nscore sum($20:3)", &one, 0, &["score 17"]);
}

#[test]
fn explore_whole_machine_answers() {
    if common::roms().is_none() {
        return;
    }
    let d = folder("commands_explore");
    let lock = lock();
    let write = |name: &str, text: String| std::fs::write(d.join(name), text).unwrap();
    // `play` alone gives the start that is compared
    std::fs::write(d.join("p.prg"), program("78a9018d00c04c1308")).unwrap();
    write("play", "program p.prg\nmachine c64\nstart $e5d4\nplay 0 poke $c000=0\nstep frames 2\ninput go:\ngoal $c000=1\nscore [$c000]\n".into());
    says(EXPLORE, &d, &["play", "--best", "--versions", "1"], 0, &["at all 2 moments"]);
    // the saved machine gets longer in the search
    write("grow", format!("program {lock}\nmachine c64\nstart $082a:3\nstep frames 1\ninput wait: poke $d020=3; poke $c000+=1\nsetup poke $c000=0\nstate $c000\ngoal $c000=3\n"));
    says(EXPLORE, &d, &["grow", "--states", "10"], 0, &["searched 4 states", "takes 3 steps"]);
    // a loaded machine that stands at the step's address already: the script waits for the next time
    says(RUN, &d, &[&lock, "--cycles", "3003536", "--save-state", "s"], 0, &["pc $082a"]);
    write("load", "machine c64\nload s\nstep to 082a\ninput press: joy2 fire / joy2 -\nstate 32:5\ngoal 35 = 2\n".into());
    says(EXPLORE, &d, &["load", "--first", "--walks", "0", "--script", "way"], 0, &["press"]);
    says(RUN, &d, &["--load-state", "s", "--input", "way", "--frames-after-start", "4", "--expect", "35=2"], 0, &["ok   expect"]);
    // the goal before the last part: the script ends there
    write("parts", format!("program {lock}\nmachine c64\nstart $082a\nstep frames 2\nsetup poke $c000=0\ninput a: poke $c000=1 / poke $c000=2 / poke $c000=3\ngoal $c000=2\nscore [$c000]\n"));
    says(EXPLORE, &d, &["parts", "--best", "--versions", "3", "--script", "way"], 0, &["score 2, 1 step, 4 frames"]);
    assert!(!std::fs::read_to_string(d.join("way")).unwrap().contains("=3"));
    write("parts", format!("program {lock}\nmachine c64\nstart $082a\nstep frames 1\nsetup poke $c000=0\ninput a: poke $c000=1 / poke $c000=2 / poke $c000+=1\nstate $c000\ngoal $c000=2\n"));
    says(EXPLORE, &d, &["parts", "--first", "--walks", "0", "--script", "way"], 0, &["takes 1 step"]);
    assert!(std::fs::read_to_string(d.join("way")).unwrap().trim_end().ends_with("poke $c000=2"));
    says(EXPLORE, &d, &["parts", "--first", "--walks", "0", "--script", "./parts"], 2, &["parts"]);
    says(EXPLORE, &d, &["parts", "--first", "--walks", "0", "--script", "one", "--way", "./one"], 2, &["one"]);
    assert!(!d.join("one").exists());
    // a transfer in the first part takes three frames: so long does it last in the script too
    std::fs::write(d.join("long.prg"), program("ad00c0c901d005a9018d01c04c0d08")).unwrap();
    says(RUN, &d, &["long.prg", "--reu", "128", "--cycles", "2970700", "--save-state", "l"], 0, &[]);
    let go = "input go: poke df07=0,0; poke df01=144 / poke c000=1 / poke c000=2 / poke c000+=1";
    write("long", format!("machine c64\nload l\nstep frames 1\nsetup poke c000=0,0\n{go}\nstate c000:2\ngoal c000=2 & c001=1\n"));
    says(EXPLORE, &d, &["long", "--first", "--walks", "0", "--script", "way"], 0, &["takes 1 step"]);
    says(RUN, &d, &["--load-state", "l", "--input", "way", "--frames-after-start", "7", "--expect", "c001=1"], 0, &["ok   expect"]);
    // no result over anything the description names
    std::fs::copy(&lock, d.join("lock.prg")).unwrap();
    std::fs::write(d.join("names"), "al C:0020 .hand\n").unwrap();
    write("own", "labels names\nprogram lock.prg\nstep call $800\ninput go:\nstate $20\ngoal $20=2\n".into());
    for f in ["own", "lock.prg", "names"] {
        says(EXPLORE, &d, &["own", "--states", "2", "--walks", "0", "--way", &format!("./{f}")], 2, &["is the description or a file it names"]);
    }
    // `for N` inside a text is text
    write("text", format!("program {lock}\nmachine c64\nstart 082a\nstep to 082a\ninput msg: type \"READY for 1\"\nstate 32\ngoal 32 = 7\n"));
    write("none", String::new());
    says(EXPLORE, &d, &["text", "--play", "none"], 3, &["neither the goal nor lost"]);
    write("bare", format!("program {lock}\nmachine c64\nstart 082a\nstep to 082a\ninput msg: type READY for 1\nstate 32\ngoal 32 = 7\n"));
    says(EXPLORE, &d, &["bare", "--play", "none"], 3, &["neither the goal nor lost"]);
    // a watched range named often is kept once
    std::fs::write(d.join("i.prg"), hex("0010e62060")).unwrap();
    write("often", format!("program i.prg\nstep call $1000 until {}\nstate $20\ngoal $20=1\ninput run:\n", vec!["changes $0000:65536"; 32].join(" | ")));
    says(EXPLORE, &d, &["often", "--memory", "1", "--first", "--walks", "0"], 0, &["takes 1 step"]);
    // what it is called with
    says(EXPLORE, &d, &["often", "--states", "2", "--walks", "0", "--way", "--first"], 2, &["--way wants a value"]);
    says(EXPLORE, &d, &["often", "--states", "2", "--walks", "0", "--way", "-h"], 2, &["--way wants a value"]);
    write("programs", format!("{}step call $1000\nstate $20\ngoal $20=1\ninput run:\n", "program i.prg\n".repeat(257)));
    says(EXPLORE, &d, &["programs", "--walks", "0"], 2, &["more than 256 programs"]);
    says(EXPLORE, &d, &["often", "--walks", "0", "--memory", "17592186044416"], 2, &["--memory: too many"]);
}

#[cfg(unix)]
#[test]
fn a_name_that_is_no_text() {
    use std::os::unix::ffi::OsStrExt;
    let o = Command::new(EXPLORE).arg(std::ffi::OsStr::from_bytes(b"\xff")).output().unwrap();
    assert_eq!(o.status.code(), Some(2), "{o:?}");
}

#[test]
fn c64run_scripts() {
    if common::roms().is_none() {
        return;
    }
    let d = folder("commands_scripts");
    let lock = lock();
    // a transfer's read is none of the CPU's
    let reu = "@$080d poke $df02=0,220,0,0,0,1,0;+0 poke $df01=144;@read:$dc00 poke $c000=42";
    says(RUN, &d, &[&lock, "--cycles", "2970610", "--reu", "128", "--input", reu, "--peek", "$c000"], 0, &["@read:$dc00: did not happen", "$c000: ff"]);
    // LDA #$2A in the VIC's registers: two reads in one instruction, and each counts once
    std::fs::write(d.join("k.prg"), program("78a9a98d00d0a92a8d01d04c00d0")).unwrap();
    let two = "@read:$d000 poke $c000=1;@read:$d001 poke $c001=2;+0 poke $c002=3";
    says(RUN, &d, &["k.prg", "--cycles", "2970620", "--input", two, "--peek", "$c000:3"], 0, &["(cycle 2970614)", "(cycle 2970615)", "$c000: 01 02 03"]);
    says(RUN, &d, &["k.prg", "--cycles", "2970620", "--input", &two.replace("d001", "d000"), "--peek", "$c000:3"], 0, &["(cycle 2970614)", "did not happen", "$c000: 01 ff"]);
    // each `keys` line in the log is what it held, two of them in one instruction too
    says(RUN, &d, &["k.prg", "--cycles", "2970616", "--input", "@read:d000 keys a;@read:d001 keys b", "--input-log", "log"], 0, &["(cycle 2970614)", "(cycle 2970615)"]);
    let log = std::fs::read_to_string(d.join("log")).unwrap();
    let keys: Vec<&str> = log.lines().filter(|l| l.contains("keys")).collect();
    assert!(keys.len() == 2 && keys[0].split("keys").nth(1) != keys[1].split("keys").nth(1), "{log}");
    // a read in the last instruction happened
    says(RUN, &d, &[&lock, "--cycles", "2983892", "--input", "@read:$dc00 poke $c000=42", "--peek", "$c000"], 0, &["@read:$dc00: frame 1 (cycle 2983891)", "2a"]);
    // the poke that ends the run is in the log
    says(RUN, &d, &[&lock, "--frames-after-start", "5", "--input", "2 poke 0400=1,2", "--until-text", "AB", "--input-log", "log"], 0, &["ok   until"]);
    assert!(std::fs::read_to_string(d.join("log")).unwrap().ends_with("poke 0400 01 02\n"));
    // a transfer that the expansion took
    let took = "@$080d poke $c000=42;+0 poke $d100=128;+0 poke $df02=0,192,1,0,0,1,0;+0 poke $df01=145";
    says(RUN, &d, &[&lock, "--frames-after-start", "2", "--reu", "128", "--expansion", "plus60k", "--input", took, "--watch", "$c000"], 0,
        &["$c000 2a -> 00", "transfer of the RAM expansion", "not stored"]);
    // labels from a pipe, read once
    let labels = std::fs::read(lock.replace(".prg", ".txt")).unwrap();
    let (code, text) = call(RUN, &d, &[&lock, "--profile", "/dev/stdin", "--peek", "hand", "--frames-after-start", "10"], &labels);
    assert!(code == 0 && text.contains("peek $0020:"), "{text}");
    // no more than a script or a label file can be
    std::fs::write(d.join("big"), vec![b'#'; 16_000_001]).unwrap();
    says(RUN, &d, &[&lock, "--input", "big", "--frames-after-start", "1"], 2, &["too big for an input script"]);
    says(BACK, &d, &[&lock, "--input", "big", "--frames-after-start", "1", "-c", "regs"], 2, &["too big for an input script"]);
    // all scripts together
    std::fs::write(d.join("half"), vec![b'#'; 8_000_001]).unwrap();
    says(RUN, &d, &[&lock, "--input", "half", "--input", "half", "--frames-after-start", "1"], 2, &["too big for an input script"]);
    says(BACK, &d, &[&lock, "--input", "half", "--input", "half", "--frames-after-start", "1", "-c", "regs"], 2, &["too big for an input script"]);
    says(RUN, &d, &[&lock, "--labels", "big", "--frames-after-start", "1"], 2, &["too big for a label file"]);
    for v in [["--ntsc", "--ntsc-old"], ["--ntsc-old", "--ntsc"]] {
        says(RUN, &d, &[&[&lock[..], "--frames-after-start", "1"], &v[..]].concat(), 2, &["one of them only"]);
    }
    says(RUN, &d, &[&lock, "--frames-after-start", "1", "--shot", "x", "--ram", "./x"], 2, &["both be written to the file"]);
    assert!(!d.join("x").exists());
    says(RUN, &d, &[&lock, "--frames-after-start", "2", "--shots-every", "1:1-1", ".", "--save-state", "./f000001.png"], 2, &["the pictures of --shots-every have such names"]);
    says(RUN, &d, &["k.prg", "--frames-after-start", "1", "--ram", "./k.prg"], 2, &["--ram would be written over", "which the run reads"]);
    std::fs::write(d.join("dma.prg"), program("78a9a98d00d0a92a8d01d04c00d0")).unwrap();
    // a picture's name in a frame that gets none; something that is no file after all
    says(RUN, &d, &[&lock, "--frames-after-start", "2", "--shots-every", "1:1-1", "pics", "--ram", "pics/f000002.png"], 0, &[]);
    says(RUN, &d, &[&lock, "--frames-after-start", "1", "--input", "0 keys a", "--ram", "./0 keys a"], 0, &[]);
    // with a RAM expansion too, as long as nothing is transferred
    says(RUN, &d, &["dma.prg", "--reu", "128", "--frames-after-start", "7", "--shots-every", "3:2-7", "pics", "--shot", "pics/f000004.png"], 0, &[]);
    // but a transfer can carry the run past the frame, to a later one's name: what was there stays
    std::fs::write(d.join("f000004.png"), "old").unwrap();
    says(RUN, &d, &["dma.prg", "--reu", "128", "--frames-after-start", "7", "--input", "@read:d000 poke df01=144", "--shots-every", "3:2-7", ".", "--ram", "f000004.png"], 2,
        &["f000004.png", "nothing written there"]);
    assert_eq!(std::fs::read(d.join("f000004.png")).unwrap(), b"old");
    // the machine's own ROMs
    let m = r65::c64::C64::new(r65::c64::Roms::find().unwrap());
    let rom = |from: u16| (0..0x2000).map(|i| m.bus.peek(from + i)).collect::<Vec<u8>>();
    let (kernal, basic) = (rom(0xe000), rom(0xa000));
    std::fs::create_dir_all(d.join("roms")).unwrap();
    for (n, b) in [("kernal-901227-03.bin", &kernal[..]), ("basic-901226-01.bin", &basic[..]), ("chargen-901225-01.bin", &[0; 4096][..])] {
        std::fs::write(d.join("roms").join(n), b).unwrap();
    }
    let o = Command::new(RUN).current_dir(&d).env("R65_C64_ROMS", "roms").args(["k.prg", "--frames-after-start", "1", "--ram", "roms/basic-901226-01.bin"]).output().unwrap();
    assert!(o.status.code() == Some(2) && String::from_utf8_lossy(&o.stderr).contains("which the run reads"), "{o:?}");
    assert!(std::fs::read(d.join("roms/basic-901226-01.bin")).unwrap() == basic);
    // a script like a picture: it is still there
    std::fs::write(d.join("f000001.png"), "0 joy2 fire\n").unwrap();
    says(RUN, &d, &[&lock, "--frames-after-start", "2", "--shots-every", "1:1-1", ".", "--input", "f000001.png"], 2, &["f000001.png", "nothing written there"]);
    assert_eq!(std::fs::read(d.join("f000001.png")).unwrap(), b"0 joy2 fire\n");
    std::fs::remove_file(d.join("f000001.png")).unwrap();
    // a loaded state only by the state that follows it
    says(RUN, &d, &[&lock, "--frames-after-start", "1", "--save-state", "s"], 0, &[]);
    let state = std::fs::read(d.join("s")).unwrap();
    for o in ["--input-log", "--ram", "--shot", "--wav", "--sid-log"] {
        says(RUN, &d, &["--load-state", "s", "--frames-after-start", "1", o, "s"], 2, &["would be written over s"]);
    }
    assert!(std::fs::read(d.join("s")).unwrap() == state);
    // a transfer takes frames: what counts from the read before it comes before a later line
    let late = "3 poke c000=3;@read:d000 poke df01=144;+1 poke c000=2";
    says(RUN, &d, &["dma.prg", "--reu", "128", "--frames-after-start", "7", "--input", late, "--expect", "c000=3"], 0, &["ok   expect"]);
    std::fs::write(d.join("in"), "0 joy2 fire\n").unwrap();
    says(RUN, &d, &["k.prg", "--frames-after-start", "1", "--input", "in", "--input-log", "in"], 2, &["--input-log would be written over"]);
    says(RUN, &d, &["k.prg", "--frames-after-start", "1", "--shot", "-h"], 2, &["--shot"]);
    #[cfg(unix)]
    {
        // a link to a file that is not there yet; `A` and `a` are one only where the file system says so
        std::os::unix::fs::symlink("later", d.join("link")).unwrap();
        // the program from a descriptor; a link that leads there once a folder is made
        let k = std::fs::read(d.join("k.prg")).unwrap();
        let o = Command::new(RUN).current_dir(&d).args(["/dev/stdin", "--frames-after-start", "1", "--ram", "k.prg"]).stdin(std::fs::File::open(d.join("k.prg")).unwrap()).output().unwrap();
        assert!(o.status.code() == Some(2) && std::fs::read(d.join("k.prg")).unwrap() == k, "{o:?}");
        std::os::unix::fs::symlink("missing/..", d.join("round")).unwrap();
        says(RUN, &d, &["k.prg", "--frames-after-start", "1", "--save-state", "missing/s", "--ram", "round/k.prg"], 2, &["nothing written there"]);
        assert!(std::fs::read(d.join("k.prg")).unwrap() == k);
        std::fs::remove_dir_all(d.join("missing")).unwrap();
        says(RUN, &d, &["k.prg", "--frames-after-start", "1", "--save-state", "missing/s", "--shot", "new", "--ram", "round/new"], 2, &["nothing written there"]);
        assert!(std::fs::read(d.join("new")).unwrap().starts_with(b"\x89PNG"));
        says(RUN, &d, &[&lock, "--frames-after-start", "1", "--shot", "link", "--ram", "later"], 2, &["both be written to the file"]);
        // a picture's name that leads to another file, a result or not: no picture goes there
        std::fs::write(d.join("result"), "old").unwrap();
        for (to, now, ram) in [("result", Some("old"), "result"), ("fresh", None, "fresh"), ("result", Some("old"), "gone/../result"), ("result", Some("old"), "other")] {
            std::os::unix::fs::symlink(to, d.join("f000001.png")).unwrap();
            says(RUN, &d, &["k.prg", "--frames-after-start", "2", "--shots-every", "1:1-1", ".", "--save-state", "gone/s", "--ram", ram], 2, &["a link to another file", "nothing written there"]);
            assert_eq!(std::fs::read(d.join(to)).ok(), now.map(|n| n.as_bytes().to_vec()));
            let _ = std::fs::remove_dir_all(d.join("gone"));
            std::fs::remove_file(d.join("f000001.png")).unwrap();
        }
        std::fs::write(d.join("Case"), "").unwrap();
        let one = d.join("cASE").exists();
        says(RUN, &d, &[&lock, "--frames-after-start", "1", "--shot", "tmp-Zz", "--ram", "tmp-zz"], if one { 2 } else { 0 }, &[]);
    }
    assert!(!d.join("later").exists() && !d.join("f000001.png").exists());
    says(RUN, &d, &[&lock, "--frames-after-start", "1", "--shot", "/dev/null", "--ram", "/dev/null"], 0, &[]);
    // a recording that goes on keeps its voices off, unless told otherwise
    let song = format!("{}/tests/data/vice/sidsound.prg", env!("CARGO_MANIFEST_DIR"));
    let sound = |n: &str| std::fs::read(d.join(n)).unwrap()[44..].to_vec();
    let whole = ["--cycles", "3300000", "--wav"];
    says(RUN, &d, &[&[&song[..], "--mute", "1,d"], &whole[..], &["whole"]].concat(), 0, &[]);
    says(RUN, &d, &[&song, "--mute", "1,d", "--cycles", "3100000", "--wav", "first", "--save-state", "s"], 0, &[]);
    says(RUN, &d, &[&["--load-state", "s"], &whole[..], &["rest"]].concat(), 0, &[]);
    says(RUN, &d, &[&["--load-state", "s", "--mute", "2"], &whole[..], &["other"]].concat(), 0, &[]);
    assert!([sound("first"), sound("rest")].concat() == sound("whole"));
    assert!(sound("rest") != sound("other"));
}

#[test]
fn c64run_disks() {
    if common::roms().is_none() || common::drive_rom().is_none() {
        return;
    }
    let d = folder("commands_disks");
    let lock = lock();
    let mut disk = vec![0; 174_848];
    std::fs::write(d.join("a.d64"), &disk).unwrap();
    disk[0] = 1;
    std::fs::write(d.join("b.d64"), &disk).unwrap();
    std::fs::write(d.join("p.p64"), [&b"P64-1541"[..], &[0; 16]].concat()).unwrap();
    std::fs::create_dir(d.join("sub")).unwrap();
    let sub = d.join("sub");
    let short = ["--frames-after-start", "9"];
    let with = |disk: &'static str, script: &'static str, more: &[&'static str]| -> Vec<String> {
        [&[&lock[..], "--disk", disk, "--input", script], &short[..], more].concat().iter().map(|s| s.to_string()).collect()
    };
    let run = |args: Vec<String>, code: i32, parts: &[&str]| says(RUN, &d, &args.iter().map(|s| &s[..]).collect::<Vec<_>>(), code, parts);
    // a saved machine knows its disks by names that lead nowhere from another folder
    run(with("a.d64", "0 disk b.d64", &["--save-state", "s"]), 0, &[]);
    let original = std::fs::read(d.join("a.d64")).unwrap();
    says(RUN, &sub, &["--load-state", "../s", "--frames-after-start", "1", "--disks-out", ".."], 2, &["could be the disk itself"]);
    says(RUN, &sub, &["--load-state", "../s", "--frames-after-start", "1", "--disk-out", "../a.d64"], 2, &["one of the run's disks itself"]);
    // also when another file has the name in the folder it goes on in
    std::fs::write(sub.join("a.d64"), &disk).unwrap();
    std::fs::write(sub.join("b.d64"), &original).unwrap();
    says(RUN, &sub, &["--load-state", "../s", "--frames-after-start", "1", "--disks-out", ".."], 2, &["could be the disk itself"]);
    says(RUN, &sub, &["--load-state", "../s", "--frames-after-start", "1", "--ram", "../b.d64"], 2, &["that is a disk of the run (b.d64), or could be"]);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("a.d64", d.join("alias")).unwrap();
        // the disk was a link itself, and another link leads through it
        std::fs::write(d.join("image"), &original).unwrap();
        std::os::unix::fs::symlink("image", d.join("chain.d64")).unwrap();
        std::os::unix::fs::symlink("chain.d64", d.join("through")).unwrap();
        run(with("chain.d64", "0 keys a", &["--save-state", "sc"]), 0, &[]);
        says(RUN, &d, &["--load-state", "sc", "--frames-after-start", "1", "--save-state", "made/s", "--ram", "made/../through"], 2, &["that is a disk of the run (chain.d64), or could be"]);
        assert!(std::fs::read(d.join("image")).unwrap() == original);
        says(RUN, &sub, &["--load-state", "../s", "--frames-after-start", "1", "--ram", "../alias"], 2, &["that is a disk of the run (a.d64), or could be"]);
        // by a picture's name; by a way that is there only once a folder is made
        std::os::unix::fs::symlink("a.d64", d.join("f000001.png")).unwrap();
        says(RUN, &sub, &["--load-state", "../s", "--frames-after-start", "2", "--shots-every", "1:1-1", ".."], 2, &["nothing written there"]);
        std::fs::remove_file(d.join("f000001.png")).unwrap();
        says(RUN, &sub, &["--load-state", "../s", "--frames-after-start", "1", "--save-state", "made/s", "--ram", "made/../../a.d64"], 2, &["nothing written there"]);
        // that name can itself be a link to a file with another
        std::fs::remove_dir_all(sub.join("made")).unwrap();
        std::fs::rename(d.join("a.d64"), d.join("store")).unwrap();
        std::os::unix::fs::symlink("store", d.join("a.d64")).unwrap();
        says(RUN, &sub, &["--load-state", "../s", "--frames-after-start", "1", "--save-state", "made/s", "--ram", "made/../../a.d64"], 2, &["nothing written there"]);
        std::fs::remove_file(d.join("a.d64")).unwrap();
        std::fs::rename(d.join("store"), d.join("a.d64")).unwrap();
        // the first of two disks from a descriptor
        let o = Command::new(RUN).current_dir(&d).args([&lock, "--disk", "/dev/stdin", "--input", "0 disk b.d64", "--frames-after-start", "2", "--disk-out", "a.d64"])
            .stdin(std::fs::File::open(d.join("a.d64")).unwrap()).output().unwrap();
        assert!(o.status.code() == Some(2), "{o:?}");
    }
    assert!(std::fs::read(d.join("a.d64")).unwrap() == original && std::fs::read(d.join("b.d64")).unwrap() == disk);
    says(RUN, &d, &["--load-state", "s", "--frames-after-start", "1", "--disks-out", "again"], 0, &[]);
    says(RUN, &d, &["--load-state", "s", "--frames-after-start", "1", "--disks-out", "again"], 2, &["could be the disk itself"]);
    // no other result over a disk either; a state over itself, and the only disk, on purpose
    for o in ["--save-state", "--ram", "--input-log", "--shot"] {
        run(with("a.d64", "0 disk b.d64", &[o, "sub/../b.d64"]), 2, &["that is a disk of the run (b.d64)"]);
        says(RUN, &d, &["--disk", "a.d64", "--frames-after-start", "1", o, "a.d64"], 2, &["a.d64"]);
    }
    assert!(std::fs::read(d.join("a.d64")).unwrap() == original && std::fs::read(d.join("b.d64")).unwrap() == disk);
    says(RUN, &d, &["--load-state", "s", "--frames-after-start", "1", "--save-state", "s"], 0, &[]);
    std::fs::write(d.join("only.d64"), &original).unwrap();
    for _ in 0..2 {
        says(RUN, &d, &[&lock, "--disk", "only.d64", "--frames-after-start", "1", "--disk-out", "only.d64", "--disks-out", "too"], 0, &[]);
    }
    assert!(d.join("too/only.d64").exists());
    // two results in one file, there already or not
    run(with("a.d64", "0 disk b.d64", &["--disk-out", "out/a.d64", "--disks-out", "out"]), 2, &["--disk-out and --disks-out would both"]);
    run(with("a.d64", "0 disk b.d64", &["--save-state", "out/../out/a.d64", "--disks-out", "out"]), 2, &["--save-state and --disks-out would both"]);
    assert!(!d.join("out/a.d64").exists());
    run(with("a.d64", "0 disk b.d64", &["--disk-out", "out/c.d64", "--disks-out", "out"]), 0, &[]);
    assert!(std::fs::read(d.join("out/a.d64")).unwrap() == original && std::fs::read(d.join("out/c.d64")).unwrap() == disk);
    // a .p64 is in the way only where it would be written
    run(with("p.p64", "0 disk a.d64", &["--disk-out", "p1"]), 0, &[]);
    run(with("a.d64", "999 disk p.p64", &["--disk-out", "p2"]), 0, &[]);
    assert!(std::fs::read(d.join("p2")).unwrap() == original);
    run(with("a.d64", "0 disk p.p64", &["--disk-out", "p3"]), 2, &["in the drive at the end", "does not write them"]);
    run(with("a.d64", "999 disk p.p64", &["--disks-out", "p4"]), 2, &["p.p64", "does not write them"]);
    assert!(!d.join("p3").exists() && !d.join("p4").exists());
    // a disk from a pipe, read once
    let (code, text) = call(RUN, &d, &["--disk", "/dev/stdin", "--frames-after-start", "1"], &original);
    assert_eq!(code, 0, "{text}");
    // more disks than one machine takes
    let mut script = String::new();
    for i in 0..400 {
        std::fs::write(d.join(format!("{i}.g64")), b"GCR-1541\0\0\0\0").unwrap();
        script += &format!("999 disk {i}.g64;");
    }
    says(RUN, &d, &[&lock, "--input", &script, "--frames-after-start", "1"], 2, &["too many disks for one machine"]);
    says(BACK, &d, &[&lock, "--input", &script, "--frames-after-start", "1", "-c", "regs"], 2, &["too many disks for one machine"]);
}
