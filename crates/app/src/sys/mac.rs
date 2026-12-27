//! macOS, through its C and Objective-C interfaces.

#![allow(non_upper_case_globals)]

use super::{FrontApp, LoneEvent, Pair, Press, tell_lone};
use crate::shortcut::{Lone, MAC_CODES, mac_code};
use block2::RcBlock;
use dioxus::desktop::tao::{platform::macos::WindowExtMacOS, window::Window};
use objc2::{class, encode::Encode, encode::Encoding, msg_send, rc::Retained, rc::autoreleasepool, runtime::{AnyClass, AnyObject, Imp, Sel}, ffi::class_addMethod};
use objc2_foundation::{NSArray, NSData, NSPoint, NSRect, NSSize, NSString, NSURL};
use std::{
    cell::RefCell,
    ffi::{CStr, CString, c_char, c_void},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering::Relaxed},
        mpsc,
    },
    time::Duration,
};
use outloud_core::keystrokes::Keystroke;

type Ref = *const c_void;

fn shared(class: &objc2::runtime::AnyClass) -> Retained<AnyObject> {
    unsafe { msg_send![class, performSelector: objc2::sel!(sharedApplication)] }
}
fn application() -> Retained<AnyObject> {
    shared(class!(NSApplication))
}
fn workspace() -> Retained<AnyObject> {
    unsafe { msg_send![class!(NSWorkspace), sharedWorkspace] }
}
fn url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}
fn path_of(url: &NSURL) -> Option<PathBuf> {
    url.path().map(|p| PathBuf::from(p.to_string()))
}

// The main thread

#[link(name = "System", kind = "dylib")]
unsafe extern "C" {
    static _dispatch_main_q: c_void;
    fn dispatch_async_f(queue: *const c_void, context: *mut c_void, work: extern "C" fn(*mut c_void));
}

/// The Dock and logging out end the app without its menu, so they too ask about changes to the open sound.
/// The window library leaves this question to the app unanswered; the answer is added to its delegate.
pub fn ask_before_ending() {
    extern "C-unwind" fn should_end(_: &AnyObject, _: Sel, _: *mut AnyObject) -> usize {
        if !crate::app::app().desk.has_changes() {
            return 1;
        }
        crate::app::app().quit();
        0
    }
    unsafe {
        let app = application();
        let delegate: Option<Retained<AnyObject>> = msg_send![&app, delegate];
        let Some(delegate) = delegate else { return };
        let answer: extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize = should_end;
        let class = (delegate.class() as *const AnyClass).cast_mut();
        // The types: an unsigned number from an object, a selector and an object.
        class_addMethod(class, objc2::sel!(applicationShouldTerminate:), std::mem::transmute::<extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize, Imp>(answer), c"Q@:@".as_ptr());
        // Set anew, or the system wouldn't notice what the delegate can do now.
        let _: () = msg_send![&app, setDelegate: &*delegate];
    }
}

/// Ends the app the way the Dock does.
#[cfg(feature = "trial")]
pub fn end_from_outside() {
    unsafe {
        let _: () = msg_send![&application(), terminate: null::<AnyObject>()];
    }
}

/// Runs `work` on the main thread, soon.
pub fn on_main(work: impl FnOnce() + Send + 'static) {
    extern "C" fn run(context: *mut c_void) {
        let work = unsafe { Box::from_raw(context.cast::<Box<dyn FnOnce()>>()) };
        // A panic must not run into the C code that called us.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
    }
    let work: Box<Box<dyn FnOnce()>> = Box::new(Box::new(work));
    unsafe { dispatch_async_f(&raw const _dispatch_main_q, Box::into_raw(work).cast(), run) }
}

pub fn is_main() -> bool {
    unsafe { msg_send![class!(NSThread), isMainThread] }
}

// Core Foundation

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: Ref);
    fn CFGetTypeID(object: Ref) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFStringGetLength(string: Ref) -> isize;
    fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
    fn CFStringGetCString(string: Ref, buffer: *mut c_char, size: isize, encoding: u32) -> bool;
    fn CFDataGetBytePtr(data: Ref) -> *const u8;
    static kCFBooleanTrue: Ref;
    static kCFTypeDictionaryKeyCallBacks: c_void;
    static kCFTypeDictionaryValueCallBacks: c_void;
    fn CFDictionaryCreate(
        allocator: Ref, keys: *const Ref, values: *const Ref, count: isize, key_calls: *const c_void, value_calls: *const c_void,
    ) -> Ref;
}

const UTF8: u32 = 0x0800_0100;

/// Something that was handed over to us, released when dropped.
struct Owned(Ref);
impl Owned {
    fn new(object: Ref) -> Option<Self> {
        (!object.is_null()).then_some(Self(object))
    }
    fn text(&self) -> Option<String> {
        unsafe {
            if CFGetTypeID(self.0) != CFStringGetTypeID() {
                return None;
            }
            let size = CFStringGetMaximumSizeForEncoding(CFStringGetLength(self.0), UTF8) + 1;
            let mut buffer = vec![0u8; size as usize];
            CFStringGetCString(self.0, buffer.as_mut_ptr().cast(), size, UTF8)
                .then(|| CStr::from_ptr(buffer.as_ptr().cast()).to_string_lossy().into_owned())
        }
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}

fn constant(text: &str) -> Retained<NSString> {
    NSString::from_str(text)
}
/// An `NSString` is a `CFString`.
fn cf(text: &NSString) -> Ref {
    (&raw const *text).cast()
}

// Accessibility

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: Ref) -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> Ref;
    fn AXUIElementSetMessagingTimeout(element: Ref, seconds: f32) -> i32;
    fn AXUIElementCopyAttributeValue(element: Ref, attribute: Ref, value: *mut Ref) -> i32;
}

