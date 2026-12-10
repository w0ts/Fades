//! The track card of a touch screen: a tap on a track opens a card with its
//! cover and facts. Dragging the card sideways loads it into a deck (A and B
//! above the middle, C and D below it; left or right), and up or down turns to
//! the next or previous track in the list. The rules for the drag are in
//! `hub.rs`.

use crate::toolkit::Type;
use eframe::egui::{self, Align2, Color32, Context, FontId, Id, Order, Pos2, Rect, Sense, Vec2};

use super::{Browser, BrowserAction};
use crate::hub::{CardDrop, card_deck, card_drop};
use crate::theme;

/// The cover's side on the card, and the cache's.
const COVER_SIDE: f32 = 360.0;
const DECK_NAMES: [&str; 4] = ["A", "B", "C", "D"];
/// Between a card and the one waiting above or below it.
const CARD_GAP: f32 = 24.0;
/// How long the load animation runs before the track goes to its deck.
const LAUNCH_SECONDS: f64 = 0.28;

/// The card that is open, if any, and the drag in progress.
#[derive(Default)]
pub(super) struct CardState {
    /// Whether taps open cards (the compact hub is on).
    pub enabled: bool,
    /// The track the card shows.
    pub id: Option<i64>,
    /// The deck whose cover opened the library: the card offers a big Load
    /// for it above the four.
    pub target: Option<usize>,
    /// Which decks play now (a load onto one may be refused).
    pub playing: [bool; 4],
    /// A load under way: the deck and when the animation began.
    launch: Option<(usize, f64)>,
    covers: std::cell::RefCell<Option<crate::covers::CoverCache>>,
}

impl Browser {
    /// Whether taps on a track open its card.
    pub fn set_cards(&mut self, on: bool) {
        self.touch.card.enabled = on;
        if !on {
            self.touch.card.id = None;
        }
    }

    /// Hides the Next area's bar (its buttons and the matching cards) or
    /// shows it again: the list takes the room.
    pub fn set_matches_bar(&mut self, shown: bool) {
        self.touch.bar_hidden = !shown;
    }

    /// Whether the Next area's bar is shown.
    pub fn matches_bar_shown(&self) -> bool {
        !self.touch.bar_hidden
    }

    /// Whether taps on a track open its card.
    #[cfg(test)]
    pub fn cards_on(&self) -> bool {
        self.touch.card.enabled
    }

    /// The deck a cover tap chose to load into (`None`: the usual card).
    pub fn set_load_target(&mut self, deck: Option<usize>) {
        self.touch.card.target = deck;
    }

    pub(super) fn open_card(&mut self, id: i64) {
        if self.touch.card.enabled {
            self.touch.card.id = Some(id);
        }
    }

    /// The track before (`-1`) or after (`1`) the card's in the list, and the
    /// card moves to it.
    fn turn_card(&mut self, step: isize) -> bool {
        let Some(next) = self.card_neighbour(step) else {
            return false;
        };
        let at = self.view.iter().position(|&v| v == next);
        if let Some(at) = at {
            self.selection.select(at);
        }
        self.scroll_to_selected = true;
        self.touch.card.id = Some(next);
        true
    }

    /// The track `step` places from the card's in the list, if there is one.
    fn card_neighbour(&self, step: isize) -> Option<i64> {
        let id = self.touch.card.id?;
        let at = self.view.iter().position(|&v| v == id)?;
        let next = at
            .checked_add_signed(step)
            .filter(|&n| n < self.view.len())?;
        Some(self.view[next])
    }

