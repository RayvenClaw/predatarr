//! The panic hook (`predatarr::panics`): a caught panic leaves the process running, any other ends
//! it, so the container restarts predatarr whole instead of running on with a dead worker. Each
//! case runs in a child copy of this test binary, since the hook aborts the process it is in.

use std::os::unix::process::ExitStatusExt;
use std::process::Command;
use std::time::Duration;

const CHILD: &str = "PREDATARR_PANIC_CHILD";
const SIGABRT: i32 = 6;

/// Runs `test` alone in a child process with `CHILD` set to `case`, in a directory of its own that
/// is removed after (an abort may leave a core dump there).
fn child(test: &str, case: &str) -> std::process::ExitStatus {
    let dir = std::env::temp_dir().join(format!("predatarr-panic-{case}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args([test, "--exact", "--test-threads=1", "--nocapture"])
        .env(CHILD, case)
        .current_dir(&dir)
        .status()
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    status
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap()
}

#[test]
fn caught_panics_leave_the_process_running() {
    if std::env::var(CHILD).is_ok() {
        predatarr::panics::install();
        assert_eq!(predatarr::panics::catch(|| -> u8 { panic!("in the filter") }), None);
        let request = runtime().block_on(predatarr::panics::catch_async(async { panic!("in a request") }));
        assert_eq!(request, None::<()>);
        return;
    }
    let status = child("caught_panics_leave_the_process_running", "caught");
    assert!(status.success(), "{status:?}");
}

#[test]
fn a_panic_in_a_background_task_ends_the_process() {
    if std::env::var(CHILD).is_ok() {
        predatarr::panics::install();
        let rt = runtime();
        rt.block_on(async {
            // Even spawned from inside a request: the request's scope does not reach the task.
            predatarr::panics::catch_async(async {
                drop(tokio::spawn(async { panic!("in a worker") }));
            })
            .await;
            tokio::time::sleep(Duration::from_secs(10)).await;
        });
        return;
    }
    let status = child("a_panic_in_a_background_task_ends_the_process", "worker");
    assert_eq!(status.signal(), Some(SIGABRT), "{status:?}");
}
