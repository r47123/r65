//! `explore --best` on the demo programs. LOCK can be reckoned: the hand moves on every two
//! frames, so a press counts or not by the frame it comes in. The whole-machine tests need
//! the C64 ROMs and skip without them.

use r65::c64::{C64, Roms};
use r65::explore::{Best, BestLimits, Description, Limits, best, search};
use r65::input::Script;
use r65::profile::Labels;
use std::path::PathBuf;

const FLAT: &str = "\nscore moves\nkeep pos, have, sum(map:63)\n";

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/explore")
}

fn example(name: &str) -> String {
    std::fs::read_to_string(folder().join(name)).unwrap()
}

fn read(text: &str) -> Description {
    Description::parse(text, &folder()).unwrap()
}

/// So many versions, however long they take.
fn versions(n: u64) -> BestLimits {
    BestLimits { versions: n, seconds: f64::INFINITY, ..BestLimits::default() }
}

fn run<'d>(d: &'d Description, l: &BestLimits) -> Best<'d> {
    let b = best(d, l, |_, _, _, _| ()).unwrap();
    assert_eq!(b.ends.iter().map(|e| e.1).sum::<u64>(), b.versions, "each version ended somehow");
    let r = b.replay().unwrap();
    assert_eq!(r.same, r.of);
    b
}

fn no_roms() -> bool {
    let none = Roms::find().is_err();
    if none {
        assert!(std::env::var_os("R65_REQUIRE_ROMS").is_none(), "no C64 ROMs");
        eprintln!("skipped: no C64 ROMs");
    }
    none
}

/// Bolts and tries, after a script played as c64run does.
fn lock_after(mut m: C64, script: &str) -> (u8, u8) {
    let labels = Labels::parse(&example("lock.txt")).unwrap();
    let mut s = Script::parse_with(script, false, &labels).unwrap();
    while !s.done() {
        s.poll(&mut m);
        m.step();
    }
    m.run_frames(20);
    (m.bus.ram[0x22], m.bus.ram[0x23])
}

fn lock_on() -> C64 {
    let mut m = C64::new(Roms::find().unwrap());
    m.autostart_like_vice(&std::fs::read(folder().join("lock.prg")).unwrap()).unwrap();
    m
}

#[test]
fn corridors_by_trying() {
    let d = read(&(example("flat.txt") + FLAT));
    let b = run(&d, &versions(200_000));
    assert!(b.goal, "{:?}", b.ends);
    // the complete search says 26 is the shortest
    let way: Vec<usize> = b.way().iter().map(|t| t.input).collect();
    assert!(way.len() >= 26);
    assert_eq!(r65::explore::Search::play(&d, &way).unwrap(), (r65::explore::Kind::Goal, way.len()));
    assert!(b.script().is_none());
}

#[test]
fn threads_change_only_the_time() {
    let d = read(&(example("flat.txt") + FLAT));
    let one = |threads, seed, n| {
        let b = run(&d, &BestLimits { threads, seed, ..versions(n) });
        (b.goal, b.score, b.versions, b.steps, b.kept, b.way(), b.state(), b.ends.clone())
    };
    for n in [1, 40, 1000, 200_000] {
        assert!(one(1, 5, n) == one(3, 5, n), "{n} versions");
    }
    assert!(one(1, 5, 1000) != one(1, 6, 1000));
}

#[test]
fn what_is_not_found_is_not_denied() {
    let text = example("flat.txt").replace("won = 1", "won = 2") + FLAT;
    let d = read(&text);
    let b = run(&d, &versions(300));
    assert!(!b.goal);
    assert_eq!((b.versions, b.stopped), (300, "the number of versions"));
    assert!(b.ends.iter().all(|e| e.0 != "the goal"));
    let b = best(&d, &BestLimits { seconds: 0.2, ..BestLimits::default() }, |_, _, _, _| ()).unwrap();
    assert!(!b.goal && b.stopped == "the time" && b.seconds < 5.0);
}

#[test]
fn memory_drops_moments_not_the_way() {
    let text = example("flat.txt").replace("won = 1", "won = 2") + FLAT;
    let d = read(&text);
    let all = run(&d, &versions(3000)).kept;
    let few = run(&d, &BestLimits { memory: 5_000, ..versions(3000) });
    assert!(few.kept < all / 2 && few.kept > 0, "{} of {all}", few.kept);
    assert!(!few.way().is_empty());
}