    /// Draws the open card over the window and acts on what is done to it.
    pub(super) fn card_ui(
        &mut self,
        ctx: &Context,
        (decks, playing): (usize, [bool; 4]),
        actions: &mut Vec<BrowserAction>,
    ) {
        self.touch.card.playing = playing;
        let Some(id) = self.touch.card.id else { return };
        let Some(row) = self.row(id).cloned() else {
            self.touch.card.id = None;
            return;
        };
        let screen = ctx.content_rect();
        let size = Vec2::new(
            (screen.width() * 0.5).clamp(280.0, 520.0),
            (screen.height() * 0.78).clamp(320.0, 760.0),
        );
        let home = screen.center() - size / 2.0;
        let pitch = size.y + CARD_GAP;
        let drag_id = Id::unique("track-card-drag");
        let offset: Vec2 = ctx.data(|d| d.get_temp(drag_id)).unwrap_or_default();
        let t = theme::get(ctx);
        let now = ctx.input(|i| i.time);
        if let Some((deck, start)) = self.touch.card.launch {
            if now - start >= LAUNCH_SECONDS {
                actions.push(BrowserAction::Load { deck, track: id });
                self.touch.card.id = None;
                self.touch.card.launch = None;
                return;
            }
            ctx.request_repaint();
        }
        let hovered = card_deck((offset.x, offset.y), decks);
        let slide = bubble_slide(ctx, drag_id.with("slide"), offset);
        let pull = (offset.x.abs() / (size.x * 0.7)).clamp(0.0, 1.0);
        let tint = hovered.map(|d| (t.deck(d), pull));
        self.card_scrim(ctx, screen, tint);
        for step in [-1, 1] {
            if let Some(near) = self.card_neighbour(step).and_then(|n| self.row(n).cloned()) {
                let _ = self.card_cover(ctx, &near);
            }
        }
        let area = egui::Area::new(Id::unique("track-card"))
            .order(Order::Tooltip)
            // The card follows the finger past the window's edges (a sweep
            // up or down must be able to leave the screen, as the deck
            // bubbles do); egui would pin an area inside the screen.
            .constrain(false)
            .fixed_pos(home + offset)
            .show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
                ui.painter().rect(
                    rect,
                    16.0,
                    t.surface,
                    egui::Stroke::new(1.0, t.border),
                    egui::StrokeKind::Inside,
                );
                self.card_content(ui, rect, &row);
                let picked = load_buttons(ui, rect, decks, (self.touch.card.target, playing));
                // The cards before and after wait above and below, so they
                // slide in as the finger swipes; their covers are read
                // already, so nothing is slow.
                for step in [-1, 1] {
                    let near = self.card_neighbour(step).and_then(|n| self.row(n).cloned());
                    if let Some(near) = near {
                        let at = rect.translate(Vec2::new(-offset.x, step as f32 * pitch));
                        ui.painter().rect(
                            at,
                            16.0,
                            t.surface,
                            egui::Stroke::new(1.0, t.border),
                            egui::StrokeKind::Inside,
                        );
                        self.card_content(ui, at, &near);
                    }
                }
                (response, picked)
            });
        let (response, mut picked) = area.inner;
        if self.touch.card.launch.is_none() {
            let near = [-1, 1].map(|step| self.card_neighbour(step).is_some());
            picked = picked.or(deck_hints(
                ctx,
                screen,
                (decks, playing),
                (hovered, slide, pitch),
                near,
            ));
        }
        if self.touch.card.launch.is_some() {
            self.launch_glow(ctx, screen);
            return;
        }
        if let Some(deck) = picked {
            self.touch.card.launch = Some((deck, now));
            ctx.request_repaint();
            return;
        }
        self.follow_drag(ctx, &response, drag_id, (offset, decks, pitch, now));
    }

    /// The card follows the finger; let go, it turns, loads or glides home.
    fn follow_drag(
        &mut self,
        ctx: &Context,
        response: &egui::Response,
        drag_id: Id,
        (offset, decks, pitch, now): (Vec2, usize, f32, f64),
    ) {
        if response.dragged() {
            let delta = response.drag_delta();
            ctx.data_mut(|d| d.insert_temp(drag_id, offset + delta));
            ctx.request_repaint();
        } else if response.drag_stopped() {
            let left = self.release_card(offset, decks, (pitch, now));
            ctx.data_mut(|d| d.insert_temp(drag_id, left));
            ctx.request_repaint();
        } else if offset != Vec2::ZERO {
            // Let go: the card glides to its place.
            let dt = ctx.input(|i| i.stable_dt).min(0.05);
            let next = offset * (-14.0 * dt).exp();
            let next = if next.length() < 0.5 {
                Vec2::ZERO
            } else {
                next
            };
            ctx.data_mut(|d| d.insert_temp(drag_id, next));
            ctx.request_repaint();
        }
    }

    /// The card let go at `offset`: where it comes to rest. Over a deck it
    /// starts that load; past the top or bottom it turns to a neighbour.
    fn release_card(&mut self, offset: Vec2, decks: usize, (pitch, now): (f32, f64)) -> Vec2 {
        match card_drop((offset.x, offset.y), decks) {
            CardDrop::Deck(deck) => {
                self.touch.card.launch = Some((deck, now));
                Vec2::ZERO
            }
            CardDrop::Next if self.turn_card(1) => Vec2::new(0.0, offset.y + pitch),
            CardDrop::Previous if self.turn_card(-1) => Vec2::new(0.0, offset.y - pitch),
            _ => offset,
        }
    }

    /// The deck's colour floods the window as the load goes through.
    fn launch_glow(&self, ctx: &Context, screen: Rect) {
        let Some((deck, start)) = self.touch.card.launch else {
            return;
        };
        let spent = ((ctx.input(|i| i.time) - start) / LAUNCH_SECONDS).clamp(0.0, 1.0) as f32;
        let color = theme::get(ctx).deck(deck).gamma_multiply(spent * 0.8);
        ctx.layer_painter(egui::LayerId::new(
            Order::Debug,
            Id::unique("track-card-glow"),
        ))
        .rect_filled(screen, 0.0, color);
    }

    /// A dim layer over the window: a tap on it closes the card.
    fn card_scrim(&mut self, ctx: &Context, screen: Rect, tint: Option<(Color32, f32)>) {
        egui::Area::new(Id::unique("track-card-scrim"))
            .order(Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter()
                    .rect_filled(rect, 0.0, Color32::from_black_alpha(150));
                if let Some((color, pull)) = tint {
                    ui.painter()
                        .rect_filled(rect, 0.0, color.gamma_multiply(pull * 0.55));
                }
                if response.clicked() {
                    self.touch.card.id = None;
                }
            });
    }

    fn card_content(&self, ui: &egui::Ui, rect: Rect, row: &fades_library::TrackRow) {
        let t = theme::get(ui.ctx());
        let painter = ui.painter();
        let side = (rect.width() - 40.0)
            .min(COVER_SIDE)
            .min(rect.height() * 0.5);
        let cover = Rect::from_center_size(
            Pos2::new(rect.center().x, rect.top() + 24.0 + side / 2.0),
            Vec2::splat(side),
        );
        if let Some(texture) = self.card_cover(ui.ctx(), row) {
            painter.image(
                texture,
                cover,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            painter.rect_filled(cover, 10.0, t.well);
            painter.text(
                cover.center(),
                Align2::CENTER_CENTER,
                "♪",
                FontId::proportional(side * 0.4),
                t.well_dim,
            );
        }
        let mut y = cover.bottom() + 18.0;
        let line =
            |painter: &egui::Painter, y: &mut f32, text: &str, font: FontId, color: Color32| {
                let galley = painter.layout(text.to_owned(), font, color, rect.width() - 32.0);
                let height = galley.size().y;
                painter.galley(
                    Pos2::new(rect.center().x - galley.size().x / 2.0, *y),
                    galley,
                    color,
                );
                *y += height + 6.0;
            };
        line(
            painter,
            &mut y,
            &row.title,
            FontId::proportional(Type::DISPLAY),
            t.text,
        );
        line(
            painter,
            &mut y,
            &row.artist,
            FontId::proportional(Type::TITLE),
            t.text_dim,
        );
        if !row.album.is_empty() {
            line(
                painter,
                &mut y,
                &row.album,
                FontId::proportional(Type::BODY),
                t.text_dim,
            );
        }
        let mut facts = Vec::new();
        if let Some(bpm) = row.bpm {
            facts.push(format!("{bpm:.1} BPM"));
        }
        if !row.key_text.is_empty() {
            facts.push(row.key_text.clone());
        }
        if let Some(seconds) = row.duration_s {
            let total = seconds.round() as u64;
            facts.push(format!("{}:{:02}", total / 60, total % 60));
        }
        line(
            painter,
            &mut y,
            &facts.join("   ·   "),
            FontId::monospace(Type::TITLE),
            t.text,
        );
        painter.text(
            Pos2::new(
                rect.center().x,
                rect.bottom()
                    - if self.touch.card.target.is_some() {
                        84.0
                    } else {
                        24.0
                    },
            ),
            Align2::CENTER_CENTER,
            "Tap a deck, or drag the card to a side · swipe up or down for more",
            FontId::proportional(Type::CAPTION),
            t.text_dim,
        );
    }

    /// The pictures the card keeps (for the memory log).
    pub(super) fn card_covers_kept(&self) -> usize {
        self.touch
            .card
            .covers
            .borrow()
            .as_ref()
            .map_or(0, crate::covers::CoverCache::kept)
    }

    fn card_cover(&self, ctx: &Context, row: &fades_library::TrackRow) -> Option<egui::TextureId> {
        let mut covers = self.touch.card.covers.borrow_mut();
        let covers = covers.get_or_insert_with(|| crate::covers::CoverCache::new(ctx, COVER_SIDE));
        covers.get(ctx, row).map(egui::TextureHandle::id)
    }
}

