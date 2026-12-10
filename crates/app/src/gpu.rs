//! What the app asks the GPU for. eframe asks for wgpu's default limits,
//! and an adapter that has a little less than those (the iOS GPUs allow 15
//! inter-stage variables where the defaults want 16) then fails to give any
//! device at all. The limits asked for here are eframe's own, never beyond
//! what the adapter reports.

use std::sync::Arc;

use eframe::egui_wgpu::wgpu::{self, Limits};
use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};

/// eframe's request, with a texture large enough for a 4k+ screen, lowered
/// where `adapter` has less.
fn limits_for(adapter: &Limits) -> Limits {
    Limits {
        max_texture_dimension_2d: 8192,
        ..Limits::default()
    }
    .or_worse_values_from(adapter)
}

pub fn configuration() -> WgpuConfiguration {
    let setup = WgpuSetupCreateNew {
        device_descriptor: Arc::new(|adapter| wgpu::DeviceDescriptor {
            label: Some("Fades device"),
            required_limits: limits_for(&adapter.limits()),
            ..Default::default()
        }),
        ..WgpuSetupCreateNew::without_display_handle()
    };
    WgpuConfiguration {
        wgpu_setup: WgpuSetup::CreateNew(setup),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_adapter_with_fewer_inter_stage_variables_is_not_asked_for_more() {
        let adapter = Limits {
            max_inter_stage_shader_variables: 15,
            ..Limits::default()
        };
        let asked = limits_for(&adapter);
        assert_eq!(asked.max_inter_stage_shader_variables, 15);
    }

    #[test]
    fn an_adapter_with_enough_gets_the_defaults_and_the_large_texture() {
        let adapter = Limits {
            max_texture_dimension_2d: 16384,
            ..Limits::default()
        };
        let asked = limits_for(&adapter);
        assert_eq!(asked.max_texture_dimension_2d, 8192);
        assert_eq!(
            asked.max_inter_stage_shader_variables,
            Limits::default().max_inter_stage_shader_variables
        );
    }

    #[test]
    fn a_small_texture_limit_lowers_the_request() {
        let adapter = Limits {
            max_texture_dimension_2d: 4096,
            ..Limits::default()
        };
        assert_eq!(limits_for(&adapter).max_texture_dimension_2d, 4096);
    }
}
