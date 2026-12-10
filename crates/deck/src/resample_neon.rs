//! The stereo accumulator of the resampler on NEON: left and right in the two
//! lanes of one `float32x2_t`. The only file of the crate that calls
//! intrinsics that need `unsafe`; a plain multiply and a plain add per lane
//! (never a fused multiply-add) and a lane-wise divide, so each lane does
//! exactly the IEEE `f32` operations, in the same order, as the scalar `Acc`
//! it replaces on this target. The safe file next to it (`resample.rs`)
//! decides everything else; the scalar twin is kept for other targets and as
//! the reference in the tests.

#![allow(
    unsafe_code,
    reason = "the NEON load of a frame has no safe wrapper in core::arch; this is the only caller"
)]

use std::arch::aarch64::{
    float32x2_t, vadd_f32, vdiv_f32, vdup_n_f32, vget_lane_f32, vld1_f32, vmul_f32,
};

/// `[l, r]` sums of `frame * weight`, in call order.
#[derive(Clone, Copy)]
pub(crate) struct Acc(float32x2_t);

// SAFETY (all blocks below): NEON is part of the aarch64 baseline, so every
// intrinsic is available on every target this file is built for; the only
// pointer use is the load in `add`, justified there.
impl Acc {
    #[inline]
    pub(crate) fn new() -> Self {
        Self(unsafe { vdup_n_f32(0.0) })
    }

    /// `acc += frame * weight` for both channels.
    #[inline]
    pub(crate) fn add(&mut self, frame: [f32; 2], weight: f32) {
        // `frame` is a reference to two `f32`: the 8 bytes read are valid
        // and aligned for `f32`. Multiply, then add: no fused operation.
        self.0 = unsafe {
            vadd_f32(
                self.0,
                vmul_f32(vld1_f32(frame.as_ptr()), vdup_n_f32(weight)),
            )
        };
    }

    /// Both sums divided by `total`.
    #[inline]
    pub(crate) fn divided(self, total: f32) -> [f32; 2] {
        unsafe {
            let q = vdiv_f32(self.0, vdup_n_f32(total));
            [vget_lane_f32::<0>(q), vget_lane_f32::<1>(q)]
        }
    }
}
