//! The Files app's document picker, for the dialogs that open files and
//! folders. The calls block the thread that makes them (the app's dialogs
//! run on a worker thread), while the picker shows on the main one.
//!
//! What the picker hands out is a security-scoped URL: the app may read it
//! only after `startAccessingSecurityScopedResource`, and only until it is
//! closed. So each pick starts the access and keeps a bookmark of the URL in
//! the app's data folder; `restore_access` starts the access again at the
//! next launch, before the library looks at its folders.

#![allow(
    unsafe_code,
    reason = "UIKit and Foundation through objc2: the delegate class, and the security scope calls"
)]
#![allow(
    deprecated,
    reason = "the picker's modern initialiser takes UTType, which another crate wraps; the key window is the app's only one"
)]

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use crate::native_dialog::gone::Watch;

use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{
    NSArray, NSData, NSObject, NSObjectProtocol, NSString, NSURL, NSURLBookmarkCreationOptions,
    NSURLBookmarkResolutionOptions,
};
use objc2_ui_kit::{
    UIApplication, UIDocumentPickerDelegate, UIDocumentPickerMode, UIDocumentPickerViewController,
    UIViewController,
};

/// What the picker may offer: any file, or only folders.
#[derive(Clone, Copy)]
pub enum Kind {
    Files,
    Folders,
}

impl Kind {
    fn types(self) -> &'static str {
        match self {
            Self::Files => "public.item",
            Self::Folders => "public.folder",
        }
    }
}

define_class!(
    /// Answers the picker: the paths picked, or none when it is cancelled.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FadesPickerDelegate"]
    #[ivars = mpsc::Sender<Vec<PathBuf>>]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UIDocumentPickerDelegate for Delegate {
        #[unsafe(method(documentPicker:didPickDocumentsAtURLs:))]
        fn documentPicker_didPickDocumentsAtURLs(
            &self,
            _controller: &UIDocumentPickerViewController,
            urls: &NSArray<NSURL>,
        ) {
            let paths = urls.iter().filter_map(|url| keep_access(&url)).collect();
            let _ = self.ivars().send(paths);
        }

        #[unsafe(method(documentPickerWasCancelled:))]
        fn documentPickerWasCancelled(&self, _controller: &UIDocumentPickerViewController) {
            let _ = self.ivars().send(Vec::new());
        }
    }
);

/// How often a picker without an answer is looked at.
const LOOK_EVERY: Duration = Duration::from_millis(500);

thread_local! {
    /// What the last picker was shown over (main thread only).
    static UNDER: RefCell<Option<Retained<UIViewController>>> = const { RefCell::new(None) };
}

