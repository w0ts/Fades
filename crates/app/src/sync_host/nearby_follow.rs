//! `SyncHost` and the nearby list: the browse runs only while the Add
//! device dialog is open (`scope.adding`) and the mDNS switch is on; it
//! starts with the dialog and stops when it closes, with the list. Nothing
//! runs otherwise, whatever this device's Discoverable says.

use std::time::Instant;

use super::SyncHost;
use super::nearby::Device;
use super::nearby_browse::Browse;
use super::settings::{Feature, SyncSettings};

/// What the dialog shows of the browse.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NearbyView {
    pub devices: Vec<Device>,
    /// The system refuses this app the local network (iOS).
    pub denied: bool,
    /// The browse could not start.
    pub failed: bool,
    /// The person switched local network discovery off.
    pub off: bool,
}

impl SyncHost {
    /// One frame: starts, feeds or stops the browse.
    pub(super) fn follow_nearby(&mut self, settings: &SyncSettings, now: Instant) {
        if !self.scope.adding || !settings.feature_on(Feature::Mdns) {
            self.nearby_browse = None;
            self.nearby.clear();
            return;
        }
        let transport = self.nearby_transport.clone();
        let browse = self
            .nearby_browse
            .get_or_insert_with(|| Browse::start(transport));
        let heard = browse.heard();
        let own = self
            .identity
            .as_ref()
            .ok()
            .map(fades_bep::Identity::device_id);
        if let Some(own) = own {
            for found in &heard {
                self.nearby.hear(found, settings, own, now);
            }
        }
        self.nearby.settle(settings);
        self.nearby.expire(now);
    }

    /// The nearby list as the dialog shows it.
    pub fn nearby_view(&self, settings: &SyncSettings) -> NearbyView {
        NearbyView {
            devices: self.nearby.shown(),
            denied: self.nearby_browse.as_ref().is_some_and(Browse::denied),
            failed: self.nearby_browse.as_ref().is_some_and(Browse::failed),
            off: !settings.feature_on(Feature::Mdns),
        }
    }

    /// Whether a browse runs (tests).
    #[cfg(test)]
    pub fn browsing(&self) -> bool {
        self.nearby_browse.is_some()
    }

    /// The browse uses `transport` (tests).
    #[cfg(test)]
    pub fn browse_with(&mut self, transport: std::sync::Arc<dyn fades_bep::MdnsTransport>) {
        self.nearby_transport = transport;
    }
}