/// How far the deck bubbles have slid. They stand still while the card is
/// dragged toward one of them, and follow it only once the vertical swipe is
/// far enough that letting go would turn the page; then they ease onto the
/// card's offset, and back again when it returns, so nothing jumps.
fn bubble_slide(ctx: &Context, id: Id, offset: Vec2) -> f32 {
    let turning = matches!(
        card_drop((offset.x, offset.y), 4),
        CardDrop::Next | CardDrop::Previous
    );
    let target = if turning { offset.y } else { 0.0 };
    let now: f32 = ctx.data(|d| d.get_temp(id)).unwrap_or(0.0);
    let dt = ctx.input(|i| i.stable_dt).min(0.05);
    let next = now + (target - now) * (1.0 - (-24.0 * dt).exp());
    let next = if (target - next).abs() < 0.5 {
        target
    } else {
        ctx.request_repaint();
        next
    };
    ctx.data_mut(|d| d.insert_temp(id, next));
    next
}

/// The four deck targets at the window's edges, the one the card is over
/// lit in its colour; a playing deck is dimmed and marked.
/// Where deck `deck`'s bubble stands, moved by its card's `slide`.
fn bubble_at(screen: Rect, deck: usize, slide: f32) -> Pos2 {
    let (right, low) = (deck % 2 == 1, deck >= 2);
    let x = if right {
        screen.right() - 70.0
    } else {
        screen.left() + 70.0
    };
    let y = if low {
        screen.center().y + 110.0
    } else {
        screen.center().y - 110.0
    };
    Pos2::new(x, y + slide)
}