fn attribute(element: &Owned, name: &str) -> Option<Owned> {
    let mut value = null();
    let status = unsafe { AXUIElementCopyAttributeValue(element.0, cf(&constant(name)), &mut value) };
    if status == 0 { Owned::new(value) } else { None }
}

/// The identifier of the app in front: quick, unlike asking that app about its window.
pub fn front_id() -> Option<String> {
    autoreleasepool(|_| {
        let app: Option<Retained<AnyObject>> = unsafe { msg_send![&*workspace(), frontmostApplication] };
        let id: Option<Retained<NSString>> = unsafe { msg_send![&*app?, bundleIdentifier] };
        id.map(|id| id.to_string())
    })
}

pub fn front_app(wants_selection: bool) -> FrontApp {
    autoreleasepool(|_| {
        let app: Option<Retained<AnyObject>> = unsafe { msg_send![&*workspace(), frontmostApplication] };
        let Some(app) = app else { return FrontApp::default() };
        let (name, id, pid): (Option<Retained<NSString>>, Option<Retained<NSString>>, i32) =
            unsafe { (msg_send![&*app, localizedName], msg_send![&*app, bundleIdentifier], msg_send![&*app, processIdentifier]) };
        let mut front = FrontApp { name: name.map(|n| n.to_string()), id: id.map(|n| n.to_string()), ..Default::default() };
        let Some(element) = Owned::new(unsafe { AXUIElementCreateApplication(pid) }) else { return front };
        unsafe { AXUIElementSetMessagingTimeout(element.0, 0.25) };
        front.document = attribute(&element, "AXFocusedWindow")
            .and_then(|window| attribute(&window, "AXDocument")?.text())
            .and_then(|address| NSURL::URLWithString(&constant(&address)))
            .filter(|url| url.isFileURL())
            .and_then(|url| path_of(&url));
        if wants_selection {
            front.selection = attribute(&element, "AXFocusedUIElement").and_then(|focused| attribute(&focused, "AXSelectedText")?.text());
        }
        front
    })
}

pub fn can_type() -> bool {
    unsafe { AXIsProcessTrusted() }
}

/// Shows the system's own question, or the page of its settings when it was asked already.
pub fn ask_to_type() {
    let key = constant("AXTrustedCheckOptionPrompt");
    let is_trusted = unsafe {
        let (keys, values) = ([cf(&key)], [kCFBooleanTrue]);
        let options = Owned(CFDictionaryCreate(
            null(), keys.as_ptr(), values.as_ptr(), 1, &raw const kCFTypeDictionaryKeyCallBacks, &raw const kCFTypeDictionaryValueCallBacks,
        ));
        AXIsProcessTrustedWithOptions(options.0)
    };
    if !is_trusted {
        open_settings("com.apple.preference.security?Privacy_Accessibility");
    }
}

fn open_settings(page: &str) {
    let address = NSURL::URLWithString(&constant(&format!("x-apple.systempreferences:{page}")));
    if let Some(address) = address {
        let _: bool = unsafe { msg_send![&*workspace(), openURL: &*address] };
    }
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    static AVMediaTypeAudio: *const NSString;
}

fn hearing() -> isize {
    unsafe { msg_send![class!(AVCaptureDevice), authorizationStatusForMediaType: &*AVMediaTypeAudio] }
}

pub fn can_hear() -> bool {
    hearing() == 3
}

pub fn ask_to_hear() {
    if hearing() == 0 {
        let done = RcBlock::new(|_: objc2::runtime::Bool| ());
        unsafe {
            let _: () = msg_send![class!(AVCaptureDevice), requestAccessForMediaType: &*AVMediaTypeAudio, completionHandler: &*done];
        }
    } else {
        open_settings("com.apple.preference.security?Privacy_Microphone");
    }
}

// Typing

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceCreate(state: i32) -> Ref;
    fn CGEventCreateKeyboardEvent(source: Ref, key: u16, down: bool) -> Ref;
    fn CGEventSetFlags(event: Ref, flags: u64);
    fn CGEventKeyboardSetUnicodeString(event: Ref, length: usize, text: *const u16);
    fn CGEventPost(tap: u32, event: Ref);
}

const SHIFT: u64 = 1 << 17;
const COMMAND: u64 = 1 << 20;
const RETURN: u16 = 36;

/// Its own source, so that a shortcut key still held down doesn't join in.
fn source() -> Option<Owned> {
    Owned::new(unsafe { CGEventSourceCreate(-1) })
}

