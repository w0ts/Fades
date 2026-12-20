//! Offers the bridge box firmware when a board shows up (desktop only, the
//! loader is out of reach on iOS): an update for a box with older firmware,
//! an install for a Teensy 4.1 or a board waiting in its loader. Never
//! without the user's yes: the board may be meant for something else.
//! "Not now" holds until the box or board goes away; a question whose board or
//! box went away (or was brought up to date) goes away with it.

use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use eframe::egui::Context;
use fades_control::tunnel::boards::{self, Board};
use fades_control::tunnel::firmware::{self, BUNDLED_VERSION, Offer};

use crate::App;
use crate::bridge_box::{self, Install};
use crate::i18n::tr;
use crate::toolkit::Space;
use crate::toolkit::popup::{self, Answer, Popup};

const BOARD_CHECK: Duration = Duration::from_secs(2);
/// After an install, the restarting box and its loader may still be listed
/// for a scan or two: nothing is offered meanwhile.
const AFTER_INSTALL: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Proposal {
    Update([u8; 3]),
    Install(Board),
}

/// What the user said "not now" to, while it stays plugged in.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Declined {
    update: bool,
    boards: Vec<Board>,
}

impl Declined {
    /// Forgets what is no longer plugged in, so plugging it in asks again.
    fn forget_gone(&mut self, on_box: Option<[u8; 3]>, boards: &[Board]) {
        if on_box.is_none() {
            self.update = false;
        }
        self.boards.retain(|b| boards.contains(b));
    }

    fn decline(&mut self, proposal: Proposal) {
        match proposal {
            Proposal::Update(_) => self.update = true,
            Proposal::Install(board) => self.boards.push(board),
        }
    }
}

fn propose(
    on_box: Option<[u8; 3]>,
    boards: &[Board],
    declined: &Declined,
    installing: bool,
) -> Option<Proposal> {
    if installing {
        return None;
    }
    if let Some(v) = on_box
        && firmware::offer(v) == Offer::Update
        && !declined.update
    {
        return Some(Proposal::Update(v));
    }
    boards
        .iter()
        .find(|b| !declined.boards.contains(b))
        .map(|b| Proposal::Install(*b))
}

/// Whether what a question asks about is still there: a board that left its
/// loader (another tool flashing it, say) or a box brought up to date takes
/// its question away.
fn still_stands(proposal: Proposal, on_box: Option<[u8; 3]>, boards: &[Board]) -> bool {
    match proposal {
        Proposal::Update(_) => on_box.is_some_and(|v| firmware::offer(v) == Offer::Update),
        Proposal::Install(board) => boards.contains(&board),
    }
}

#[derive(Debug, Default)]
pub(crate) struct BridgeOffer {
    scan: Option<Receiver<Vec<Board>>>,
    boards: Vec<Board>,
    declined: Declined,
    asking: Option<Proposal>,
    /// The install the question started: its progress shows in it.
    started: bool,
    was_installing: bool,
    quiet_until: Option<Instant>,
}

impl BridgeOffer {
    /// Never looks at the USB devices: the tests' app, which must not touch
    /// the machine's own (hundreds of scans at once break the USB library).
    #[cfg(test)]
    pub(crate) fn detached() -> Self {
        let (_, none) = mpsc::channel();
        Self {
            scan: Some(none),
            ..Self::default()
        }
    }
}

/// Lists the boards on a thread of its own, every `BOARD_CHECK`; the
/// thread ends with the receiver.
fn start_scan(ctx: Context) -> Receiver<Vec<Board>> {
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("board-scan".into())
        .spawn(move || {
            loop {
                if tx.send(boards::plugged_in()).is_err() {
                    return;
                }
                ctx.request_repaint();
                std::thread::sleep(BOARD_CHECK);
            }
        });
    if let Err(e) = spawned {
        log::warn!("cannot start the board scan: {e}");
    }
    rx
}

impl App {
    pub(crate) fn offer_bridge_firmware(&mut self, ctx: &Context) {
        // The setup fills the window: the question waits until it is done.
        let covered = self.full_page();
        let offer = &mut self.bridge_offer;
        let scan = offer.scan.get_or_insert_with(|| start_scan(ctx.clone()));
        if let Some(boards) = scan.try_iter().last() {
            offer.boards = boards;
        }
        let on_box = fades_control::tunnel::box_version();
        offer.declined.forget_gone(on_box, &offer.boards);
        let installing = bridge_box::installing();
        if offer.was_installing && !installing {
            offer.quiet_until = Some(Instant::now() + AFTER_INSTALL);
        }
        offer.was_installing = installing;
        if covered && !offer.started {
            offer.asking = None;
            return;
        }
        let quiet = offer.quiet_until.is_some_and(|t| Instant::now() < t);
        if !offer.started
            && offer
                .asking
                .is_some_and(|p| !still_stands(p, on_box, &offer.boards))
        {
            offer.asking = None;
        }
        if offer.asking.is_none() && !quiet {
            offer.asking = propose(on_box, &offer.boards, &offer.declined, installing);
            offer.started = false;
        }
        let Some(proposal) = offer.asking else {
            return;
        };
        let install = if offer.started {
            bridge_box::install()
        } else {
            None
        };
        let answer = question(ctx, proposal, install.as_ref());
        match answer {
            Some(Answer::Primary) if install.is_none() => {
                bridge_box::start_install(ctx.clone());
                offer.started = true;
            }
            Some(_) => {
                if install.is_none() {
                    offer.declined.decline(proposal);
                }
                offer.asking = None;
            }
            None => {}
        }
    }
}

