//! The explorer on its demo puzzle (`examples/explore`). An independent model of the
//! puzzle in Python gave the same numbers: 343 states, 26 steps, 282 dead ends. The
//! whole-machine test needs the C64 ROMs and skips without them.

use r65::c64::Roms;
use r65::explore::{complete, search, Description, End, Kind, Limits, Search};
use std::path::PathBuf;

const STATES: usize = 343;
const SHORTEST: usize = 26;
const DEAD_ENDS: usize = 282;

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/explore")
}

fn example(name: &str) -> String {
    std::fs::read_to_string(folder().join(name)).unwrap()
}

fn read(text: &str) -> Description {
    Description::parse(text, &folder()).unwrap()
}

/// A description for `code` at $1000, called as one step; `rest` is the remainder.
fn small(name: &str, code: &[u8], rest: &str) -> Description {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("r65-explore-{}-{n}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("p.prg"), [&[0x00, 0x10], code].concat()).unwrap();
    let d = Description::parse(&format!("program p.prg\n{rest}"), &dir);
    std::fs::remove_dir_all(&dir).unwrap();
    d.unwrap()
}

fn finds_everything(d: &Description, walk: u64) {
    for threads in [1, 2] {
        let s = search(d, &Limits { threads, ..Limits::default() }, |_, _, _| ()).unwrap();
        assert_eq!(s.end, End::Complete);
        assert_eq!((s.len(), s.dead_ends().0, s.failed), (STATES, DEAD_ENDS, 0));
        let way = s.way(s.goal.unwrap());
        assert_eq!(way.len(), SHORTEST);
        let w = s.walks(walk).unwrap();
        assert!(w.miss.is_none() && w.merges > 0, "{:?}", w.miss);
        assert!(s.suspects.iter().all(|s| s.ignored), "{:?}", s.suspects);
    }
}

#[test]
fn flat_finds_what_the_model_says() {
    let d = read(&example("flat.txt"));
    finds_everything(&d, 20_000);
    // and the way, played from the start, wins with its last step
    let s = search(&d, &Limits { first: true, ..Limits::default() }, |_, _, _| ()).unwrap();
    assert_eq!(s.end, End::FirstGoal);
    let way = s.way(s.goal.unwrap());
    let play = |way: &[usize]| r65::explore::Search::play(&d, way).unwrap();
    assert_eq!(play(&way), (Kind::Goal, SHORTEST));
    assert_eq!(play(&way[..SHORTEST - 1]), (Kind::Going, SHORTEST - 1));
}

#[test]
fn the_whole_machine_finds_the_same() {
    if Roms::find().is_err() {
        eprintln!("skipped: no C64 ROMs");
        return;
    }
    finds_everything(&read(&example("c64.txt")), 400);
}

#[test]
fn a_byte_left_out_is_noticed() {
    let mut d = read(&example("flat.txt"));
    d.forget("have").unwrap();
    let have = d.labels.addr("have").unwrap();
    let s = search(&d, &Limits::default(), |_, _, _| ()).unwrap();
    assert!(s.suspects.iter().any(|x| x.addr == have && !x.ignored));
    let miss = s.walks(20_000).unwrap().miss.expect("the walks must notice it too");
    assert_eq!(miss.because, [have]);
}

#[test]
fn a_false_promise_is_noticed() {
    // `ignore have` instead of leaving it out: only the walks can tell
    let text = example("flat.txt").replace("pos have map:63", "pos map:63").replace("ignore  moves", "ignore  moves have");
    let d = read(&text);
    let s = search(&d, &Limits::default(), |_, _, _| ()).unwrap();
    assert!(s.suspects.iter().all(|x| x.ignored));
    assert!(s.walks(20_000).unwrap().miss.is_some());
}

#[test]
fn auto_finds_the_bytes_alone() {
    let text = example("flat.txt").replace("pos have map:63", "auto");
    let mut added = 0;
    let d = complete(&read(&text), &Limits::default(), |a| added += a.len()).unwrap();
    assert!(added > 0);
    finds_everything(&d, 20_000);
}

#[test]
fn a_limit_is_no_answer() {
    let d = read(&example("flat.txt"));
    let s = search(&d, &Limits { states: 50, ..Limits::default() }, |_, _, _| ()).unwrap();
    assert!(matches!(s.end, End::NotFinished(_)), "{:?}", s.end);
    assert!(s.goal.is_none());
}

#[test]
fn a_blocked_way_is_impossible() {
    // no way down: the search is complete and there is no goal
    let text = example("flat.txt").replace("input   down:  poke mv=2\n", "");
    let d = read(&text);
    assert_eq!(d.input_names(), ["up", "left", "right"]);
    let s = search(&d, &Limits::default(), |_, _, _| ()).unwrap();
    assert_eq!((s.end.clone(), s.goal, s.goals), (End::Complete, None, 0));
}

#[test]
fn many_states() {
    // a 16-bit counter, by 1 or by 256: every value once, the farthest 510 steps away
    let code = [0x18, 0xa5, 0x20, 0x65, 0x22, 0x85, 0x20, 0xa5, 0x21, 0x65, 0x23, 0x85, 0x21, 0x60];
    let d = small("count", &code, "step call $1000\ninput one: poke $22=1,0\ninput page: poke $22=0,1\nstate $20:2\ngoal $24 = 1\n");
    let s = search(&d, &Limits::default(), |_, _, _| ()).unwrap();
    assert_eq!((s.end.clone(), s.len(), s.steps), (End::Complete, 65_536, 131_072));
    assert_eq!(s.way(s.len() as u32 - 1).len(), 510);
}

#[test]
fn when_until_and_parts() {
    // INC $20: RTS
    let code = [0xe6, 0x20, 0x60];
    let len = |rest: &str| {
        let d = small("inc", &code, rest);
        let s = search(&d, &Limits::default(), |_, _, _| ()).unwrap();
        assert_eq!((s.end.clone(), s.failed), (End::Complete, 0));
        (s.len(), s.goal.map(|g| s.way(g).len()))
    };
    assert_eq!(len("step call $1000\ninput i: poke $30=0\nstate $20\ngoal $20 = 200\n"), (201, Some(200)));
    assert_eq!(len("step call $1000\ninput i when $20 < 9: poke $30=0\nstate $20\ngoal $20 = 10\n"), (10, None));
    assert_eq!(len("step call $1000 until $20 = 15 | $20 = 30 | $20 = 45\ninput i: poke $30=0\nstate $20\ngoal $20 = 45\n"), (4, Some(3)));
    assert_eq!(len("step call $1000\ninput i: poke $30=0 / poke $30=1\nstate $20\ngoal $20 = 6\n"), (4, Some(3)));
}

#[test]
fn a_step_that_never_returns_is_reported() {
    // INC $20: LDA $20: CMP #3: BEQ self: RTS
    let code = [0xe6, 0x20, 0xa5, 0x20, 0xc9, 0x03, 0xf0, 0xfe, 0x60];
    let d = small("hang", &code, "step call $1000\ninput i: poke $30=0\nstate $20\ngoal $20 = 9\ncycles 1000\n");
    let s = search(&d, &Limits::default(), |_, _, _| ()).unwrap();
    let (from, _, why) = s.failure.clone().unwrap();
    assert_eq!((s.failed, s.goal, s.way(from).len()), (1, None, 2));
    assert!(why.contains("$1006"), "{why}");
}

#[test]
fn mistakes_in_a_description_are_named() {
    for (line, says) in [
        ("state   nowhere", "nowhere"),
        ("setup   poke pos=256", "256"),
        ("goal    won", "condition"),
        ("machine amiga", "amiga"),
    ] {
        let e = Description::parse(&format!("{}{line}\n", example("flat.txt")), &folder()).err().expect(line);
        assert!(e.contains(says) && e.contains("line"), "{line}: {e}");
    }
}

/// A description whose step does nothing: the inputs' pokes are the program.
fn pokes(rest: &str) -> Description {
    small("pokes", &[0x60], &format!("step call $1000\nstate $20\n{rest}"))
}

fn all(d: &Description) -> Search<'_> {
    search(d, &Limits::default(), |_, _, _| ()).unwrap()
}