fn post(source: &Owned, key: u16, flags: u64, text: Option<&[u16]>) {
    for down in [true, false] {
        let Some(event) = Owned::new(unsafe { CGEventCreateKeyboardEvent(source.0, key, down) }) else { return };
        unsafe {
            CGEventSetFlags(event.0, flags);
            if let Some(text) = text {
                CGEventKeyboardSetUnicodeString(event.0, text.len(), text.as_ptr());
            }
            CGEventPost(1, event.0);
        }
    }
}

/// Types into the app in front. Returns `false` when the system doesn't let us.
pub fn type_keys(keys: &[Keystroke], is_stopped: &dyn Fn() -> bool) -> bool {
    if !can_type() {
        return false;
    }
    let Some(source) = source() else { return false };
    for key in keys {
        if is_stopped() {
            break;
        }
        match key {
            Keystroke::LineBreak => post(&source, RETURN, SHIFT, Some(&[13])),
            Keystroke::Text(text) => post(&source, 0, 0, Some(&text.encode_utf16().collect::<Vec<_>>())),
        }
        // Some apps drop events that arrive all at once.
        std::thread::sleep(Duration::from_millis(4));
    }
    true
}

/// Where C and V are in the layout in use. Only the main thread may ask, so it's found ahead of time.
static LETTERS: [AtomicU32; 2] = [AtomicU32::new(8), AtomicU32::new(9)];

pub fn find_letters() {
    for (letter, place) in ["c", "v"].iter().zip(&LETTERS) {
        if let Some(code) = (0..128).find(|code| character(*code).as_deref() == Some(letter)) {
            place.store(code.into(), Relaxed);
        }
    }
}

pub fn press(what: Press) -> bool {
    if !can_type() {
        return false;
    }
    let (key, flags) = match what {
        Press::Copy => (LETTERS[0].load(Relaxed) as u16, COMMAND),
        Press::Paste => (LETTERS[1].load(Relaxed) as u16, COMMAND),
        Press::Enter => (RETURN, 0),
        Press::MainEnter => (RETURN, COMMAND),
    };
    source().map(|source| post(&source, key, flags, None)).is_some()
}

// The clipboard

/// Everything on the clipboard, in every form it's there in.
pub struct Clipboard(Vec<Vec<(Retained<NSString>, Retained<NSData>)>>);
unsafe impl Send for Clipboard {}

fn pasteboard() -> Retained<AnyObject> {
    unsafe {
        match crate::trial::name() {
            Some(name) => msg_send![class!(NSPasteboard), pasteboardWithName: &*constant(name)],
            None => msg_send![class!(NSPasteboard), generalPasteboard],
        }
    }
}

pub fn clipboard_count() -> isize {
    unsafe { msg_send![&*pasteboard(), changeCount] }
}

pub fn clipboard_text() -> Option<String> {
    let text: Option<Retained<NSString>> = unsafe { msg_send![&*pasteboard(), stringForType: &*constant("public.utf8-plain-text")] };
    text.map(|t| t.to_string())
}

/// `is_passing` asks clipboard managers not to remember it. Returns whether the text is there now.
pub fn copy(text: &str, is_passing: bool) -> bool {
    let board = pasteboard();
    unsafe {
        let _: isize = msg_send![&*board, clearContents];
        let is_done: bool = msg_send![&*board, setString: &*constant(text), forType: &*constant("public.utf8-plain-text")];
        if is_passing {
            let _: bool = msg_send![&*board, setData: &*NSData::new(), forType: &*constant("org.nspasteboard.TransientType")];
        }
        is_done
    }
}

/// `None` when it can't be read, which never happens on a Mac.
pub fn clipboard() -> Option<Clipboard> {
    let items: Option<Retained<NSArray<AnyObject>>> = unsafe { msg_send![&*pasteboard(), pasteboardItems] };
    let read = |item: Retained<AnyObject>| {
        let kinds: Retained<NSArray<NSString>> = unsafe { msg_send![&*item, types] };
        kinds.iter().filter_map(|kind| {
            let data: Option<Retained<NSData>> = unsafe { msg_send![&*item, dataForType: &*kind] };
            Some((kind, data?))
        }).collect()
    };
    Some(Clipboard(items.map(|all| all.iter().map(read).collect()).unwrap_or_default()))
}

pub fn restore(clipboard: Clipboard) {
    let board = pasteboard();
    let items: Vec<Retained<AnyObject>> = clipboard.0.into_iter().filter(|i| !i.is_empty()).map(|contents| unsafe {
        let item: Retained<AnyObject> = msg_send![class!(NSPasteboardItem), new];
        for (kind, data) in contents {
            let _: bool = msg_send![&*item, setData: &*data, forType: &*kind];
        }
        item
    }).collect();
    unsafe {
        let _: isize = msg_send![&*board, clearContents];
        let _: bool = msg_send![&*board, writeObjects: &*NSArray::from_retained_slice(&items)];
    }
}

// Keys

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn TISCopyCurrentASCIICapableKeyboardLayoutInputSource() -> Ref;
    fn TISGetInputSourceProperty(source: Ref, key: Ref) -> Ref;
    static kTISPropertyUnicodeKeyLayoutData: Ref;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const u8, key: u16, action: u16, modifiers: u32, keyboard: u32, options: u32, dead: *mut u32, room: usize,
        length: *mut usize, text: *mut u16,
    ) -> i32;
}

