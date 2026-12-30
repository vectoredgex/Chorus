//! Keeping the computer awake and at full speed during a service.

/// While this exists, Windows neither dims the screens nor goes to sleep, as
/// during a film, and does not slow the program down when its window is
/// covered (by Zoom, say) or minimised. Belongs to the thread that made it,
/// so it can't be sent to another one. Does nothing on other systems.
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
    full_speed(on);
}

/// On battery, Windows runs a program whose window is covered or minimised
/// at the most saving processor speed, on the slow cores ("Quality of
/// Service" in its documentation). The speech engines can't keep up then.
#[cfg(windows)]
fn full_speed(on: bool) {
    /// `PROCESS_POWER_THROTTLING_STATE`
    #[repr(C)]
    struct PowerThrottling {
        version: u32,
        control_mask: u32,
        state_mask: u32,
    }
    const PROCESS_POWER_THROTTLING: i32 = 4;
    const EXECUTION_SPEED: u32 = 0x1;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn SetProcessInformation(
            process: *mut std::ffi::c_void,
            class: i32,
            information: *const PowerThrottling,
            size: u32,
        ) -> i32;
    }

    // "Slowing down" is ours to decide and off, or Windows decides again.
    let state = PowerThrottling { version: 1, control_mask: if on { EXECUTION_SPEED } else { 0 }, state_mask: 0 };
    #[expect(clippy::cast_possible_truncation, reason = "12 bytes")]
    let size = std::mem::size_of::<PowerThrottling>() as u32;
    // SAFETY: `state` has the layout this class asks for, lives through the
    // call and is only read; the process handle is always valid.
    let accepted = unsafe { SetProcessInformation(GetCurrentProcess(), PROCESS_POWER_THROTTLING, &raw const state, size) };
    if accepted == 0 {
        log::warn!("[AWAKE] full speed not accepted (on={on}): {}", std::io::Error::last_os_error());
    } else {
        log::info!("[AWAKE] full speed {}", if on { "on, also when the window is covered" } else { "off" });
    }
}

#[cfg(not(windows))]
fn set(_on: bool) {}