#[test]
fn a_win_that_changes_no_described_byte_is_found() {
    let win = "input win: poke $21=1\ngoal $21=1\n";
    let d = pokes(win);
    let s = all(&d);
    assert_eq!((s.len(), s.goals, s.way(s.goal.unwrap())), (2, 1, vec![0]));
    // and it is not beaten by a longer way that shows in the described bytes
    let d = pokes(&format!("{win}input advance: poke $20=1\ninput slow when $20=1: poke $20=2,1\n"));
    let s = all(&d);
    assert_eq!(s.way(s.goal.unwrap()), [0]);
}

#[test]
fn a_way_that_is_none_is_noticed_when_played() {
    // $20 and $21 count together, but the search puts $21 back after each step
    let d = pokes("input tick: poke $20+=1; poke $21+=1\ngoal $20=2 & $21=1\n");
    let s = all(&d);
    let g = s.goal.expect("the search believes it");
    let miss = s.replay(g).unwrap().expect("but it is not so");
    assert_eq!((miss.way, miss.because), (vec![0], vec![0x21]));
    assert!(s.suspects.iter().any(|x| x.addr == 0x21));
    // and a true one passes
    let d = pokes("input tick: poke $20+=1; poke $21+=1\ngoal $20=2\n");
    let s = all(&d);
    assert!(s.replay(s.goal.unwrap()).unwrap().is_none());
}

