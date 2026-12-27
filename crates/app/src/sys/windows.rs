//! Windows' side: `mac.rs` with the same functions. What only the Mac has says so.

use super::{FrontApp, LoneEvent, Pair, Press, tell_lone};
use crate::{app::app, shell, shortcut::Lone, words::t};
use dioxus::desktop::tao::{platform::windows::WindowExtWindows, window::Window};
use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString, c_void},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::Command,
    sync::{
        OnceLock,
        atomic::{AtomicIsize, AtomicU32, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};
use outloud_core::keystrokes::Keystroke;
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, RECT, WAIT_FAILED, WAIT_TIMEOUT, WPARAM},
        Globalization::{GetUserPreferredUILanguages, LCIDToLocaleName, MUI_LANGUAGE_NAME},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
        Media::Audio::{Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender},
        System::{
            Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree},
            DataExchange::{
                COPYDATASTRUCT, CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardSequenceNumber,
                IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
            },
            Diagnostics::Debug::OutputDebugStringW,
            LibraryLoader::GetModuleHandleW,
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
            Registry::{
                HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegCloseKey, RegCreateKeyW, RegDeleteKeyValueW, RegGetValueW, RegSetValueExW,
            },
            Threading::{
                CreateMutexW, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
                QueryFullProcessImageNameW, WaitForSingleObject,
            },
        },
        UI::{
            Accessibility::{CUIAutomation, IUIAutomation, IUIAutomationTextPattern, UIA_TextPatternId},
            Input::KeyboardAndMouse::{
                GetAsyncKeyState, GetKeyboardLayoutList, HKL, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
                KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput, VIRTUAL_KEY, VK_C, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN,
                VK_RCONTROL, VK_RETURN, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_V,
            },
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                ASFW_ANY, AllowSetForegroundWindow, CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, EnumWindows,
                FindWindowExW, GWL_EXSTYLE, GetCursorPos, GetForegroundWindow, GetMessageW, GetWindowLongPtrW, GetWindowRect,
                GetWindowTextLengthW, GetWindowThreadProcessId, HHOOK, HWND_MESSAGE, HWND_TOPMOST, IDYES, IsWindowVisible, KBDLLHOOKSTRUCT, MB_ICONINFORMATION, MB_YESNO, MSG,
                MessageBoxW,
                PostMessageW, PostThreadMessageW, RegisterClassW, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOSIZE, SWP_SHOWWINDOW, SendMessageW,
                SetWindowLongPtrW, SetWindowPos, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WINDOW_EX_STYLE, WINDOW_STYLE,
                WM_APP, WM_COPYDATA, WM_KEYDOWN, WM_QUIT, WM_SYSKEYDOWN, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            },
        },
    },
    core::{BOOL, HSTRING, PCWSTR, PWSTR, w},
};

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}
fn narrow(text: &[u16]) -> OsString {
    OsString::from_wide(&text[..text.iter().position(|c| *c == 0).unwrap_or(text.len())])
}

// The main thread, and one Outloud at a time

static MAIN: AtomicU32 = AtomicU32::new(0);
/// A window nobody sees, which hands work to the main thread.
static MESSAGES: AtomicIsize = AtomicIsize::new(0);
const CLASS: PCWSTR = w!("OutloudMessages");
const WORK: u32 = WM_APP + 1;
/// Tells a new copy that the old one is about to end.
const AGAIN: &str = "--again";

type Work = Box<dyn FnOnce() + Send>;

extern "system" fn received(window: HWND, message: u32, first: WPARAM, second: LPARAM) -> LRESULT {
    match message {
        WORK => {
            // Taken out first: the work may well queue more.
            let work = QUEUE.lock().pop_front();
            if let Some(work) = work {
                // A panic must not run into the system's code that called us.
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            }
            LRESULT(0)
        }
        // Another copy was started: with files to open, or just to see the window.
        WM_COPYDATA => {
            let data = unsafe { (second.0 as *const COPYDATASTRUCT).as_ref() };
            if let Some(data) = data.filter(|d| !d.lpData.is_null()) {
                let text = unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) };
                let files: Vec<PathBuf> = String::from_utf8_lossy(text).lines().map(PathBuf::from).collect();
                on_main(move || {
                    app().show(None);
                    open_all(files);
                });
            }
            LRESULT(1)
        }
        _ => unsafe { DefWindowProcW(window, message, first, second) },
    }
}

