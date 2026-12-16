use eframe::egui::{self, Color32, Ui, vec2};
use fades_engine::{Command, EngineState, MAX_CLOCK_BPM, MIN_CLOCK_BPM, SyncCommand};

use crate::App;

const TEMPO_EPSILON: f64 = 1e-4;
/// How far (in beats) the session may drift from a leading master deck before
/// Fades moves the session's beat grid back onto the deck.
const PHASE_PUSH_BEATS: f64 = 0.01;
/// The bar shared with the session, in beats.
const LINK_QUANTUM: f64 = 4.0;

pub(crate) fn label(peers: usize) -> String {
    match peers {
        0 => "LINK".into(),
        1 => "1 LINK".into(),
        n => format!("{n} LINKS"),
    }
}

/// Where Link sends its discovery to: each connected device's LAN address
/// at Link's unicast port.
pub(crate) fn link_addresses(ips: &[std::net::IpAddr]) -> Vec<std::net::SocketAddr> {
    ips.iter()
        .map(|ip| std::net::SocketAddr::new(*ip, fades_link::net::UNICAST_PORT))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum TempoMove {
    ToClock(f64),
    ToSession(f64),
}

/// Whether the session's beat phase has drifted from Fades' clock enough to
/// move it back. Both phases are fractions of a beat.
pub(crate) fn needs_phase_push(clock_phase: f64, session_phase: f64) -> bool {
    let gap = (clock_phase - session_phase).rem_euclid(1.0);
    gap.min(1.0 - gap) > PHASE_PUSH_BEATS
}

/// How Fades' tempo and the Link session's tempo meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Join {
    /// Tempo changes are shared both ways.
    Shared,
    /// Fades joined to lead: its tempo goes to the session until the
    /// session has it.
    Claiming,
}

/// While Fades leads a session it has just joined: its tempo goes to the
/// session, whatever the session says.
pub(crate) fn lead_move(clock: f64, session: f64) -> Option<TempoMove> {
    ((clock - session).abs() > TEMPO_EPSILON).then_some(TempoMove::ToSession(clock))
}

/// The claim ends once another app is in the session and has Fades'
/// tempo; from then on tempo changes are shared as usual.
pub(crate) fn claim_done(clock: f64, session: f64, peers: usize) -> bool {
    peers > 0 && (clock - session).abs() <= TEMPO_EPSILON
}

pub(crate) fn tempo_move(
    clock: f64,
    session: f64,
    last_session: f64,
    peers: usize,
) -> Option<TempoMove> {
    if (clock - session).abs() <= TEMPO_EPSILON {
        return None;
    }
    if (session - last_session).abs() > TEMPO_EPSILON && peers > 0 {
        return (MIN_CLOCK_BPM..=MAX_CLOCK_BPM)
            .contains(&session)
            .then_some(TempoMove::ToClock(session));
    }
    Some(TempoMove::ToSession(clock))
}

impl App {
    pub(crate) fn set_link(&mut self, on: bool) {
        log::info!(
            "link: {} (lead {})",
            if on { "switched on" } else { "switched off" },
            self.settings.link_lead
        );
        self.link.enable(on);
        self.link_tempo = 0.0;
        self.link_join = if on && self.settings.link_lead {
            Join::Claiming
        } else {
            Join::Shared
        };
        self.outbox.push(Command::Sync(SyncCommand::SetLink(on)));
        if on {
            self.outbox
                .push(Command::Sync(SyncCommand::SetExternal(false)));
        } else {
            self.outbox.push(Command::LinkTimeline(None));
        }
    }

