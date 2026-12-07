//! The adapter of a signal handler's cleanup runs a program after the program is ending on a signal,
//! and answers at once. Own test binary: the refusal is process-wide.

use mx_ports::{Proc, ProcError, ProcExit, ProcSpec, RealProc, refuse_new_children};
use std::time::{Duration, Instant};

#[test]
fn a_cleanup_adapter_starts_a_program_after_the_refusal_and_does_not_hold_while_another_adapter_does()
 {
    let spec = ProcSpec::command("true", Vec::<String>::new(), Duration::from_secs(5));
    let plain = RealProc::new("/usr/bin:/bin", Vec::new());
    let cleanup = RealProc::new("/usr/bin:/bin", Vec::new()).for_cleanup();
    refuse_new_children(Duration::from_millis(600));

    let started = Instant::now();
    let answer = cleanup.run(&spec).expect("the cleanup adapter must start the program");
    assert_eq!(answer.exit, ProcExit::Code(0));
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "the cleanup call held for the program"
    );

    let started = Instant::now();
    let refused = plain.run(&spec).expect_err("a plain adapter must still be refused");
    assert!(matches!(refused, ProcError::Spawn { .. }), "got {refused:?}");
    assert!(started.elapsed() >= Duration::from_millis(600), "the plain adapter did not hold");
}