static QUEUE: parking_lot::Mutex<std::collections::VecDeque<Work>> = parking_lot::Mutex::new(std::collections::VecDeque::new());

fn open_all(files: Vec<PathBuf>) {
    let files: Vec<_> = files.into_iter().filter(|f| f.is_absolute() && f.exists()).collect();
    if !files.is_empty() {
        shell::open_files(files);
    }
}

/// To be called first of all, on the main thread. Ends the program when it's running already.
pub fn prepare() {
    MAIN.store(unsafe { GetCurrentThreadId() }, Relaxed);
    let files: Vec<PathBuf> = std::env::args_os().skip(1).filter(|a| a != AGAIN).filter_map(|f| std::path::absolute(f).ok()).collect();
    if crate::trial::name().is_none() && !is_only_one() {
        hand_over(&files);
        std::process::exit(0);
    }
    listen();
    if !files.is_empty() {
        on_main(move || open_all(files));
    }
}

/// Makes the window that `on_main` sends to.
fn listen() {
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(received),
            hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0), CLASS, w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(class.hInstance), None,
        );
        MESSAGES.store(window.expect("a window for messages can always be made").0 as isize, Relaxed);
    }
}

/// The interface is drawn by WebView2, which Windows 11 has and an old Windows 10 may not.
/// Comes after the settings are read, as they say in which language to ask.
pub fn need_pages() {
    if dioxus::desktop::wry::webview_version().is_ok() {
        return;
    }
    let text = t("Outloud needs Microsoft’s WebView2 to draw its window, and this computer doesn’t have it. Open the page to download it?");
    let answer = unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Outloud"), MB_YESNO | MB_ICONINFORMATION) };
    if answer == IDYES {
        launch("https://developer.microsoft.com/microsoft-edge/webview2/#download");
    }
    std::process::exit(1);
}

/// Takes the mark that says Outloud is running. It goes away with this program.
fn is_only_one() -> bool {
    unsafe {
        let Ok(mark) = CreateMutexW(None, false, w!("Local\\OutloudIsRunning")) else { return true };
        let patience = if std::env::args().any(|a| a == AGAIN) { 10_000 } else { 0 };
        let state = WaitForSingleObject(mark, patience);
        state != WAIT_TIMEOUT && state != WAIT_FAILED
    }
}