fn character(code: u16) -> Option<String> {
    if !is_main() {
        return None;
    }
    unsafe {
        let source = Owned::new(TISCopyCurrentASCIICapableKeyboardLayoutInputSource())?;
        let layout = TISGetInputSourceProperty(source.0, kTISPropertyUnicodeKeyLayoutData);
        if layout.is_null() {
            return None;
        }
        let (mut dead, mut length, mut text) = (0, 0, [0u16; 4]);
        let status = UCKeyTranslate(CFDataGetBytePtr(layout), code, 3, 0, LMGetKbdType().into(), 1, &mut dead, 4, &mut length, text.as_mut_ptr());
        let text = String::from_utf16_lossy(&text[..length.min(4)]).trim().to_string();
        (status == 0 && !text.is_empty()).then_some(text)
    }
}

/// What a key types in the Latin layout in use.
pub fn key_character(code: &str) -> Option<String> {
    character(mac_code(code)?)
}

const LONE: [(Lone, u16, usize); 5] = [
    (Lone::RightCommand, 54, 1 << 20),
    (Lone::RightOption, 61, 1 << 19),
    (Lone::RightControl, 62, 1 << 18),
    (Lone::RightShift, 60, 1 << 17),
    (Lone::Function, 63, 1 << 23),
];
const OTHERS: usize = 1 << 20 | 1 << 19 | 1 << 18 | 1 << 17;

thread_local! {
    static MONITORS: RefCell<Vec<Retained<AnyObject>>> = const { RefCell::new(vec![]) };
}

fn monitor(mask: u64, tell: impl Fn(&AnyObject) -> bool + Clone + 'static) {
    let everywhere = tell.clone();
    let outside = RcBlock::new(move |event: *mut AnyObject| {
        everywhere(unsafe { &*event });
    });
    let inside = RcBlock::new(move |event: *mut AnyObject| if tell(unsafe { &*event }) { null_mut() } else { event });
    unsafe {
        let outside: Option<Retained<AnyObject>> = msg_send![class!(NSEvent), addGlobalMonitorForEventsMatchingMask: mask, handler: &*outside];
        let inside: Option<Retained<AnyObject>> = msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: mask, handler: &*inside];
        MONITORS.with_borrow_mut(|all| all.extend([outside, inside].into_iter().flatten()));
    }
}

/// Starts or stops telling about modifier keys. Call again once typing is allowed: what was started before stays deaf.
pub fn watch_lone(on: bool) {
    MONITORS.with_borrow_mut(|all| {
        for monitor in all.drain(..) {
            let _: () = unsafe { msg_send![class!(NSEvent), removeMonitor: &*monitor] };
        }
    });
    if !on {
        return;
    }
    // A change of modifiers, a key, the mouse.
    monitor(1 << 12 | 1 << 10 | 1 << 1, |event| {
        let kind: usize = unsafe { msg_send![event, type] };
        if kind != 12 {
            tell_lone(LoneEvent::Other);
            return false;
        }
        let (code, flags): (u16, usize) = unsafe { (msg_send![event, keyCode], msg_send![event, modifierFlags]) };
        tell_lone(match LONE.iter().find(|(_, number, _)| *number == code) {
            Some((key, _, flag)) if flags & flag != 0 => LoneEvent::Down { key: *key, alone: flags & OTHERS & !flag == 0 },
            Some((key, ..)) => LoneEvent::Up(*key),
            None => LoneEvent::Other,
        });
        false
    });
}

thread_local! {
    static KEYS: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

/// Hands over the keys pressed in the main window before anyone else sees them: the menu would take ⌘Z for text.
/// `tell` gets the key, the modifiers as in `Shortcut`, and whether it's being held; it returns whether it took it.
pub fn watch_keys(window: &Window, tell: impl Fn(&str, u8, bool) -> bool + 'static) {
    let own: *const AnyObject = native(window);
    let inside = RcBlock::new(move |event: *mut AnyObject| {
        let seen = unsafe { &*event };
        // A panel for choosing a file has text fields of its own.
        let place: *const AnyObject = unsafe { msg_send![seen, window] };
        if place != own {
            return event;
        }
        let (code, flags, held): (u16, usize, bool) =
            unsafe { (msg_send![seen, keyCode], msg_send![seen, modifierFlags], msg_send![seen, isARepeat]) };
        let modifiers = [1 << 18, 1 << 19, 1 << 17, 1 << 20].iter().enumerate().filter(|(_, f)| flags & *f != 0).map(|(i, _)| 1 << i).sum();
        let Some((name, _)) = MAC_CODES.iter().find(|(_, number)| *number == code) else { return event };
        if tell(name, modifiers, held) { null_mut() } else { event }
    });
    let monitor: Option<Retained<AnyObject>> =
        unsafe { msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: 1u64 << 10, handler: &*inside] };
    KEYS.set(monitor);
}

// Sound

#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyData(
        object: u32, address: *const Address, qualifiers: u32, qualifier: *const c_void, size: *mut u32, data: *mut c_void,
    ) -> i32;
    fn AudioObjectSetPropertyData(
        object: u32, address: *const Address, qualifiers: u32, qualifier: *const c_void, size: u32, data: *const c_void,
    ) -> i32;
}

