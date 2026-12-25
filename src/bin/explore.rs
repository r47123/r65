//! Search a C64 program's states: can the goal be reached, what is the shortest way, and
//! from where can it never be reached again?
//!
//!     explore DESCRIPTION [--first] [--states N] [--memory MB] [--seconds S] [--threads N]
//!                         [--walks STEPS] [--way FILE] [--script FILE] [--play FILE]
//!                         [--without ADDR[:N]]...
//!
//! The program's own code is run, once for every input in every state; no rule is written
//! twice. The description is a text file, one entry a line, `#` starts a comment:
//!
//!     program game.prg            its load address in the first two bytes; may be repeated
//!     labels  labels.txt          then every ADDR below can be a label, or LABEL+N
//!     machine flat | c64          64 KB of memory and a CPU (fast), or the whole C64
//!     cpu     real                (flat) also undocumented opcodes
//!
//!     setup   call init_level     (flat) before the start, in this order; also
//!     setup   poke level=2        poke ADDR=VALUE[,VALUE] or ADDR+=VALUE
//!     setup   copy map2:220 map   copy FROM:COUNT TO
//!     play    @"PRESS FIRE" joy2 fire       (c64) an input script up to the start
//!     start   main_loop:1         (c64) the start: the Nth arrival there
//!
//!     step    call tick           (flat) one step calls this routine once, or
//!     step    call tick until changes px:2 | state > 2 max 600     again and again
//!     step    to main_loop:4      (c64) runs to the 4th next arrival there
//!
//!     input   left:  poke mv=3; poke fire=0           one line for each thing a player can
//!     input   jump when jumps > 0: joy2 up / joy2 -   do; ` / `: the step once for each part.
//!                                 Actions: poke, copy; a=, x=, y=, call (flat); joy1,
//!                                 joy2, keys as in c64run's input scripts (c64)
//!     state   px py level_map:220 the bytes that make up a state
//!     state   auto                (flat) also every other byte that turns out to matter
//!     ignore  timer sound:8       these don't matter: a promise of yours, only sampled
//!     goal    event = EV_EXIT & hops >= 1     conditions: = != < <= > >= with & and |; several
//!     lose    lives = 0           lines: any of them. The right side is a number, a
//!                                 label's value, or [ADDR] for what stands there
//!     cycles  100000              one call, or one way to the next arrival, takes at most this
//!
//! The answer is about the program as described: these inputs, once per step, from this
//! start. "Can't be reached" is only said after a complete search. Two checks look for bytes
//! the description leaves out. In flat memory every byte is watched that a step reads
//! before writing it; if none of them ever changed, that settles it. And random ways are
//! played again without taking anything back (--walks STEPS, default 20000 flat, 2000 c64;
//! 0: none); where one leads elsewhere, the bytes responsible are named. --without leaves
//! bytes out of `state` on purpose (also of what `auto` finds), to see that happen.
//! The way to the goal is always played through like that before it is shown or written.
//!
//! --first stops at the first way to the goal, a shortest one. --way FILE writes it, an
//! input's name a line; --script FILE as an input script for c64run (c64 only); --play FILE
//! searches nothing and plays such a list of names. Limits: --states (20 million), --memory
//! (2048 MB for what the search keeps), --seconds, the last two looked at between two states;
//! --threads (2) changes only the time.
//!
//! Exit status: 0 the goal can be reached, 1 it can't, 3 not finished (or --play ended short of
//! the goal), 4 the description leaves something out that matters, 2 an error.

use r65::explore::{Description, End, Kind, Limits, Miss, Search, Walked, complete, search};
use std::process::ExitCode;
use std::time::Instant;

const HELP: &str = include_str!("explore.rs");

fn help() -> String {
    let lines = HELP.lines().take_while(|l| l.starts_with("//!"));
    lines.map(|l| l.trim_start_matches("//!").strip_prefix(' ').unwrap_or("").to_string() + "\n").collect()
}

