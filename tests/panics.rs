//! The panic hook (`predatarr::panics`): a caught panic leaves the process running, any other ends
//! it, so the container restarts predatarr whole instead of running on with a dead worker. Each
//! case runs in a child copy of this test binary, since the hook aborts the process it is in.

use std::os::unix::process::ExitStatusExt;
use std::process::Command;
use std::time::Duration;

const CHILD: &str = "PREDATARR_PANIC_CHILD";
/// The data directory of a child that keeps a run journal.
const DATA: &str = "PREDATARR_PANIC_DATA";
const SIGABRT: i32 = 6;

/// Runs `test` alone in a child process with `CHILD` set to `case`, in a directory of its own that
/// is removed after (an abort may leave a core dump there).
fn child(test: &str, case: &str) -> std::process::ExitStatus {
    child_in(test, case, std::path::Path::new(""))
}

/// Like `child`, with `data` as the child's data directory.
fn child_in(test: &str, case: &str, data: &std::path::Path) -> std::process::ExitStatus {
    let dir = std::env::temp_dir().join(format!("predatarr-panic-{case}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args([test, "--exact", "--test-threads=1", "--nocapture"])
        .env(CHILD, case)
        .env(DATA, data)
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

#[test]
fn a_panic_that_ends_the_process_is_on_record_for_the_next_start() {
    if std::env::var(CHILD).is_ok() {
        predatarr::panics::install();
        predatarr::runs::begin(std::path::Path::new(&std::env::var(DATA).unwrap()));
        runtime().block_on(async {
            drop(tokio::spawn(async { panic!("the worker met apikey=0123456789abcdef0123456789abcdef") }));
            tokio::time::sleep(Duration::from_secs(10)).await;
        });
        return;
    }
    let data = predatarr::testutil::tempdir().unwrap();
    let status = child_in("a_panic_that_ends_the_process_is_on_record_for_the_next_start", "journal", data.path());
    assert_eq!(status.signal(), Some(SIGABRT), "{status:?}");
    // What the next start finds: the run it follows, how it ended and why.
    let next = predatarr::runs::Journal::begin(data.path(), "next", None, predatarr::now() + 5);
    let before = &next.runs()[1];
    assert_eq!(before.ending, Some(predatarr::runs::Ending::Panic), "{before:?}");
    let detail = before.detail.as_deref().unwrap();
    assert!(detail.contains("the worker met") && detail.contains("tests/panics.rs"), "{detail}");
    assert!(!detail.contains("0123456789abcdef"), "{detail}");
    assert!(next.unclean(predatarr::now() + 6).is_some());
}
