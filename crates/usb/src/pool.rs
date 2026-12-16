//! Work spread over a few threads: each item is done once, on whichever thread is free, and
//! its result is handed back on the calling thread as it lands, in no particular order.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;

/// How many files are read at once: half the cores, at most eight, so the machine stays
/// usable.
pub fn reader_count(items: usize) -> usize {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    (cores / 2).clamp(1, 8).min(items.max(1))
}

/// Does `work(i)` for each `i` in `0..count` on `workers` threads, handing each result to
/// `each(i, result)` on this thread. Once `stop` is set no new item starts; the ones under
/// way finish and are handed back.
pub fn run_each<T: Send>(
    count: usize,
    workers: usize,
    stop: &AtomicBool,
    work: &(dyn Fn(usize) -> T + Sync),
    each: &mut dyn FnMut(usize, T),
) {
    let next = AtomicUsize::new(0);
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|scope| {
        for _ in 0..workers.clamp(1, count.max(1)) {
            let tx = tx.clone();
            let next = &next;
            scope.spawn(move || {
                loop {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= count || tx.send((i, work(i))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        for (i, result) in rx {
            each(i, result);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_item_is_done_once_whatever_the_threads() {
        let stop = AtomicBool::new(false);
        for workers in [1, 3, 8] {
            let mut seen = vec![0; 50];
            run_each(50, workers, &stop, &|i| i * 2, &mut |i, v| {
                assert_eq!(v, i * 2);
                seen[i] += 1;
            });
            assert!(seen.iter().all(|&n| n == 1), "{workers} workers: {seen:?}");
        }
        run_each(0, 4, &stop, &|i| i, &mut |_, _| panic!("nothing to do"));
    }

    #[test]
    fn a_stop_starts_nothing_new() {
        let stop = AtomicBool::new(false);
        let mut done = 0;
        let slow = |i| {
            std::thread::sleep(std::time::Duration::from_millis(1));
            i
        };
        run_each(1000, 1, &stop, &slow, &mut |_, _| {
            done += 1;
            stop.store(true, Ordering::Relaxed);
        });
        assert!(done < 1000, "{done}");
        assert!((1..=8).contains(&reader_count(100)));
        assert_eq!(reader_count(0), 1);
    }
}
