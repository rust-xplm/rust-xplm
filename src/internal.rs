use std::ffi::CString;
use std::os::raw::c_char;
use std::ptr;

/// Copies up to 256 bytes (including null termination) to
/// the provided destination. If the provided source string is too long, it will be
/// truncated.
pub unsafe fn copy_to_c_buffer(mut src: String, dest: *mut c_char) {
    // Truncate to 255 bytes (256 including the null terminator)
    src.truncate(255);
    let src_c = CString::new(src).unwrap_or_else(|_| CString::new("<invalid>").unwrap());
    let src_c_length = src_c.to_bytes_with_nul().len();
    debug_assert!(src_c_length <= 256);
    ptr::copy_nonoverlapping(src_c.as_ptr(), dest, src_c_length);
}

/// Performs initialization required for the XPLM crate to work correctly
pub fn xplm_init() {
    super::paths::path_init();
}

/// Debug-build guard for the rule that X-Plane's API is main-thread only.
///
/// Every RAII handle captures the current thread when it is created and asserts
/// against it just before releasing the SDK resource - in `Drop`, or in the public
/// method that releases it (`SoundChannel::stop`). A `Drop` impl cannot be `unsafe`,
/// so this is the only point where the rule can be checked rather than only
/// documented.
///
/// Handles are already `!Send`, so safe code cannot move one across threads in the
/// first place. What the guard therefore catches is a handle stashed behind
/// `unsafe` (a `static`, a `Box::into_raw`/`from_raw` round trip, a leaked box
/// reclaimed later) and - the more useful case - a callback this crate delivers
/// running on a thread other than the one that created the handle, such as an
/// async completion that turns out not to arrive from the main thread.
///
/// X-Plane has its own hard assertion for off-main-thread API use and exits with a
/// `threading violation` line in Log.txt; a Rust panic from here names the handle
/// and leaves a backtrace instead. Compiles away entirely in release builds.
#[derive(Copy, Clone, Debug)]
pub struct SameThread {
    #[cfg(debug_assertions)]
    created_on: std::thread::ThreadId,
}

#[cfg(debug_assertions)]
impl SameThread {
    /// Records the calling thread. Call this where the SDK resource is created.
    #[inline]
    pub fn capture() -> Self {
        Self {
            created_on: std::thread::current().id(),
        }
    }

    /// Panics unless the calling thread is the recorded one.
    ///
    /// `what` names the handle and the SDK call about to be made, e.g.
    /// `"window::Window (XPLMDestroyWindow)"`.
    #[inline]
    pub fn assert_same(&self, what: &str) {
        let current = std::thread::current().id();
        debug_assert_eq!(
            current, self.created_on,
            "{} must be released on the thread that created it: created on {:?}, \
             now on {:?}. X-Plane's API is main-thread only.",
            what, self.created_on, current
        );
    }
}

#[cfg(not(debug_assertions))]
impl SameThread {
    /// Records the calling thread. Reduces to nothing in release builds.
    #[inline(always)]
    pub fn capture() -> Self {
        Self {}
    }

    /// No-op in release builds.
    #[inline(always)]
    pub fn assert_same(&self, _what: &str) {}
}

#[cfg(test)]
mod tests {
    use super::SameThread;

    #[test]
    fn same_thread_guard_accepts_the_creating_thread() {
        SameThread::capture().assert_same("test handle");
    }

    /// Only meaningful when the assertion exists: in a release build the guard is
    /// a no-op, and a test that expects no panic there would pass vacuously. The
    /// panic has to be observed inside the spawned thread - `#[should_panic]`
    /// looks at the test thread, and a panic elsewhere would go unnoticed.
    #[cfg(debug_assertions)]
    #[test]
    fn same_thread_guard_rejects_a_different_thread() {
        let guard = SameThread::capture();
        let message = std::thread::spawn(move || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                guard.assert_same("test::Handle (TestTeardown)")
            }))
            .err()
            .map(|payload| {
                payload
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| {
                        payload
                            .downcast_ref::<&str>()
                            .map(|text| (*text).to_string())
                    })
                    .unwrap_or_default()
            })
            .expect("the guard must panic on the spawned thread")
        })
        .join()
        .expect("the guard must panic, not abort the process");

        assert!(
            message.contains("test::Handle (TestTeardown) must be released on the thread"),
            "the panic must name the handle and the SDK call, got: {message}"
        );
        assert!(
            message.contains("X-Plane's API is main-thread only"),
            "the panic must say why, got: {message}"
        );
    }
}