const fn four(name: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*name)
}
const MUTE: Address = Address { selector: four(b"mute"), scope: four(b"outp"), element: 0 };

fn number(object: u32, address: &Address) -> Option<u32> {
    let (mut value, mut size) = (0u32, 4);
    let status = unsafe { AudioObjectGetPropertyData(object, address, 0, null(), &mut size, (&raw mut value).cast()) };
    (status == 0).then_some(value)
}

/// The device that was silenced.
pub type Silenced = u32;

/// Silences the computer. Returns what to give `unmute`, or `None` if it was silent already or can't be silenced.
pub fn mute() -> Option<Silenced> {
    let device = number(1, &Address { selector: four(b"dOut"), scope: four(b"glob"), element: 0 }).filter(|d| *d != 0)?;
    (number(device, &MUTE)? == 0 && set_mute(device, 1)).then_some(device)
}
pub fn unmute(device: Silenced) {
    set_mute(device, 0);
}
fn set_mute(device: u32, value: u32) -> bool {
    unsafe { AudioObjectSetPropertyData(device, &MUTE, 0, null(), 4, (&raw const value).cast()) == 0 }
}

// Files

/// Remembers a file so that it's found after being moved or renamed.
pub fn bookmark(path: &Path) -> Option<String> {
    let data: Option<Retained<NSData>> = unsafe {
        msg_send![&*url(path), bookmarkDataWithOptions: 0usize, includingResourceValuesForKeys: None::<&AnyObject>,
            relativeToURL: None::<&NSURL>, error: null_mut::<*mut AnyObject>()]
    };
    let text: Retained<NSString> = unsafe { msg_send![&*data?, base64EncodedStringWithOptions: 0usize] };
    Some(text.to_string())
}

pub fn find(bookmark: &str) -> Option<PathBuf> {
    let data: Option<Retained<NSData>> = unsafe {
        let new: objc2::rc::Allocated<NSData> = msg_send![class!(NSData), alloc];
        msg_send![new, initWithBase64EncodedString: &*constant(bookmark), options: 0usize]
    };
    // 1 << 8: without asking anyone; 1 << 9: without mounting disks.
    let found: Option<Retained<NSURL>> = unsafe {
        msg_send![class!(NSURL), URLByResolvingBookmarkData: &*data?, options: 1usize << 8 | 1 << 9, relativeToURL: None::<&NSURL>,
            bookmarkDataIsStale: null_mut::<objc2::runtime::Bool>(), error: null_mut::<*mut AnyObject>()]
    };
    path_of(&*found?).filter(|p| p.exists())
}

/// Shows a file in the Finder.
pub fn reveal(path: &Path) {
    let urls = NSArray::from_retained_slice(&[url(path)]);
    let _: () = unsafe { msg_send![&*workspace(), activateFileViewerSelectingURLs: &*urls] };
}

/// Opens a file or folder in its own app.
pub fn open(path: &Path) {
    let _: bool = unsafe { msg_send![&*workspace(), openURL: &*url(path)] };
}

pub fn data_folder() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Library/Application Support/Outloud")
}

/// What the Swift app saved, under the app's old name.
pub fn earlier_preferences() -> Option<Vec<u8>> {
    if crate::trial::name().is_some() {
        return None;
    }
    let old: Option<Retained<AnyObject>> = unsafe { msg_send![msg_send![class!(NSUserDefaults), alloc], initWithSuiteName: &*constant("com.amikolabs.talky")] };
    let data: Option<Retained<NSData>> = unsafe { msg_send![&*old?, dataForKey: &*constant("preferences")] };
    data.map(|d| d.to_vec())
}

/// The user's languages, best first, as short codes.
pub fn languages() -> Vec<String> {
    let all: Retained<NSArray<NSString>> = unsafe { msg_send![class!(NSLocale), preferredLanguages] };
    all.iter().map(|l| l.to_string().split(['-', '_']).next().unwrap_or_default().to_lowercase()).collect()
}

// The app and its windows

pub fn set_in_dock(on: bool) {
    let _: bool = unsafe { msg_send![&*application(), setActivationPolicy: if on { 0isize } else { 1 }] };
}
pub fn activate() {
    let _: () = unsafe { msg_send![&*application(), activateIgnoringOtherApps: true] };
}

/// `None` follows the system.
pub fn set_dark(dark: Option<bool>) {
    let look: Option<Retained<AnyObject>> = dark.and_then(|dark| unsafe {
        let name = constant(if dark { "NSAppearanceNameDarkAqua" } else { "NSAppearanceNameAqua" });
        msg_send![class!(NSAppearance), appearanceNamed: &*name]
    });
    let _: () = unsafe { msg_send![&*application(), setAppearance: look.as_deref()] };
}

fn native(window: &Window) -> &AnyObject {
    unsafe { &*window.ns_window().cast::<AnyObject>() }
}

/// Makes a window float over everything, on every desktop, and never take the keyboard or the mouse.
pub fn make_overlay(window: &Window) {
    let window = native(window);
    unsafe {
        let _: () = msg_send![window, setLevel: 25isize];
        // On all desktops, still, not in the window cycle, over full-screen apps.
        let _: () = msg_send![window, setCollectionBehavior: 1usize | 1 << 4 | 1 << 6 | 1 << 8];
        let _: () = msg_send![window, setIgnoresMouseEvents: true];
        let _: () = msg_send![window, setHasShadow: false];
        let _: () = msg_send![window, setHidesOnDeactivate: false];
    }
}