/// One deck bubble: its colour, lit while the card is over it.
fn draw_bubble(painter: &egui::Painter, at: Pos2, deck: usize, lit: bool, playing: bool) {
    let color = theme::get(painter.ctx()).deck(deck);
    let fill = if lit {
        color
    } else {
        color.gamma_multiply(0.25)
    };
    painter.circle_filled(at, 46.0, fill);
    if playing {
        // The deck that plays glows, so a load there is a choice.
        let time = painter.ctx().input(|i| i.time);
        let pulse = (0.5 + 0.5 * (time * 3.0).sin()) as f32;
        for (grow, alpha) in [(14.0, 0.10), (8.0, 0.18), (3.0, 0.30)] {
            painter.circle_stroke(
                at,
                46.0 + grow * pulse,
                egui::Stroke::new(4.0, color.gamma_multiply(alpha + 0.25 * pulse)),
            );
        }
        painter.ctx().request_repaint();
    }
    let ink = if lit {
        crate::toolkit::ink::on(color)
    } else {
        crate::toolkit::ink::readable_on(color, crate::toolkit::palette().panel)
    };
    let (name_at, mark) = if playing {
        (
            Pos2::new(at.x, at.y - 8.0),
            Some(Pos2::new(at.x, at.y + 22.0)),
        )
    } else {
        (at, None)
    };
    painter.text(
        name_at,
        Align2::CENTER_CENTER,
        DECK_NAMES[deck],
        FontId::proportional(34.0),
        ink,
    );
    if let Some(mark) = mark {
        painter.text(
            mark,
            Align2::CENTER_CENTER,
            "▶ playing",
            FontId::proportional(Type::CAPTION),
            ink,
        );
    }
}