#[test]
fn each_reason_to_lose_is_counted() {
    let d = read(&(example("flat.txt").replace("won = 1", "won = 2") + "\nlose moves = 9 | moves = 4\nlose have = 1\n" + FLAT));
    let b = run(&d, &versions(500));
    let n = |name: &str| b.ends.iter().find(|e| e.0 == name).map_or(0, |e| e.1);
    assert!(n("moves = 4") > 0 && n("moves = 9") == 0, "{:?}", b.ends);
    assert!(b.score < 4);
    let d = read(&(example("flat.txt").replace("won = 1", "won = 2") + "\nlose moves = 20\nlose have > 0\n" + FLAT));
    let b = run(&d, &versions(500));
    assert!(b.ends.iter().any(|e| e.0 == "have > 0"), "{:?}", b.ends);
}

#[test]
fn mistakes_are_named() {
    let c64 = example("best.txt");
    for (text, wanted) in [
        (example("flat.txt"), "score line"),
        (example("flat.txt") + "\nscore moves\ngoal won = 0\n", "goal holds at the start"),
        (example("flat.txt") + "\nscore moves\nlose won = 0\n", "lost already: won = 0"),
        (example("flat.txt") + "\nscore nobody\n", "nobody"),
        (example("flat.txt") + "\nscore moves when won\n", "won"),
        (example("flat.txt").replace("input   up:    poke mv=1", "input up: poke mv=1 for 3"), "step frames"),
        (example("flat.txt") + "\nload lock.prg\n", "load needs: machine c64"),
        (c64.clone() + "\nload lock.prg\n", "takes the place"),
        (c64.replace("frames 1-12", "frames 0-12"), "number of frames"),
        (c64.replace("frames 1-12", "frames 12-1"), "number of frames"),
        (c64.replace("for 2 /", "for 2-1 /"), "number of frames"),
    ] {
        let e = Description::parse(&text, &folder()).and_then(|d| best(&d, &versions(10), |_, _, _, _| ()).map(|_| ()));
        let e = e.expect_err(wanted);
        assert!(e.contains(wanted), "{e:?} should say {wanted:?}");
    }
    // the complete search wants what it always did
    let e = search(&read(&c64), &Limits::default(), |_, _, _| ()).map(|_| ()).unwrap_err();
    assert!(e.contains("no state line"), "{e}");
    let e = search(&read(&(c64 + "\nstate bolts\n")), &Limits::default(), |_, _, _| ()).map(|_| ()).unwrap_err();
    assert!(e.contains("--best only"), "{e}");
}

#[test]
fn the_lock_opens() {
    if no_roms() {
        return;
    }
    let d = read(&example("best.txt"));
    let b = run(&d, &versions(5000));
    assert!(b.goal, "{:?}", b.ends);
    let script = b.script().unwrap();
    let (bolts, tries) = lock_after(lock_on(), &script);
    assert_eq!(bolts, 3);
    assert_eq!(b.score, 300 + 10 * tries as i64);
    // the frames matter: a press later and the last bolt stays
    let (head, tail) = script.trim_end().rsplit_once("joy2 fire").unwrap();
    let (head, wait) = head.trim_end().rsplit_once('+').unwrap();
    let later = format!("{head}+{} joy2 fire{tail}\n", wait.parse::<u32>().unwrap() + 4);
    assert_eq!(lock_after(lock_on(), &later).0, 2);
    // the same with three threads
    let c = run(&d, &BestLimits { threads: 3, ..versions(5000) });
    assert!(b.way() == c.way() && b.state() == c.state() && b.versions == c.versions);
}

