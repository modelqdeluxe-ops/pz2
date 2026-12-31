//! What a program that is always on asks of the computer: not to fall asleep
//! while the server is on, and time to save before it is turned off.

/// The computer does not go to sleep by itself while this program runs; the
/// screen does as always.
pub fn stays_awake() {
    #[cfg(windows)]
    // SAFETY: a plain call, of this thread, which lives as long as the program.
    unsafe {
        use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED};
        SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
    }
}

/// What this thread does can wait for the rest: the game that is being played
/// in this same computer does not notice it.
pub fn goes_behind() {
    #[cfg(windows)]
    // SAFETY: plain calls, about this thread.
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
        SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }
}

/// The world is open: this program goes no longer behind the others, or those
/// who play in it would notice.
pub fn keeps_pace() {
    #[cfg(windows)]
    // SAFETY: plain calls, about this program.
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetPriorityClass, NORMAL_PRIORITY_CLASS};
        SetPriorityClass(GetCurrentProcess(), NORMAL_PRIORITY_CLASS);
    }
}

/// `ends` is called when the computer is being turned off, or whoever uses it
/// signs out, and it is waited for: it gives back once all is saved.
pub fn tells_the_end(ends: impl Fn() + Send + 'static) {
    #[cfg(windows)]
    windows::listen(Box::new(ends));
    #[cfg(unix)]
    unix::listen(Box::new(ends));
    #[cfg(not(any(unix, windows)))]
    drop(ends);
}

/// Of the one who has the world open: it is told by who watches, and does not
/// end before it when the computer is turned off.
pub fn ends_after_the_rest() {
    #[cfg(windows)]
    // SAFETY: plain calls; the handler touches nothing.
    unsafe {
        use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
        use windows_sys::Win32::System::Threading::SetProcessShutdownParameters;
        unsafe extern "system" fn waits(_: u32) -> i32 {
            // The system ends it anyway when its patience does.
            std::thread::sleep(std::time::Duration::from_secs(30));
            1
        }
        SetProcessShutdownParameters(0x100, 0);
        SetConsoleCtrlHandler(Some(waits), 1);
    }
}

#[cfg(unix)]
mod unix {
    use std::io::Read;
    use std::os::fd::IntoRawFd;
    use std::os::unix::net::UnixStream;
    use std::sync::atomic::{AtomicI32, Ordering};

    static BELL: AtomicI32 = AtomicI32::new(-1);

    extern "C" {
        fn signal(what: i32, does: extern "C" fn(i32)) -> usize;
        fn write(file: i32, what: *const std::ffi::c_void, size: usize) -> isize;
    }

    extern "C" fn rings(_: i32) {
        // SAFETY: `write` may be called from a signal.
        unsafe {
            write(BELL.load(Ordering::Relaxed), b"x".as_ptr().cast(), 1);
        }
    }

    pub fn listen(ends: Box<dyn Fn() + Send>) {
        let Ok((mut hears, bell)) = UnixStream::pair() else { return };
        BELL.store(bell.into_raw_fd(), Ordering::Relaxed);
        for what in [1, 2, 15] {
            // SAFETY: the handler only writes to a file that is never closed.
            unsafe {
                signal(what, rings);
            }
        }
        let _ = std::thread::Builder::new().name("final".into()).stack_size(64 << 10).spawn(move || {
            while hears.read_exact(&mut [0]).is_ok() {
                ends();
            }
        });
    }
}

#[cfg(windows)]
mod windows {
    use std::cell::RefCell;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW, MSG, WM_ENDSESSION, WM_QUERYENDSESSION, WNDCLASSW, WS_OVERLAPPED,
    };

    thread_local! {
        static ENDS: RefCell<Option<Box<dyn Fn() + Send>>> = const { RefCell::new(None) };
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    unsafe extern "system" fn hears(window: HWND, what: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        match what {
            // It does not mind, but it is asked for a moment.
            WM_QUERYENDSESSION => {
                ShutdownBlockReasonCreate(window, wide("Guardando el mundo de tu servidor").as_ptr());
                1
            }
            WM_ENDSESSION => {
                if w != 0 {
                    ENDS.with(|e| {
                        if let Some(ends) = e.borrow().as_ref() {
                            ends();
                        }
                    });
                }
                ShutdownBlockReasonDestroy(window);
                0
            }
            _ => DefWindowProcW(window, what, w, l),
        }
    }

    /// Only a window is told, though it is never seen.
    pub fn listen(ends: Box<dyn Fn() + Send>) {
        let _ = std::thread::Builder::new().name("final".into()).stack_size(256 << 10).spawn(move || {
            ENDS.with(|e| *e.borrow_mut() = Some(ends));
            let name = wide("MajesticZServidor");
            // SAFETY: the names live as long as the window, whose messages are
            // read by the thread that made it.
            unsafe {
                let program = GetModuleHandleW(std::ptr::null());
                let mut class: WNDCLASSW = std::mem::zeroed();
                class.lpfnWndProc = Some(hears);
                class.hInstance = program;
                class.lpszClassName = name.as_ptr();
                RegisterClassW(&class);
                let window = CreateWindowExW(
                    0, name.as_ptr(), wide("Majestic Z").as_ptr(), WS_OVERLAPPED, 0, 0, 0, 0,
                    std::ptr::null_mut(), std::ptr::null_mut(), program, std::ptr::null(),
                );
                if window.is_null() {
                    return;
                }
                let mut said: MSG = std::mem::zeroed();
                while GetMessageW(&mut said, std::ptr::null_mut(), 0, 0) > 0 {
                    DispatchMessageW(&said);
                }
            }
        });
    }
}
