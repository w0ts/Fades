//! The trash as the app uses it: which one this device has, what is in
//! Fades' own, and what is done to it (put back, deleted for good, emptied,
//! and once a day what is due). The work on the files runs on threads; the
//! library takes a track back here.

use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui::Context;

use super::Browser;
use super::deletion::Refused;
use crate::i18n::tr;
use crate::kits::Change as KitChange;
use crate::modal::{self, Ask};
use crate::trash::{self, Emptied, KeepFor, Listing, Own, Returned, Trash, What, rules};
use crate::wifi_sync::audio::size_text;

/// What a question about the trash does once answered yes.
#[derive(Debug, Clone)]
pub(super) enum TrashAsk {
    /// Deletes these items for good: one, or all there were when it was
    /// asked (what comes in after the question stays).
    Delete(Vec<String>),
    /// Deletes for good the files it did not take.
    Refused(Vec<Refused>),
}

/// Who deleted for good.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum By {
    Person,
    /// Their time was up.
    Time,
}

enum Event {
    Back(Vec<Returned>, Vec<String>),
    Deleted(Emptied, Option<KeepFor>),
    /// The time to keep files could not be written.
    NotKept(String),
    /// A job ended: what is in the trash now.
    Listed(Listing),
}

/// What Fades' own trash holds, for Preferences.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Held {
    pub files: usize,
    pub bytes: u64,
    pub busy: bool,
    pub keep: KeepFor,
}

impl Held {
    /// "3 files · 45 MB".
    pub fn text(self) -> String {
        if self.files == 0 {
            return tr("The Trash is empty").to_owned();
        }
        format!("{} · {}", files_text(self.files), size_text(self.bytes))
    }

    /// Whether there is something to empty, and nothing runs.
    pub fn can_empty(self) -> bool {
        self.files > 0 && !self.busy
    }
}

pub(super) fn files_text(files: usize) -> String {
    match files {
        1 => tr("1 file").to_owned(),
        n => format!("{n} {}", tr("files")),
    }
}

pub(crate) struct Desk {
    pub(super) trash: Trash,
    pub(super) listing: Listing,
    /// Jobs running.
    running: usize,
    done: Sender<Event>,
    events: Receiver<Event>,
    /// When what is due was last looked for.
    looked_ms: Option<u64>,
    asking: Option<Ask<TrashAsk>>,
    /// Files went to the trash or came back since the app last asked.
    files_moved: bool,
}

impl Default for Desk {
    fn default() -> Self {
        let (done, events) = channel();
        Self {
            trash: Trash::default(),
            listing: Listing::default(),
            running: 0,
            done,
            events,
            looked_ms: None,
            asking: None,
            files_moved: false,
        }
    }
}

impl Desk {
    pub(super) fn trash(&self) -> &Trash {
        &self.trash
    }

    pub(super) fn ask(&mut self, question: Ask<TrashAsk>) {
        self.asking = Some(question);
    }

    pub(super) fn held(&self) -> Held {
        Held {
            files: self.listing.items.len(),
            bytes: self.listing.bytes(),
            busy: self.running > 0,
            keep: self.listing.keep,
        }
    }

    /// Files went in, or came out.
    pub(super) fn changed(&mut self, ctx: Option<&Context>) {
        self.files_moved = true;
        self.run(ctx, By::Person, |_| None);
    }

    /// Does `work` on Fades' own trash on a thread, then lists it again.
    fn run(
        &mut self,
        ctx: Option<&Context>,
        by: By,
        work: impl FnOnce(&Own) -> Option<Event> + Send + 'static,
    ) {
        let Some(own) = self.trash.own().cloned() else {
            return;
        };
        let (desk, ctx) = (self.done.clone(), ctx.cloned());
        let spawned = std::thread::Builder::new()
            .name("trash".into())
            .spawn(move || {
                if by == By::Time {
                    crate::background_pace::lowest_priority();
                }
                let done = work(&own);
                // The app may have closed meanwhile.
                for event in done.into_iter().chain([Event::Listed(own.list())]) {
                    drop(desk.send(event));
                }
                if let Some(ctx) = ctx {
                    ctx.request_repaint();
                }
            });
        match spawned {
            Ok(_) => self.running += 1,
            Err(e) => crate::toast::error(format!("{} {e}", tr("The Trash cannot be read:"))),
        }
    }
}

