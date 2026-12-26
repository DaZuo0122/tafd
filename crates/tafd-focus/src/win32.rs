use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use tafd_core::{FocusRule, Result, TafdError, FOCUSED};
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowTextW, GetWindowThreadProcessId,
    PostThreadMessageW, EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    WM_QUIT, WM_USER,
};

const WM_REEVALUATE: u32 = WM_USER + 1;

static FOCUS_THREAD_ID: AtomicU32 = AtomicU32::new(0);
static SHARED_RULE: OnceLock<Arc<RwLock<FocusRule>>> = OnceLock::new();

pub struct Win32Focus;

pub fn notify_rule_updated() {
    let tid = FOCUS_THREAD_ID.load(Ordering::Relaxed);
    if tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(tid, WM_REEVALUATE, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn wake_focus_thread() {
    let tid = FOCUS_THREAD_ID.load(Ordering::Relaxed);
    if tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

impl crate::FocusBackend for Win32Focus {
    fn run(&self, rule: Arc<RwLock<FocusRule>>, shutdown: &AtomicBool) -> Result<()> {
        let _ = SHARED_RULE.set(rule);

        // Evaluate the current foreground window immediately on startup.
        evaluate_hwnd(unsafe { GetForegroundWindow() });

        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        if hook.is_invalid() {
            return Err(TafdError::FocusInit(
                "SetWinEventHook(EVENT_SYSTEM_FOREGROUND) failed".into(),
            ));
        }

        FOCUS_THREAD_ID.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
        log::info!("Windows foreground focus monitor installed");

        let mut msg = Default::default();
        loop {
            if shutdown.load(Ordering::Relaxed) {
                break;
            }
            let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) };
            if ret.0 <= 0 {
                break;
            }
            if msg.message == WM_REEVALUATE {
                evaluate_hwnd(unsafe { GetForegroundWindow() });
                continue;
            }
            unsafe {
                DispatchMessageW(&msg);
            }
        }

        FOCUS_THREAD_ID.store(0, Ordering::Relaxed);
        unsafe {
            let _ = UnhookWinEvent(hook);
        }
        log::info!("Windows foreground focus monitor removed");
        Ok(())
    }
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    evaluate_hwnd(hwnd);
}

fn evaluate_hwnd(hwnd: HWND) {
    let Some(rule_lock) = SHARED_RULE.get() else {
        return;
    };
    let Ok(rule) = rule_lock.read() else {
        return;
    };

    let (process_name, title) = if hwnd.0 == 0 {
        (String::new(), String::new())
    } else {
        (query_process_name(hwnd), query_window_title(hwnd))
    };

    let enabled = rule.should_enable(&process_name, &title);
    let prev = FOCUSED.swap(enabled, Ordering::Relaxed);
    if prev != enabled {
        log::debug!(
            "Focus changed -> process='{}', title='{}', enabled={}",
            process_name,
            title,
            enabled
        );
    }
}

fn query_process_name(hwnd: HWND) -> String {
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return String::new();
    }

    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return String::new();
    };

    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
    };
    unsafe {
        let _ = CloseHandle(handle);
    }

    if ok && len > 0 {
        String::from_utf16_lossy(&buf[..len as usize])
    } else {
        String::new()
    }
}

fn query_window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len > 0 {
        String::from_utf16_lossy(&buf[..len as usize])
    } else {
        String::new()
    }
}
