//! The system share sheet for one file, which is how iOS "shows" a file the
//! app keeps in its own folder (the log): save it to Files, AirDrop it, mail it.

#![allow(
    unsafe_code,
    reason = "UIKit through objc2: the share sheet's initialiser and its popover anchor"
)]

use std::path::Path;

use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_foundation::{NSArray, NSString, NSURL};
use objc2_ui_kit::UIActivityViewController;

use super::picker::top_controller;

/// Shows the share sheet for `path`, from the main thread's top view.
pub fn share_file(path: &Path) {
    let path = path.to_string_lossy().into_owned();
    DispatchQueue::main().exec_async(move || present(&path));
}

fn present(path: &str) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(top) = top_controller(mtm) else {
        log::warn!("the share sheet: no window to show it over");
        return;
    };
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    // SAFETY: an NSURL is an object, which is all the sheet's items must be.
    let item: Retained<AnyObject> = unsafe { Retained::cast_unchecked(url) };
    let items = NSArray::from_retained_slice(&[item]);
    // SAFETY: the items are file URLs, which the sheet accepts; no custom
    // activities.
    let sheet = unsafe {
        UIActivityViewController::initWithActivityItems_applicationActivities(
            UIActivityViewController::alloc(mtm),
            &items,
            None,
        )
    };
    // On an iPad the sheet is a popover and needs an anchor: the middle of
    // the view under it.
    if let Some(popover) = sheet.popoverPresentationController() {
        let view = top.view();
        if let Some(view) = view {
            let bounds = view.bounds();
            popover.setSourceView(Some(&view));
            popover.setSourceRect(objc2_core_foundation::CGRect::new(
                objc2_core_foundation::CGPoint::new(
                    bounds.size.width / 2.0,
                    bounds.size.height / 2.0,
                ),
                objc2_core_foundation::CGSize::new(1.0, 1.0),
            ));
        }
    }
    top.presentViewController_animated_completion(&sheet, true, None);
}