#[test]
fn a_failed_step_leaves_the_shortest_way_open() {
    // `short` fails (BRK at $1100), `long` takes three steps
    let d = pokes("input short when $20=0: call $1100; poke $20=9\ninput long: poke $20+=1\ngoal $20=3\n");
    let s = all(&d);
    let g = s.goal.unwrap();
    assert_eq!((s.failed, s.way(g).len(), s.is_shortest(g)), (1, 3, false));
    // one that fails too late to be on a shorter way
    let d = pokes("input late when $20=2: call $1100\ninput long: poke $20+=1\ngoal $20=3\n");
    let s = all(&d);
    assert_eq!((s.failed, s.is_shortest(s.goal.unwrap())), (1, true));
}

#[test]
fn walks_look_at_what_is_allowed() {
    // the promise is false, and shows only in `finish` not being allowed any more
    let d = pokes("ignore $21\ninput prepare when $20=0: poke $20=1,1\ninput finish when $20=1 & $21=0: poke $20=2\ngoal $20=2\n");
    let s = all(&d);
    let miss = s.walks(1000).unwrap().miss.expect("a walk must notice");
    assert_eq!((miss.way, miss.input, miss.because), (vec![0], 1, vec![0x21]));
    assert!(s.replay(s.goal.unwrap()).unwrap().is_some());
}

#[test]
fn all_bytes_responsible_are_named() {
    // $21 and $22 both go in; either alone gives another result again
    let d = pokes("input tick: poke $20=[$21]; poke $20+=[$22]; poke $21=1,1\ngoal $20=3\n");
    let miss = all(&d).walks(1000).unwrap().miss.unwrap();
    assert_eq!((miss.differs, miss.because), (vec![(0x20, 2, 0)], vec![0x21, 0x22]));
}

#[test]
fn merges_count_only_steps_made() {
    let d = pokes("input a when $20=0: poke $20=1\ninput b when $20=0: poke $20=1\ngoal $20=2\n");
    let w = all(&d).walks(50).unwrap();
    assert_eq!((w.steps, w.merges), (50, 0));
}

#[test]
fn what_is_left_out_stays_out_of_auto() {
    let mut d = pokes("state auto\ninput tick: poke $21+=1; poke $20=[$21]\ngoal $20=2\n");
    assert_eq!(complete(&d, &Limits::default(), |_| ()).unwrap().name(0x21), "$21");
    assert_eq!(all(&complete(&d, &Limits::default(), |_| ()).unwrap()).described(), [0x20, 0x21]);
    d.forget("$21").unwrap();
    let d = complete(&d, &Limits::default(), |a| panic!("{a:?}")).unwrap();
    let s = all(&d);
    assert_eq!(s.described(), [0x20]);
    assert!(s.suspects.iter().any(|x| x.addr == 0x21 && !x.ignored));
}

