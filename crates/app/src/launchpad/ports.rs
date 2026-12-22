//! Which MIDI ports are a Launchpad's, and which of them carries its lights
//! and its programmer-mode messages. A Launchpad lists one port per USB
//! cable, in cable order (a Launchpad X on a Mac: "LPX DAW", then
//! "LPX MIDI"); a model names its cables by number.

use fades_launchpad::lpx::Model;

/// A Launchpad found among the ports: its model and the names of the ports
/// for its lights and for its programmer-mode messages (input and output).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub model: &'static Model,
    /// The output its lights go to.
    pub lights: String,
    /// The output its programmer-mode messages go to.
    pub sysex: String,
    /// The inputs its pads and buttons come from (all of its ports: a
    /// Launchpad sends its presses on one of them, its answers on another).
    pub inputs: Vec<String>,
}

/// The first Launchpad among `outputs` and `inputs` (the ports' names in
/// the order the system lists them), leaving out every port in `taken`
/// (ports a DJ controller of the person's already uses).
pub fn find(outputs: &[String], inputs: &[String], taken: &[String]) -> Option<Found> {
    let free = |n: &&String| !taken.iter().any(|t| t == *n);
    let first = outputs
        .iter()
        .filter(free)
        .find_map(|n| fades_launchpad::lpx::find(n))?;
    let outs: Vec<&String> = outputs
        .iter()
        .filter(free)
        .filter(|n| fades_launchpad::lpx::find(n).is_some_and(|m| std::ptr::eq(m, first)))
        .collect();
    let ins: Vec<String> = inputs
        .iter()
        .filter(free)
        .filter(|n| fades_launchpad::lpx::find(n).is_some_and(|m| std::ptr::eq(m, first)))
        .cloned()
        .collect();
    if ins.is_empty() {
        return None;
    }
    let cable = |k: u8| outs[usize::from(k).min(outs.len() - 1)].clone();
    Some(Found {
        model: first,
        lights: cable(first.cable),
        sysex: cable(first.sysex_cable),
        inputs: ins,
    })
}

#[cfg(test)]
mod tests {
    use super::find;

    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_launchpad_x_has_its_lights_and_messages_on_its_second_port() {
        let ports = names(&["IAC Bus 1", "LPX DAW", "LPX MIDI"]);
        let f = find(&ports, &ports, &[]).unwrap();
        assert_eq!(f.model.label, "Launchpad X");
        assert_eq!(f.lights, "LPX MIDI");
        assert_eq!(f.sysex, "LPX MIDI");
        assert_eq!(f.inputs, names(&["LPX DAW", "LPX MIDI"]));
    }

    #[test]
    fn a_mini_takes_programmer_mode_on_its_first_port() {
        let ports = names(&["LPMiniMK3 DAW", "LPMiniMK3 MIDI"]);
        let f = find(&ports, &ports, &[]).unwrap();
        assert_eq!(f.sysex, "LPMiniMK3 DAW");
        assert_eq!(f.lights, "LPMiniMK3 MIDI");
    }

    #[test]
    fn a_launchpad_with_one_port_uses_it_for_everything() {
        let ports = names(&["Launchpad MK2"]);
        let f = find(&ports, &ports, &[]).unwrap();
        assert_eq!(
            (f.lights.as_str(), f.sysex.as_str()),
            ("Launchpad MK2", "Launchpad MK2")
        );
    }

    #[test]
    fn no_launchpad_or_one_a_controller_uses_is_not_found() {
        let ports = names(&["Elektron Digitone II", "IAC Bus 1"]);
        assert!(find(&ports, &ports, &[]).is_none());
        let lp = names(&["LPX DAW", "LPX MIDI"]);
        assert!(find(&lp, &lp, &lp).is_none());
        assert!(find(&lp, &[], &[]).is_none());
    }
}