/// `right ×3, up, left`.
fn names(d: &Description, way: &[usize]) -> String {
    let all = d.input_names();
    let runs = way.chunk_by(|a, b| a == b);
    let v: Vec<String> =
        runs.map(|r| if r.len() == 1 { all[r[0]].to_string() } else { format!("{} ×{}", all[r[0]], r.len()) }).collect();
    if v.is_empty() { "(nothing: the start itself)".into() } else { v.join(", ") }
}

fn many(n: usize, one: &str) -> String {
    let digits = n.to_string();
    let groups: Vec<&str> = digits.as_bytes().rchunks(3).rev().map(|g| std::str::from_utf8(g).unwrap()).collect();
    format!("{} {one}{}", groups.join(","), if n == 1 { "" } else { "s" })
}

fn list(d: &Description, addrs: impl IntoIterator<Item = u16>) -> String {
    let v: Vec<String> = addrs.into_iter().map(|a| d.name(a)).collect();
    if v.len() > 12 { format!("{} and {} more", v[..12].join(", "), v.len() - 12) } else { v.join(", ") }
}

fn reader(d: &Description, pc: Option<u16>) -> String {
    pc.map_or("the conditions here".into(), |a| d.name(a))
}

fn run() -> Result<u8, String> {
    let mut limits = Limits::default();
    let (mut file, mut way_file, mut script, mut play) = (None, None, None, None);
    let mut walks = None;
    let mut without = vec![];
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut next = || args.next().ok_or(format!("{a} wants a value"));
        let number = |v: String| v.replace(['_', ','], "").parse::<u64>().map_err(|_| format!("{a}: no number: {v}"));
        match a.as_str() {
            "--help" | "-h" => {
                print!("{}", help());
                return Ok(0);
            }
            "--first" => limits.first = true,
            "--states" => limits.states = number(next()?)?.max(1) as usize,
            "--memory" => limits.memory = (number(next()?)? as usize) << 20,
            "--seconds" => limits.seconds = number(next()?)? as f64,
            "--threads" => limits.threads = number(next()?)?.clamp(1, 256) as usize,
            "--walks" => walks = Some(number(next()?)?),
            "--way" => way_file = Some(next()?),
            "--script" => script = Some(next()?),
            "--play" => play = Some(next()?),
            "--without" => without.push(next()?),
            _ if a.starts_with('-') => return Err(format!("unknown option {a} (--help)")),
            _ if file.is_none() => file = Some(a),
            _ => return Err(format!("a second description: {a}")),
        }
    }
    let file = file.ok_or("no description file (--help)")?;
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
    let folder = std::path::Path::new(&file).parent().unwrap_or(std::path::Path::new(""));
    let mut d = Description::parse(&text, folder).map_err(|e| format!("{file}: {e}"))?;
    for w in &without {
        d.forget(w).map_err(|e| format!("--without: {e}"))?;
    }

    if let Some(p) = play {
        let text = std::fs::read_to_string(&p).map_err(|e| format!("{p}: {e}"))?;
        let all = d.input_names();
        let way: Vec<usize> = text
            .split_whitespace()
            .map(|w| all.iter().position(|n| *n == w).ok_or(format!("{p}: no input {w}")))
            .collect::<Result<_, _>>()?;
        let (kind, steps) = Search::play(&d, &way)?;
        let what = match kind {
            Kind::Goal => "the goal is reached",
            Kind::Lost => "lost",
            Kind::Going => "neither the goal nor lost",
        };
        println!("played {} of {}: {what}", steps, many(way.len(), "input"));
        return Ok(if kind == Kind::Goal { 0 } else { 3 });
    }

    let t0 = Instant::now();
    let d = {
        let plain = &d;
        let names = |b: &[u16]| eprintln!("these matter too: {}", list(plain, b.iter().copied()));
        complete(plain, &limits, names)?
    };
    let limits = Limits { seconds: (limits.seconds - t0.elapsed().as_secs_f64()).max(0.0), ..limits };
    let s = search(&d, &limits, |states, steps, depth| {
        eprintln!("… {}, {}, {} deep", many(states, "state"), many(steps as usize, "step"), depth);
    })?;
    println!(
        "searched {} and {}, {} deep, in {:.1} s ({} a second), {:.0} MB",
        many(s.len(), "state"), many(s.steps as usize, "step"), s.depth, s.seconds,
        many((s.steps as f64 / s.seconds.max(1e-6)) as usize, "step"), s.peak_memory as f64 / (1 << 20) as f64,
    );
    let complete = s.end == End::Complete;
    match &s.end {
        End::Complete => println!("complete: every state this description allows"),
        End::FirstGoal => println!("stopped at the first way to the goal"),
        End::NotFinished(why) => println!("NOT FINISHED: stopped at {why}"),
    }

    // is the description enough?
    let open: Vec<_> = s.suspects.iter().filter(|s| !s.ignored).collect();
    let steps = walks.unwrap_or(if d.is_flat() { 20_000 } else { 2_000 });
    // the way to the goal: is each step as in the search, and does it win at all?
    let broken = s.goal.map(|g| s.replay(g)).transpose()?.flatten();
    let wins = match (s.goal, &broken) {
        (Some(g), Some(_)) => {
            let way = s.way(g);
            matches!(Search::play(&d, &way), Ok((Kind::Goal, n)) if n == way.len())
        }
        _ => true,
    };
    let walked = if broken.is_none() && steps > 0 { Some(s.walks(steps)?) } else { None };
    let bad = broken.is_some() || walked.as_ref().is_some_and(|w| w.miss.is_some());
    let sure = !bad && open.is_empty();

    // the answer
    let assumed = s.suspects.iter().any(|s| s.ignored);
    if !wins {
        println!("the search found a way to the goal, but played through it does not lead there (below)");
    } else if let Some(g) = s.goal {
        let way = s.way(g);
        let a = if sure && s.is_shortest(g) { "a shortest way" } else { "a way (maybe not a shortest)" };
        println!("the goal can be reached; {a} takes {}:", many(way.len(), "step"));
        println!("  {}", names(&d, &way));
        let all = d.input_names();
        if let Some(f) = &way_file {
            let text: String = way.iter().map(|&i| all[i].to_string() + "\n").collect();
            std::fs::write(f, text).map_err(|e| format!("{f}: {e}"))?;
        }
        if let Some(f) = &script {
            let text = d.script(&way).ok_or("--script works for: machine c64, with plain pokes")?;
            std::fs::write(f, text).map_err(|e| format!("{f}: {e}"))?;
        }
    } else if complete && !sure {
        println!("no way to the goal found, but the description leaves something out (below): there may be one");
    } else if complete && s.failed == 0 {
        println!("the goal can't be reached, with these inputs from this start");
    } else if complete {
        println!("no way to the goal found, but some steps failed (below): what comes after them is unknown");
    } else {
        println!("no way to the goal so far; that says nothing about the rest");
    }
    println!("{} where it is reached, {} where it is lost", many(s.goals, "state"), s.lost);
    if complete && s.goal.is_some() && sure && s.failed > 0 {
        println!("dead ends can't be told: some steps failed (below), and what comes after them is unknown");
    } else if complete && s.goal.is_some() && sure {
        match s.dead_ends() {
            (0, _) => println!("no dead ends: as long as nothing is lost the goal can still be reached"),
            (n, Some(first)) => {
                let way = s.way(first);
                println!("{} not lost yet, but the goal can't be reached any more; the nearest:", many(n, "state"));
                println!("  {}", names(&d, &way));
                if let Some((last, _)) = way.split_last() {
                    println!("  (the last one, {}, was the mistake)", d.input_names()[*last]);
                }
            }
            _ => unreachable!(),
        }
    }
    if let Some((at, input, why)) = &s.failure {
        println!("{} failed, the first after:", many(s.failed, "step"));
        println!("  {}, then {}: {why}", names(&d, &s.way(*at)), d.input_names()[*input]);
    }

    // the checks
    if d.is_flat() {
        if open.is_empty() {
            let but = if assumed { " but the ignored ones" } else { "" };
            let so_far = if complete { "" } else { " so far" };
            println!("state: {}{so_far}; no other byte{but} carries anything from one step to the next",
                     many(s.described().len(), "byte"));
        } else {
            println!("state: these bytes are not in it, yet change and are read again later:");
            for x in open.iter().take(12) {
                println!("  {}, read by {}", d.name(x.addr), reader(&d, x.reader));
            }
            if open.len() > 12 {
                println!("  and {} more", open.len() - 12);
            }
        }
        if assumed {
            println!("ignored, on your word: {}", list(&d, s.suspects.iter().filter(|s| s.ignored).map(|s| s.addr)));
        }
        if !s.chip_reads.is_empty() {
            let v: Vec<String> = s.chip_reads.iter().take(6).map(|&(a, r)| format!("${a:04x} by {}", reader(&d, r))).collect();
            println!("chips are read, but in flat memory none answer: {}", v.join(", "));
        }
    } else {
        let how = if walked.is_some() || broken.is_some() { "only sampled:" } else { "NOT CHECKED (--walks 0)" };
        println!("state: {}; whether it is enough is {how}", many(s.described().len(), "byte"));
    }
    match (&broken, &walked) {
        (Some(m), _) | (_, Some(Walked { miss: Some(m), .. })) => report_miss(&d, m),
        (_, Some(w)) => println!("walked {} at random, {} from states with two ways in: all as in the search",
                                 many(w.steps as usize, "step"), w.merges),
        _ => {}
    }
    if bad {
        let but = if s.goal.is_some() && wins { "; only the way itself is sure, it was played through" } else { "" };
        println!("THE DESCRIPTION IS NOT ENOUGH: don't trust the answer above{but}");
        return Ok(4);
    }
    if !open.is_empty() {
        println!("so the answer is not proved; add these bytes to state (or: state auto), or ignore them");
    }
    Ok(match (s.goal, complete && s.failed == 0) {
        (Some(_), _) => 0,
        (None, true) if open.is_empty() => 1,
        _ => 3,
    })
}

