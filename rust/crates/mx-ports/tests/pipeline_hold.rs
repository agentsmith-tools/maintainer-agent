//! A pipeline that a signal's handler killed holds before it answers, as a `Proc` call does, so the
//! program prints no verdict about it before the handler ends the process. Own test binary: the
//! refusal is process-wide.

use mx_core::NonEmpty;
use mx_ports::{Pipe, PipelineSpec, RealPipe, StageSpec, kill_live_pipelines, refuse_new_children};
use std::time::{Duration, Instant};

#[test]
fn a_pipeline_that_ends_while_the_program_is_stopping_holds_before_it_answers() {
    let stage = StageSpec::new(NonEmpty::new("sleep".to_string(), ["30".to_string()]));
    let spec = PipelineSpec {
        stages: NonEmpty::new(stage, std::iter::empty()),
        timeout: Duration::from_secs(20),
    };
    let pipe = RealPipe::new("/usr/bin:/bin", None);
    refuse_new_children(Duration::from_millis(700));
    let killer = std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(200));
        let _ = kill_live_pipelines();
    });
    let started = Instant::now();
    let _ = pipe.run_pipeline(&spec);
    killer.join().expect("the killer ends");
    assert!(
        started.elapsed() >= Duration::from_millis(850),
        "the pipeline answered at {:?}, before the hold ran out",
        started.elapsed()
    );
}
