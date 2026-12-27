//! Keeping the computer and its screens on during a service.

/// While this exists, Windows neither dims the screens nor goes to sleep, as
/// during a film. Belongs to the thread that made it, so it can't be sent to
/// another one. Does nothing on other systems.
#[derive(Debug)]
pub struct KeepAwake(std::marker::PhantomData<*const ()>);

impl KeepAwake {
    #[expect(clippy::new_without_default, reason = "making one changes how the computer behaves")]
    pub fn new() -> Self {
        set(true);
        Self(std::marker::PhantomData)
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        set(false);
    }
}

#[cfg(windows)]
fn set(on: bool) {
    const CONTINUOUS: u32 = 0x8000_0000;
    const SYSTEM_REQUIRED: u32 = 0x0000_0001;
    const DISPLAY_REQUIRED: u32 = 0x0000_0002;

    #[link(name = "kernel32")]
    extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }

    let flags = if on { CONTINUOUS | SYSTEM_REQUIRED | DISPLAY_REQUIRED } else { CONTINUOUS };
    // SAFETY: takes and returns plain numbers; any combination is allowed.
    if unsafe { SetThreadExecutionState(flags) } == 0 {
        log::warn!("[AWAKE] Windows did not accept the request (on={on})");
    }
}

#[cfg(not(windows))]
fn set(_on: bool) {}
