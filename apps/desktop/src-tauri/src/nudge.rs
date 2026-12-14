//! Waking a Claude app session for the user. A Claude Code session in the Claude app that is
//! not running takes a message only when a turn starts, and the app has no way in from outside
//! that starts one: its links open a session but carry no words into it. So when the user asks
//! Dispatch to wake one, Dispatch opens the session and types one line into it for them, as
//! they would: it pastes the line (which says Dispatch typed it) and presses Return. The hook
//! then hands the session its messages with that turn.
//!
//! This needs the Accessibility permission on macOS, which the user gives in System Settings.
//! Only the Claude app is ever typed into, and only right after the user asked for it. Nothing
//! is typed while the screen is locked, while the user is typing, or while the Claude app shows
//! a dialog or a sheet: the line would land in the wrong place, or mix with theirs.
//!
//! Opening a session does not put the keyboard in its message box: it stays where the user
//! left it, which can be a button, the terminal panel or a page in the browser pane. And the
//! window may show another session than the one asked for. So Dispatch puts the keyboard in
//! that session's message box itself, through the accessibility interface (no key, no click),
//! and every key is pressed only while the Claude app says its window shows that session and
//! its message box has the keyboard. The line is pasted only into an empty box (words the user
//! has not sent stay theirs), and Return is pressed only once the line is seen to be in the box.
//!
//! Seen from outside the Claude app on 2026-12-14 (a run from Terminal): the keyboard is not in
//! the box after the link opens the session; putting it there this way works; and keys reach
//! the box both when sent to the Claude process and when sent to the app in front. A letter
//! key goes through the user's input method (pinyin turns it into candidates), so no letter is
//! ever typed: the line is pasted.

/// The Claude app.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub const CLAUDE: &str = "com.anthropic.claudefordesktop";

#[cfg(target_os = "macos")]
mod mac {
    use super::CLAUDE;
    use core_foundation::array::CFArray;
    use core_foundation::base::{CFType, CFTypeRef, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::string::{CFString, CFStringRef};
    use core_foundation::url::CFURL;
    use core_graphics::event::{CGEvent, CGEventFlags, CGKeyCode};
    use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use std::ffi::{CStr, CString};
    use std::time::{Duration, Instant};

    type AXUIElementRef = *const std::ffi::c_void;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> bool;
        fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> bool;
        static kAXTrustedCheckOptionPrompt: CFStringRef;
        fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
        fn AXUIElementCopyAttributeValue(element: AXUIElementRef, attribute: CFStringRef, value: *mut CFTypeRef) -> i32;
        fn AXUIElementSetAttributeValue(element: AXUIElementRef, attribute: CFStringRef, value: CFTypeRef) -> i32;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;
        fn CGEventSourceSecondsSinceLastEventType(state: u32, event_type: u32) -> f64;
    }

    /// `kCGEventSourceStateHIDSystemState` and `kCGEventKeyDown`.
    const HID_SYSTEM_STATE: u32 = 1;
    const KEY_DOWN: u32 = 10;

    /// Whether the screen is locked (or the login window is up): nothing can be typed then.
    fn screen_locked() -> bool {
        // SAFETY: a dictionary we own (create rule), read and released here
        unsafe {
            let d = CGSessionCopyCurrentDictionary();
            if d.is_null() {
                return false;
            }
            let dict: CFDictionary<CFString, CFType> = CFDictionary::wrap_under_create_rule(d);
            dict.find(CFString::from_static_string("CGSSessionScreenIsLocked")).and_then(|v| v.downcast::<CFBoolean>()).map(bool::from).unwrap_or(false)
        }
    }