/// The deck bubbles of the open card, which slide with it (`slide`) only while
/// a swipe up or down is about to turn the page; the neighbouring cards' bubbles wait `pitch` above and
/// below. Returns the deck tapped.
fn deck_hints(
    ctx: &Context,
    screen: Rect,
    (decks, playing): (usize, [bool; 4]),
    (over, slide, pitch): (Option<usize>, f32, f32),
    near: [bool; 2],
) -> Option<usize> {
    let mut picked = None;
    let beside = ctx.layer_painter(egui::LayerId::new(
        Order::Debug,
        Id::unique("track-card-near-hints"),
    ));
    for deck in 0..decks.min(4) {
        for (step, there) in [(-1.0, near[0]), (1.0, near[1])] {
            if there {
                let at = bubble_at(screen, deck, slide + step * pitch);
                if screen.expand(60.0).contains(at) {
                    draw_bubble(&beside, at, deck, false, playing[deck]);
                }
            }
        }
        let at = bubble_at(screen, deck, slide);
        // A button above the card, which is dragged over it.
        let reach = Rect::from_center_size(at, Vec2::splat(92.0));
        let painter = egui::Area::new(Id::unique(("track-card-hint", deck)))
            .order(Order::Debug)
            .fixed_pos(reach.min)
            .show(ctx, |ui| {
                let hit = ui.allocate_rect(reach, Sense::click());
                if hit.clicked() {
                    picked = Some(deck);
                }
                ui.painter().clone()
            })
            .inner;
        draw_bubble(&painter, at, deck, over == Some(deck), playing[deck]);
    }
    picked
}

/// A deck whose cover opened the library gets a big button at the card's
/// foot: a tap loads the track there. A playing deck's button says so.
fn load_buttons(
    ui: &mut egui::Ui,
    card: Rect,
    decks: usize,
    (target, playing): (Option<usize>, [bool; 4]),
) -> Option<usize> {
    let t = theme::get(ui.ctx());
    let decks = decks.clamp(1, 4);
    let mut picked = None;
    if let Some(deck) = target.filter(|&d| d < decks) {
        let rect = Rect::from_min_size(
            Pos2::new(card.left() + 16.0, card.bottom() - 68.0),
            Vec2::new(card.width() - 32.0, 52.0),
        );
        let label = if playing[deck] {
            format!("{} is playing", DECK_NAMES[deck])
        } else {
            format!("Load on {}", DECK_NAMES[deck])
        };
        if ui
            .put(rect, deck_button(&t, &label, deck, 22.0, playing[deck]))
            .clicked()
        {
            picked = Some(deck);
        }
    }
    picked
}

/// A deck's button in its colour, dimmed while the deck plays.
fn deck_button(
    t: &theme::Theme,
    label: &str,
    deck: usize,
    size: f32,
    playing: bool,
) -> egui::Button<'static> {
    let (fill, ink) = if playing {
        (t.decks[deck].gamma_multiply(0.3), t.decks[deck])
    } else {
        (t.decks[deck], t.decks_ink[deck])
    };
    egui::Button::new(egui::RichText::new(label.to_owned()).size(size).color(ink)).fill(fill)
}