/// Puts the overlay on the screen the pointer is on, without activating anything.
pub fn show_overlay(window: &Window, on_top: bool) {
    let window = native(window);
    unsafe {
        let pointer: NSPoint = msg_send![class!(NSEvent), mouseLocation];
        let screens: Retained<NSArray<AnyObject>> = msg_send![class!(NSScreen), screens];
        let has = |r: NSRect| {
            (r.origin.x..=r.origin.x + r.size.width).contains(&pointer.x) && (r.origin.y..=r.origin.y + r.size.height).contains(&pointer.y)
        };
        let screen = screens.iter().find(|s| has(msg_send![&**s, frame])).or_else(|| screens.iter().next());
        if let Some(screen) = screen {
            let area: NSRect = msg_send![&*screen, visibleFrame];
            let frame: NSRect = msg_send![window, frame];
            let y = if on_top { area.origin.y + area.size.height - frame.size.height - 4.0 } else { area.origin.y + 12.0 };
            let _: () = msg_send![window, setFrameOrigin: NSPoint::new(area.origin.x + (area.size.width - frame.size.width) / 2.0, y)];
        }
        let _: () = msg_send![window, orderFrontRegardless];
    }
}

/// Apps that are open now, by name.
pub fn open_apps() -> Vec<(String, String)> {
    let all: Retained<NSArray<AnyObject>> = unsafe { msg_send![&*workspace(), runningApplications] };
    let mut found: Vec<_> = all.iter().filter_map(|app| {
        let (policy, id, name): (isize, Option<Retained<NSString>>, Option<Retained<NSString>>) =
            unsafe { (msg_send![&*app, activationPolicy], msg_send![&*app, bundleIdentifier], msg_send![&*app, localizedName]) };
        (policy == 0).then_some((id?.to_string(), name?.to_string()))
    }).collect();
    found.sort_by_key(|(_, name)| name.to_lowercase());
    found
}

/// An app's icon as a PNG.
pub fn app_icon(id: &str) -> Option<Vec<u8>> {
    unsafe {
        let place: Option<Retained<NSURL>> = msg_send![&*workspace(), URLForApplicationWithBundleIdentifier: &*constant(id)];
        let icon: Retained<AnyObject> = msg_send![&*workspace(), iconForFile: &*place?.path()?];
        let mut area = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(44.0, 44.0));
        let image: *mut CGImage = msg_send![&*icon, CGImageForProposedRect: &raw mut area, context: None::<&AnyObject>, hints: None::<&AnyObject>];
        png(image)
    }
}

#[repr(C)]
struct CGImage([u8; 0]);
unsafe impl objc2::RefEncode for CGImage {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("CGImage", &[]));
}
const _: () = assert!(size_of::<NSRect>() == 32 && matches!(<f64 as Encode>::ENCODING, Encoding::Double));

unsafe fn png(image: *mut CGImage) -> Option<Vec<u8>> {
    if image.is_null() {
        return None;
    }
    unsafe {
        let new: objc2::rc::Allocated<AnyObject> = msg_send![class!(NSBitmapImageRep), alloc];
        let picture: Retained<AnyObject> = msg_send![new, initWithCGImage: image];
        let options: Retained<AnyObject> = msg_send![class!(NSDictionary), dictionary];
        let data: Option<Retained<NSData>> = msg_send![&*picture, representationUsingType: 4usize, properties: &*options];
        data.map(|d| d.to_vec())
    }
}

#[cfg_attr(not(feature = "trial"), expect(dead_code, reason = "only trials use it"))]
/// Pictures of our own windows, glass and all, for trials. macOS lets an app take them without a permission, though the
/// function is no longer declared.
pub fn pictures() -> Vec<(String, Vec<u8>)> {
    type Capture = unsafe extern "C" fn(NSRect, u32, u32, u32) -> *mut CGImage;
    unsafe {
        let function = libc::dlsym(libc::RTLD_DEFAULT, c"CGWindowListCreateImage".as_ptr());
        if function.is_null() {
            return vec![];
        }
        let capture: Capture = std::mem::transmute(function);
        let windows: Retained<NSArray<AnyObject>> = msg_send![&*application(), windows];
        let nowhere = NSRect::new(NSPoint::new(f64::INFINITY, f64::INFINITY), NSSize::new(0.0, 0.0));
        windows.iter().filter_map(|window| {
            let (visible, frame, number, title): (bool, NSRect, isize, Retained<NSString>) =
                (msg_send![&*window, isVisible], msg_send![&*window, frame], msg_send![&*window, windowNumber], msg_send![&*window, title]);
            if !visible || frame.size.width < 200.0 {
                return None;
            }
            let image = capture(nowhere, 8, number as u32, 1);
            let data = png(image);
            if !image.is_null() {
                CFRelease(image.cast_const().cast());
            }
            Some((title.to_string(), data?))
        }).collect()
    }
}

