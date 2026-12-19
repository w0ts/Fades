//! Two fingers on a big waveform (iPad, iPhone, a touch screen): spread or
//! pinched they zoom it, slid left or right they hold the track and move it,
//! as a mouse's drag does. (One finger slid bends the playing deck's speed:
//! `deck_view::scrub`.)
//!
//! The finger that lands second takes the waveform from the first: the
//! pointer the first one drives is let go away from everything, so the deck
//! is not bent, searched or a menu opened, and stays away until every finger
//! is up. What the fingers do is settled once per pair (`Way`): a zoom never
//! moves the track, and a slide never zooms. Fingers on two waveforms only
//! zoom: a slide there would hold a track nobody meant to.

use eframe::egui::{
    Context, Event, Id, LayerId, Modifiers, PointerButton, Pos2, Rect, TouchDeviceId, TouchId,
    TouchPhase, Ui, pos2,
};

use crate::deck_view::ZoomKind;

/// How far the fingers move, in points, before it is settled what they do.
const SETTLE: f32 = 10.0;
/// How far above or below the waveform the second finger may land, in
/// points: the strips are lower than a hand is wide.
const REACH: f32 = 44.0;
/// Fingers closer than this, in points, count as this far apart: a zoom
/// compares distances.
const CLOSEST: f32 = 24.0;
/// Where the first finger's pointer is let go: over nothing.
const AWAY: Pos2 = pos2(-10_000.0, -10_000.0);
/// A big waveform as drawn in the last frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Area {
    pub deck: usize,
    pub kind: ZoomKind,
    pub rect: Rect,
    /// Track seconds a point to the right moves the track (below 0: back).
    pub seconds_per_point: f64,
    pub layer: LayerId,
}

fn areas_id() -> Id {
    Id::unique("two fingers' waveforms")
}

/// Names the waveform drawn at `rect`, showing `window`, for the next
/// touches; not while controls are being mapped.
pub(crate) fn offer(ui: &Ui, deck: usize, kind: ZoomKind, (rect, window): (Rect, (f64, f64))) {
    let seconds_per_point = crate::waveform::drag_seconds(rect, window, 1.0);
    let rect = rect.intersect(ui.clip_rect());
    if !rect.is_positive() || crate::learn_mode::is_on(ui.ctx()) {
        return;
    }
    let area = Area {
        deck,
        kind,
        rect,
        seconds_per_point,
        layer: ui.layer_id(),
    };
    ui.ctx().data_mut(|d| {
        d.get_temp_mut_or_default::<Vec<Area>>(areas_id())
            .push(area);
    });
}

/// The waveforms of the last frame, forgotten.
pub(crate) fn offered(ctx: &Context) -> Vec<Area> {
    ctx.data_mut(|d| d.remove_temp(areas_id()))
        .unwrap_or_default()
}

/// What the fingers asked for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Move {
    /// Zooms the decks' views of that kind; above 1, in.
    Zoom(ZoomKind, f32),
    /// Holds the track, from the first one on, and moves it by these
    /// track seconds.
    Hold(f64),
    /// The held track is let go.
    LetGo,
}

/// What a pair of fingers does, once it moved enough to tell.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    Zoom,
    Slide,
}

/// Two fingers down.
#[derive(Debug, Clone, Copy)]
struct Pair {
    from: [Pos2; 2],
    last: [Pos2; 2],
    way: Option<Way>,
}

impl Pair {
    fn new(at: [Pos2; 2]) -> Self {
        Self {
            from: at,
            last: at,
            way: None,
        }
    }
}

fn apart([a, b]: [Pos2; 2]) -> f32 {
    a.distance(b)
}

fn middle([a, b]: [Pos2; 2]) -> f32 {
    f32::midpoint(a.x, b.x)
}

