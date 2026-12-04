//! The Track Editor's deck (`EDITOR`): a channel of its own, the clock like
//! any deck, its click, and nothing changed for the player decks while it
//! is silent.

use std::sync::Arc;

use super::*;

const RATE: u32 = 48_000;
const BLOCK: usize = 256;

fn track(value: f32) -> Arc<Track> {
    Arc::new(Track::from_stereo(
        RATE,
        [value, -value].repeat(RATE as usize * 4),
    ))
}

fn send(controller: &mut Controller, commands: impl IntoIterator<Item = Command>) {
    for command in commands {
        controller.send(command).unwrap();
    }
}

fn plain_master(controller: &mut Controller) {
    send(
        controller,
        [
            Command::Mixer(MixerCommand::MasterVolume(1.0)),
            Command::Mixer(MixerCommand::Limiter(false)),
            Command::Mixer(MixerCommand::Headroom(0.0)),
        ],
    );
}

fn play(controller: &mut Controller, deck: usize, track: Arc<Track>, bpm: f64) {
    send(
        controller,
        [
            Command::Deck(deck, DeckCommand::Load(track)),
            Command::Deck(deck, DeckCommand::SetGrid(Some(Grid::new(bpm, 0.0)))),
            Command::Deck(deck, DeckCommand::Play),
        ],
    );
}

/// Renders `blocks` blocks of four channels (master, then the cue).
fn render(renderer: &mut Renderer, blocks: usize) -> Vec<f32> {
    let mut all = Vec::new();
    let mut out = vec![0.0f32; 4 * BLOCK];
    for _ in 0..blocks {
        renderer.render(&mut out, 4, Some((2, 3)));
        all.extend_from_slice(&out);
    }
    all
}

#[test]
fn the_editor_deck_plays_through_its_own_channel() {
    let (mut renderer, mut controller) = channel(RATE);
    plain_master(&mut controller);
    play(&mut controller, EDITOR, track(0.5), 120.0);
    send(
        &mut controller,
        [Command::Mixer(MixerCommand::Cue(EDITOR, true))],
    );
    let out = render(&mut renderer, 20);
    let last = &out[out.len() - 4..];
    assert!((last[0] - 0.5).abs() < 0.01, "on the master: {last:?}");
    assert!(last[2].abs() > 0.01, "and in the headphones: {last:?}");
    let state = controller.state();
    assert!(state.decks[EDITOR].playing);
    assert!(state.mixer.channel_peaks[EDITOR] > 0.4);
    assert!(state.decks[..DECKS].iter().all(|d| !d.loaded));
    send(
        &mut controller,
        [Command::Mixer(MixerCommand::Fader(EDITOR, 0.0))],
    );
    let out = render(&mut renderer, 20);
    let last = &out[out.len() - 4..];
    assert!(last[0].abs() < 1e-3, "its fader closes it: {last:?}");
}

#[test]
fn the_editor_deck_leads_and_follows_the_clock_like_any_deck() {
    let (mut renderer, mut controller) = channel(RATE);
    play(&mut controller, EDITOR, track(0.1), 126.0);
    render(&mut renderer, 4);
    assert_eq!(controller.state().sync.master, Some(EDITOR));
    assert!((controller.state().sync.clock_bpm - 126.0).abs() < 1e-6);
    play(&mut controller, 0, track(0.1), 120.0);
    send(
        &mut controller,
        [
            Command::Sync(SyncCommand::SetMaster(Some(0))),
            Command::Sync(SyncCommand::SetSync(EDITOR, true)),
        ],
    );
    render(&mut renderer, 40);
    let state = controller.state();
    assert_eq!(state.sync.master, Some(0));
    let bpm = state.decks[EDITOR].effective_bpm().unwrap();
    assert!((bpm - 120.0).abs() < 0.5, "the editor deck follows: {bpm}");
}

#[test]
fn a_silent_editor_deck_changes_nothing_for_the_player_decks() {
    let setup = |with_editor: bool| {
        let (mut renderer, mut controller) = channel(RATE);
        for deck in 0..2 {
            play(&mut controller, deck, track(0.3), 120.0 + deck as f64);
            send(
                &mut controller,
                [
                    Command::Mixer(MixerCommand::Eq(deck, Band::Low, 0.2)),
                    Command::Mixer(MixerCommand::Filter(deck, 0.3)),
                    Command::Mixer(MixerCommand::Cue(deck, true)),
                    Command::Sync(SyncCommand::SetSync(1, true)),
                ],
            );
        }
        if with_editor {
            // Loaded, its strip running, but stopped: silence.
            send(
                &mut controller,
                [
                    Command::Deck(EDITOR, DeckCommand::Load(track(0.3))),
                    Command::Mixer(MixerCommand::Cue(EDITOR, true)),
                    Command::EditorClick(Some(ClickSound::Rim)),
                ],
            );
        }
        render(&mut renderer, 60)
    };
    let without = setup(false);
    let with = setup(true);
    assert!(without.iter().any(|x| x.abs() > 0.1));
    assert!(
        without
            .iter()
            .zip(&with)
            .all(|(a, b)| a.to_bits() == b.to_bits()),
        "bit for bit"
    );
}

#[test]
fn the_click_lands_on_the_editor_decks_beats_in_its_channel() {
    let (mut renderer, mut controller) = channel(RATE);
    plain_master(&mut controller);
    // 120 BPM: beat 1 at 0.5 s, frame 24 000.
    play(&mut controller, EDITOR, track(0.0), 120.0);
    send(
        &mut controller,
        [Command::EditorClick(Some(ClickSound::Kick))],
    );
    let out = render(&mut renderer, 110);
    let master: Vec<f32> = out.chunks(4).map(|f| f[0]).collect();
    let first = master.iter().position(|x| x.abs() > 0.0).unwrap();
    assert!(first.abs_diff(24_000) <= 1, "first click at frame {first}");
    assert_eq!(
        controller.state().editor_click,
        Some(ClickSound::Kick),
        "the state tells the sound"
    );
    send(
        &mut controller,
        [Command::Mixer(MixerCommand::Fader(EDITOR, 0.0))],
    );
    let out = render(&mut renderer, 110);
    assert!(
        out.chunks(4).skip(4_800).all(|f| f[0].abs() < 1e-3),
        "the fader takes the click along"
    );
}

#[test]
fn an_external_mixer_hears_the_editor_deck_on_the_preview_pair() {
    let (mut renderer, mut controller) = channel(RATE);
    play(&mut controller, EDITOR, track(0.5), 120.0);
    let pairs = ExternalOutputs {
        preview: Some((2, 3)),
        ..ExternalOutputs::default()
    };
    send(
        &mut controller,
        [
            Command::Outputs(Outputs::External(pairs)),
            Command::Mixer(MixerCommand::MasterVolume(1.0)),
        ],
    );
    let mut out = vec![0.0f32; 4 * 4_800];
    renderer.render(&mut out, 4, None);
    let last = &out[out.len() - 4..];
    assert!(last[2].abs() > 0.1, "{last:?}");
}
