//! A Digitone II's own name (the one the User gave the box), read once
//! over its MIDI port when the box plays here and dn2d does not tell it.
//! The question and its answer are Wishes' own (`wishmidi::devname`: the
//! Device request, its reply's parser, its tries and timeout); this is
//! only their non-blocking side, for the deck's session, which owns the
//! port and the clock. Read only: nothing else is ever sent from here.

use std::time::Instant;

use wishmidi::devname::{device_request, parse_device};
use wishmidi::storage::{
    LIST_TIMEOUT, LIST_TRIES, MsgIds, RETRY_PAUSE, StorageRequest, answers, decode_api,
};

/// The question and its answer, without I/O: `tick` gives what to send,
/// `on_message` reads what came, `take` hands the name over once.
pub struct NameAsk {
    ids: MsgIds,
    /// The question out now, and when it went.
    out: Option<(StorageRequest, Instant)>,
    tries: u32,
    /// No new try before then (the pause after one went unanswered).
    not_before: Option<Instant>,
    /// Answered, or every try went unanswered.
    done: bool,
    name: Option<String>,
}

impl Default for NameAsk {
    fn default() -> Self {
        Self {
            ids: MsgIds::new(),
            out: None,
            tries: 0,
            not_before: None,
            done: false,
            name: None,
        }
    }
}

impl NameAsk {
    /// What to send now, if anything: the question, again after an
    /// unanswered try, at most `LIST_TRIES` times.
    pub fn tick(&mut self, now: Instant) -> Option<Vec<u8>> {
        if self.done {
            return None;
        }
        if let Some((_, sent)) = &self.out {
            if now.duration_since(*sent) < LIST_TIMEOUT {
                return None;
            }
            self.out = None;
            self.retry_or_give_up(now, "no answer");
            return None;
        }
        if self.not_before.is_some_and(|t| now < t) {
            return None;
        }
        let request = device_request(self.ids.next_id());
        self.tries += 1;
        let bytes = request.bytes().to_vec();
        self.out = Some((request, now));
        Some(bytes)
    }

    fn retry_or_give_up(&mut self, now: Instant, why: &str) {
        if self.tries >= LIST_TRIES {
            self.done = true;
            log::info!("DN2: its name was not read ({why}): the model's is shown");
        } else {
            self.not_before = Some(now + RETRY_PAUSE);
        }
    }

    /// Reads a message from the port; `true` when it is the answer to the
    /// question out (no one else needs it then).
    pub fn on_message(&mut self, message: &[u8], now: Instant) -> bool {
        let Some((request, _)) = &self.out else {
            return false;
        };
        let Some(reply) = decode_api(message).filter(|r| answers(r, request)) else {
            return false;
        };
        self.out = None;
        let parsed = if reply.terminated {
            parse_device(&reply.body).map_err(|e| e.to_string())
        } else {
            Err("a reply cut short".to_owned())
        };
        match parsed {
            Ok(info) => {
                log::info!("DN2: its name is \"{}\"", info.name);
                self.done = true;
                self.name = Some(info.name);
            }
            Err(why) => self.retry_or_give_up(now, &why),
        }
        true
    }

    /// The name the box told, once.
    pub fn take(&mut self) -> Option<String> {
        self.name.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wishmidi::devname::PRODUCT_DIGITONE_II;
    use wishmidi::frame::{EOX, pack7};
    use wishmidi::storage::API_HEADER;

    /// The box's reply to the request `request` (its first two payload
    /// bytes are its id), naming the box `name`.
    fn reply(request: &[u8], name: &[u8], eox: bool) -> Vec<u8> {
        let payload = wishmidi::frame::unpack7(&request[API_HEADER.len()..request.len() - 1]);
        let mut p = vec![0x20, 0x00, payload[0], payload[1], 0x81];
        p.extend_from_slice(&[PRODUCT_DIGITONE_II, 1, 0x01]);
        p.extend_from_slice(name);
        p.push(0);
        let mut m = API_HEADER.to_vec();
        m.extend(pack7(&p));
        if eox {
            m.push(EOX);
        }
        m
    }

    #[test]
    fn the_answer_gives_the_name_once_and_nothing_more_is_sent() {
        let t0 = Instant::now();
        let mut ask = NameAsk::default();
        let q = ask.tick(t0).expect("asks at once");
        assert!(q.starts_with(&API_HEADER), "the file API's Device request");
        assert_eq!(ask.tick(t0), None, "one question at a time");
        assert!(!ask.on_message(&[0xF0, 0x00, 0x20, 0x3C, 0x7D, 0x01, 0xF7], t0));
        assert!(ask.on_message(&reply(&q, b"Digitone II mots", true), t0));
        assert_eq!(ask.take().as_deref(), Some("Digitone II mots"));
        assert_eq!(ask.take(), None);
        assert_eq!(ask.tick(t0 + LIST_TIMEOUT * 10), None);
    }

    #[test]
    fn an_answer_to_another_question_is_not_read() {
        let t0 = Instant::now();
        let mut ask = NameAsk::default();
        let q = ask.tick(t0).unwrap();
        let mut other = q.clone();
        // Another id: the request's last id byte changed.
        let mut payload = wishmidi::frame::unpack7(&other[API_HEADER.len()..other.len() - 1]);
        payload[1] ^= 1;
        other = API_HEADER.to_vec();
        other.extend(pack7(&payload));
        other.push(EOX);
        assert!(!ask.on_message(&reply(&other, b"Someone else", true), t0));
        assert_eq!(ask.take(), None);
    }

    #[test]
    fn unanswered_it_tries_a_bounded_number_of_times_then_stops() {
        let t0 = Instant::now();
        let mut ask = NameAsk::default();
        let mut sent = 0;
        let mut now = t0;
        for _ in 0..1000 {
            if ask.tick(now).is_some() {
                sent += 1;
            }
            now += std::time::Duration::from_millis(50);
        }
        assert_eq!(sent, LIST_TRIES);
        assert_eq!(ask.take(), None);
    }

    #[test]
    fn a_reply_cut_short_is_asked_again() {
        let t0 = Instant::now();
        let mut ask = NameAsk::default();
        let q = ask.tick(t0).unwrap();
        assert!(ask.on_message(&reply(&q, b"Digitone II mots", false), t0));
        assert_eq!(ask.take(), None);
        assert_eq!(ask.tick(t0), None, "a pause first");
        let again = ask.tick(t0 + RETRY_PAUSE).expect("asked again");
        assert!(ask.on_message(&reply(&again, b"Digitone II mots", true), t0));
        assert_eq!(ask.take().as_deref(), Some("Digitone II mots"));
    }
}