#[cfg(test)]
mod tests {
    use super::super::list_ui_tests::{browser, context, frame};
    use super::bubble_at;
    use eframe::egui::{Pos2, Rect, Vec2};

    #[test]
    fn a_decks_bubble_slides_with_its_card() {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 400.0));
        let at = bubble_at(screen, 0, 0.0);
        assert_eq!(bubble_at(screen, 0, 50.0), at + Vec2::new(0.0, 50.0));
        assert_eq!(bubble_at(screen, 1, -30.0).x, screen.right() - 70.0);
    }

    #[test]
    fn a_card_opens_only_on_a_touch_screen_and_turns_through_the_list() {
        let (mut b, ctx) = (browser(), context());
        frame(&mut b, &ctx, vec![]);
        let (first, second) = (b.view[0], b.view[1]);
        b.open_card(first);
        assert_eq!(b.touch.card.id, None);
        b.set_cards(true);
        b.open_card(first);
        assert_eq!(b.touch.card.id, Some(first));
        b.turn_card(1);
        assert_eq!(b.touch.card.id, Some(second));
        b.turn_card(1);
        assert_eq!(b.touch.card.id, Some(second));
        b.turn_card(-1);
        assert_eq!(b.touch.card.id, Some(first));
        frame(&mut b, &ctx, vec![]);
        assert_eq!(b.touch.card.id, Some(first));
        b.set_cards(false);
        assert_eq!(b.touch.card.id, None);
    }

    #[test]
    fn tapping_a_decks_button_on_the_card_loads_the_track_there() {
        use super::super::BrowserAction;
        use eframe::egui::{self, Event, PointerButton};
        let (mut b, ctx) = (browser(), context());
        b.set_cards(true);
        frame(&mut b, &ctx, vec![]);
        let id = b.view[0];
        b.open_card(id);
        // A new area is sized in its first frame and shown from the next.
        frame(&mut b, &ctx, vec![]);
        let texts = frame(&mut b, &ctx, vec![]);
        let (_, rect) = texts
            .iter()
            .find(|(text, rect)| text == "B" && rect.center().x > 1600.0)
            .expect("the card shows a B target");
        let at = rect.center();
        let click = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        let mut actions = Vec::new();
        let input = |(events, time)| egui::RawInput {
            time: Some(time),
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1800.0, 700.0),
            )),
            events,
            ..Default::default()
        };
        // The load runs its animation first: the action comes a moment later.
        for events in [
            (vec![Event::PointerMoved(at), click(true)], 1.0),
            (vec![click(false)], 1.01),
            (vec![], 2.0),
        ] {
            let _ = ctx.run_ui(input(events), |ui| {
                actions.extend(b.ui(ui, (2, [false; 4]), None));
            });
        }
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, BrowserAction::Load { deck: 1, track } if *track == id)),
            "{} actions, none a load into B",
            actions.len()
        );
        assert_eq!(b.touch.card.id, None);
    }

    #[test]
    fn the_card_follows_a_sweep_past_the_edge_of_the_screen() {
        use eframe::egui::{Event, PointerButton, Pos2};
        let (mut b, ctx) = (browser(), context());
        b.set_cards(true);
        frame(&mut b, &ctx, vec![]);
        let id = b.view[0];
        b.open_card(id);
        frame(&mut b, &ctx, vec![]);
        let hint = |texts: &[(String, eframe::egui::Rect)]| {
            texts
                .iter()
                .find(|(text, _)| text.starts_with("Tap a deck"))
                .map(|(_, rect)| rect.center().y)
                .expect("the card shows its hint")
        };
        let rest = hint(&frame(&mut b, &ctx, vec![]));
        let from = Pos2::new(900.0, 350.0);
        let press = Event::PointerButton {
            pos: from,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: eframe::egui::Modifiers::default(),
        };
        frame(&mut b, &ctx, vec![Event::PointerMoved(from), press]);
        let mut y = from.y;
        let mut last = rest;
        for _ in 0..8 {
            y -= 50.0;
            last = hint(&frame(
                &mut b,
                &ctx,
                vec![Event::PointerMoved(Pos2::new(900.0, y))],
            ));
        }
        // The card went up by more than the room the screen leaves above it.
        assert!(rest - last > 300.0, "the card moved {} px", rest - last);
    }

    /// Opens the first track's card and presses on it; returns the finger.
    fn pressed_card() -> (super::Browser, eframe::egui::Context, eframe::egui::Pos2) {
        use eframe::egui::{Event, PointerButton, Pos2};
        let (mut b, ctx) = (browser(), context());
        b.set_cards(true);
        frame(&mut b, &ctx, vec![]);
        let id = b.view[0];
        b.open_card(id);
        for _ in 0..3 {
            frame(&mut b, &ctx, vec![]);
        }
        let from = Pos2::new(900.0, 350.0);
        let press = Event::PointerButton {
            pos: from,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: eframe::egui::Modifiers::default(),
        };
        frame(&mut b, &ctx, vec![Event::PointerMoved(from), press]);
        (b, ctx, from)
    }

    /// Where deck B's bubble stands (the one in view).
    fn bubble_b(texts: &[(String, eframe::egui::Rect)]) -> eframe::egui::Pos2 {
        texts
            .iter()
            .find(|(text, rect)| text == "B" && rect.center().x > 1600.0 && rect.center().y < 450.0)
            .map(|(_, rect)| rect.center())
            .expect("the card shows deck B's bubble")
    }

    /// Moves the finger to `to` over several frames; returns B's bubble.
    fn drag_to(
        b: &mut super::Browser,
        ctx: &eframe::egui::Context,
        from: eframe::egui::Pos2,
        to: eframe::egui::Vec2,
    ) -> eframe::egui::Pos2 {
        use eframe::egui::Event;
        let mut last = bubble_b(&frame(b, ctx, vec![]));
        for step in 1..=10 {
            let at = from + to * (step as f32 / 10.0);
            last = bubble_b(&frame(b, ctx, vec![Event::PointerMoved(at)]));
        }
        for _ in 0..30 {
            last = bubble_b(&frame(b, ctx, vec![]));
        }
        last
    }

    #[test]
    fn the_bubbles_stand_still_while_the_card_is_dragged_toward_one() {
        use eframe::egui::vec2;
        let (mut b, ctx, from) = pressed_card();
        let rest = bubble_b(&frame(&mut b, &ctx, vec![]));
        // Short of the page turn: sideways, and up a little.
        let at = drag_to(&mut b, &ctx, from, vec2(70.0, -60.0));
        assert_eq!(at, rest);
        // Over the bubble: the card is far past the side line, still up.
        let at = drag_to(&mut b, &ctx, from, vec2(300.0, -200.0));
        assert_eq!(at, rest);
    }

    #[test]
    fn the_bubbles_follow_once_the_swipe_is_about_to_turn_the_page() {
        use eframe::egui::vec2;
        let (mut b, ctx, from) = pressed_card();
        let rest = bubble_b(&frame(&mut b, &ctx, vec![]));
        let at = drag_to(&mut b, &ctx, from, vec2(0.0, -200.0));
        assert!(
            (rest.y - at.y - 200.0).abs() < 1.0,
            "moved {}",
            rest.y - at.y
        );
        // Back under the threshold: they return to their places.
        let at = drag_to(&mut b, &ctx, from, vec2(0.0, -40.0));
        assert_eq!(at, rest);
    }

    #[test]
    fn dropping_the_card_on_a_still_bubble_loads_the_track_there() {
        use eframe::egui::{Event, PointerButton, vec2};
        let (mut b, ctx, from) = pressed_card();
        let _ = drag_to(&mut b, &ctx, from, vec2(300.0, -20.0));
        let release = Event::PointerButton {
            pos: from + vec2(300.0, -20.0),
            button: PointerButton::Primary,
            pressed: false,
            modifiers: eframe::egui::Modifiers::default(),
        };
        frame(&mut b, &ctx, vec![release]);
        assert!(matches!(b.touch.card.launch, Some((1, _))));
    }
}