fn report_miss(d: &Description, m: &Miss) {
    println!("two ways to what looks like one state:");
    println!("  {}", names(d, &m.way));
    println!("  {}", names(d, &m.other_way));
    println!("but then {} leads to different ones: {}", d.input_names()[m.input], match m.differs.len() {
        0 => "goal, loss, a failed step or an input not allowed".to_string(),
        n => {
            let v: Vec<String> =
                m.differs.iter().take(6).map(|&(a, x, y)| format!("{} {x} or {y}", d.name(a))).collect();
            v.join(", ") + if n > 6 { ", …" } else { "" }
        }
    });
    if !m.because.is_empty() {
        println!("because of: {}", list(d, m.because.iter().copied()));
    } else if !m.outside.is_empty() {
        let n = m.outside.len();
        println!("because of something outside the RAM: {}{}", m.outside[..n.min(8)].join(", "), if n > 8 { ", …" } else { "" });
    }
}

fn main() -> ExitCode {
    // `explore … | head`: when the reader has gone, stop quietly, as c64run does
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info.payload().downcast_ref::<String>();
        if msg.is_some_and(|m| m.starts_with("failed printing to std") && m.contains("Broken pipe")) {
            std::process::exit(141);
        }
        report(info);
    }));
    match run() {
        Ok(n) => ExitCode::from(n),
        Err(e) => {
            eprintln!("explore: {e}");
            ExitCode::from(2)
        }
    }
}