#[test]
fn threads_change_only_the_time() {
    // 256 ways to one state and a 257th to the goal, all in one batch or not
    let mut text = String::from("state $21\ninput go: poke $20+=1\ngoal $21=1\n");
    text += "input win when $20=255: poke $21=1\ninput fail when $20=200: call $1100\ninput far: poke $20+=16\n";
    let d = pokes(&text);
    let run = |threads, states, first| {
        let s = search(&d, &Limits { threads, states, first, ..Limits::default() }, |_, _, _| ()).unwrap();
        let suspects: Vec<u16> = s.suspects.iter().map(|x| x.addr).collect();
        (s.end.clone(), s.len(), s.steps, s.depth, s.failed, s.goal, suspects)
    };
    for states in [1, 2, 3, 100, 255, 256, 257, 258, 1000] {
        for first in [false, true] {
            let one = run(1, states, first);
            assert!(one.1 <= states);
            for threads in [2, 3, 8] {
                assert_eq!(run(threads, states, first), one, "{threads} threads, {states} states");
            }
        }
    }
    assert_eq!(run(2, 257, false).0, End::Complete);
    assert_eq!(run(2, 1000, true).0, End::FirstGoal);
}

#[test]
fn limits_hold() {
    let d = pokes("state auto\ninput tick: poke $20+=1; poke $21+=1\ngoal $20=200 & $21=1\n");
    let none = Limits { seconds: 0.0, ..Limits::default() };
    let s = search(&d, &none, |_, _, _| ()).unwrap();
    assert_eq!((s.end.clone(), s.steps), (End::NotFinished("0 seconds".into()), 0));
    assert_eq!(all(&complete(&d, &none, |a| panic!("{a:?}")).unwrap()).described(), [0x20]);
    let two = Limits { states: 2, ..Limits::default() };
    let s = search(&d, &two, |_, _, _| ()).unwrap();
    assert_eq!((s.end.clone(), s.len()), (End::NotFinished("2 states".into()), 2));
    // 8 KB states, 255 ways on: more than 1 MB waits after the first one, and it is counted
    let mut text = String::from("state $2000:8192\ngoal $21=1\n");
    for i in 1..=255 {
        text += &format!("input i{i}: poke $2000={i}\n");
    }
    let s_all = pokes(&text);
    let s = search(&s_all, &Limits { memory: 1 << 20, ..Limits::default() }, |_, _, _| ()).unwrap();
    assert!(s.peak_memory > 255 * 8192, "{}", s.peak_memory);
}

#[test]
fn ranges_and_counts() {
    let d = small("whole", &[0x60], "step call $1000 until changes $0000:65536\ninput i: poke $30=0\nstate $0000:65536\ngoal $20=1\n");
    let s = all(&d);
    // the call's own stack bytes do not change after the first
    assert_eq!((s.described().len(), s.failed), (65_536, 1));
    let whole = |line: &str| Description::parse(&format!("{}{line}\n", example("c64.txt").replace("step ", "#").replace("start ", "#")), &folder());
    assert!(whole("step to $ff00:300\nstart $ff00:70000").is_ok(), "{:?}", whole("step to $ff00:300\nstart $ff00:70000").err());
    let mut text = String::new();
    for i in 0..=65_536 {
        text += &format!("input i{i}: poke $30=0\n");
    }
    let e = Description::parse(&format!("{}{text}", example("flat.txt")), &folder()).err().unwrap();
    assert!(e.contains("more than 65536 inputs"), "{e}");
}

#[test]
fn a_script_keeps_the_parts_that_do_nothing() {
    let d = read(&example("c64.txt").lines().filter(|l| !l.starts_with("input")).collect::<Vec<_>>().join("\n").replace("goal ", "input go: ; / poke won=1 / ; / joy2 up\ngoal "));
    let script = d.script(&[0]).unwrap();
    let does: Vec<&str> = script.lines().filter(|l| l.starts_with(['@', '+'])).map(|l| l.split_once(' ').unwrap().1).collect();
    assert_eq!(does[does.len() - 4..], ["type \"\"", "poke $0022=1", "type \"\"", "joy2 up"], "{script}");
}

