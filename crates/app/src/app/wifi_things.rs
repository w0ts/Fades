//! Shared mappings (Fades Share), the app's side: it publishes the copies of
//! the tables under a live offer, and puts in a mapping another person
//! shared and this device accepted, as a new table that is not in use. Runs
//! on the screen's thread, because the mappings live here.

use std::time::Instant;

use crate::App;
use crate::controls::sync::label_of;
use crate::wifi_sync::things::{Imported, Local};

impl App {
    pub(crate) fn apply_wifi_things(&mut self) {
        let work = self.wifi.borrow_mut().things_poll(Instant::now());
        if let (Some(keys), Some(controls)) = (&work.refresh, &self.controls) {
            let local = Local::build(controls, keys);
            self.wifi.borrow_mut().set_local(local, Instant::now());
        }
        for import in work.imports {
            self.import_shared_mapping(&import);
        }
    }

    /// A mapping another person shared, asked for with Import: it becomes a
    /// new table that is not in use.
    fn import_shared_mapping(&mut self, import: &Imported) {
        let result = match (&mut self.controls, std::str::from_utf8(&import.bytes)) {
            (Some(controls), Ok(text)) => controls.import_shared(text, &import.giver_name),
            (None, _) => Err("mappings are not available now".to_owned()),
            (_, Err(_)) => Err(format!("{} is not readable", label_of(&import.name))),
        };
        self.wifi
            .borrow_mut()
            .import_finished(result, &import.finish);
    }
}