#[cfg_attr(not(feature = "trial"), expect(dead_code, reason = "only trials use it"))]
/// Presses a key in the main window through the event queue, as if a Russian layout were on. For trials.
pub fn press_in_window(window: &Window, code: &str, modifiers: u8) {
    let Some(code) = mac_code(code) else { return };
    let flags: usize = [1 << 18, 1 << 19, 1 << 17, 1 << 20].iter().enumerate().filter(|(i, _)| modifiers & 1 << i != 0).map(|(_, f)| f).sum();
    unsafe {
        let number: isize = msg_send![native(window), windowNumber];
        let letters = constant("ф");
        let event: Option<Retained<AnyObject>> = msg_send![class!(NSEvent), keyEventWithType: 10usize, location: NSPoint::new(0.0, 0.0),
            modifierFlags: flags, timestamp: 0.0f64, windowNumber: number, context: None::<&AnyObject>, characters: &*letters,
            charactersIgnoringModifiers: &*letters, isARepeat: false, keyCode: code];
        if let Some(event) = event {
            let _: () = msg_send![&*application(), postEvent: &*event, atStart: false];
        }
    }
}

// Starting with the computer.

#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

pub fn starts_at_login() -> bool {
    let service: Retained<AnyObject> = unsafe { msg_send![class!(SMAppService), mainAppService] };
    let status: isize = unsafe { msg_send![&*service, status] };
    status == 1
}
pub fn start_at_login(on: bool) -> Result<(), String> {
    let service: Retained<AnyObject> = unsafe { msg_send![class!(SMAppService), mainAppService] };
    let mut error: *mut AnyObject = null_mut();
    let is_done: bool = unsafe {
        if on { msg_send![&*service, registerAndReturnError: &raw mut error] } else { msg_send![&*service, unregisterAndReturnError: &raw mut error] }
    };
    if is_done || error.is_null() {
        return Ok(());
    }
    let text: Retained<NSString> = unsafe { msg_send![&*error, localizedDescription] };
    Err(text.to_string())
}

// Translating and rewriting: Shim.swift

type Answer = extern "C" fn(*mut c_void, bool, *const c_char);

unsafe extern "C" {
    fn outloud_pair(from: *const c_char, to: *const c_char, context: *mut c_void, answer: Answer);
    fn outloud_languages(context: *mut c_void, answer: Answer);
    fn outloud_translate(text: *const c_char, from: *const c_char, to: *const c_char, context: *mut c_void, answer: Answer);
    fn outloud_download(window: *mut c_void, from: *const c_char, to: *const c_char, context: *mut c_void, answer: Answer);
    fn outloud_model_ready() -> bool;
    fn outloud_model_knows(language: *const c_char) -> bool;
    fn outloud_model_ask(system: *const c_char, user: *const c_char, context: *mut c_void, answer: Answer);
}

type Reply = Result<String, String>;

extern "C" fn answered(context: *mut c_void, is_good: bool, text: *const c_char) {
    let sender = unsafe { Box::from_raw(context.cast::<mpsc::Sender<Reply>>()) };
    let text = if text.is_null() { String::new() } else { unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned() };
    let _ = sender.send(if is_good { Ok(text) } else { Err(text) });
}

fn asking() -> (*mut c_void, mpsc::Receiver<Reply>) {
    let (sender, receiver) = mpsc::channel::<Reply>();
    (Box::into_raw(Box::new(sender)).cast(), receiver)
}
fn wait(receiver: mpsc::Receiver<Reply>) -> Reply {
    receiver.recv().unwrap_or_else(|_| Err(String::new()))
}
fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

pub const HAS_TRANSLATOR: bool = true;

pub fn pair(from: &str, to: &str) -> Pair {
    let (context, answer) = asking();
    unsafe { outloud_pair(c(from).as_ptr(), c(to).as_ptr(), context, answered) };
    match wait(answer).as_deref() {
        Ok("ready") => Pair::Ready,
        Ok("download") => Pair::ToDownload,
        _ => Pair::Unknown,
    }
}
pub fn translator_languages() -> Vec<String> {
    let (context, answer) = asking();
    unsafe { outloud_languages(context, answered) };
    wait(answer).unwrap_or_default().split(',').filter(|c| !c.is_empty()).map(String::from).collect()
}
pub fn translate(text: &str, from: &str, to: &str) -> Reply {
    let (context, answer) = asking();
    unsafe { outloud_translate(c(text).as_ptr(), c(from).as_ptr(), c(to).as_ptr(), context, answered) };
    wait(answer)
}
/// Call it on the main thread; `done` is told when the languages are here, or weren't wanted.
pub fn download_languages(window: &Window, from: &str, to: &str, done: impl FnOnce() + Send + 'static) {
    let (context, answer) = asking();
    unsafe { outloud_download(window.ns_window(), c(from).as_ptr(), c(to).as_ptr(), context, answered) };
    std::thread::spawn(move || {
        let _ = wait(answer);
        done();
    });
}

pub fn has_model() -> bool {
    unsafe { outloud_model_ready() }
}
pub fn model_knows(language: &str) -> bool {
    unsafe { outloud_model_knows(c(language).as_ptr()) }
}
pub fn ask_model(system: &str, user: &str) -> Reply {
    let (context, answer) = asking();
    unsafe { outloud_model_ask(c(system).as_ptr(), c(user).as_ptr(), context, answered) };
    wait(answer)
}

