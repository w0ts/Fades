//! The limits from the scenario grid, and a file from before the grid turned
//! into grid results.

use crate::grid::{Scenario, cost_order, status};
use crate::model::{Capability, CaseSet, ModelWindow, ScenarioResult, StemMode};
use crate::score::{
    Allowed, Env, KeylockQuality, Limits, MIN_HEADROOM_PCT, Reason, STEMS_SHARE, StemModel,
    decks_for_audio, stems_for_audio, stems_for_memory, stems_for_speed,
};

fn cell(decks: u8, stems: StemMode, keylock: KeylockQuality) -> Scenario {
    Scenario {
        decks,
        stems,
        keylock,
    }
}

/// The deck counts a file from before the grid recorded (and a newer file
/// may still hold): the grid itself tests only [`DECK_TIERS`].
const RECORDED_TIERS: [u8; 3] = [1, 2, 4];

/// Whether the saved stem bench says one live-stems deck keeps up: its window
/// fits the share of its hop. No bench: no.
fn one_live_deck_fits(c: &Capability) -> bool {
    c.stem_bench
        .as_ref()
        .is_some_and(|b| b.window_s <= STEMS_SHARE * b.hop_s)
}

/// What a device is taken to do at one deck when no scenario says: plain and
/// offline stems are assumed (a device runs one deck without a test); live
/// stems only when one deck's saved window fits.
fn one_deck_assumed(c: &Capability, stems: StemMode) -> bool {
    stems != StemMode::Realtime || one_live_deck_fits(c)
}

/// The most decks (of 4, 2, 1) whose scenario passes, and the scenario just
/// above it that failed (for the reason). One deck has no scenario of its own:
/// a recorded result for it counts, else [`one_deck_assumed`]; 0 when not even
/// one deck works.
fn largest_passing(
    c: &Capability,
    stems: StemMode,
    keylock: KeylockQuality,
) -> (u8, Option<Scenario>) {
    let mut failed = None;
    for decks in RECORDED_TIERS.into_iter().rev() {
        let s = cell(decks, stems, keylock);
        let known = status(&c.scenarios, s);
        if known == Some(true) || (known.is_none() && decks == 1 && one_deck_assumed(c, stems)) {
            return (decks, failed);
        }
        if known.is_some() || decks != 1 {
            failed = Some(s);
        }
    }
    (0, failed)
}

fn failure_reason(c: &Capability, s: Scenario) -> Reason {
    let found = c.scenarios.iter().find(|r| r.scenario() == s);
    Reason::ScenarioFailed {
        scenario: s,
        headroom_pct: found.map_or(0.0, |r| r.headroom_pct),
        dropouts: found.map_or(0, |r| r.dropouts),
    }
}

/// Three decks have no scenario of their own: with two decks passing, three
/// when three windows still fit the share of the hop (the window of the
/// 4-deck realtime run, the slower, safe measure).
fn three_decks_fit(c: &Capability, keylock: KeylockQuality) -> bool {
    let four = cell(4, StemMode::Realtime, keylock);
    // The audio held at four decks (what failed is the windows' time), and
    // three windows fit.
    c.scenarios
        .iter()
        .rev()
        .find(|r| r.scenario() == four)
        .is_some_and(|r| {
            r.headroom_pct >= MIN_HEADROOM_PCT
                && r.dropouts == 0
                && r.window_s.is_some_and(|w| w * 3.0 <= STEMS_SHARE * c.hop_s)
        })
}

fn live_decks(c: &Capability, keylock: KeylockQuality, reasons: &mut Vec<Reason>) -> u8 {
    let (rt, failed) = largest_passing(c, StemMode::Realtime, keylock);
    if let Some(s) = failed {
        reasons.push(failure_reason(c, s));
    }
    if rt == 2 && three_decks_fit(c, keylock) {
        3
    } else {
        rt
    }
}

fn allowed_for(c: &Capability, env: Env, keylock: KeylockQuality) -> (Limits, Allowed) {
    let mut reasons = Vec::new();
    let (plain, failed) = largest_passing(c, StemMode::None, keylock);
    if let Some(s) = failed {
        reasons.push(failure_reason(c, s));
    }
    let max_decks = plain.max(1);
    let live = live_decks(c, keylock, &mut reasons);
    let live = stems_for_memory(c, env, live, &mut reasons);
    let stem_model = match (live, c.quality) {
        (0, _) => StemModel::Off,
        (_, ModelWindow::Long) => StemModel::Long,
        (_, ModelWindow::Short) => StemModel::Short,
    };
    let allowed = Allowed {
        max_decks,
        live_stems_decks: live,
        stem_model,
    };
    let limits = Limits {
        max_decks,
        live_stems_decks: live,
        stem_model,
        keylock: None,
        light: Limits::none().light,
        fine: None,
        reasons,
    };
    (limits, allowed)
}

/// Fine only when every scenario that Fast passes also passes on Fine.
fn fine_loses_nothing(c: &Capability) -> bool {
    cost_order()
        .into_iter()
        .filter(|s| s.keylock == KeylockQuality::Light)
        .filter(|s| status(&c.scenarios, *s) == Some(true))
        .all(|s| {
            let fine = Scenario {
                keylock: KeylockQuality::Fine,
                ..s
            };
            status(&c.scenarios, fine) == Some(true)
        })
}

