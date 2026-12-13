//! Key presses from a low-level keyboard hook (WH_KEYBOARD_LL) on a thread of its own, which runs
//! the message loop the hook is called through.

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use ::windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use ::windows::Win32::System::LibraryLoader::GetModuleHandleW;
use ::windows::Win32::System::Threading::GetCurrentThreadId;
use ::windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, GetKeyboardLayout, MAPVK_VK_TO_CHAR, MapVirtualKeyExW, ToUnicodeEx, VIRTUAL_KEY, VK_CAPITAL, VK_CONTROL, VK_LWIN, VK_MENU,
    VK_RWIN, VK_SHIFT,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, MSG, PM_NOREMOVE,
    PeekMessageW, PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN, WM_USER,
};
use ::windows::core::PCWSTR;
use model::Mods;

use crate::input::{KeyListener, RawKey};
use crate::win_logic::{VK_PACKET, base_key_label, is_modifier_key, packet_label, special_key_name, typed_label};

/// A low-level hook needs no permission on Windows. (It doesn't see keys typed into windows of
/// elevated apps unless Dollyscope runs elevated too.)
pub fn key_listener_needs_permission() -> bool {
    false
}

type Callback = Box<dyn Fn(RawKey) + Send>;

thread_local! {
    /// The hook thread's callback: a low-level hook procedure gets no user pointer.
    static CALLBACK: RefCell<Option<Callback>> = const { RefCell::new(None) };
}

pub fn key_listener(cb: Callback) -> Option<Box<dyn KeyListener>> {
    let (ready_tx, ready_rx) = channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let cancelled2 = cancelled.clone();
    let thread = std::thread::Builder::new().name("dollyscope-keys".into()).spawn(move || run_hook(cb, ready_tx, cancelled2)).ok()?;
    match ready_rx.recv_timeout(Duration::from_secs(2)) {
        Ok(Some(thread_id)) => Some(Box::new(WinKeys { thread_id, thread: Some(thread) })),
        Ok(None) => {
            let _ = thread.join();
            None
        }
        // Signal the thread to exit cleanly so a late startup never leaves an orphaned global hook.
        Err(_) => {
            cancelled.store(true, Ordering::Release);
            None
        }
    }
}

struct WinKeys {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl WinKeys {
    /// Ends the hook thread's message loop and waits for it to unhook.
    fn end(&mut self) {
        if let Some(thread) = self.thread.take() {
            // SAFETY: plain values; the thread made its message queue before reporting ready, and
            // posting to a thread that already exited just fails.
            let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
            let _ = thread.join();
        }
    }
}

impl KeyListener for WinKeys {
    fn stop(mut self: Box<Self>) {
        self.end();
    }
}

impl Drop for WinKeys {
    fn drop(&mut self) {
        self.end();
    }
}

fn run_hook(cb: Callback, ready: Sender<Option<u32>>, cancelled: Arc<AtomicBool>) {
    if cancelled.load(Ordering::Acquire) {
        return;
    }
    let mut msg = MSG::default();
    // SAFETY: creates this thread's message queue (so WM_QUIT can be posted to it) and removes
    // nothing.
    let _ = unsafe { PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE) };
    CALLBACK.set(Some(cb));
    // SAFETY: the hook procedure is a plain function; the module is this executable.
    let module = unsafe { GetModuleHandleW(PCWSTR::null()) }.ok().map(HINSTANCE::from);
    // SAFETY: as above; the hook is removed below, on this same thread.
    let Ok(hook) = (unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook), module, 0) }) else {
        CALLBACK.set(None);
        let _ = ready.send(None);
        return;
    };
    // SAFETY: no arguments.
    let sent = ready.send(Some(unsafe { GetCurrentThreadId() })).is_ok();
    if !sent || cancelled.load(Ordering::Acquire) {
        let _ = unsafe { UnhookWindowsHookEx(hook) };
        CALLBACK.set(None);
        return;
    }
    // Low-level hooks are called through this thread's message loop. GetMessageW returns 0 for
    // WM_QUIT and -1 on error.
    // SAFETY: `msg` is ours to fill and read.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        // SAFETY: dispatches the message GetMessageW just returned.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    // SAFETY: the hook installed above, removed on the thread that installed it.
    let _ = unsafe { UnhookWindowsHookEx(hook) };
    CALLBACK.set(None);
}

unsafe extern "system" fn keyboard_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && matches!(wparam.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN) {
        // SAFETY: for HC_ACTION, `lparam` points at this event's KBDLLHOOKSTRUCT.
        let event = unsafe { *(lparam.0 as *const KBDLLHOOKSTRUCT) };
        // A panic must not unwind into the OS. (The hook also has to return promptly; the
        // callback only appends to the input log.)
        let _ = catch_unwind(AssertUnwindSafe(|| key_down(&event)));
    }
    // SAFETY: passes the event on unchanged, as every hook must.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

fn key_down(event: &KBDLLHOOKSTRUCT) {
    let vk = event.vkCode as u16;
    if is_modifier_key(vk) {
        return;
    }
    let time = crate::clock::now();
    let mods =
        Mods { shift: down(VK_SHIFT), ctrl: down(VK_CONTROL), alt: down(VK_MENU) || event.flags.contains(LLKHF_ALTDOWN), cmd: down(VK_LWIN) || down(VK_RWIN) };
    let (label, special) = label(vk, event.scanCode, mods);
    CALLBACK.with_borrow(|cb| {
        if let Some(cb) = cb {
            cb(RawKey { time, label, mods, special });
        }
    });
}

fn down(vk: VIRTUAL_KEY) -> bool {
    // SAFETY: plain values in and out.
    (unsafe { GetAsyncKeyState(vk.0 as i32) } as u16 & 0x8000) != 0
}

/// A key's label and whether it is a special (non-text) key, as the macOS backend reports them:
/// special keys by name, plain typing as the typed character, and with Ctrl, Alt or Windows held
/// the key's own character in uppercase.
fn label(vk: u16, scan: u32, mods: Mods) -> (Option<String>, bool) {
    if let Some(name) = special_key_name(vk) {
        return (Some(name.to_string()), true);
    }
    if vk == VK_PACKET {
        return (packet_label(scan), false);
    }
    // The keyboard layout of the app being typed into, not this thread's.
    // SAFETY: plain handles; with no foreground window the thread id is 0, meaning this thread.
    let layout = unsafe { GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), None)) };
    if !mods.any_command() {
        let mut state = [0u8; 256];
        if mods.shift {
            state[VK_SHIFT.0 as usize] = 0x80;
        }
        // SAFETY: plain values in and out.
        if unsafe { GetKeyState(VK_CAPITAL.0 as i32) } & 1 != 0 {
            state[VK_CAPITAL.0 as usize] = 0x01;
        }
        let mut buf = [0u16; 8];
        // Flag 4 leaves the keyboard state alone (Windows 10 1607+), so dead keys keep working in
        // the app being typed into.
        // SAFETY: `state` and `buf` are the buffers ToUnicodeEx fills or reads.
        let n = unsafe { ToUnicodeEx(vk as u32, scan, &state, &mut buf, 4, Some(layout)) };
        if let Some(text) = typed_label(&buf, n) {
            return (Some(text), false);
        }
    }
    // SAFETY: plain values in and out.
    let mapped = unsafe { MapVirtualKeyExW(vk as u32, MAPVK_VK_TO_CHAR, Some(layout)) };
    (base_key_label(vk, mapped), false)
}