/// What fingers that went `from` there `to` here do: the larger of how far
/// they spread and how far both slid sideways.
fn way(from: [Pos2; 2], to: [Pos2; 2]) -> Option<Way> {
    let spread = (apart(to) - apart(from)).abs();
    let slid = (middle(to) - middle(from)).abs();
    (spread.max(slid) >= SETTLE).then_some(if slid > spread { Way::Slide } else { Way::Zoom })
}

/// The waveform the fingers took, until every one is up.
#[derive(Debug, Clone, Copy)]
struct Taken {
    area: Area,
    /// The second finger is on another waveform, out of `REACH`: the pair
    /// zooms or does nothing.
    split: bool,
    pair: Option<Pair>,
}

/// The fingers on the screen, in the order they landed.
#[derive(Debug, Default)]
pub(crate) struct Fingers {
    down: Vec<((TouchDeviceId, TouchId), Pos2)>,
    taken: Option<Taken>,
    moved: Option<(usize, Move)>,
}

impl Fingers {
    /// Takes a frame's `events` in and gives back what the screen sees of
    /// them. `areas`: the waveforms drawn; `top`: the layer on top at a
    /// point (a window over a waveform keeps its touches).
    pub fn follow(
        &mut self,
        events: Vec<Event>,
        areas: &[Area],
        top: impl Fn(Pos2) -> Option<LayerId>,
    ) -> Vec<Event> {
        let mut seen = Vec::with_capacity(events.len());
        for event in events {
            match event {
                Event::Touch {
                    device_id,
                    id,
                    phase,
                    pos,
                    ..
                } => {
                    seen.push(event);
                    if self.touch((device_id, id), phase, pos) && self.take(areas, &top) {
                        seen.extend(let_go());
                    }
                }
                Event::PointerMoved(_)
                | Event::PointerGone
                | Event::PointerButton {
                    button: PointerButton::Primary,
                    ..
                } if self.taken.is_some() => {}
                _ => seen.push(event),
            }
        }
        self.measure();
        if self.down.is_empty() {
            self.taken = None;
        }
        seen
    }

    /// What the last events asked for, of which deck.
    pub fn take_move(&mut self) -> Option<(usize, Move)> {
        self.moved.take()
    }

    /// Keeps a finger's place; true when it just landed.
    fn touch(&mut self, id: (TouchDeviceId, TouchId), phase: TouchPhase, pos: Pos2) -> bool {
        match phase {
            TouchPhase::Start => {
                self.part();
                self.down.retain(|(on, _)| *on != id);
                if self.down.is_empty() {
                    self.taken = None;
                }
                self.down.push((id, pos));
            }
            TouchPhase::Move => {
                if let Some(finger) = self.down.iter_mut().find(|(on, _)| *on == id) {
                    finger.1 = pos;
                }
            }
            TouchPhase::End | TouchPhase::Cancel => {
                self.down.retain(|(on, _)| *on != id);
                self.part();
            }
        }
        phase == TouchPhase::Start
    }

    /// A finger landed or left: the pair is no more, and what it held is let
    /// go.
    fn part(&mut self) {
        let Some(taken) = &mut self.taken else {
            return;
        };
        if taken.pair.take().and_then(|pair| pair.way) == Some(Way::Slide) {
            self.moved = Some((taken.area.deck, Move::LetGo));
        }
    }

    /// The second finger landed: the waveform under the first one is taken
    /// when the second is on it too, just above or below, or on another one.
    fn take(&mut self, areas: &[Area], top: impl Fn(Pos2) -> Option<LayerId>) -> bool {
        let (None, &[(_, first), (_, second)]) = (self.taken, self.down.as_slice()) else {
            return false;
        };
        let shown = |at: Pos2, area: &Area| top(at).is_none_or(|layer| layer == area.layer);
        let on = |at: Pos2| {
            let mut under = areas.iter().copied();
            under.find(|area| area.rect.contains(at) && shown(at, area))
        };
        self.taken = on(first).and_then(|area| {
            let reach = area.rect.expand2(eframe::egui::vec2(0.0, REACH));
            let near = reach.contains(second) && shown(second, &area);
            (near || on(second).is_some()).then_some(Taken {
                area,
                split: !near,
                pair: None,
            })
        });
        self.taken.is_some()
    }

