//! The capture clock: the same monotonic clock the OS stamps captured frames with
//! (mach host time on macOS, QueryPerformanceCounter on Windows, CLOCK_MONOTONIC on Linux).

/// Seconds since an arbitrary epoch.
pub fn now() -> f64 {
    imp::now()
}

#[cfg(target_os = "macos")]
mod imp {
    #[repr(C)]
    struct Timebase {
        numer: u32,
        denom: u32,
    }
    unsafe extern "C" {
        fn mach_absolute_time() -> u64;
        fn mach_timebase_info(info: *mut Timebase) -> i32;
    }
    pub fn now() -> f64 {
        static RATIO: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
        let ratio = *RATIO.get_or_init(|| {
            let mut tb = Timebase { numer: 0, denom: 0 };
            unsafe { mach_timebase_info(&mut tb) };
            if tb.denom == 0 { 1e-9 } else { tb.numer as f64 / tb.denom as f64 * 1e-9 }
        });
        unsafe { mach_absolute_time() as f64 * ratio }
    }
}

#[cfg(target_os = "windows")]
mod imp {
    unsafe extern "system" {
        fn QueryPerformanceCounter(count: *mut i64) -> i32;
        fn QueryPerformanceFrequency(freq: *mut i64) -> i32;
    }
    pub fn now() -> f64 {
        static FREQ: std::sync::OnceLock<f64> = std::sync::OnceLock::new();
        let freq = *FREQ.get_or_init(|| {
            let mut f = 0i64;
            unsafe { QueryPerformanceFrequency(&mut f) };
            f.max(1) as f64
        });
        let mut c = 0i64;
        unsafe { QueryPerformanceCounter(&mut c) };
        c as f64 / freq
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod imp {
    pub fn now() -> f64 {
        let mut ts = libc_timespec { tv_sec: 0, tv_nsec: 0 };
        unsafe { clock_gettime(1, &mut ts) }; // CLOCK_MONOTONIC
        ts.tv_sec as f64 + ts.tv_nsec as f64 * 1e-9
    }
    #[repr(C)]
    struct libc_timespec {
        tv_sec: i64,
        tv_nsec: i64,
    }
    unsafe extern "C" {
        fn clock_gettime(clk: i32, ts: *mut libc_timespec) -> i32;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn is_monotonic_and_in_seconds() {
        let a = super::now();
        std::thread::sleep(std::time::Duration::from_millis(20));
        let b = super::now();
        assert!(b > a);
        assert!((b - a) > 0.015 && (b - a) < 0.5, "{}", b - a);
    }
}