/// The question before everything in the trash goes for good.
pub(super) fn empty_question(held: Held) -> String {
    format!(
        "{} {} ({}) {}",
        tr("Delete"),
        match held.files {
            1 => tr("the 1 file in the Trash").to_owned(),
            n => format!("{} {n} {}", tr("all"), tr("files in the Trash")),
        },
        size_text(held.bytes),
        tr("for good? This cannot be undone.")
    )
}

/// What was deleted for good, in one line.
/// `time` is how long it stayed, when that was why.
fn deleted_text(emptied: &Emptied, time: Option<KeepFor>) -> String {
    let what = format!(
        "{} {} ({})",
        tr("Deleted for good:"),
        files_text(emptied.files),
        size_text(emptied.bytes)
    );
    match time {
        None => what,
        Some(keep) => format!("{what}, {} {}", tr("in the Trash for"), tr(keep.name())),
    }
}

impl Browser {
    /// The trash the files deleted here go to; until it is set, none takes
    /// any.
    pub(crate) fn set_trash(&mut self, trash: Trash) {
        self.trash.trash = trash;
        self.trash.run(self.ctx.as_ref(), By::Person, |_| None);
    }

    /// What Fades' own trash holds; none where the system's is used.
    pub(crate) fn trash_held(&self) -> Option<Held> {
        self.trash.trash.own().map(|_| self.trash.held())
    }

    /// Whether files went to the trash or came back since the last call.
    pub(crate) fn take_files_moved(&mut self) -> bool {
        std::mem::take(&mut self.trash.files_moved)
    }

    /// What became of drum kits and their sounds since the last call.
    pub(crate) fn take_kit_changes(&mut self) -> Vec<KitChange> {
        std::mem::take(&mut self.kit_changes)
    }

    /// Keeps deleted files for another time from now on.
    pub(crate) fn keep_deleted_for(&mut self, keep: KeepFor) {
        self.trash.listing.keep = keep;
        self.trash.run(self.ctx.as_ref(), By::Person, move |own| {
            let written = own.keep_for(keep);
            written.err().map(|e| Event::NotKept(e.to_string()))
        });
    }

    /// Every frame: takes in what the threads did, and at the start and then
    /// once a day deletes for good what stayed as long as was chosen.
    pub(crate) fn tick_trash(&mut self) {
        while let Ok(event) = self.trash.events.try_recv() {
            match event {
                Event::Listed(listing) => {
                    self.trash.running -= 1;
                    self.trash.listing = listing;
                }
                Event::Back(returned, problems) => self.take_back(returned, problems),
                Event::Deleted(emptied, time) => self.say_deleted(&emptied, time),
                Event::NotKept(e) => {
                    crate::toast::error(format!("{} {e}", tr("The choice cannot be saved:")));
                }
            }
        }
        self.tick_recall();
        let now_ms = trash::now_ms();
        if self.trash.trash.own().is_some() && rules::look_again(self.trash.looked_ms, now_ms) {
            self.trash.looked_ms = Some(now_ms);
            self.trash.run(self.ctx.as_ref(), By::Time, move |own| {
                let emptied = own.look(now_ms);
                Some(Event::Deleted(emptied, Some(own.list().keep)))
            });
        }
    }

    fn say_deleted(&mut self, emptied: &Emptied, time: Option<KeepFor>) {
        if emptied.files > 0 {
            let text = deleted_text(emptied, time);
            crate::toast::info(text.clone());
            self.activity.push(crate::activity::Level::Done, text);
        }
        if !emptied.problems.is_empty() {
            crate::toast::error(format!(
                "{}\n{}",
                tr("Not deleted from the Trash:"),
                emptied.problems.join("\n")
            ));
        }
    }

    /// Files went to the trash by other ways than this list's: it is read
    /// again.
    pub(crate) fn trash_changed(&mut self) {
        self.trash.changed(self.ctx.as_ref());
    }

    /// Puts items back where their files were.
    pub(crate) fn put_back(&mut self, ids: Vec<String>) {
        self.trash.run(self.ctx.as_ref(), By::Person, move |own| {
            let (mut returned, mut problems) = (Vec::new(), Vec::new());
            for id in &ids {
                match own.put_back(id) {
                    Ok(r) => returned.push(r),
                    Err(e) => problems.push(e),
                }
            }
            Some(Event::Back(returned, problems))
        });
    }

