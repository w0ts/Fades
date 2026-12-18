//! Scrolling without smoothing: a mouse-wheel notch moves the lists at
//! once, all of its distance in the frame it comes in.
//!
//! The toolkit spreads a large wheel step over several frames and applies
//! small steps (a trackpad's) at once. Each large step is cut here into
//! small ones before the toolkit sees it: the same distance, applied at
//! once.

use eframe::egui::{Event, MouseWheelUnit, Vec2};

/// The largest step the toolkit applies at once, a little under its limit.
const STEP: f32 = 7.5;

/// The points of wheel that zoom by a factor e.
const ZOOM_POINTS: f32 = 200.0;

/// `events` with every wheel step in lines, or in points larger than
/// [`STEP`], cut into steps in points of at most [`STEP`]. `line` is the
/// points one line scrolls. Page steps and everything else pass unchanged.
pub fn unsmoothed(events: Vec<Event>, line: f32) -> Vec<Event> {
    let mut out = Vec::with_capacity(events.len());
    for event in events {
        let Event::MouseWheel {
            unit,
            delta,
            phase,
            source,
            modifiers,
        } = event
        else {
            out.push(event);
            continue;
        };
        let points = match unit {
            MouseWheelUnit::Point => delta,
            MouseWheelUnit::Line => delta * line,
            MouseWheelUnit::Page => {
                out.push(event);
                continue;
            }
        };
        let steps = steps(points);
        let each = points / steps as f32;
        out.extend((0..steps).map(|_| Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: each,
            phase,
            source,
            modifiers,
        }));
    }
    out
}

/// How far `events` zoom what the pointer is over (above 1, in): the wheel
/// with Ctrl or Cmd held, or a trackpad's pinch. `None` when they do not.
pub fn zoom(events: &[Event]) -> Option<f32> {
    let by = |event: &Event| match event {
        Event::Zoom(by) => Some(*by),
        Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta,
            modifiers,
            ..
        } if modifiers.ctrl || modifiers.command => Some((delta.y / ZOOM_POINTS).exp()),
        _ => None,
    };
    events
        .iter()
        .filter_map(by)
        .reduce(|all, by| all * by)
        .filter(|by| *by > 0.0)
}

/// How many steps of at most [`STEP`] make up `points`; at least one.
fn steps(points: Vec2) -> usize {
    ((points.length() / STEP).ceil() as usize).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Modifiers, MouseWheelSource, TouchPhase, vec2};

    fn wheel(unit: MouseWheelUnit, delta: Vec2) -> Event {
        Event::MouseWheel {
            unit,
            delta,
            phase: TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        }
    }

    fn points(events: &[Event]) -> Vec<Vec2> {
        events
            .iter()
            .map(|e| match e {
                Event::MouseWheel {
                    unit: MouseWheelUnit::Point,
                    delta,
                    ..
                } => *delta,
                other => panic!("not a step in points: {other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_notch_becomes_small_steps_of_the_same_distance() {
        let out = unsmoothed(vec![wheel(MouseWheelUnit::Line, vec2(0.0, -1.0))], 40.0);
        let steps = points(&out);
        assert!(steps.len() > 1);
        assert!(steps.iter().all(|s| s.length() <= STEP + 1e-4));
        let total = steps.iter().fold(Vec2::ZERO, |sum, s| sum + *s);
        assert!((total - vec2(0.0, -40.0)).length() < 1e-3);
    }

    #[test]
    fn small_steps_and_other_events_pass_unchanged() {
        let small = wheel(MouseWheelUnit::Point, vec2(0.0, 3.0));
        let page = wheel(MouseWheelUnit::Page, vec2(0.0, 1.0));
        let key = Event::Text("a".into());
        let out = unsmoothed(vec![small.clone(), page.clone(), key.clone()], 40.0);
        assert_eq!(out, vec![small, page, key]);
    }
    #[test]
    fn the_wheel_zooms_with_ctrl_and_a_pinch_without() {
        let held = |modifiers, y| {
            let Event::MouseWheel {
                unit,
                phase,
                source,
                ..
            } = wheel(MouseWheelUnit::Point, Vec2::ZERO)
            else {
                unreachable!("a wheel event");
            };
            Event::MouseWheel {
                unit,
                delta: vec2(0.0, y),
                phase,
                source,
                modifiers,
            }
        };
        assert!(zoom(&[held(Modifiers::CTRL, 7.0)]) > Some(1.0), "up: in");
        let out = zoom(&[held(Modifiers::COMMAND, -7.0)]);
        assert!(out.is_some_and(|by| by < 1.0), "down: out");
        assert_eq!(zoom(&[held(Modifiers::NONE, 7.0)]), None);
        assert_eq!(zoom(&[Event::Zoom(1.5)]), Some(1.5));
    }
}