/// Shows the picker and waits for the answer: the paths picked, none when
/// it was cancelled or could not be shown. The picker runs in a process of
/// the system's: when that one fails, iOS takes the picker away and tells
/// nobody, so the wait also ends once it is gone.
pub fn pick(kind: Kind, multiple: bool) -> Vec<PathBuf> {
    let (answer, wait) = mpsc::channel();
    DispatchQueue::main().exec_async(move || present(&answer, kind, multiple));
    let mut watch = Watch::default();
    loop {
        match wait.recv_timeout(LOOK_EVERY) {
            Ok(paths) => return paths,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Vec::new(),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if watch.gone(on_screen()) {
            log::warn!("the Files picker closed without an answer");
            crate::toast::error(crate::i18n::tr(
                "The Files window of iOS closed by itself. Try again, or restart the device.",
            ));
            return Vec::new();
        }
    }
}

/// Whether the last picker is still shown, asked on the main thread. What it
/// was shown over says so: the picker itself does not (it hands its place to
/// the system's process), and the key window is another one meanwhile.
fn on_screen() -> bool {
    let (say, hear) = mpsc::channel();
    DispatchQueue::main().exec_async(move || {
        let there = UNDER.with_borrow(|under| {
            under
                .as_ref()
                .is_some_and(|under| under.presentedViewController().is_some())
        });
        let _ = say.send(there);
    });
    // The main thread is gone only when the app ends.
    hear.recv().unwrap_or(false)
}

/// On the main thread: the view controller on top of the app's window.
pub(super) fn top_controller(mtm: MainThreadMarker) -> Option<Retained<UIViewController>> {
    let window = UIApplication::sharedApplication(mtm).keyWindow()?;
    let mut top = window.rootViewController()?;
    while let Some(next) = top.presentedViewController() {
        top = next;
    }
    Some(top)
}

fn present(answer: &mpsc::Sender<Vec<PathBuf>>, kind: Kind, multiple: bool) {
    let Some(mtm) = MainThreadMarker::new() else {
        let _ = answer.send(Vec::new());
        return;
    };
    let Some(top) = top_controller(mtm) else {
        log::warn!("the Files picker: no window to show it over");
        let _ = answer.send(Vec::new());
        return;
    };
    let types = NSArray::from_retained_slice(&[NSString::from_str(kind.types())]);
    let this = Delegate::alloc(mtm).set_ivars(answer.clone());
    let delegate: Retained<Delegate> = unsafe { msg_send![super(this), init] };
    let picker = UIDocumentPickerViewController::initWithDocumentTypes_inMode(
        UIDocumentPickerViewController::alloc(mtm),
        &types,
        UIDocumentPickerMode::Open,
    );
    picker.setAllowsMultipleSelection(multiple);
    picker.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    // The picker holds its delegate weakly: this one lives until the app ends
    // (a few bytes a pick).
    std::mem::forget(delegate);
    top.presentViewController_animated_completion(&picker, true, None);
    UNDER.set(Some(top));
}

/// Starts the access to a picked URL, keeps its bookmark, gives its path.
fn keep_access(url: &NSURL) -> Option<PathBuf> {
    // False for a URL that needs no scope (the app's own folder): it reads
    // all the same.
    let _ = unsafe { url.startAccessingSecurityScopedResource() };
    let path = PathBuf::from(url.path()?.to_string());
    if let Err(e) = remember(url, &path) {
        log::warn!("{}: no bookmark kept: {e}", path.display());
    }
    Some(path)
}

fn bookmarks() -> PathBuf {
    crate::dirs::data().join("bookmarks")
}

fn bookmark_file(path: &Path) -> PathBuf {
    let mut hash = DefaultHasher::new();
    path.hash(&mut hash);
    bookmarks().join(format!("{:016x}.bookmark", hash.finish()))
}

fn remember(url: &NSURL, path: &Path) -> Result<(), String> {
    let data = url
        .bookmarkDataWithOptions_includingResourceValuesForKeys_relativeToURL_error(
            NSURLBookmarkCreationOptions(0),
            None,
            None,
        )
        .map_err(|e| e.localizedDescription().to_string())?;
    std::fs::create_dir_all(bookmarks()).map_err(|e| e.to_string())?;
    std::fs::write(bookmark_file(path), data.to_vec()).map_err(|e| e.to_string())
}

/// The URL a kept bookmark leads to, and whether the bookmark is stale
/// (the item moved or the system wants it made again).
fn resolve(bytes: &[u8]) -> Result<(Retained<NSURL>, bool), String> {
    let data = NSData::with_bytes(bytes);
    let mut stale = objc2::runtime::Bool::NO;
    // SAFETY: `stale` is a valid pointer for the call.
    let url = unsafe {
        NSURL::URLByResolvingBookmarkData_options_relativeToURL_bookmarkDataIsStale_error(
            &data,
            NSURLBookmarkResolutionOptions(0),
            None,
            &raw mut stale,
        )
    }
    .map_err(|e| e.localizedDescription().to_string())?;
    Ok((url, stale.as_bool()))
}

/// At launch: starts the access to every folder and file picked in earlier
/// runs, so the library can read them again. A stale bookmark is made
/// again from where it leads now (kept under that path).
pub fn restore_access() {
    let Ok(entries) = std::fs::read_dir(bookmarks()) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(bytes) = std::fs::read(entry.path()) else {
            continue;
        };
        match resolve(&bytes) {
            Ok((url, stale)) => {
                let _ = unsafe { url.startAccessingSecurityScopedResource() };
                let path = url.path().map(|p| PathBuf::from(p.to_string()));
                if stale && let Some(path) = path {
                    match remember(&url, &path) {
                        Ok(()) if bookmark_file(&path) != entry.path() => {
                            let _ = std::fs::remove_file(entry.path());
                            log::info!("a bookmark was renewed: {}", path.display());
                        }
                        Ok(()) => log::info!("a bookmark was renewed: {}", path.display()),
                        Err(e) => {
                            log::warn!("{}: a stale bookmark not renewed: {e}", path.display())
                        }
                    }
                }
            }
            Err(e) => log::warn!("a bookmark does not resolve: {e}"),
        }
    }
}

/// A picked folder is no longer used (taken out of the collections): its
/// access ends and its bookmark goes.
pub fn release_access(path: &Path) {
    let file = bookmark_file(path);
    let Ok(bytes) = std::fs::read(&file) else {
        return;
    };
    if let Ok((url, _)) = resolve(&bytes) {
        unsafe { url.stopAccessingSecurityScopedResource() };
    }
    if let Err(e) = std::fs::remove_file(&file) {
        log::warn!("{}: bookmark not removed: {e}", path.display());
    }
}