    pub(super) fn tick_link(&mut self, ctx: &egui::Context, state: &EngineState) {
        let starts = state.silent_start.count;
        let started = starts != std::mem::replace(&mut self.link_start, starts) && starts != 0;
        if !self.link.enabled() {
            self.link_peers = 0;
            return;
        }
        self.link
            .set_peers(link_addresses(&self.sync.borrow().link_peers()));
        let session = self.link.tempo();
        let peers = self.link.num_peers();
        // The LINK button shows the count; no notice.
        if self.link_peers != peers {
            log::info!("link: {peers} peer(s) in the session, tempo {session:.2}");
        }
        self.link_peers = peers;
        let clock = state.sync.clock_bpm;
        let mv = if self.link_join == Join::Claiming {
            if claim_done(clock, session, peers) {
                self.link_join = Join::Shared;
            }
            lead_move(clock, session)
        } else {
            tempo_move(clock, session, self.link_tempo, peers)
        };
        match mv {
            Some(TempoMove::ToClock(bpm)) => {
                log::info!("link: adopted the session's tempo {bpm:.2} (clock was {clock:.2})");
                self.clock_bpm = bpm;
                self.outbox
                    .push(Command::Sync(SyncCommand::SetSessionBpm(bpm)));
            }
            Some(TempoMove::ToSession(bpm)) => {
                self.link.set_tempo(bpm, fades_link::host_micros());
            }
            None => {}
        }
        if !(started && self.lead_link_bar(state)) {
            self.lead_link_phase(state);
        }
        self.link_tempo = self.link.tempo();
        self.outbox
            .push(Command::LinkTimeline(Some(self.link.capture().0)));
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }

    /// Playback started here after silence, with Fades leading Link (M) and
    /// a master deck playing: the session's bar moves onto the track's, and
    /// the peers with it. Says whether it did.
    pub(super) fn lead_link_bar(&self, state: &EngineState) -> bool {
        let lead = self.settings.link_lead && state.sync.leading;
        let Some(time) = state.link_clock_us.filter(|_| lead) else {
            return false;
        };
        let beat = state.sync.clock_beat + state.silent_start.bar_shift;
        log::info!("link: the session's bar moves onto the starting track's");
        self.link.force_beat_at_time(beat, time, LINK_QUANTUM);
        true
    }

    /// A playing master deck sets the session's beat: when the session drifts
    /// from the clock it leads, the session's grid is moved onto it.
    fn lead_link_phase(&self, state: &EngineState) {
        let Some(time) = state.link_clock_us.filter(|_| state.sync.leading) else {
            return;
        };
        let beat = state.sync.clock_beat;
        if needs_phase_push(beat.rem_euclid(1.0), self.link.phase_at_time(time, 1.0)) {
            self.link.force_beat_at_time(beat, time, 1.0);
        }
    }

    /// LINK as the chain icon, with the number of peers after it, and the
    /// lead / follow switch on its right.
    pub(super) fn link_toggles(&mut self, ui: &mut Ui, accent: Color32) {
        let on = self.link.enabled();
        let lead = self.settings.link_lead;
        let peers = if on { self.link.num_peers() } else { 0 };
        // Three states in one button: off, lead (M), follow (F), then the
        // peers there are.
        let mut text = String::new();
        if on {
            text.push(if lead { 'M' } else { 'F' });
        }
        if peers > 0 {
            // Peers are counted only while Link is on: M or F comes first.
            text.push(' ');
            text.push_str(&peers.min(99).to_string());
        }
        let link = crate::toolkit::Button::icon_text(crate::toolkit::Icon::Link, &text)
            .lit(on)
            .color(accent)
            .size(vec2(LINK_WIDTH, 22.0));
        let hint = format!(
            "{} · {}",
            label(peers),
            crate::i18n::tr(if !on {
                "Link: shares tempo and beat phase with other apps on the network. Click: \
                 start it as the lead"
            } else if lead {
                "Link lead (M): Fades keeps its tempo and sets it on the session. Click: follow"
            } else {
                "Link follow (F): Fades takes the session's tempo. Click: switch Link off"
            }),
        );
        if ui.add(link).on_hover_text(hint).clicked() {
            match (on, lead) {
                (false, _) => {
                    self.settings.link_lead = true;
                    self.set_link(true);
                }
                (true, true) => self.settings.link_lead = false,
                (true, false) => self.set_link(false),
            }
        }
    }