fn hand_over(files: &[PathBuf]) {
    let text = files.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>().join("\n");
    // Never empty: there would be nothing to point at.
    let text = text + "\n";
    let data = COPYDATASTRUCT { dwData: 0, cbData: text.len() as u32, lpData: text.as_ptr().cast_mut().cast() };
    unsafe {
        // The other one may only just have started.
        for _ in 0..50 {
            if let Ok(window) = FindWindowExW(Some(HWND_MESSAGE), None, CLASS, None) {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                SendMessageW(window, WM_COPYDATA, None, Some(LPARAM(&raw const data as isize)));
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

/// Runs `work` on the main thread, soon.
pub fn on_main(work: impl FnOnce() + Send + 'static) {
    QUEUE.lock().push_back(Box::new(work));
    let _ = unsafe { PostMessageW(Some(HWND(MESSAGES.load(Relaxed) as *mut c_void)), WORK, WPARAM(0), LPARAM(0)) };
}

/// Each thread that talks to other programs has to say so once.
fn start_com() {
    thread_local!(static STARTED: () = {
        // Fails on the main thread, which has been started in its own way.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    });
    STARTED.with(|()| ());
}

// The app in front

fn program_of(window: HWND) -> Option<PathBuf> {
    unsafe {
        let mut id = 0;
        GetWindowThreadProcessId(window, Some(&mut id));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let (mut path, mut length) = ([0u16; 1024], 1024);
        let found = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut length);
        let _ = CloseHandle(process);
        found.ok()?;
        Some(narrow(&path[..length as usize]).into())
    }
}

/// An app's name for itself is in its file; the file's own name is close enough and always there.
fn named(program: &Path) -> (String, String) {
    let id = program.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let stem = program.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut letters = stem.chars();
    let name = letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default();
    (id, name)
}

pub fn front_id() -> Option<String> {
    program_of(unsafe { GetForegroundWindow() }).map(|program| named(&program).0)
}

pub fn front_app(wants_selection: bool) -> FrontApp {
    let window = unsafe { GetForegroundWindow() };
    let Some((id, name)) = program_of(window).map(|p| named(&p)) else { return FrontApp::default() };
    FrontApp { name: Some(name), id: Some(id), document: None, selection: if wants_selection { selection() } else { None } }
}

fn selection() -> Option<String> {
    start_com();
    unsafe {
        let automation: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL).ok()?;
        let element = automation.GetFocusedElement().ok()?;
        let pattern: IUIAutomationTextPattern = element.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        let ranges = pattern.GetSelection().ok()?;
        let parts = (0..ranges.Length().ok()?).filter_map(|i| Some(ranges.GetElement(i).ok()?.GetText(-1).ok()?.to_string()));
        Some(parts.collect::<Vec<_>>().join("\n"))
    }
}

/// Apps that are open now, by name.
pub fn open_apps() -> Vec<(String, String)> {
    extern "system" fn add(window: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the map below, which outlives the call.
        let found = unsafe { &mut *(found.0 as *mut BTreeMap<String, String>) };
        let is_shown = unsafe {
            IsWindowVisible(window).as_bool()
                && GetWindowTextLengthW(window) > 0
                && GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
        };
        if is_shown && let Some(program) = program_of(window) {
            let (id, name) = named(&program);
            found.insert(name, id);
        }
        true.into()
    }
    let mut found = BTreeMap::<String, String>::new();
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&raw mut found as isize)) };
    found.into_iter().map(|(name, id)| (id, name)).collect()
}
pub fn app_icon(_: &str) -> Option<Vec<u8>> {
    None
}

// Permissions. Any program may type; the microphone can be switched off for all.

pub fn can_type() -> bool {
    true
}
pub fn ask_to_type() {}

const MICROPHONE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";

pub fn can_hear() -> bool {
    let is_allowed = |key: &str| registry(key, "Value").is_none_or(|v| v != "Deny");
    is_allowed(MICROPHONE) && is_allowed(&format!(r"{MICROPHONE}\NonPackaged"))
}
pub fn ask_to_hear() {
    launch("ms-settings:privacy-microphone");
}

fn registry(key: &str, name: &str) -> Option<String> {
    let (mut text, mut size) = ([0u16; 1024], 2048u32);
    let status = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut size))
    };
    status.is_ok().then(|| narrow(&text).to_string_lossy().into_owned())
}

// Typing

fn stroke(key: VIRTUAL_KEY, letter: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    let input = KEYBDINPUT { wVk: key, wScan: letter, dwFlags: flags, time: 0, dwExtraInfo: OURS };
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: input } }
}
/// Marks our own keys, so that they aren't taken for the user's.
const OURS: usize = 0x7A1C;

fn send(strokes: &[INPUT]) -> bool {
    unsafe { SendInput(strokes, size_of::<INPUT>() as i32) == strokes.len() as u32 }
}

fn chord(held: Option<VIRTUAL_KEY>, key: VIRTUAL_KEY) -> bool {
    let down = |k| stroke(k, 0, KEYBD_EVENT_FLAGS(0));
    let up = |k| stroke(k, 0, KEYEVENTF_KEYUP);
    match held {
        Some(held) => send(&[down(held), down(key), up(key), up(held)]),
        None => send(&[down(key), up(key)]),
    }
}