    /// The files are in their places: the library takes their tracks back,
    /// then the trash forgets them.
    fn take_back(&mut self, returned: Vec<Returned>, mut problems: Vec<String>) {
        let mut plain = Vec::new();
        for r in &returned {
            if r.what != What::File {
                let change = KitChange::Back(r.path.clone(), r.what.clone());
                self.kit_changes.push(change);
                continue;
            }
            let Some(kept) = &r.kept else {
                if crate::is_audio(&r.path) {
                    plain.push(r.path.clone());
                }
                continue;
            };
            let back = self.with_lib_value(|lib| lib.bring_back(kept, &r.path));
            if let Err(e) = back {
                problems.push(format!("{}: {e}", r.path.display()));
                plain.push(r.path.clone());
            }
        }
        // Nothing was kept about these: new files to the collection.
        self.add_files(&plain);
        if !returned.is_empty() {
            let text = match returned.as_slice() {
                [one] => format!("{} {}", tr("Put back:"), one.path.display()),
                all => format!("{} {}", tr("Put back:"), files_text(all.len())),
            };
            crate::toast::info(text.clone());
            self.activity.push(crate::activity::Level::Done, text);
        }
        if !problems.is_empty() {
            crate::toast::error(problems.join("\n"));
        }
        self.trash.files_moved = true;
        self.trash.run(self.ctx.as_ref(), By::Person, move |own| {
            for r in &returned {
                own.forget(&r.id);
            }
            None
        });
        self.refresh_changed(&[]);
        self.refresh_soon();
    }

    /// Asks before everything in the trash goes for good: the one question
    /// of both Empty Trash buttons.
    pub(crate) fn ask_empty_trash(&mut self) {
        let held = self.trash.held();
        if held.can_empty() {
            let items = &self.trash.listing.items;
            let all = items.iter().map(|i| i.id.clone()).collect();
            self.trash.ask(Ask::destructive(
                "Empty Trash",
                empty_question(held),
                "Empty Trash",
                TrashAsk::Delete(all),
            ));
        }
    }

    /// Asks before an item goes for good.
    pub(super) fn ask_delete_now(&mut self, id: String, name: &str) {
        self.trash.ask(Ask::destructive(
            "Delete Now",
            format!(
                "{} {name} {}",
                tr("Delete"),
                tr("for good? This cannot be undone.")
            ),
            "Delete Now",
            TrashAsk::Delete(vec![id]),
        ));
    }

    /// The question about the trash that is open, over whatever shows.
    pub(crate) fn trash_prompt(&mut self, ctx: &Context) {
        let Some(answer) = modal::show(ctx, &mut self.trash.asking) else {
            return;
        };
        self.answer_trash(answer);
    }

    pub(super) fn answer_trash(&mut self, answer: TrashAsk) {
        let emptied = |e| Some(Event::Deleted(e, None));
        let ctx = self.ctx.as_ref();
        match answer {
            TrashAsk::Delete(ids) => self
                .trash
                .run(ctx, By::Person, move |own| emptied(own.delete(&ids))),
            TrashAsk::Refused(refused) => self.delete_refused(refused),
        }
    }

    #[cfg(test)]
    pub(crate) fn trash_asks(&self) -> bool {
        self.trash.asking.is_some()
    }

    /// Closes the open question (tests).
    #[cfg(test)]
    pub(crate) fn drop_trash_question(&mut self) {
        self.trash.asking = None;
    }

    /// Answers the open question yes (tests).
    #[cfg(test)]
    pub(crate) fn answer_trash_yes(&mut self) {
        let ask = self.trash.asking.take().expect("a question");
        let answer = ask.yes().expect("a yes");
        self.answer_trash(answer);
    }

    /// Waits for what runs on the trash to end (tests).
    #[cfg(test)]
    pub(crate) fn wait_for_trash(&mut self) {
        // Generous: a busy machine leaves a low-priority thread waiting.
        for _ in 0..100_000 {
            self.tick_trash();
            if self.trash.running == 0 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        panic!("the trash is still at work");
    }
}