    /// Wait until no key has been pressed for `quiet`, for at most `max`: the user typing
    /// somewhere would have their keys land in the Claude app too, or the line in what they type.
    fn keys_quiet(quiet: Duration, max: Duration) -> bool {
        let start = Instant::now();
        loop {
            // SAFETY: a plain query of the event system
            let since = unsafe { CGEventSourceSecondsSinceLastEventType(HID_SYSTEM_STATE, KEY_DOWN) };
            if since >= quiet.as_secs_f64() {
                return true;
            }
            if start.elapsed() > max {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// An attribute of an accessibility element, as a CF object we own.
    fn attribute(element: AXUIElementRef, name: &'static str) -> Option<CFType> {
        let mut value: CFTypeRef = std::ptr::null();
        let key = CFString::from_static_string(name);
        // SAFETY: `element` is a live AXUIElement; a value it hands back follows the create rule
        let err = unsafe { AXUIElementCopyAttributeValue(element, key.as_concrete_TypeRef(), &mut value) };
        // SAFETY: a non-null value is a CF object we now own
        (err == 0 && !value.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(value) })
    }

    /// Whether the Claude app's front window is a dialog, or has a sheet over it: the line
    /// would go into that, not into the session.
    fn dialog_up(pid: i32) -> bool {
        // SAFETY: an element we own for the app, released when `app` drops
        let app = unsafe { AXUIElementCreateApplication(pid) };
        if app.is_null() {
            return false;
        }
        // SAFETY: AXUIElementCreateApplication follows the create rule
        let app = unsafe { CFType::wrap_under_create_rule(app as CFTypeRef) };
        let Some(window) = attribute(app.as_CFTypeRef(), "AXFocusedWindow") else { return false };
        let w = window.as_CFTypeRef();
        let subrole = attribute(w, "AXSubrole").and_then(|v| v.downcast::<CFString>()).map(|s| s.to_string()).unwrap_or_default();
        let modal = attribute(w, "AXModal").and_then(|v| v.downcast::<CFBoolean>()).map(bool::from).unwrap_or(false);
        let sheets = attribute(w, "AXSheets").and_then(|v| v.downcast::<CFArray>()).map(|a| a.len() > 0).unwrap_or(false);
        modal || sheets || matches!(subrole.as_str(), "AXDialog" | "AXSystemDialog")
    }

    /// The Claude app as an accessibility element we own.
    fn app_element(pid: i32) -> Option<CFType> {
        // SAFETY: AXUIElementCreateApplication follows the create rule; null is checked
        unsafe {
            let app = AXUIElementCreateApplication(pid);
            (!app.is_null()).then(|| CFType::wrap_under_create_rule(app as CFTypeRef))
        }
    }

    /// Ask the Claude app to describe what is in its window. It is an Electron app: until
    /// something asks, it says nothing about what its window holds, and nothing could be
    /// checked. Asking is what assistive tools do; it changes nothing the user sees.
    fn describe(pid: i32) {
        let Some(app) = app_element(pid) else { return };
        let key = CFString::from_static_string("AXManualAccessibility");
        // SAFETY: a live element, a CFString and a CFBoolean that outlive the call
        unsafe { AXUIElementSetAttributeValue(app.as_CFTypeRef(), key.as_concrete_TypeRef(), CFBoolean::true_value().as_CFTypeRef()) };
    }

    fn word(element: AXUIElementRef, name: &'static str) -> String {
        attribute(element, name).and_then(|v| v.downcast::<CFString>()).map(|s| s.to_string()).unwrap_or_default()
    }

    const NOT_SHOWN: &str = "the Claude app's window is not showing this session";
    const NOT_IN_THE_BOX: &str = "the keyboard is not in the Claude app's message box";

    /// Whether what has the keyboard is the box a message to `session` is typed in, by what
    /// the Claude app says about it (seen 2026-12-14 with Claude 18.35363): a text area it
    /// calls "Prompt", on a page whose address ends in the session's own id (`local_…`). The
    /// address tells the session from any other the window may show instead, and the app's own
    /// page from one in its browser pane, which can have a "Prompt" box too; the name tells
    /// the message box from the terminal panel. When a later Claude says these differently,
    /// nothing is typed.
    fn judge(role: &str, label: &str, page: &str, session: &str) -> Result<(), &'static str> {
        let shown = session.len() >= 12 && page.split(['/', '?', '#', '&', '=']).any(|part| part.eq_ignore_ascii_case(session));
        match (shown, role == "AXTextArea" && label == "Prompt") {
            (false, _) => Err(NOT_SHOWN),
            (true, false) => Err(NOT_IN_THE_BOX),
            (true, true) => Ok(()),
        }
    }

    /// The address of the page `element` is on.
    fn page(element: &CFType) -> String {
        let mut at = Some(element.clone());
        for _ in 0..80 {
            let Some(e) = at else { break };
            if word(e.as_CFTypeRef(), "AXRole") == "AXWebArea" {
                return attribute(e.as_CFTypeRef(), "AXURL").and_then(|v| v.downcast::<CFURL>()).map(|u| u.get_string().to_string()).unwrap_or_default();
            }
            at = attribute(e.as_CFTypeRef(), "AXParent");
        }
        String::new()
    }

    /// The message box of `session` (the Claude app's id for it), when the window shows that
    /// session and the box has the keyboard.
    fn message_box(pid: i32, session: &str) -> Result<CFType, &'static str> {
        let focused = app_element(pid).and_then(|app| attribute(app.as_CFTypeRef(), "AXFocusedUIElement")).ok_or(NOT_IN_THE_BOX)?;
        let f = focused.as_CFTypeRef();
        judge(&word(f, "AXRole"), &word(f, "AXDescription"), &page(&focused), session)?;
        Ok(focused)
    }