/// A shortcut key still held down would turn letters into commands. Waits for the user to let go, and then helps.
fn let_go() {
    let modifiers = [VK_LMENU, VK_RMENU, VK_LCONTROL, VK_RCONTROL, VK_LSHIFT, VK_RSHIFT, VK_LWIN, VK_RWIN];
    let is_down = |key: &VIRTUAL_KEY| unsafe { GetAsyncKeyState(key.0.into()) } < 0;
    let start = Instant::now();
    while modifiers.iter().any(is_down) {
        if start.elapsed() > Duration::from_millis(700) {
            let held: Vec<_> = modifiers.into_iter().filter(|k| is_down(k)).map(|k| stroke(k, 0, KEYEVENTF_KEYUP)).collect();
            send(&held);
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Types into the app in front. Returns `false` when the system doesn't let us: an app run as administrator.
pub fn type_keys(keys: &[Keystroke], is_stopped: &dyn Fn() -> bool) -> bool {
    let_go();
    for key in keys {
        if is_stopped() {
            break;
        }
        let is_sent = match key {
            Keystroke::LineBreak => chord(Some(VK_SHIFT), VK_RETURN),
            Keystroke::Text(text) => {
                let letters = text.encode_utf16().flat_map(|letter| {
                    [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP].map(|flags| stroke(VIRTUAL_KEY(0), letter, flags))
                });
                send(&letters.collect::<Vec<_>>())
            }
        };
        if !is_sent {
            return false;
        }
        // Some apps drop events that arrive all at once.
        std::thread::sleep(Duration::from_millis(4));
    }
    true
}

/// Letters are found by the layout's own keys here, so there is nothing to look up ahead of time.
pub fn find_letters() {}
pub fn key_character(_: &str) -> Option<String> {
    None
}

pub fn press(what: Press) -> bool {
    let_go();
    match what {
        Press::Copy => chord(Some(VK_CONTROL), VK_C),
        Press::Paste => chord(Some(VK_CONTROL), VK_V),
        Press::Enter => chord(None, VK_RETURN),
        Press::MainEnter => chord(Some(VK_CONTROL), VK_RETURN),
    }
}

// The clipboard

/// Everything on the clipboard that is plain memory, by its kind.
pub struct Clipboard(Vec<(u32, Vec<u8>)>);

const TEXT: u32 = 13;

/// Closes the clipboard again when dropped.
struct Open;
impl Open {
    /// Another program may be using it; that doesn't take long.
    fn new() -> Option<Self> {
        let window = HWND(MESSAGES.load(Relaxed) as *mut c_void);
        (0..20).find_map(|_| {
            if unsafe { OpenClipboard(Some(window)) }.is_ok() {
                return Some(Self);
            }
            std::thread::sleep(Duration::from_millis(10));
            None
        })
    }
    fn read(&self, kind: u32) -> Option<Vec<u8>> {
        unsafe {
            let memory = HGLOBAL(GetClipboardData(kind).ok()?.0);
            let start = GlobalLock(memory).cast::<u8>();
            if start.is_null() {
                return None;
            }
            let data = std::slice::from_raw_parts(start, GlobalSize(memory)).to_vec();
            let _ = GlobalUnlock(memory);
            Some(data)
        }
    }
    fn write(&self, kind: u32, data: &[u8]) -> bool {
        unsafe {
            let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1)) else { return false };
            let start = GlobalLock(memory).cast::<u8>();
            if start.is_null() {
                return false;
            }
            start.copy_from_nonoverlapping(data.as_ptr(), data.len());
            let _ = GlobalUnlock(memory);
            // From here on it belongs to the system.
            SetClipboardData(kind, Some(HANDLE(memory.0))).is_ok()
        }
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

pub fn clipboard_count() -> isize {
    unsafe { GetClipboardSequenceNumber() as isize }
}

pub fn clipboard_text() -> Option<String> {
    unsafe { IsClipboardFormatAvailable(TEXT) }.ok()?;
    let data = Open::new()?.read(TEXT)?;
    let text: Vec<u16> = data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    Some(narrow(&text).to_string_lossy().replace("\r\n", "\n"))
}

/// `is_passing` asks the clipboard history not to remember it. Returns whether the text is there now.
pub fn copy(text: &str, is_passing: bool) -> bool {
    let Some(open) = Open::new() else { return false };
    if unsafe { EmptyClipboard() }.is_err() {
        return false;
    }
    let text = text.replace("\r\n", "\n").replace('\n', "\r\n");
    let data: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let is_done = open.write(TEXT, &data);
    if is_passing {
        open.write(unsafe { RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing")) }, &[0; 4]);
    }
    is_done
}

/// `None` when another program doesn't let go of it: then it mustn't be taken for empty.
pub fn clipboard() -> Option<Clipboard> {
    let open = Open::new()?;
    let mut kinds = vec![];
    let mut kind = 0;
    loop {
        kind = unsafe { EnumClipboardFormats(kind) };
        if kind == 0 {
            break;
        }
        // These hold pictures by a handle, not memory, or something only their own program knows. The system makes them again from the ones that are kept.
        let is_handle = matches!(kind, 2 | 3 | 9 | 14 | 0x80..=0x8E | 0x200..=0x3FF);
        if !is_handle {
            kinds.push(kind);
        }
    }
    Some(Clipboard(kinds.into_iter().filter_map(|kind| Some((kind, open.read(kind)?))).collect()))
}

pub fn restore(clipboard: Clipboard) {
    let Some(open) = Open::new() else { return };
    if unsafe { EmptyClipboard() }.is_ok() {
        for (kind, data) in &clipboard.0 {
            open.write(*kind, data);
        }
    }
}

// Keys

const LONE: [(Lone, VIRTUAL_KEY); 4] = [
    (Lone::RightCommand, VK_RWIN),
    (Lone::RightOption, VK_RMENU),
    (Lone::RightControl, VK_RCONTROL),
    (Lone::RightShift, VK_RSHIFT),
];

/// The thread that listens; 0 when none does.
static LISTENER: AtomicU32 = AtomicU32::new(0);
/// The lone key that is down: holding it repeats it.
static HELD: AtomicU32 = AtomicU32::new(0);

extern "system" fn heard(code: i32, what: WPARAM, about: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: that's what this kind of hook is given.
        let key = unsafe { &*(about.0 as *const KBDLLHOOKSTRUCT) };
        // Right Alt comes with a Control nobody pressed in many layouts; its scan code gives it away.
        if key.dwExtraInfo != OURS && key.scanCode != 0x21D {
            note(VIRTUAL_KEY(key.vkCode as u16), matches!(what.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN));
        }
    }
    unsafe { CallNextHookEx(None, code, what, about) }
}

fn note(key: VIRTUAL_KEY, is_down: bool) {
    let lone = LONE.iter().find(|(_, k)| *k == key).map(|(lone, _)| *lone);
    let event = match (lone, is_down) {
        (Some(lone), true) => {
            if HELD.swap(key.0.into(), Relaxed) == u32::from(key.0) {
                return;
            }
            let others = [VK_LMENU, VK_RMENU, VK_LCONTROL, VK_RCONTROL, VK_LSHIFT, VK_RSHIFT, VK_LWIN, VK_RWIN];
            // Left Control is left out for right Alt, for the same reason as above.
            let is_held = |k: &VIRTUAL_KEY| {
                *k != key && !(key == VK_RMENU && *k == VK_LCONTROL) && unsafe { GetAsyncKeyState(k.0.into()) } < 0
            };
            LoneEvent::Down { key: lone, alone: !others.iter().any(is_held) }
        }
        (Some(lone), false) => {
            HELD.store(0, Relaxed);
            LoneEvent::Up(lone)
        }
        (None, true) => LoneEvent::Other,
        (None, false) => return,
    };
    on_main(move || tell_lone(event));
}

/// Starts or stops telling about modifier keys. The listening has a thread of its own: were it slow, all typing would be.
pub fn watch_lone(on: bool) {
    let old = LISTENER.load(Relaxed);
    if on == (old != 0) {
        return;
    }
    if !on {
        LISTENER.store(0, Relaxed);
        let _ = unsafe { PostThreadMessageW(old, WM_QUIT, WPARAM(0), LPARAM(0)) };
        return;
    }
    let (ready, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        let hook: Option<HHOOK> = SetWindowsHookExW(WH_KEYBOARD_LL, Some(heard), GetModuleHandleW(None).ok().map(Into::into), 0).ok();
        let _ = ready.send(if hook.is_some() { GetCurrentThreadId() } else { 0 });
        let Some(hook) = hook else { return };
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
        let _ = UnhookWindowsHookEx(hook);
    });
    LISTENER.store(wait.recv().unwrap_or(0), Relaxed);
}

/// The page passes its keys on by itself here.
pub fn watch_keys(_: &Window, _: impl Fn(&str, u8, bool) -> bool + 'static) {}

// Sound

fn devices() -> Option<IMMDeviceEnumerator> {
    start_com();
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() }
}

/// The system's name for the device that was silenced: another may be the default by the time it gets its sound back,
/// and another thread the one that gives it back.
pub type Silenced = HSTRING;

/// Silences the computer. Returns what to give `unmute`, or `None` if it was silent already or can't be silenced.
pub fn mute() -> Option<Silenced> {
    unsafe {
        let device = devices()?.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let name = device.GetId().ok()?;
        let id = name.to_hstring();
        CoTaskMemFree(Some(name.0.cast_const().cast()));
        let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
        if volume.GetMute().ok()?.as_bool() {
            return None;
        }
        volume.SetMute(true, std::ptr::null()).ok()?;
        Some(id)
    }
}
pub fn unmute(device: Silenced) {
    // Gone if it was unplugged since.
    let volume = devices().and_then(|all| unsafe { all.GetDevice(&device).ok()?.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok() });
    if let Some(volume) = volume {
        let _ = unsafe { volume.SetMute(false, std::ptr::null()) };
    }
}

// Files

/// Only the Mac can find a file that was moved.
pub fn bookmark(_: &Path) -> Option<String> {
    None
}
pub fn find(_: &str) -> Option<PathBuf> {
    None
}

/// Shows a file in the Explorer.
pub fn reveal(path: &Path) {
    // It reads its command line in its own way, and a file's name can't have a quote in it.
    let _ = Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
}

/// Opens a file or folder in its own app.
pub fn open(path: &Path) {
    launch(path);
}
pub fn open_page(address: &str) {
    launch(address);
}

/// The folder with the program, whose files a newer version replaces.
pub fn own_place() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

/// Whether a folder has the program in it.
pub fn is_ours(folder: &Path) -> bool {
    std::fs::read(folder.join("Outloud.exe")).is_ok_and(|program| program.starts_with(b"MZ"))
}

fn launch(what: impl AsRef<OsStr>) {
    let what = wide(what);
    unsafe { ShellExecuteW(None, w!("open"), PCWSTR(what.as_ptr()), None, None, SW_SHOWNORMAL) };
}

pub fn data_folder() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Outloud")
}
pub fn earlier_preferences() -> Option<Vec<u8>> {
    None
}

/// The user's languages, best first, as short codes: the interface's, then those they have keyboards for.
pub fn languages() -> Vec<String> {
    let mut found = vec![];
    unsafe {
        let (mut count, mut names, mut length) = (0, [0u16; 512], 512);
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, Some(PWSTR(names.as_mut_ptr())), &mut length).is_ok() {
            found.extend(names[..length as usize].split(|c| *c == 0).filter(|n| !n.is_empty()).map(String::from_utf16_lossy));
        }
        let mut layouts = [HKL::default(); 32];
        let count = GetKeyboardLayoutList(Some(&mut layouts)).clamp(0, 32);
        for layout in &layouts[..count as usize] {
            let mut name = [0u16; 85];
            if LCIDToLocaleName(layout.0 as usize as u32 & 0xFFFF, Some(&mut name), 0) > 0 {
                found.push(narrow(&name).to_string_lossy().into_owned());
            }
        }
    }
    let mut codes: Vec<String> = vec![];
    for name in found {
        let code = name.split(['-', '_']).next().unwrap_or_default().to_lowercase();
        if !code.is_empty() && !codes.contains(&code) {
            codes.push(code);
        }
    }
    codes
}

// The app and its windows

/// A window that's hidden is off the taskbar too.
pub fn set_in_dock(_: bool) {}
pub fn activate() {}
/// The window's own theme does it.
pub fn set_dark(_: Option<bool>) {}

fn native(window: &Window) -> HWND {
    HWND(window.hwnd() as *mut c_void)
}

/// Makes a window float over everything, and never take the keyboard or the mouse.
pub fn make_overlay(window: &Window) {
    let _ = window.set_ignore_cursor_events(true);
    unsafe {
        let style = GetWindowLongPtrW(native(window), GWL_EXSTYLE);
        SetWindowLongPtrW(native(window), GWL_EXSTYLE, style | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0 as isize);
    }
}

/// Puts the overlay on the screen the pointer is on, without activating anything.
pub fn show_overlay(window: &Window, on_top: bool) {
    let window = native(window);
    unsafe {
        let mut pointer = POINT::default();
        let _ = GetCursorPos(&mut pointer);
        let mut screen = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST), &mut screen);
        let (area, mut own) = (screen.rcWork, RECT::default());
        let _ = GetWindowRect(window, &mut own);
        let (width, height) = (own.right - own.left, own.bottom - own.top);
        let x = area.left + (area.right - area.left - width) / 2;
        let y = if on_top { area.top + 4 } else { area.bottom - height - 12 };
        let _ = SetWindowPos(window, Some(HWND_TOPMOST), x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

/// For trials, which look at the page itself here.
#[cfg_attr(not(feature = "trial"), allow(dead_code))]
pub fn pictures() -> Vec<(String, Vec<u8>)> {
    vec![]
}
#[cfg_attr(not(feature = "trial"), allow(dead_code))]
pub fn press_in_window(_: &Window, code: &str, modifiers: u8) {
    shell::key(code, crate::shortcut::Modifiers(modifiers), false);
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

pub fn starts_at_login() -> bool {
    registry(RUN, "Outloud").is_some()
}
pub fn start_at_login(on: bool) -> Result<(), String> {
    let status = unsafe {
        if on {
            let program = std::env::current_exe().map_err(|e| e.to_string())?;
            let line = wide(format!("\"{}\"", program.display()));
            let bytes = std::slice::from_raw_parts(line.as_ptr().cast::<u8>(), line.len() * 2);
            let mut key = Default::default();
            RegCreateKeyW(HKEY_CURRENT_USER, &HSTRING::from(RUN), &mut key).ok().map_err(|e| e.message())?;
            let status = RegSetValueExW(key, w!("Outloud"), None, REG_SZ, Some(bytes));
            let _ = RegCloseKey(key);
            status
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN), w!("Outloud"))
        }
    };
    status.ok().map_err(|e| e.message())
}

// Translating and rewriting: the system has nothing for that, so it takes an assistant.

type Reply = Result<String, String>;

pub const HAS_TRANSLATOR: bool = false;

pub fn pair(_: &str, _: &str) -> Pair {
    Pair::Unknown
}
pub fn translator_languages() -> Vec<String> {
    vec![]
}
pub fn translate(_: &str, _: &str, _: &str) -> Reply {
    Err(String::new())
}
pub fn has_model() -> bool {
    false
}
pub fn model_knows(_: &str) -> bool {
    false
}
pub fn ask_model(_: &str, _: &str) -> Reply {
    Err(String::new())
}
pub fn downloaded_languages() -> (Vec<(String, u64)>, u64) {
    (vec![], 0)
}
pub fn show_downloaded_languages() {}
pub fn manage_downloaded_languages() {}

/// Opens the app again; this one should end now.
pub fn restart() {
    if let Ok(program) = std::env::current_exe() {
        let _ = Command::new(program).arg(AGAIN).spawn();
    }
}

/// Timings, never what was said. Tools like DebugView show them.
pub fn log(text: &str) {
    static IS_TRIAL: OnceLock<bool> = OnceLock::new();
    if *IS_TRIAL.get_or_init(|| crate::trial::name().is_some()) {
        eprintln!("{text}");
    }
    let text = wide(format!("Outloud: {text}\n"));
    unsafe { OutputDebugStringW(PCWSTR(text.as_ptr())) };
}

/// These need a desktop: Windows itself, or CrossOver (scripts/windows.sh test).
#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, ES_MULTILINE, GetWindowTextW, PM_REMOVE, PeekMessageW, SetForegroundWindow, TranslateMessage, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };

    fn pump(time: u64) {
        let start = Instant::now();
        let mut message = MSG::default();
        while start.elapsed() < Duration::from_millis(time) {
            while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// One test, as there is one clipboard and one keyboard.
    #[test]
    fn the_system_does_what_it_is_asked() {
        listen();

        // Work for the main thread arrives, in order.
        let (sender, results) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for i in 0..3 {
                let sender = sender.clone();
                on_main(move || sender.send(i).unwrap());
            }
        });
        pump(200);
        assert_eq!(results.try_iter().collect::<Vec<_>>(), [0, 1, 2]);

        // The clipboard, and putting back what was there.
        copy("before\nПривет, dünya 😀", false);
        assert_eq!(clipboard_text().as_deref(), Some("before\nПривет, dünya 😀"));
        let (kept, count) = (clipboard(), clipboard_count());
        copy("passing", true);
        assert_ne!(clipboard_count(), count);
        assert_eq!(clipboard_text().as_deref(), Some("passing"));
        restore(kept.unwrap());
        assert_eq!(clipboard_text().as_deref(), Some("before\nПривет, dünya 😀"));

        // Typing into a field, in any alphabet; a line break doesn't send.
        let field = unsafe {
            let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE | WINDOW_STYLE(ES_MULTILINE as u32);
            CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), w!(""), style, 50, 50, 400, 200, None, None, None, None).unwrap()
        };
        let _ = unsafe { SetForegroundWindow(field) };
        pump(300);
        let typed = std::thread::spawn(|| {
            type_keys(&[Keystroke::Text("Привет, ə ß 😀".into()), Keystroke::LineBreak, Keystroke::Text("two".into())], &|| false)
        });
        pump(700);
        assert!(typed.join().unwrap());
        let mut text = [0u16; 100];
        let length = unsafe { GetWindowTextW(field, &mut text) } as usize;
        assert_eq!(String::from_utf16_lossy(&text[..length]), "Привет, ə ß 😀\r\ntwo");
        assert_eq!(clipboard_text().as_deref(), Some("before\nПривет, dünya 😀"));
        assert!(front_app(true).id.is_some_and(|id| id.ends_with(".exe")));
        let _ = unsafe { DestroyWindow(field) };

        // The rest answers without harm.
        assert!(!languages().is_empty());
        assert!(can_hear());
        open_apps();
        assert!(data_folder().ends_with("Outloud"));
        if let Some(volume) = mute() {
            unmute(volume);
        }
        watch_lone(true);
        assert_ne!(LISTENER.load(Relaxed), 0);
        watch_lone(false);

        let before = starts_at_login();
        start_at_login(true).unwrap();
        assert!(starts_at_login());
        start_at_login(false).unwrap();
        assert!(!starts_at_login());
        assert!(!before, "this test switched off opening at login; switch it on again in Settings");
    }
}