#[test]
fn a_dead_end_that_is_none_is_noticed() {
    // the search puts $21 back, so `finish` looks closed; played, it wins
    let d = pokes("ignore $21\ninput prepare when $20=0: poke $20=1,1\ninput finish when $20=1 & $21=1: poke $20=2\ngoal $20=2\n");
    let s = all(&d);
    assert_eq!((s.end.clone(), s.goal), (End::Complete, None));
    let miss = s.walks(1000).unwrap().miss.expect("a walk must notice");
    assert_eq!((miss.way, miss.input, miss.because), (vec![0], 1, vec![0x21]));
    assert_eq!(Search::play(&d, &[0, 1]).unwrap(), (Kind::Goal, 2));
}

#[test]
fn a_true_way_is_shown_although_the_description_is_not_enough() {
    // `extra` is allowed when played, but that does not touch the way that wins
    let dir = std::env::temp_dir().join(format!("r65-explore-{}-way", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let run = |name: &str, rest: &str| {
        let text = example("flat.txt").lines().filter(|l| l.starts_with("program")).collect::<String>();
        let text = text.replace("program ", &format!("program {}/", folder().display()));
        let file = dir.join(name);
        std::fs::write(&file, format!("{text}\nsetup poke $1000=$60\nstep call $1000\nstate $20\n{rest}")).unwrap();
        let way = file.with_extension("way");
        let o = std::process::Command::new(env!("CARGO_BIN_EXE_explore")).arg(&file).arg("--way").arg(&way).output().unwrap();
        (o.status.code().unwrap(), String::from_utf8(o.stdout).unwrap(), std::fs::read_to_string(way).ok())
    };
    let (code, said, way) = run("true", "input prepare when $20=0: poke $20=1,1\ninput finish when $20=1: poke $20=2\ninput extra when $20=1 & $21=1: poke $20=3\ngoal $20=2\n");
    assert_eq!((code, way.as_deref()), (4, Some("prepare\nfinish\n")), "{said}");
    assert!(said.contains("only the way itself is sure"), "{said}");
    let (code, said, way) = run("false", "input tick: poke $20+=1; poke $21+=1\ngoal $20=2 & $21=1\n");
    assert_eq!((code, way), (4, None), "{said}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_step_after_the_first_way_leaves_no_marks() {
    let d = pokes("input win: poke $20=1\ninput later: poke $21+=1\ngoal $20=1\n");
    for threads in [1, 2] {
        let s = search(&d, &Limits { first: true, threads, ..Limits::default() }, |_, _, _| ()).unwrap();
        assert_eq!((s.end.clone(), s.steps), (End::FirstGoal, 1));
        assert!(s.suspects.is_empty(), "{:?}", s.suspects);
        // but one taken in before does
        let d = pokes("input later: poke $21+=1\ninput win: poke $20=1\ngoal $20=1\n");
        let s = search(&d, &Limits { first: true, threads, ..Limits::default() }, |_, _, _| ()).unwrap();
        assert_eq!(s.suspects.iter().map(|x| x.addr).collect::<Vec<_>>(), [0x21]);
    }
}

#[test]
fn memory_counts_everything_kept() {
    let mut text = String::from("state $0000:65536\ngoal $20=$ff & $21=$ff\n");
    for i in 0..400 {
        text += &format!("input i{i}: poke $20={},{}\n", i % 200, i / 200);
    }
    let d = pokes(&text);
    let s = search(&d, &Limits { memory: 1 << 20, ..Limits::default() }, |_, _, _| ()).unwrap();
    assert!(matches!(&s.end, End::NotFinished(w) if w.ends_with("MB")), "{:?}", s.end);
    assert_eq!(s.goal, None);
}

#[test]
fn a_state_that_cant_be_saved_comes_after_a_win_before_it() {
    if Roms::find().is_err() {
        return;
    }
    let with = |inputs: &str| {
        let text: Vec<String> = example("c64.txt").lines().filter(|l| !l.starts_with("input") && !l.starts_with("goal") && !l.starts_with("lose")).map(String::from).collect();
        read(&format!("{}\n{inputs}goal won=1\n", text.join("\n")))
    };
    let keys = "input later: type \"12345678901\"; poke won=2\n";
    let first = |d: &Description| search(d, &Limits { first: true, ..Limits::default() }, |_, _, _| ()).map(|s| s.end);
    assert_eq!(first(&with(&format!("state won\ninput win: poke won=1\n{keys}"))), Ok(End::FirstGoal));
    assert!(first(&with(&format!("state won\n{keys}input win: poke won=1\n"))).is_err());
}