    /// What the pair did since the last events.
    fn measure(&mut self) {
        let Some(taken) = &mut self.taken else {
            return;
        };
        let &[(_, a), (_, b)] = self.down.as_slice() else {
            return;
        };
        let now = [a, b];
        let pair = taken.pair.unwrap_or(Pair::new(now));
        let last = pair.last;
        let told = || way(pair.from, now).filter(|way| !taken.split || *way == Way::Zoom);
        let settled = pair.way.or_else(told);
        taken.pair = Some(Pair {
            last: now,
            way: settled,
            ..pair
        });
        let moved = match pair.way {
            // The track is held as soon as it is told, and moves from there.
            None => (settled == Some(Way::Slide)).then_some(Move::Hold(0.0)),
            Some(Way::Zoom) => {
                let by = apart(now).max(CLOSEST) / apart(last).max(CLOSEST);
                (apart(now) - apart(last) != 0.0).then_some(Move::Zoom(taken.area.kind, by))
            }
            Some(Way::Slide) => {
                let points = middle(now) - middle(last);
                (points != 0.0)
                    .then_some(Move::Hold(f64::from(points) * taken.area.seconds_per_point))
            }
        };
        if let Some(moved) = moved {
            self.moved = Some((taken.area.deck, moved));
        }
    }
}

