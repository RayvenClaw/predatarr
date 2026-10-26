//! What a panic costs. Inside a request, or while the release filter judges a page, it fails only
//! that work: the request gets a generic 500 and the filter lets the page through unjudged. Anywhere
//! else (a hunt, sync or discovery worker) the process exits, as it did with `panic = "abort"`, so
//! the container restarts it whole instead of running on with a worker that silently died.

use std::cell::Cell;
use std::future::Future;
use std::panic::{self, AssertUnwindSafe};

use futures_util::FutureExt;

tokio::task_local! {
    /// Set while a request is answered; its panic is caught by `catch_async`.
    static IN_REQUEST: ();
}

thread_local! {
    /// Depth of `catch` calls on this thread.
    static CATCHING: Cell<u32> = const { Cell::new(0) };
}

fn recoverable() -> bool {
    CATCHING.with(Cell::get) > 0 || IN_REQUEST.try_with(|()| ()).is_ok()
}

/// Logs every panic, then exits unless something up the stack catches it. Replaces the default
/// hook, which would write the message unformatted to stderr next to the JSON log.
pub fn install() {
    panic::set_hook(Box::new(|info| {
        let message = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("(no message)");
        let location = info.location().map(ToString::to_string).unwrap_or_default();
        let recovered = recoverable();
        tracing::error!(target: "predatarr::panic", location, recovered, "panic: {message}");
        if !recovered {
            std::process::abort();
        }
    }));
}

/// Runs `f`, turning a panic into `None`.
pub fn catch<R>(f: impl FnOnce() -> R) -> Option<R> {
    struct Depth;
    impl Drop for Depth {
        fn drop(&mut self) {
            CATCHING.with(|d| d.set(d.get() - 1));
        }
    }
    CATCHING.with(|d| d.set(d.get() + 1));
    let _depth = Depth;
    panic::catch_unwind(AssertUnwindSafe(f)).ok()
}

/// Runs a request's future, turning a panic into `None`. Only the future's own polls count: work it
/// hands to another task or a blocking thread still exits the process on a panic.
pub async fn catch_async<F: Future>(f: F) -> Option<F::Output> {
    AssertUnwindSafe(IN_REQUEST.scope((), f)).catch_unwind().await.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    // `install` is left out: its hook aborts the test binary on any uncaught panic.

    #[test]
    fn catch_turns_a_panic_into_none_and_unwinds_its_depth() {
        assert_eq!(catch(|| 7), Some(7));
        assert_eq!(catch(|| -> u8 { panic!("boom") }), None);
        assert!(!recoverable(), "the depth is back to zero");
        assert_eq!(catch(|| catch(|| -> u8 { panic!("inner") })), Some(None));
        assert!(!recoverable());
    }

    #[tokio::test]
    async fn a_request_panic_is_recoverable_only_inside_the_request() {
        assert!(!recoverable());
        assert_eq!(catch_async(async { recoverable() }).await, Some(true));
        assert_eq!(catch_async(async { panic!("boom") }).await, None::<()>);
        assert!(!recoverable());
    }
}