    /// The message box of `session`, looked for in what the window holds: it need not have the
    /// keyboard. None when the window shows another session.
    fn find_box(element: &CFType, session: &str, depth: usize, seen: &mut usize) -> Option<CFType> {
        *seen += 1;
        if depth > 90 || *seen > 40_000 {
            return None;
        }
        let e = element.as_CFTypeRef();
        if word(e, "AXRole") == "AXTextArea" {
            return judge("AXTextArea", &word(e, "AXDescription"), &page(element), session).is_ok().then(|| element.clone());
        }
        let children = attribute(e, "AXChildren").and_then(|v| v.downcast::<CFArray>())?;
        // SAFETY: items of a CFArray the element handed us; each is retained here
        let children: Vec<CFType> = children.iter().map(|c| unsafe { CFType::wrap_under_get_rule(*c as CFTypeRef) }).collect();
        children.iter().find_map(|c| find_box(c, session, depth + 1, seen))
    }

    /// The message box of `session` with the keyboard in it. Opening a session leaves the
    /// keyboard where it was, so when the window shows the session and the keyboard is
    /// elsewhere, the box is asked to take it (through the accessibility interface: no key, no
    /// click). The window is given five seconds to show the session.
    fn take_the_box(pid: i32, session: &str) -> Result<CFType, &'static str> {
        let start = Instant::now();
        let mut why = NOT_SHOWN;
        loop {
            if let Ok(found) = message_box(pid, session) {
                return Ok(found);
            }
            let window = app_element(pid).and_then(|app| attribute(app.as_CFTypeRef(), "AXFocusedWindow").or_else(|| attribute(app.as_CFTypeRef(), "AXMainWindow")));
            if let Some(found) = window.and_then(|w| find_box(&w, session, 0, &mut 0)) {
                why = NOT_IN_THE_BOX;
                let key = CFString::from_static_string("AXFocused");
                // SAFETY: a live element, a CFString and a CFBoolean that outlive the call
                unsafe { AXUIElementSetAttributeValue(found.as_CFTypeRef(), key.as_concrete_TypeRef(), CFBoolean::true_value().as_CFTypeRef()) };
            }
            if start.elapsed() > Duration::from_secs(5) {
                return Err(why);
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }

    /// Whether the box holds no words: an empty one holds a line end. What it holds is looked
    /// at for this only, and kept nowhere.
    fn empty(message_box: &CFType) -> bool {
        attribute(message_box.as_CFTypeRef(), "AXValue").and_then(|v| v.downcast::<CFString>()).is_some_and(|v| v.to_string().trim().is_empty())
    }

    /// Wait for the pasted line to show in the box, which was empty. A key the app did not
    /// take leaves the box as it was, and then Return must not follow.
    fn arrived(pid: i32, session: &str) -> Result<(), String> {
        let start = Instant::now();
        loop {
            if message_box(pid, session).is_ok_and(|b| !empty(&b)) {
                return Ok(());
            }
            if start.elapsed() > Duration::from_millis(1500) {
                return Err("the line did not arrive in the Claude app's message box".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    const KEY_V: CGKeyCode = 9;
    const KEY_RETURN: CGKeyCode = 36;

    /// Whether macOS lets Dispatch post key presses to other apps. With `ask`, macOS shows its
    /// own window that sends the user to System Settings (and lists Dispatch there).
    pub fn trusted(ask: bool) -> bool {
        // SAFETY: plain calls into ApplicationServices; the dictionary outlives the call
        unsafe {
            if !ask {
                return AXIsProcessTrusted();
            }
            let key = CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt);
            let options = CFDictionary::from_CFType_pairs(&[(key.as_CFType(), CFBoolean::true_value().as_CFType())]);
            AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef())
        }
    }

    fn text(s: *mut AnyObject) -> Option<String> {
        if s.is_null() {
            return None;
        }
        // SAFETY: `s` is an NSString; UTF8String lives as long as it does, and is copied here
        unsafe {
            let p: *const std::os::raw::c_char = msg_send![s, UTF8String];
            (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
        }
    }

    fn ns_string(s: &str) -> *mut AnyObject {
        let c = CString::new(s.replace('\0', "")).unwrap_or_default();
        // SAFETY: an autoreleased NSString copied from a valid C string
        unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
    }

    /// The app in front, by bundle id, and its process id.
    fn front() -> Option<(String, i32)> {
        // SAFETY: NSWorkspace may be asked from any thread
        unsafe {
            let ws: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            if ws.is_null() {
                return None;
            }
            let app: *mut AnyObject = msg_send![ws, frontmostApplication];
            if app.is_null() {
                return None;
            }
            let id: *mut AnyObject = msg_send![app, bundleIdentifier];
            let pid: i32 = msg_send![app, processIdentifier];
            Some((text(id)?, pid))
        }
    }

    /// What is on the clipboard: every item, every type with its bytes.
    type Saved = Vec<Vec<(String, Vec<u8>)>>;

    fn pasteboard() -> *mut AnyObject {
        // SAFETY: the general pasteboard; NSPasteboard may be used off the main thread
        unsafe { msg_send![class!(NSPasteboard), generalPasteboard] }
    }

    fn save() -> Saved {
        let mut out = vec![];
        // SAFETY: reading the pasteboard's items; every object is checked before use
        unsafe {
            let pb = pasteboard();
            let items: *mut AnyObject = msg_send![pb, pasteboardItems];
            if items.is_null() {
                return out;
            }
            let n: usize = msg_send![items, count];
            for i in 0..n {
                let item: *mut AnyObject = msg_send![items, objectAtIndex: i];
                let types: *mut AnyObject = msg_send![item, types];
                if types.is_null() {
                    continue;
                }
                let mut kept = vec![];
                let m: usize = msg_send![types, count];
                for j in 0..m {
                    let ty: *mut AnyObject = msg_send![types, objectAtIndex: j];
                    let data: *mut AnyObject = msg_send![item, dataForType: ty];
                    let (Some(name), false) = (text(ty), data.is_null()) else { continue };
                    let len: usize = msg_send![data, length];
                    let bytes: *const std::ffi::c_void = msg_send![data, bytes];
                    if !bytes.is_null() {
                        kept.push((name, std::slice::from_raw_parts(bytes.cast::<u8>(), len).to_vec()));
                    }
                }
                out.push(kept);
            }
        }
        out
    }

    fn restore(saved: &Saved) {
        // SAFETY: writing fresh pasteboard items built from copies of the saved bytes
        unsafe {
            let pb = pasteboard();
            let _: isize = msg_send![pb, clearContents];
            if saved.is_empty() {
                return;
            }
            let list: *mut AnyObject = msg_send![class!(NSMutableArray), array];
            for kept in saved {
                let item: Option<objc2::rc::Retained<AnyObject>> = msg_send![class!(NSPasteboardItem), new];
                let Some(item) = item else { continue };
                for (ty, bytes) in kept {
                    let data: *mut AnyObject = msg_send![class!(NSData), dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(), length: bytes.len()];
                    let _: bool = msg_send![&*item, setData: data, forType: ns_string(ty)];
                }
                let _: () = msg_send![list, addObject: &*item];
            }
            let _: bool = msg_send![pb, writeObjects: list];
        }
    }

    fn put_text(line: &str) {
        // SAFETY: the pasteboard takes a copy of the string
        unsafe {
            let pb = pasteboard();
            let _: isize = msg_send![pb, clearContents];
            let _: bool = msg_send![pb, setString: ns_string(line), forType: ns_string("public.utf8-plain-text")];
        }
    }

    /// Press a key in the Claude app. Checked right before each one: the app is in front, its
    /// window shows `session`, and the message box has the keyboard. Anything else, and
    /// nothing is pressed.
    fn press(pid: i32, session: &str, key: CGKeyCode, command: bool) -> Result<(), String> {
        match front() {
            Some((id, p)) if id == CLAUDE && p == pid => {}
            _ => return Err("the Claude app is no longer in front".into()),
        }
        message_box(pid, session)?;
        let source = CGEventSource::new(CGEventSourceStateID::HIDSystemState).map_err(|_| "no event source".to_string())?;
        for down in [true, false] {
            let e = CGEvent::new_keyboard_event(source.clone(), key, down).map_err(|_| "no key event".to_string())?;
            if command {
                e.set_flags(CGEventFlags::CGEventFlagCommand);
            }
            // to the Claude app only, wherever the user clicks meanwhile
            e.post_to_pid(pid);
            std::thread::sleep(Duration::from_millis(25));
        }
        Ok(())
    }

    /// Wait for the Claude app to come to the front with the session the link opened (`session`:
    /// the app's own id for it, `local_…`), then paste `line` into it and press Return. The
    /// clipboard is put back as it was.
    pub fn type_line(line: &str, session: &str) -> Result<(), String> {
        if !trusted(false) {
            return Err("no Accessibility permission".into());
        }
        let start = Instant::now();
        let pid = loop {
            match front() {
                Some((id, pid)) if id == CLAUDE => break pid,
                _ if start.elapsed() > Duration::from_secs(8) => return Err("the Claude app did not come to the front".into()),
                _ => std::thread::sleep(Duration::from_millis(100)),
            }
        };
        // asked now, so that it has an answer once the session shows
        describe(pid);
        // the link switches the window to the session: give it a moment to show it
        std::thread::sleep(Duration::from_millis(1500));
        if screen_locked() {
            return Err("the screen is locked".into());
        }
        if !keys_quiet(Duration::from_millis(700), Duration::from_secs(6)) {
            return Err("keys were being pressed".into());
        }
        if dialog_up(pid) {
            return Err("the Claude app shows a dialog".into());
        }
        match front() {
            Some((id, p)) if id == CLAUDE && p == pid => {}
            _ => return Err("the Claude app is no longer in front".into()),
        }
        if !empty(&take_the_box(pid, session)?) {
            return Err("the Claude app's message box holds words that were not sent".into());
        }
        objc2::rc::autoreleasepool(|_| {
            let saved = save();
            put_text(line);
            let typed = press(pid, session, KEY_V, true).and_then(|_| arrived(pid, session)).and_then(|_| press(pid, session, KEY_RETURN, false));
            std::thread::sleep(Duration::from_millis(400));
            restore(&saved);
            typed
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_the_message_box_of_the_session_asked_for_is_typed_into() {
            let (session, page) = ("local_c2f77331-a226-4d8a-8c83-29a77675bc02", "https://claude.ai/epitaxy/local_c2f77331-a226-4d8a-8c83-29a77675bc02");
            assert_eq!(judge("AXTextArea", "Prompt", page, session), Ok(()));
            assert_eq!(judge("AXTextArea", "Prompt", &format!("{page}?panel=diff#top"), &session.to_uppercase()), Ok(()));
            // the window shows another session: the line would be sent to the wrong one
            assert_eq!(judge("AXTextArea", "Prompt", "https://claude.ai/epitaxy/local_11ea3326-0000-4000-8000-000000000000", session), Err(NOT_SHOWN));
            // a page in the browser pane with a box of the same name
            assert_eq!(judge("AXTextArea", "Prompt", "https://example.com/chat", session), Err(NOT_SHOWN));
            // a button the user clicked last (Return would press it again), the terminal panel
            // (the line would run as a command), the session's name being changed
            assert_eq!(judge("AXButton", "Run", page, session), Err(NOT_IN_THE_BOX));
            assert_eq!(judge("AXTextArea", "Terminal input", page, session), Err(NOT_IN_THE_BOX));
            assert_eq!(judge("AXTextField", "Prompt", page, session), Err(NOT_IN_THE_BOX));
            // an app that says nothing about its window, and a session whose id is not known
            assert_eq!(judge("", "", "", session), Err(NOT_SHOWN));
            assert_eq!(judge("AXTextArea", "Prompt", "https://claude.ai/epitaxy/", ""), Err(NOT_SHOWN));
            assert_eq!(judge("AXTextArea", "Prompt", page, "local_"), Err(NOT_SHOWN));
        }

        /// Reads only: what the running Claude app says has the keyboard now. Run by hand.
        #[test]
        #[ignore]
        fn what_the_claude_app_says_has_the_keyboard() {
            let rows = String::from_utf8(std::process::Command::new("ps").args(["-axo", "pid=,comm="]).output().unwrap().stdout).unwrap();
            let pid: i32 = rows.lines().find(|r| r.trim_end().ends_with("Claude.app/Contents/MacOS/Claude")).and_then(|r| r.split_whitespace().next()).and_then(|p| p.parse().ok()).expect("the Claude app is running");
            let page = app_element(pid).and_then(|app| attribute(app.as_CFTypeRef(), "AXFocusedUIElement")).map(|f| page(&f)).unwrap_or_default();
            let showing = page.rsplit('/').next().unwrap_or_default().to_string();
            eprintln!("the session the window shows ({:?}): {:?}", showing.get(..14), message_box(pid, &showing).map(|b| empty(&b)));
            let window = app_element(pid).and_then(|app| attribute(app.as_CFTypeRef(), "AXFocusedWindow")).expect("a window");
            let mut seen = 0;
            eprintln!("its box found in the window: {} (looked at {seen})", find_box(&window, &showing, 0, &mut seen).is_some());
            eprintln!("another session: {:?}", message_box(pid, "local_00000000-0000-4000-8000-000000000000").map(|_| ()));
        }
    }
}

/// Whether Dispatch may type into the Claude app (macOS Accessibility). With `ask`, macOS
/// shows its window that sends the user to System Settings.
pub fn trusted(ask: bool) -> bool {
    #[cfg(target_os = "macos")]
    return mac::trusted(ask);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = ask;
        false
    }
}

/// Type `line` into the Claude app once it is in front with the session just opened
/// (`session`: the Claude app's own id for it, `local_…`).
pub fn type_line(line: &str, session: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return mac::type_line(line, session);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (line, session);
        Err("only on macOS".into())
    }
}
