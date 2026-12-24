use fades_control::profile::{Audio, Profile};

use super::Controls;

pub(super) fn output_for(profile: &Profile, input: &str, outputs: &[String]) -> String {
    if outputs.iter().any(|o| o == input) {
        return input.to_owned();
    }
    profile
        .ports
        .iter()
        .find(|p| outputs.contains(p))
        .or(profile.ports.first())
        .cloned()
        .unwrap_or_else(|| input.to_owned())
}

fn unmapped_known(
    profiles: &[Profile],
    inputs: &[String],
    mapped: impl Fn(&str) -> bool,
) -> Vec<(String, Profile)> {
    inputs
        .iter()
        .filter(|p| !mapped(p))
        .filter_map(|p| {
            let profile = profiles.iter().find(|profile| profile.owns(p))?;
            Some((p.clone(), profile.clone()))
        })
        .collect()
}

pub(super) fn user_dir() -> std::path::PathBuf {
    super::mappings_path()
        .parent()
        .map_or_default(|d| d.join("Profiles"))
}

impl Controls {
    pub(super) fn add_profile(&mut self, profile: &Profile, input: &str) {
        let output = output_for(profile, input, &self.output_ports());
        // Opened afresh, with the profile's first messages.
        self.retire_inputs(|p| p != input);
        self.set.add_profile(profile, input, &output);
        self.retire_outputs(|p| p != output);
        self.ask_ports();
        self.message = Some(format!("Added {}", profile.name()));
        self.audio_offer.clone_from(&profile.audio);
        // Its table now, not when the manager opens: the next version
        // brings a stock table up to date, not rows without one.
        self.sync_tables();
        self.save();
    }

    pub(super) fn recognize(&mut self, inputs: &[String]) {
        for (input, profile) in unmapped_known(&self.profiles, inputs, |p| self.set.has_port(p)) {
            if profile.ask {
                self.setup_offer = Some((input, profile));
            } else {
                self.add_profile(&profile, &input);
            }
        }
        if let Some((input, _)) = &self.setup_offer
            && !self.input_ports().contains(input)
        {
            self.setup_offer = None;
        }
    }

    /// The device waiting for a yes before it is set up.
    pub fn setup_offer(&self) -> Option<&Profile> {
        self.setup_offer.as_ref().map(|(_, profile)| profile)
    }

    /// A device waiting for its yes, without its ports.
    #[cfg(test)]
    pub fn wait_for_setup(&mut self, port: &str) {
        self.setup_offer = fades_control::profile::for_port(port).map(|p| (port.to_owned(), p));
    }

    /// The answer to `setup_offer`: a yes maps the device and gives its
    /// sound card.
    pub fn answer_setup(&mut self, yes: bool) -> Option<Audio> {
        let (input, profile) = self.setup_offer.take()?;
        if !yes {
            return None;
        }
        self.add_profile(&profile, &input);
        self.take_audio_offer()
    }

    pub fn native_card_pending(&mut self) -> bool {
        let devices = &self.devices;
        self.cards_offered
            .retain(|name| devices.iter().any(|d| d.name() == *name && d.connected()));
        self.devices.iter().any(|d| {
            d.connected() && d.audio().is_some() && !self.cards_offered.contains(&d.name())
        })
    }

    pub fn offer_native_card(&mut self, cards: &[String]) {
        if self.audio_offer.is_some() {
            return;
        }
        for d in &self.devices {
            if !d.connected() || self.cards_offered.contains(&d.name()) {
                continue;
            }
            let Some(mut audio) = d.audio() else {
                continue;
            };
            if let Some(card) = fades_control::profile::card_named(&audio.device, cards) {
                audio.device = card;
                self.cards_offered.push(d.name());
                self.audio_offer = Some(audio);
                return;
            }
        }
    }

    pub fn take_audio_offer(&mut self) -> Option<Audio> {
        self.audio_offer.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_control::profile;

    fn flx4() -> Profile {
        profile::for_port("DDJ-FLX4").unwrap()
    }

    #[test]
    fn known_inputs_without_mappings_get_their_profile() {
        let inputs = vec!["DDJ-FLX4".to_owned(), "Other".to_owned()];
        let all = profile::all();
        let found = unmapped_known(&all, &inputs, |_| false);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "DDJ-FLX4");
        assert_eq!(unmapped_known(&all, &inputs, |p| p == "DDJ-FLX4").len(), 0);
    }

    #[test]
    fn a_sampler_is_set_up_only_after_a_yes() {
        let port = "SP-404MKII".to_owned();
        let plug = |c: &mut Controls| {
            c.take_ports(super::super::ports::SystemPorts {
                inputs: vec![port.clone()],
                outputs: vec![port.clone()],
            });
        };
        let mut c = Controls::detached();
        c.profiles = profile::all();
        plug(&mut c);
        assert_eq!(
            c.setup_offer().map(Profile::name).as_deref(),
            Some("Roland SP-404MKII")
        );
        assert!(!c.set.has_port(&port), "left alone until then");
        assert!(c.answer_setup(false).is_none());
        assert!(c.setup_offer().is_none() && !c.set.has_port(&port));
        c.take_ports(super::super::ports::SystemPorts::default());
        plug(&mut c);
        let audio = c.answer_setup(true).unwrap();
        assert_eq!(audio.device, "SP-404MKII-OUT");
        assert!(c.set.has_port(&port));
        assert!(c.set.port_messages[0].deck_text);
        plug(&mut c);
        assert!(c.setup_offer().is_none(), "never asked again");
        let rows = c.set.mappings.len();
        c.set.mappings.retain(|m| m.port.as_ref() != Some(&port));
        c.refresh_stock_tables();
        assert_eq!(c.set.mappings.len(), rows, "kept up to date afterwards");
    }

    #[test]
    fn ports_pair_by_name() {
        let p = flx4();
        assert_eq!(output_for(&p, "DDJ-FLX4", &["DDJ-FLX4".into()]), "DDJ-FLX4");
        assert_eq!(output_for(&p, "DDJ-FLX4", &[]), "DDJ-FLX4", "opens later");
    }
}