    /// The beat phase of the Link session, under LINK while it is on.
    pub(super) fn link_phase(&self, ui: &mut Ui, accent: Color32) {
        if !self.link.enabled() {
            return;
        }
        let phase = self
            .link
            .phase_at_time(fades_link::host_micros(), LINK_QUANTUM)
            / LINK_QUANTUM;
        let (rect, _) = ui.allocate_exact_size(vec2(LINK_WIDTH, 3.0), egui::Sense::hover());
        let t = crate::theme::get(ui.ctx());
        ui.painter().rect_filled(rect, 1.0, t.well);
        let mut fill = rect;
        fill.set_width(rect.width() * phase as f32);
        ui.painter().rect_filled(fill, 1.0, accent);
    }
}

/// LINK's width: the chain, M or F and two digits of peers.
const LINK_WIDTH: f32 = 58.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peers_are_sent_to_at_links_unicast_port() {
        let ips = ["192.168.1.9".parse().unwrap(), "fe80::7".parse().unwrap()];
        let shown: Vec<String> = link_addresses(&ips)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(shown, ["192.168.1.9:20809", "[fe80::7]:20809"]);
        assert_eq!(link_addresses(&[]), []);
    }

    #[test]
    fn labels_count_the_peers() {
        assert_eq!(label(0), "LINK");
        assert_eq!(label(1), "1 LINK");
        assert_eq!(label(3), "3 LINKS");
    }

    #[test]
    fn the_phase_is_pushed_only_past_the_tolerance_and_across_the_beat() {
        assert!(!needs_phase_push(0.5, 0.5));
        assert!(!needs_phase_push(0.505, 0.5));
        assert!(needs_phase_push(0.52, 0.5));
        assert!(!needs_phase_push(0.995, 0.002));
        assert!(needs_phase_push(0.95, 0.05));
    }

    #[test]
    fn a_master_whose_tempo_changes_gives_the_session_each_tempo_as_it_is() {
        // A ramp from 120 to 130 and a step to 128, as the clock follows a
        // master deck's tempo map: no glide, no rounding.
        let ramp = (0..=64).map(|k| 120.0 + 10.0 * f64::from(k) / 64.0);
        let mut session = 120.0;
        for clock in ramp.chain([128.0, 128.0]) {
            match tempo_move(clock, session, session, 2) {
                Some(TempoMove::ToSession(bpm)) => {
                    assert_eq!(bpm.to_bits(), clock.to_bits());
                    session = bpm;
                }
                None => assert!((clock - session).abs() <= TEMPO_EPSILON),
                other => panic!("{other:?} for {clock}"),
            }
            assert_eq!(session.to_bits(), clock.to_bits());
        }
    }

    #[test]
    fn the_session_wins_only_when_it_moved_with_peers() {
        assert_eq!(tempo_move(120.0, 120.0, 0.0, 1), None);
        assert_eq!(
            lead_move(120.0, 128.0),
            Some(TempoMove::ToSession(120.0)),
            "lead keeps ours"
        );
        assert_eq!(lead_move(120.0, 120.0), None);
        assert!(
            !claim_done(120.0, 120.0, 0),
            "alone: still waiting for others"
        );
        assert!(!claim_done(120.0, 128.0, 1), "session not ours yet");
        assert!(claim_done(120.0, 120.0, 1));
        assert_eq!(
            tempo_move(120.0, 128.0, 0.0, 1),
            Some(TempoMove::ToClock(128.0))
        );
        assert_eq!(
            tempo_move(120.0, 128.0, 0.0, 0),
            Some(TempoMove::ToSession(120.0))
        );
        assert_eq!(
            tempo_move(124.0, 128.0, 128.0, 2),
            Some(TempoMove::ToSession(124.0))
        );
        assert_eq!(tempo_move(120.0, 500.0, 0.0, 1), None);
    }
}