/// The first finger's pointer, let go away from everything: what it held is
/// released there, which is neither a click nor a long press.
fn let_go() -> [Event; 3] {
    [
        Event::PointerMoved(AWAY),
        Event::PointerButton {
            pos: AWAY,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        },
        Event::PointerGone,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(deck: usize, top: f32) -> Area {
        Area {
            deck,
            kind: ZoomKind::Deck,
            rect: Rect::from_min_max(pos2(100.0, top), pos2(500.0, top + 100.0)),
            seconds_per_point: -0.01,
            layer: LayerId::background(),
        }
    }

    fn touch(id: u64, phase: TouchPhase, x: f32, y: f32) -> Event {
        Event::Touch {
            device_id: TouchDeviceId(0),
            id: TouchId(id),
            phase,
            pos: pos2(x, y),
            force: None,
        }
    }

    fn feed(fingers: &mut Fingers, events: Vec<Event>) -> Vec<Event> {
        let areas = [area(0, 100.0), area(1, 300.0)];
        fingers.follow(events, &areas, |_| Some(LayerId::background()))
    }

    /// Two fingers down at `a` and `b` (on one height).
    fn down(a: f32, b: f32) -> Fingers {
        let mut fingers = Fingers::default();
        let first = vec![touch(1, TouchPhase::Start, a, 150.0)];
        assert_eq!(feed(&mut fingers, first.clone()), first);
        let seen = feed(&mut fingers, vec![touch(2, TouchPhase::Start, b, 150.0)]);
        assert_eq!(seen.len(), 4, "the pointer is let go");
        fingers
    }

    fn to(fingers: &mut Fingers, a: f32, b: f32) -> Option<(usize, Move)> {
        let moves = vec![
            touch(1, TouchPhase::Move, a, 150.0),
            touch(2, TouchPhase::Move, b, 150.0),
        ];
        feed(fingers, moves);
        fingers.take_move()
    }

    #[test]
    fn spread_fingers_zoom_in_and_pinched_ones_out() {
        let mut fingers = down(250.0, 350.0);
        assert_eq!(to(&mut fingers, 248.0, 352.0), None, "not told yet");
        assert_eq!(to(&mut fingers, 240.0, 360.0), None, "told");
        let Some((0, Move::Zoom(ZoomKind::Deck, by))) = to(&mut fingers, 210.0, 390.0) else {
            panic!("a zoom");
        };
        assert!((by - 1.5).abs() < 1e-6);
        let Some((0, Move::Zoom(_, by))) = to(&mut fingers, 255.0, 345.0) else {
            panic!("a zoom");
        };
        assert!((by - 0.5).abs() < 1e-6);
        assert_eq!(to(&mut fingers, 255.0, 345.0), None, "held still");
        let Some((_, Move::Zoom(_, by))) = to(&mut fingers, 300.0, 300.0) else {
            panic!("a zoom");
        };
        assert!(by > 0.2, "fingers that meet: {by}");
        let slid = to(&mut fingers, 400.0, 400.0);
        assert_eq!(slid, None, "a zoom never slides");
    }

    /// Where the two fingers are, on the waveforms of decks A and B.
    fn on_both(phase: TouchPhase, a: (f32, f32), b: (f32, f32)) -> Vec<Event> {
        vec![touch(1, phase, a.0, a.1), touch(2, phase, b.0, b.1)]
    }

    #[test]
    fn fingers_on_two_waveforms_zoom() {
        let mut fingers = Fingers::default();
        let start = on_both(TouchPhase::Start, (300.0, 180.0), (300.0, 330.0));
        assert_eq!(feed(&mut fingers, start).len(), 5, "the pointer is let go");
        let mut to = |a, b| {
            feed(&mut fingers, on_both(TouchPhase::Move, a, b));
            fingers.take_move()
        };
        assert_eq!(to((300.0, 170.0), (300.0, 340.0)), None, "told");
        let Some((0, Move::Zoom(ZoomKind::Deck, by))) = to((300.0, 120.0), (300.0, 375.0)) else {
            panic!("a zoom");
        };
        assert!((by - 1.5).abs() < 1e-6, "{by}");
    }

    #[test]
    fn fingers_slid_on_two_waveforms_hold_no_track() {
        let mut fingers = Fingers::default();
        let start = on_both(TouchPhase::Start, (200.0, 150.0), (200.0, 350.0));
        feed(&mut fingers, start);
        for x in [215.0, 250.0, 320.0] {
            let slid = on_both(TouchPhase::Move, (x, 150.0), (x, 350.0));
            feed(&mut fingers, slid);
            assert_eq!(fingers.take_move(), None, "at {x}");
        }
        feed(&mut fingers, vec![touch(2, TouchPhase::End, 320.0, 350.0)]);
        assert_eq!(fingers.take_move(), None, "nothing to let go");
    }

    #[test]
    fn one_finger_still_and_one_moving_zoom() {
        let mut fingers = down(250.0, 350.0);
        to(&mut fingers, 250.0, 370.0);
        let moved = to(&mut fingers, 250.0, 400.0);
        assert!(matches!(moved, Some((0, Move::Zoom(_, by))) if by > 1.0));
    }

    #[test]
    fn slid_fingers_hold_the_track_and_move_it_until_one_is_up() {
        let mut fingers = down(250.0, 350.0);
        assert_eq!(to(&mut fingers, 255.0, 355.0), None, "not told yet");
        let held = Some((0, Move::Hold(0.0)));
        assert_eq!(to(&mut fingers, 265.0, 365.0), held, "told");
        let slide = |moved| match moved {
            Some((0, Move::Hold(seconds))) => seconds,
            other => panic!("{other:?}"),
        };
        // To the right goes back in the track, as the waveform follows.
        assert!((slide(to(&mut fingers, 275.0, 375.0)) + 0.1).abs() < 1e-9);
        assert!((slide(to(&mut fingers, 255.0, 355.0)) - 0.2).abs() < 1e-9);
        // The fingers spread on the way: still a slide.
        assert!((slide(to(&mut fingers, 245.0, 385.0)) + 0.1).abs() < 1e-9);
        assert_eq!(to(&mut fingers, 245.0, 385.0), None, "held still");
        feed(&mut fingers, vec![touch(2, TouchPhase::End, 385.0, 150.0)]);
        assert_eq!(fingers.take_move(), Some((0, Move::LetGo)));
        feed(&mut fingers, vec![touch(1, TouchPhase::Move, 300.0, 150.0)]);
        assert_eq!(fingers.take_move(), None, "the other one moves nothing");
    }

    #[test]
    fn a_finger_changed_for_another_at_once_does_not_jump() {
        let mut fingers = down(250.0, 350.0);
        to(&mut fingers, 270.0, 370.0);
        let changed = vec![
            touch(2, TouchPhase::End, 370.0, 150.0),
            touch(3, TouchPhase::Start, 470.0, 150.0),
        ];
        feed(&mut fingers, changed);
        assert_eq!(fingers.take_move(), Some((0, Move::LetGo)));
    }

    #[test]
    fn zooming_fingers_let_nothing_go() {
        let mut fingers = down(250.0, 350.0);
        to(&mut fingers, 230.0, 370.0);
        feed(&mut fingers, vec![touch(2, TouchPhase::End, 370.0, 150.0)]);
        assert_eq!(fingers.take_move(), None);
    }

    #[test]
    fn the_pointer_stays_away_until_every_finger_is_up() {
        let mut fingers = down(250.0, 350.0);
        let up = |pos| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        };
        let at = pos2(250.0, 150.0);
        let first = touch(1, TouchPhase::End, 250.0, 150.0);
        let lifted = vec![first.clone(), up(at), Event::PointerGone];
        assert_eq!(feed(&mut fingers, lifted), [first]);
        // The other one left alone moves nothing.
        let alone = touch(2, TouchPhase::Move, 450.0, 150.0);
        let events = vec![alone.clone(), Event::PointerMoved(at)];
        assert_eq!(feed(&mut fingers, events), [alone]);
        assert_eq!(fingers.take_move(), None);
        feed(
            &mut fingers,
            vec![touch(2, TouchPhase::End, 450.0, 150.0), up(at)],
        );
        let next = vec![
            touch(3, TouchPhase::Start, 250.0, 150.0),
            Event::PointerMoved(at),
        ];
        assert_eq!(feed(&mut fingers, next.clone()), next, "a finger as ever");
    }

    #[test]
    fn two_fingers_on_waveforms_take_the_first_one_s() {
        // Where the second one lands: on the same waveform, just below it,
        // on the next one, beside them.
        for (x, y, takes) in [
            (300.0, 230.0, true),
            (300.0, 350.0, true),
            (600.0, 150.0, false),
            (600.0, 350.0, false),
        ] {
            let mut fingers = Fingers::default();
            let events = vec![
                touch(1, TouchPhase::Start, 250.0, 150.0),
                touch(2, TouchPhase::Start, x, y),
            ];
            let seen = feed(&mut fingers, events);
            assert_eq!(seen.len() > 2, takes, "{x}, {y}");
        }
        // A window on top keeps its touches.
        let mut fingers = Fingers::default();
        let events = vec![
            touch(1, TouchPhase::Start, 250.0, 150.0),
            touch(2, TouchPhase::Start, 350.0, 150.0),
        ];
        let window = LayerId::debug();
        let seen = fingers.follow(events.clone(), &[area(0, 100.0)], |_| Some(window));
        assert_eq!(seen, events);
    }

    #[test]
    fn a_third_finger_stops_it_and_two_left_start_again() {
        let mut fingers = down(250.0, 350.0);
        to(&mut fingers, 270.0, 370.0);
        feed(
            &mut fingers,
            vec![touch(3, TouchPhase::Start, 450.0, 150.0)],
        );
        assert_eq!(fingers.take_move(), Some((0, Move::LetGo)));
        assert_eq!(to(&mut fingers, 290.0, 390.0), None);
        feed(&mut fingers, vec![touch(3, TouchPhase::End, 450.0, 150.0)]);
        assert_eq!(to(&mut fingers, 295.0, 395.0), None, "told anew");
    }
}
