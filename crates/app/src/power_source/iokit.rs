//! The Mac's power-source service (`IOKit`'s `IOPowerSources`): the name of the
//! supply the machine runs on. Two calls into C and the string they give
//! back, nothing else.

#![allow(
    unsafe_code,
    reason = "IOKit's power-source calls and Core Foundation's string read are a C interface"
)]

use std::ffi::{c_char, c_void};

type CfType = *const c_void;
type CfString = *const c_void;
type CfIndex = isize;

/// `kCFStringEncodingUTF8`.
const UTF8: u32 = 0x0800_0100;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    /// A snapshot of the power sources; the caller releases it. Null when
    /// the service cannot be reached.
    fn IOPSCopyPowerSourcesInfo() -> CfType;
    /// The supply in use, named by a string the snapshot owns.
    fn IOPSGetProvidingPowerSourceType(snapshot: CfType) -> CfString;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringGetCString(
        string: CfString,
        buffer: *mut c_char,
        size: CfIndex,
        encoding: u32,
    ) -> u8;
    fn CFRelease(object: CfType);
}

/// The supply in use ("AC Power", "Battery Power", "UPS Power"), or `None`
/// when the service cannot say.
pub(super) fn supply() -> Option<String> {
    let mut buffer = [0 as c_char; 64];
    // SAFETY: the snapshot is released before returning and the string it
    // owns is read before that; the buffer's size is what `CFStringGetCString`
    // is told it may write, and it ends the text with a nul on success.
    let read = unsafe {
        let snapshot = IOPSCopyPowerSourcesInfo();
        if snapshot.is_null() {
            return None;
        }
        let name = IOPSGetProvidingPowerSourceType(snapshot);
        let read = !name.is_null()
            && CFStringGetCString(name, buffer.as_mut_ptr(), buffer.len() as CfIndex, UTF8) != 0;
        CFRelease(snapshot);
        read
    };
    if !read {
        return None;
    }
    // SAFETY: a successful read ended the buffer's text with a nul.
    let text = unsafe { std::ffi::CStr::from_ptr(buffer.as_ptr()) };
    Some(text.to_string_lossy().into_owned())
}