/// The limits the grid's results give (the result has scenarios). Unknown
/// scenarios count as not passed.
pub(crate) fn grid_limits(c: &Capability, env: Env) -> Limits {
    let (light_l, light) = allowed_for(c, env, KeylockQuality::Light);
    let fine_measured = c
        .scenarios
        .iter()
        .any(|r| r.keylock == KeylockQuality::Fine);
    if !fine_measured {
        return Limits {
            keylock: None,
            light,
            ..light_l
        };
    }
    let (fine_l, fine) = allowed_for(c, env, KeylockQuality::Fine);
    let pick_fine = fine_loses_nothing(c);
    let mut chosen = if pick_fine { fine_l } else { light_l };
    if !pick_fine {
        chosen.reasons.push(Reason::FineKeylockLess);
    }
    chosen.keylock = Some(if pick_fine {
        KeylockQuality::Fine
    } else {
        KeylockQuality::Light
    });
    chosen.light = light;
    chosen.fine = Some(fine);
    chosen
}

/// The decks that can play stem files (offline stems) with the chosen
/// keylock, capped by memory like the live stems. A file from before the grid
/// has the audio cases with stems mixed in.
pub fn offline_stems_decks(c: &Capability, env: Env) -> u8 {
    let keylock = crate::score::pick_keylock(c, env).unwrap_or(KeylockQuality::Light);
    let decks = if c.scenarios.is_empty() {
        let view = view_of(c, keylock);
        stems_for_audio(&view, &mut Vec::new())
    } else {
        largest_passing(c, StemMode::Offline, keylock).0
    };
    stems_for_memory(c, env, decks, &mut Vec::new())
}

fn view_of(c: &Capability, keylock: KeylockQuality) -> Capability {
    match keylock {
        KeylockQuality::Fine if c.audio.fine.measured() => Capability {
            audio: c.audio.with_set(&c.audio.fine),
            ..c.clone()
        },
        _ => c.clone(),
    }
}

fn result(
    s: Scenario,
    passed: bool,
    set: &CaseSet,
    window_s: Option<f32>,
    worst_ms: f32,
) -> ScenarioResult {
    let (headroom, dropouts) = match (s.decks, s.stems) {
        (4, StemMode::None) => (set.headroom_pct_4, set.dropouts_4),
        (4, _) => (set.headroom_pct_4s, set.dropouts_4s),
        (_, StemMode::None) => (set.headroom_pct_2, set.dropouts_2),
        (_, _) => (set.headroom_pct_2s, set.dropouts_2s),
    };
    ScenarioResult {
        decks: s.decks,
        stems: s.stems,
        keylock: s.keylock,
        passed,
        headroom_pct: headroom.unwrap_or(if passed { MIN_HEADROOM_PCT } else { 0.0 }),
        dropouts,
        worst_ms,
        window_s,
        ..ScenarioResult::default()
    }
}

/// One tier ladder (4, 2, 1) as results: the decks up to `allowed` pass, the
/// dearer ones fail.
fn ladder(
    keylock: KeylockQuality,
    stems: StemMode,
    allowed: u8,
    set: &CaseSet,
    windows: [Option<f32>; 3],
    worst_ms: f32,
) -> Vec<ScenarioResult> {
    RECORDED_TIERS
        .into_iter()
        .rev()
        .map(|d| {
            let w = windows[match d {
                4 => 2,
                2 => 1,
                _ => 0,
            }];
            result(cell(d, stems, keylock), d <= allowed, set, w, worst_ms)
        })
        .collect()
}

/// A file from before the grid as grid results, so that the grid's rules give
/// the same limits (decks, offline and live stems): one ladder of plain decks,
/// one of decks playing stem files and one of live stems, for each keylock
/// that was measured. The three-deck live tier is kept by giving the 4-deck
/// live result its window only then. Cases not measured at all give no result.
pub fn legacy_to_grid(c: &Capability) -> Vec<ScenarioResult> {
    let mut out = Vec::new();
    let sets = [
        (KeylockQuality::Light, c.audio.light_set()),
        (KeylockQuality::Fine, c.audio.fine),
    ];
    for (keylock, set) in sets {
        if !set.measured() {
            continue;
        }
        let view = view_of(c, keylock);
        let none = decks_for_audio(&view, &mut Vec::new());
        let offline = stems_for_audio(&view, &mut Vec::new());
        let speed = stems_for_speed(&view, &mut Vec::new());
        let live = speed.min(offline);
        let worst = if keylock == KeylockQuality::Light {
            c.audio.worst_ms_4
        } else {
            0.0
        };
        let w = c.stems.window_s;
        let live_windows = [w[0], w[1], if live == 3 { w[2] } else { None }];
        out.extend(ladder(
            keylock,
            StemMode::None,
            none,
            &set,
            [None; 3],
            worst,
        ));
        out.extend(ladder(
            keylock,
            StemMode::Offline,
            offline,
            &set,
            [None; 3],
            worst,
        ));
        let mut realtime = ladder(keylock, StemMode::Realtime, live, &set, live_windows, worst);
        if live == 3 {
            // The audio held at four decks: the windows' time is what failed.
            for r in realtime.iter_mut().filter(|r| r.decks == 4) {
                r.headroom_pct = r.headroom_pct.max(MIN_HEADROOM_PCT);
            }
        }
        out.extend(realtime);
    }
    out
}

#[cfg(test)]
mod tests;
