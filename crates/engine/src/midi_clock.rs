use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockMessage {
    pub at: Instant,
    pub byte: u8,
}

#[derive(Debug)]
pub struct MidiClockTap {
    producer: rtrb::Producer<ClockMessage>,
}

#[derive(Debug)]
pub struct MidiClockFeed {
    consumer: rtrb::Consumer<ClockMessage>,
}

const CAPACITY: usize = 256;

/// Puts the calling thread, which sends the clock, at real-time priority: a
/// tick must leave on time whatever else the computer does.
pub fn promote_clock_thread() -> Result<(), String> {
    audio_thread_priority::promote_current_thread_to_real_time(48, 48_000)
        .map(drop)
        .map_err(|e| e.to_string())
}

pub fn midi_clock_tap() -> (MidiClockTap, MidiClockFeed) {
    let (producer, consumer) = rtrb::RingBuffer::new(CAPACITY);
    (MidiClockTap { producer }, MidiClockFeed { consumer })
}

impl MidiClockTap {
    pub fn push(&mut self, message: ClockMessage) -> bool {
        self.producer.push(message).is_ok()
    }
}

impl MidiClockFeed {
    pub fn pop(&mut self) -> Option<ClockMessage> {
        self.consumer.pop().ok()
    }

    pub fn peek(&self) -> Option<ClockMessage> {
        self.consumer.peek().ok().copied()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockInput {
    pub at: Instant,
    pub status: u8,
    pub spp: u16,
}

#[derive(Debug, Clone)]
pub struct MidiClockSink {
    producer: std::sync::Arc<std::sync::Mutex<rtrb::Producer<ClockInput>>>,
}

#[derive(Debug)]
pub struct MidiClockInFeed {
    consumer: rtrb::Consumer<ClockInput>,
}

pub fn midi_clock_input() -> (MidiClockSink, MidiClockInFeed) {
    let (producer, consumer) = rtrb::RingBuffer::new(CAPACITY);
    let producer = std::sync::Arc::new(std::sync::Mutex::new(producer));
    (MidiClockSink { producer }, MidiClockInFeed { consumer })
}

impl MidiClockSink {
    pub fn push(&self, input: ClockInput) {
        if let Ok(mut producer) = self.producer.lock() {
            let _ = producer.push(input);
        }
    }
}

impl MidiClockInFeed {
    pub fn pop(&mut self) -> Option<ClockInput> {
        self.consumer.pop().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sink_reaches_the_one_feed() {
        let (sink, mut feed) = midi_clock_input();
        let other = sink.clone();
        let at = Instant::now();
        sink.push(ClockInput {
            at,
            status: 0xFA,
            spp: 0,
        });
        other.push(ClockInput {
            at,
            status: 0xF8,
            spp: 0,
        });
        assert_eq!(feed.pop().map(|m| m.status), Some(0xFA));
        assert_eq!(feed.pop().map(|m| m.status), Some(0xF8));
        assert_eq!(feed.pop(), None);
    }

    #[test]
    fn messages_come_out_in_order_and_a_full_ring_drops() {
        let (mut tap, mut feed) = midi_clock_tap();
        let at = Instant::now();
        for _ in 0..CAPACITY {
            assert!(tap.push(ClockMessage { at, byte: 0xF8 }));
        }
        assert!(!tap.push(ClockMessage { at, byte: 0xFC }));
        assert_eq!(feed.peek().map(|m| m.byte), Some(0xF8));
        let mut n = 0;
        while feed.pop().is_some() {
            n += 1;
        }
        assert_eq!(n, CAPACITY);
    }
}

/// The beat the MIDI clock is sent at for a block: the clock's own while it
/// moves on by about the block's length (`step` beats), else the beat sent
/// last plus `step`. `last` is the clock's beat and the sent beat of the
/// block before.
pub fn continuing_beat(last: Option<(f64, f64)>, clock_beat: f64, step: f64) -> f64 {
    match last {
        Some((last_clock, sent)) if (clock_beat - last_clock - step).abs() > 0.5 * step => {
            sent + step
        }
        _ => clock_beat,
    }
}

#[cfg(test)]
mod beat_tests {
    use super::continuing_beat;

    #[test]
    fn a_moving_clock_is_followed_and_a_standing_one_is_carried_on() {
        let step = 0.01;
        assert_eq!(continuing_beat(None, 3.0, step), 3.0, "first block");
        assert_eq!(continuing_beat(Some((3.0, 3.0)), 3.01, step), 3.01, "moves");
        assert!(
            (continuing_beat(Some((3.0, 7.0)), 3.0, step) - 7.01).abs() < 1e-12,
            "stands still"
        );
        assert_eq!(
            continuing_beat(Some((3.0, 7.0)), 3.01, step),
            3.01,
            "moves again: back on the clock"
        );
    }
}