/// The languages for translation with their megabytes, and the megabytes of everything together, as some packages
/// serve them all. These are the system's own files, shared by all apps, and nothing lists them, so this reads the
/// names of the packages. Removing one is refused to any app but Apple's (`com.apple.private.translation`).
pub fn downloaded_languages() -> (Vec<(String, u64)>, u64) {
    let (mut found, mut all) = (std::collections::BTreeMap::<String, u64>::new(), 0);
    let inside = |folder: &Path| std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path()).collect::<Vec<_>>();
    for package in inside(Path::new(TRANSLATION)).iter().flat_map(|purpose| inside(purpose)) {
        let bytes = room(&package);
        all += bytes;
        if let Some(code) = package_name(&package.join("Info.plist")).and_then(|name| package_language(&name)) {
            *found.entry(code).or_default() += bytes;
        }
    }
    (found.into_iter().map(|(code, bytes)| (code, bytes / 1_000_000)).collect(), all / 1_000_000)
}
/// How many bytes a folder takes on the disk.
fn room(path: &Path) -> u64 {
    let Ok(about) = std::fs::symlink_metadata(path) else { return 0 };
    if !about.is_dir() {
        return std::os::unix::fs::MetadataExt::blocks(&about) * 512;
    }
    std::fs::read_dir(path).into_iter().flatten().flatten().map(|file| room(&file.path())).sum()
}
const TRANSLATION: &str = "/System/Library/AssetsV2/com_apple_MobileAsset_UAF_Translation_Assets";

fn package_name(plist: &Path) -> Option<String> {
    let contents: Option<Retained<AnyObject>> = unsafe { msg_send![class!(NSDictionary), dictionaryWithContentsOfURL: &*url(plist)] };
    let name: Option<Retained<NSString>> = unsafe { msg_send![&*contents?, objectForKey: &*constant("CFBundleName")] };
    name.map(|name| name.to_string())
}
/// `com.apple.….asset.pb.de` holds a phrase book, `….asr.de_DE` the recogniser, and `….mt.bi-en-es-de.de.20` the
/// part of the translator for one language; `….mt.bi-en-es-de.20` serves several.
fn package_language(name: &str) -> Option<String> {
    let (_, name) = name.split_once(".asset.")?;
    let parts: Vec<_> = name.split('.').collect();
    let language = match parts[..] {
        ["pb" | "asr", language] | ["mt", _, language, _] => language,
        _ => return None,
    };
    Some(language.split(['_', '-']).next()?.to_string())
}
pub fn show_downloaded_languages() {
    open(Path::new(TRANSLATION));
}
pub fn manage_downloaded_languages() {
    open_settings("com.apple.Localization-Settings.extension");
}

/// Opens the app again; this one should end now.
pub fn restart() {
    let _ = std::process::Command::new("/usr/bin/open").arg("-n").arg(bundle()).spawn();
}

fn bundle() -> PathBuf {
    let bundle: Retained<AnyObject> = unsafe { msg_send![class!(NSBundle), mainBundle] };
    let place: Retained<NSString> = unsafe { msg_send![&*bundle, bundlePath] };
    PathBuf::from(place.to_string())
}

/// The app, to be replaced by a newer one. `None` when it isn't one, or runs from the copy macOS makes of apps opened right
/// where they were downloaded.
pub fn own_place() -> Option<PathBuf> {
    Some(bundle()).filter(|b| b.extension().is_some_and(|e| e == "app") && !b.to_string_lossy().contains("/AppTranslocation/"))
}

/// Whether this is Outloud, whole and signed.
pub fn is_ours(app: &Path) -> bool {
    let check = std::process::Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict", "-R=identifier \"com.amikolabs.outloud\""])
        .arg(app)
        .output();
    check.is_ok_and(|c| c.status.success())
}

pub fn open_page(address: &str) {
    if let Some(address) = NSURL::URLWithString(&constant(address)) {
        let _: bool = unsafe { msg_send![&*workspace(), openURL: &*address] };
    }
}

static LOG: Mutex<Option<Ref2>> = Mutex::new(None);
struct Ref2(*mut c_void);
unsafe impl Send for Ref2 {}

unsafe extern "C" {
    fn os_log_create(subsystem: *const c_char, category: *const c_char) -> *mut c_void;
    fn _os_log_impl(image: *const c_void, log: *mut c_void, kind: u8, format: *const c_char, buffer: *const u8, size: u32);
    static __dso_handle: c_void;
}

/// Timings, never what was said: `log show --info --predicate 'subsystem == "com.amikolabs.outloud"'`.
pub fn log(text: &str) {
    let mut log = LOG.lock().expect("nothing panics here");
    let log = log.get_or_insert_with(|| Ref2(unsafe { os_log_create(c"com.amikolabs.outloud".as_ptr(), c"timing".as_ptr()) }));
    let text = c(text);
    // One public string, in the layout `os_log` expects.
    let mut buffer = vec![2u8, 1, 0x22, 8];
    buffer.extend((text.as_ptr() as usize).to_ne_bytes());
    unsafe { _os_log_impl(&raw const __dso_handle, log.0, 1, c"%{public}s".as_ptr(), buffer.as_ptr(), buffer.len() as u32) };
}