#[test]
fn on_from_a_saved_machine() {
    if no_roms() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("r65-best-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let at = Labels::parse(&example("lock.txt")).unwrap().addr("main_loop").unwrap();
    let mut m = lock_on();
    m.run_to_next(at, 10_000_000).unwrap();
    m.run_frames(9);
    // in the middle of a frame, and where `step to main_loop` goes
    let middle = m.save_state();
    m.run_to_next(at, 100_000).unwrap();
    let there = m.save_state();
    std::fs::write(dir.join("lock.txt"), example("lock.txt")).unwrap();
    std::fs::write(dir.join("middle"), &middle).unwrap();
    std::fs::write(dir.join("there"), &there).unwrap();
    let presses = "input wait:\ninput press: joy2 fire / joy2 -\ngoal bolts = 3\nlose tries = 0\nscore bolts\nkeep bolts, tries, hand\n";
    for (state, step, setup) in [
        ("middle", "frames 1-9", ""),
        ("there", "frames 1-9", ""),
        ("middle", "to main_loop:3", ""),
        ("there", "to main_loop:3", ""),
        ("there", "to main_loop:3", "setup poke tries=2"),
        ("middle", "frames 2", "setup poke tries=2"),
    ] {
        let text = format!("machine c64\nlabels lock.txt\nload {state}\nstep {step}\n{setup}\n{presses}");
        let d = Description::parse(&text, &dir).unwrap();
        let b = run(&d, &versions(20_000));
        let what = format!("{state}, {step}, {setup}");
        assert!(b.goal, "{what}: {:?}", b.ends);
        let bytes = if state == "there" { &there } else { &middle };
        let m = C64::load_state(bytes, Roms::find().unwrap()).unwrap();
        let (bolts, tries) = lock_after(m, &b.script().unwrap());
        assert_eq!(bolts, 3, "{what}");
        assert!(setup.is_empty() || tries <= 2, "{what}");
        // the state it ends in can be gone on from
        let end = C64::load_state(&b.state(), Roms::find().unwrap()).unwrap();
        assert_eq!(end.bus.ram[0x22], 3);
    }
    std::fs::write(dir.join("bad"), &there[..1000]).unwrap();
    let d = Description::parse(&format!("machine c64\nlabels lock.txt\nload bad\nstep frames 1\n{presses}"), &dir).unwrap();
    assert!(best(&d, &versions(1), |_, _, _, _| ()).err().unwrap().starts_with("load: "));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn letters_get_into_the_script() {
    if no_roms() {
        return;
    }
    // BASIC waits; a typed line does the work
    let dir = std::env::temp_dir().join(format!("r65-best-type-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut m = C64::new(Roms::find().unwrap());
    m.run_frames(200);
    std::fs::write(dir.join("ready"), m.save_state()).unwrap();
    let text = "machine c64\nload ready\nstep frames 40-60\ninput a: type \"POKE 822,7\\r\"\ninput b: type \"POKE 822,1\\r\"\ngoal 822 = 7\nscore [822]\n";
    let d = Description::parse(text, &dir).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let b = run(&d, &BestLimits { length: 3, ..versions(50) });
    assert!(b.goal);
    assert!(b.script().unwrap().contains("type \""));
}

/// Steps by frames, and a saved machine, in the complete search too.
#[test]
fn the_complete_search_steps_by_frames() {
    if no_roms() {
        return;
    }
    let text = "program lock.prg\nlabels lock.txt\nmachine c64\nstart main_loop:10\nstep frames 2\ninput wait:\ninput press: joy2 fire / joy2 -\nstate hand half bolts tries firing\ngoal bolts = 1\nlose tries = 0\n";
    let d = read(text);
    let s = search(&d, &Limits::default(), |_, _, _| ()).unwrap();
    assert_eq!(s.end, r65::explore::End::Complete);
    let way = s.way(s.goal.expect("the bolt can be drawn"));
    assert!(s.walks(500).unwrap().miss.is_none());
    assert_eq!(lock_after(lock_on(), &d.script(&way).unwrap()).0, 1);
}

/// A version's way goes on from the moment it began at, also when an earlier version of
/// the same round has put another one in that moment's place.
#[test]
fn the_way_is_the_one_that_was_gone() {
    let dir = std::env::temp_dir().join(format!("r65-best-tick-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("tick.prg"), [0x00, 0x10, 0x60]).unwrap();
    let head = "program tick.prg\nmachine flat\nstep call $1000\nstate $10\n";
    let text = format!("{head}input two: poke $10+=2\ninput one: poke $10+=1\ngoal $10 = 2\nscore [$10]\nkeep 0\n");
    let d = Description::parse(&text, &dir).unwrap();
    for seed in 0..200 {
        run(&d, &BestLimits { seed, length: 1, ..versions(2) });
    }
    // longer ways, few places to keep them: they grow out of one another all the time
    let text = format!("{head}input two: poke $10+=2\ninput one: poke $10+=1\ninput none: poke $10=0\ngoal $10 = 99\nscore [$10]\nkeep [$10]/40\n");
    let d = Description::parse(&text, &dir).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let mut won = 0;
    for seed in 0..60 {
        for memory in [2_000, 1 << 30] {
            let b = run(&d, &BestLimits { seed, length: 7, memory, ..versions(900) });
            won += b.goal as u32;
            let sum = b.way().iter().fold(0, |sum, t| [sum + 2, sum + 1, 0][t.input]);
            assert_eq!(sum, if b.goal { 99 } else { b.score as i32 });
        }
    }
    assert!(won > 30, "{won}");
}

/// A transfer of the RAM expansion halts the CPU for longer than the step lasts: the
/// script says how long it really took.
#[test]
fn a_step_that_lasts_longer() {
    if no_roms() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("r65-best-reu-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut m = C64::new(Roms::find().unwrap());
    m.bus.set_reu(512).unwrap();
    m.run_frames(200);
    // fire: 64 KB into the expansion (more than three frames, so three where a step has one or two), then count
    let code = [
        0x78, 0xad, 0x00, 0xdc, 0x29, 0x10, 0xd0, 0xf9, // SEI; wait: LDA $DC00; AND #$10; BNE wait
        0xa9, 0x00, 0x8d, 0x07, 0xdf, 0x8d, 0x08, 0xdf, // length 0: 65536
        0xa9, 0x90, 0x8d, 0x01, 0xdf, 0xe6, 0xfb, // LDA #$90; STA $DF01; INC $FB
        0xad, 0x00, 0xdc, 0x29, 0x10, 0xf0, 0xf9, 0x4c, 0x01, 0xc0, // until it is let go
    ];
    m.bus.ram[0xc000..0xc000 + code.len()].copy_from_slice(&code);
    m.bus.ram[0xfb] = 0;
    m.cpu.pc = 0xc000;
    std::fs::write(dir.join("ready"), m.save_state()).unwrap();
    for setup in ["", "setup poke $FC=1\n"] {
        let text = format!("machine c64\nload ready\n{setup}step frames 1-2\ninput wait:\ninput press: joy2 fire / joy2 -\ngoal $FB = 3\nscore [$FB]\n");
        let d = Description::parse(&text, &dir).unwrap();
        let b = run(&d, &versions(300));
        assert!(b.goal, "{:?}", b.ends);
        assert!(b.way().iter().flat_map(|t| &t.frames).any(|&f| f > 2), "{:?}", b.way());
        assert!(b.replay().unwrap().of >= 1);
        // nothing found: the start itself is what is compared
        let d = Description::parse(&text.replace("$FB = 3", "$FB = 77").replace("input press: joy2 fire / joy2 -\n", ""), &dir).unwrap();
        run(&d, &BestLimits { length: 1, ..versions(1) });
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Little memory costs moments and ends long ways, but not the best score there was.
#[test]
fn the_best_one_stays() {
    let dir = std::env::temp_dir().join(format!("r65-best-top-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let text = "program count.prg\nmachine flat\nstep call $1000\ninput tick:\ngoal $12 = 1\nscore word($10)\n";
    std::fs::write(dir.join("count.prg"), [0x00, 0x10, 0xe6, 0x10, 0xd0, 0x02, 0xe6, 0x11, 0x60]).unwrap();
    let b = Description::parse(text, &dir).unwrap();
    let b = run(&b, &BestLimits { length: 1000, memory: 1 << 20, ..versions(1) });
    assert_eq!((b.score, b.way().len()), (1000, 1000));
    // nothing ever gets better: the way ends where it fills its part
    std::fs::write(dir.join("count.prg"), [0x00, 0x10, 0x60]).unwrap();
    let b = Description::parse(text, &dir).unwrap();
    let b = run(&b, &BestLimits { length: 1_000_000, memory: 1 << 20, ..versions(1) });
    assert_eq!(b.ends[0].0, "nothing decided within the memory limit");
    std::fs::remove_dir_all(&dir).unwrap();
}
