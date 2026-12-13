//! The programs in `tests/programs`, assembled with NASM and run to the end.
//!
//! NASM has to be on the PATH. Without it the tests are skipped, unless
//! RUSTY86_NASM_REQUIRED is set, as CI does.

use rusty86_dos::{BufferConsole, Dos, Event};
use std::path::PathBuf;
use std::process::Command;

fn assemble(name: &str) -> Option<Vec<u8>> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/programs");
    let out = std::env::temp_dir().join(format!("rusty86-{}-{name}.com", std::process::id()));
    let status = Command::new("nasm")
        .args(["-f", "bin", "-o"])
        .arg(&out)
        .arg(root.join(format!("{name}.asm")))
        .status();
    match status {
        Ok(s) if s.success() => {}
        Ok(s) => panic!("nasm failed on {name}.asm: {s}"),
        Err(e) => {
            assert!(
                std::env::var_os("RUSTY86_NASM_REQUIRED").is_none(),
                "nasm is required but could not run: {e}"
            );
            eprintln!("skipping {name}: nasm not found ({e})");
            return None;
        }
    }
    let bytes = std::fs::read(&out).unwrap();
    let _ = std::fs::remove_file(&out);
    Some(bytes)
}

fn run(name: &str, tail: &str) -> Option<(Event, String)> {
    let program = assemble(name)?;
    let mut dos = Dos::load_com(&program, tail.as_bytes(), BufferConsole::default()).unwrap();
    let event = dos.run(10_000_000).expect("the program did not end");
    let out = String::from_utf8(dos.console.output.clone()).unwrap();
    Some((event, out))
}

#[test]
fn hello() {
    if let Some((e, out)) = run("hello", "") {
        assert_eq!(e, Event::Exited(0));
        assert_eq!(out, "Hello from rusty86!\r\n");
    }
}

#[test]
fn args() {
    if let Some((e, out)) = run("args", " one two") {
        assert_eq!(e, Event::Exited(0));
        assert_eq!(out, " one two");
    }
}

#[test]
fn primes() {
    if let Some((e, out)) = run("primes", "") {
        assert_eq!(e, Event::Exited(0));
        assert_eq!(
            out,
            "2 3 5 7 11 13 17 19 23 29 31 37 41 43 47 53 59 61 67 71 73 79 83 89 97 \r\n"
        );
    }
}

#[test]
fn exit_code() {
    if let Some((e, out)) = run("exitcode", "") {
        assert_eq!(e, Event::Exited(42));
        assert!(out.is_empty());
    }
}
