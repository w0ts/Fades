use fades_control::{MoveMode, MoveSize};
use fades_engine::{DeckCommand, LoopEdge};

pub fn command(mode: MoveMode, size: MoveSize, steps: i32, loop_beats: f64) -> Option<DeckCommand> {
    if steps == 0 {
        return None;
    }
    let edge = match mode {
        MoveMode::BeatJump => {
            let size = if size == MoveSize::LOOP {
                MoveSize::of_loop(loop_beats)
            } else {
                size
            };
            return Some(DeckCommand::BeatJump {
                beats: size.beats()? * f64::from(steps),
                stay_in_loop: size.is_fine(),
            });
        }
        MoveMode::Loop => LoopEdge::Both,
        MoveMode::LoopIn => LoopEdge::In,
        MoveMode::LoopOut => LoopEdge::Out,
    };
    Some(DeckCommand::MoveLoop {
        edge,
        beats: size.beats(),
        steps,
    })
}

/// A pad of the move pad mode, `beats` long (back below zero): the loop
/// playing moves by that much, else the playhead does.
pub fn pad_move(beats: f64, looping: bool) -> Option<DeckCommand> {
    if beats == 0.0 || !beats.is_finite() {
        return None;
    }
    let size = MoveSize::of_loop(beats.abs());
    let steps = if beats < 0.0 { -1 } else { 1 };
    let mode = if looping {
        MoveMode::Loop
    } else {
        MoveMode::BeatJump
    };
    command(mode, size, steps, beats.abs())
}

pub fn is_fine_jump(beats: f64) -> bool {
    MoveSize::FINE
        .beats()
        .is_some_and(|fine| beats.abs() <= fine + 1e-12)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jump(command: Option<DeckCommand>) -> Option<(f64, bool)> {
        match command? {
            DeckCommand::BeatJump {
                beats,
                stay_in_loop,
            } => Some((beats, stay_in_loop)),
            _ => None,
        }
    }

    #[test]
    fn a_move_pad_moves_the_playhead_or_the_loop_playing_by_its_step() {
        assert_eq!(jump(pad_move(-0.25, false)), Some((-0.25, false)));
        assert_eq!(
            jump(pad_move(1.0 / 32.0, false)),
            Some((1.0 / 32.0, true)),
            "the finest step stays in a loop"
        );
        let moved = |c| match c {
            Some(DeckCommand::MoveLoop {
                edge: LoopEdge::Both,
                beats,
                steps,
            }) => Some((beats, steps)),
            _ => None,
        };
        assert_eq!(
            moved(pad_move(1.0 / 16.0, true)),
            Some((Some(1.0 / 16.0), 1))
        );
        assert_eq!(moved(pad_move(-0.125, true)), Some((Some(0.125), -1)));
        assert!(pad_move(0.0, true).is_none());
    }

    #[test]
    fn beatjump_uses_the_size_or_the_loop_size() {
        let four = MoveSize::of_loop(4.0);
        assert_eq!(
            jump(command(MoveMode::BeatJump, four, -2, 1.0)),
            Some((-8.0, false))
        );
        assert_eq!(
            jump(command(MoveMode::BeatJump, MoveSize::LOOP, 1, 0.5)),
            Some((0.5, false))
        );
        assert_eq!(
            jump(command(MoveMode::BeatJump, MoveSize::FINE, 1, 4.0)),
            Some((1.0 / 32.0, true))
        );
        assert!(command(MoveMode::BeatJump, four, 0, 4.0).is_none());
    }

    #[test]
    fn loop_modes_move_the_ends() {
        assert!(matches!(
            command(MoveMode::LoopOut, MoveSize::LOOP, -1, 4.0),
            Some(DeckCommand::MoveLoop {
                edge: LoopEdge::Out,
                beats: None,
                steps: -1
            })
        ));
        assert!(matches!(
            command(MoveMode::Loop, MoveSize::FINE, 3, 4.0),
            Some(DeckCommand::MoveLoop {
                edge: LoopEdge::Both,
                beats: Some(_),
                steps: 3
            })
        ));
    }

    #[test]
    fn fine_jumps() {
        assert!(is_fine_jump(-1.0 / 32.0) && is_fine_jump(1.0 / 320.0));
        assert!(!is_fine_jump(1.0 / 16.0));
    }
}