/// The question, or once answered yes, the install's progress.
fn question(ctx: &Context, proposal: Proposal, install: Option<&Install>) -> Option<Answer> {
    let popup = Popup::new("bridge-firmware", "Bridge Box");
    let popup = match install {
        Some(Install::PressButton | Install::Running { .. }) => popup.escape(false),
        Some(Install::Done | Install::Failed(_)) => popup.cancel("Close"),
        None => popup.cancel("Not Now").primary(match proposal {
            Proposal::Update(_) => "Update",
            Proposal::Install(_) => "Install",
        }),
    };
    popup
        .show(ctx, |ui| {
            if let Some(install) = install {
                bridge_box::show(ui, install);
                return;
            }
            match proposal {
                Proposal::Update(have) => {
                    popup::lead(ui, &bridge_box::state_line(have));
                    ui.add_space(Space::M);
                    popup::hint(
                        ui,
                        "The box restarts to take it: the controllers behind it stop for a few seconds.",
                    );
                }
                Proposal::Install(board) => {
                    popup::lead(
                        ui,
                        &format!(
                            "{} {}",
                            tr(match board {
                                Board::Teensy41 => "A Teensy 4.1 is plugged in. Make it a bridge box with firmware",
                                Board::Loader => "A board is waiting for firmware. Make it a bridge box with firmware",
                            }),
                            bridge_box::version_text(BUNDLED_VERSION)
                        ),
                    );
                    ui.add_space(Space::M);
                    popup::hint(
                        ui,
                        "What the board runs now is replaced. Only for a Teensy 4.1 meant to be a bridge box.",
                    );
                }
            }
        })
        .answer
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: [u8; 3] = [0, 0, 0];

    #[test]
    fn an_older_box_is_offered_an_update_first() {
        let d = Declined::default();
        assert_eq!(
            propose(Some(OLD), &[Board::Loader], &d, false),
            Some(Proposal::Update(OLD))
        );
        assert_eq!(propose(Some(BUNDLED_VERSION), &[], &d, false), None);
        assert_eq!(propose(Some(OLD), &[], &d, true), None, "installing");
    }

    #[test]
    fn no_question_over_the_setup() {
        let (mut app, _renderer) = App::offline();
        app.bridge_offer.asking = Some(Proposal::Install(Board::Loader));
        app.open_setup(crate::setup::Who::New);
        app.offer_bridge_firmware(&Context::default());
        assert_eq!(app.bridge_offer.asking, None, "it waits");
    }

    #[test]
    fn a_board_is_offered_an_install() {
        let d = Declined::default();
        assert_eq!(
            propose(None, &[Board::Teensy41], &d, false),
            Some(Proposal::Install(Board::Teensy41))
        );
        assert_eq!(propose(None, &[], &d, false), None);
    }

    #[test]
    fn a_question_goes_away_with_its_reason() {
        let install = Proposal::Install(Board::Loader);
        assert!(still_stands(install, None, &[Board::Loader]));
        assert!(
            !still_stands(install, Some(BUNDLED_VERSION), &[]),
            "the board left its loader"
        );
        let update = Proposal::Update(OLD);
        assert!(still_stands(update, Some(OLD), &[]));
        assert!(
            !still_stands(update, Some(BUNDLED_VERSION), &[]),
            "brought up to date"
        );
        assert!(!still_stands(update, None, &[]), "the box went away");
    }

    #[test]
    fn not_now_holds_until_it_is_unplugged() {
        let mut d = Declined::default();
        d.decline(Proposal::Install(Board::Teensy41));
        d.decline(Proposal::Update(OLD));
        assert_eq!(propose(Some(OLD), &[Board::Teensy41], &d, false), None);
        d.forget_gone(Some(OLD), &[]);
        assert_eq!(
            propose(Some(OLD), &[Board::Teensy41], &d, false),
            Some(Proposal::Install(Board::Teensy41)),
            "the board was unplugged and came back"
        );
        d.forget_gone(None, &[Board::Teensy41]);
        assert!(!d.update, "the box went away");
    }
}
