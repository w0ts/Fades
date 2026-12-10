//! The worker thread that takes a mapping another person shared and this
//! device accepted: it lists what the offer holds, fetches it (verified
//! against its SHA-256 by the wifisync crate) and leaves it for the app. It
//! never touches the app's mappings.

use fades_wifisync::StopFlag;
use fades_wifisync::items::CAT_MAPPINGS;

use super::{Finish, Imported, Phase, ReceiveJob, Shared, failure_text, lock};
use crate::wifi_sync::send::answer_in_background;

/// Connections tried again after a cut one.
const RETRIES: u32 = 2;

/// Takes the one mapping of an accepted offer: it lists what the offer
/// holds (exactly one table), fetches it (verified), and leaves it for the
/// app to put in. A failure tells the sender at once.
pub(super) fn receive(shared: &Shared, job: &ReceiveJob, stop: &StopFlag) {
    let client = job.base.client(stop.clone());
    let fail = |text: String| {
        answer_in_background(
            &job.base,
            job.peer.clone(),
            job.base.token.clone().unwrap_or_default(),
            "failed",
            &text,
        );
        lock(shared).phase = Phase::Failed(text);
    };
    let listed = match client.list_items(&job.peer, CAT_MAPPINGS, RETRIES) {
        Ok(listed) => listed,
        Err(e) => return fail(failure_text(&e, job.base.ios)),
    };
    let [info] = listed.as_slice() else {
        return fail("The offer is not what it said it was.".to_owned());
    };
    match client.fetch_items(&job.peer, CAT_MAPPINGS, std::slice::from_ref(info), RETRIES) {
        Ok(mut report) => {
            if let Some(got) = report.received.pop() {
                lock(shared).imports.push(Imported {
                    giver_name: job.giver_name.clone(),
                    name: got.info.name,
                    bytes: got.bytes,
                    finish: Finish {
                        job: job.base.clone(),
                        peer: job.peer.clone(),
                    },
                });
            } else {
                let why = report
                    .failed
                    .pop()
                    .map_or_else(|| "it is not there any more".to_owned(), |(_, why)| why);
                fail(why);
            }
        }
        Err(e) => fail(failure_text(&e, job.base.ios)),
    }
}
