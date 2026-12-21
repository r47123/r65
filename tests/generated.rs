//! The generated files match the vendored py65, and the generator's safety nets work.
//! Needs python3; without it the test says so and passes, unless R65_REQUIRE_PYTHON=1.

mod common;

use std::process::Command;

fn python(args: &[&str]) -> Option<std::process::Output> {
    match Command::new("python3").arg("-I").args(args).current_dir(env!("CARGO_MANIFEST_DIR")).output() {
        Ok(out) => Some(out),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && std::env::var("R65_REQUIRE_PYTHON").is_err() => {
            common::skipped("python3 not found");
            None
        }
        Err(e) => panic!("python3: {e}"),
    }
}

fn assert_ok(out: std::process::Output, what: &str) {
    assert!(
        out.status.success(),
        "{what} failed:\n{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn generated_files_match_py65() {
    if let Some(out) = python(&["tools/gen_dispatch.py", "--check"]) {
        assert_ok(out, "gen_dispatch.py --check");
    }
}

#[test]
fn generator_mutation_test() {
    if let Some(out) = python(&["tools/test_gen_dispatch.py"]) {
        assert_ok(out, "test_gen_dispatch.py");
    }
}
