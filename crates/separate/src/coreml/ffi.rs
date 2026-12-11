//! Core ML called directly: loads a compiled model (`.mlmodelc`) and runs one
//! window. The only file of the crate (with `probe/footprint.rs`) that calls
//! unsafe code: the Objective-C bindings (`objc2-core-ml`) mark every call
//! `unsafe`, and there is no safe binding to Core ML. The calls are plain
//! Objective-C messages on objects this file creates and owns; what comes out
//! is copied into `Vec`s (the caller's, kept from one window to the next),
//! and everything that decides anything lives in the safe files next to it.

#![allow(
    unsafe_code,
    reason = "Core ML has no safe Rust binding: every objc2-core-ml call is unsafe; this is the only caller"
)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::Path;
use std::ptr::NonNull;

use block2::RcBlock;

use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_core_ml::{
    MLComputeUnits, MLDictionaryFeatureProvider, MLFeatureProvider, MLFeatureValue, MLModel,
    MLModelConfiguration, MLMultiArray, MLMultiArrayDataType,
};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString, NSURL};

use super::layout;
use super::settings::Units;

/// A loaded Core ML model, run on the processors `Units` names.
#[derive(Debug)]
pub struct Model {
    model: Retained<MLModel>,
}

// SAFETY: the model is only used through `&self` from one thread at a time
// (the separator that owns it is moved to its worker thread whole), and
// Core ML documents model predictions as safe to make from any thread.
unsafe impl Send for Model {}

fn text(e: &objc2_foundation::NSError) -> String {
    e.localizedDescription().to_string()
}

impl Model {
    /// Loads the compiled model folder at `path` for `units` (by default the
    /// processor and the graphics processor, see `settings`).
    pub fn load(path: &Path, units: Units) -> Result<Self, String> {
        let path = path
            .to_str()
            .ok_or_else(|| "the model path is not text".to_owned())?;
        let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(path), true);
        // SAFETY: plain Objective-C calls on objects created here.
        let model = unsafe {
            let configuration = MLModelConfiguration::new();
            configuration.setComputeUnits(match units {
                Units::CpuAndGpu => MLComputeUnits::CPUAndGPU,
                Units::CpuAndNeuralEngine => MLComputeUnits::CPUAndNeuralEngine,
                Units::All => MLComputeUnits::All,
            });
            MLModel::modelWithContentsOfURL_configuration_error(&url, &configuration)
        }
        .map_err(|e| text(&e))?;
        Ok(Self { model })
    }

    /// Runs one window: `mix` and `spec` with their shapes (what the ONNX
    /// model takes as `mix` and `spec`). The outputs go to `spec_stems` and
    /// `wave_stems` in row-major order, in place of what they held (their
    /// memory is kept, so buffers used again are not allocated again).
    pub fn predict_into(
        &self,
        mix: (&[f32], &[usize]),
        spec: (&[f32], &[usize]),
        spec_stems: &mut Vec<f32>,
        wave_stems: &mut Vec<f32>,
    ) -> Result<(), String> {
        let mix = input(mix.0, mix.1)?;
        let spec = input(spec.0, spec.1)?;
        // SAFETY: feature values and the dictionary are made here from the
        // arrays above; the prediction takes them by reference and returns a
        // new provider.
        let out = unsafe {
            let values = [
                MLFeatureValue::featureValueWithMultiArray(&mix),
                MLFeatureValue::featureValueWithMultiArray(&spec),
            ];
            let keys = [NSString::from_str("mix"), NSString::from_str("spec")];
            let key_refs = [&*keys[0], &*keys[1]];
            let value_refs: [&AnyObject; 2] = [&values[0], &values[1]];
            let dictionary = NSDictionary::from_slices(&key_refs, &value_refs);
            let provider = MLDictionaryFeatureProvider::initWithDictionary_error(
                MLDictionaryFeatureProvider::alloc(),
                &dictionary,
            )
            .map_err(|e| text(&e))?;
            let provider = ProtocolObject::<dyn MLFeatureProvider>::from_ref(&*provider);
            self.model
                .predictionFromFeatures_error(provider)
                .map_err(|e| text(&e))?
        };
        named(&out, "spec_stems", spec_stems)?;
        named(&out, "wave_stems", wave_stems)
    }
}

/// A float32 array of `shape` over `data`, which must outlive the array
/// (it stays in use only for the prediction that follows).
fn input(data: &[f32], shape: &[usize]) -> Result<Retained<MLMultiArray>, String> {
    if shape.iter().product::<usize>() != data.len() || data.is_empty() {
        return Err("an input does not match its shape".into());
    }
    let numbers = |values: &[usize]| -> Retained<NSArray<NSNumber>> {
        let items: Vec<Retained<NSNumber>> = values
            .iter()
            .map(|&n| NSNumber::new_isize(n as isize))
            .collect();
        NSArray::from_retained_slice(&items)
    };
    let shape_array = numbers(shape);
    let strides = numbers(&layout::row_major(shape));
    let pointer = NonNull::from(data).cast::<c_void>();
    // SAFETY: `pointer` is valid for the whole array (the shape's product is
    // the slice's length, checked above), is not written through, and the
    // caller keeps `data` alive for as long as the array is used; with no
    // deallocator block Core ML never frees it.
    unsafe {
        MLMultiArray::initWithDataPointer_shape_dataType_strides_deallocator_error(
            MLMultiArray::alloc(),
            pointer,
            &shape_array,
            MLMultiArrayDataType::Float32,
            &strides,
            None,
        )
    }
    .map_err(|e| text(&e))
}

fn numbers_of(array: &NSArray<NSNumber>) -> Vec<usize> {
    array.iter().map(|n| n.as_isize().max(0) as usize).collect()
}

/// The output named `name`, copied to `into` in row-major order whatever its
/// element type and strides.
fn named(
    out: &ProtocolObject<dyn MLFeatureProvider>,
    name: &str,
    into: &mut Vec<f32>,
) -> Result<(), String> {
    // SAFETY: reads an array of the provider that is alive here.
    let (array, shape, strides, kind) = unsafe {
        let value = out
            .featureValueForName(&NSString::from_str(name))
            .ok_or_else(|| format!("the model gave no output {name}"))?;
        let array = value
            .multiArrayValue()
            .ok_or_else(|| format!("the output {name} is not an array"))?;
        let shape = numbers_of(&array.shape());
        let strides = numbers_of(&array.strides());
        let kind = array.dataType();
        (array, shape, strides, kind)
    };
    let width = if kind == MLMultiArrayDataType::Float32 {
        4
    } else if kind == MLMultiArrayDataType::Float16 {
        2
    } else {
        return Err(format!(
            "the output {name} has an element type that is not read"
        ));
    };
    let len = layout::span(&shape, &strides);
    let copied = RefCell::new(false);
    let into = RefCell::new(into);
    let handler = RcBlock::new(|bytes: NonNull<c_void>, size: isize| {
        let size = usize::try_from(size).unwrap_or(0);
        if size < len * width {
            return;
        }
        let mut target = into.borrow_mut();
        // SAFETY: the block's buffer holds `size` bytes (checked against the
        // span of the array's own shape and strides) and is read only here,
        // inside the block, for the elements of that span.
        unsafe {
            if width == 4 {
                let data = std::slice::from_raw_parts(bytes.as_ptr().cast::<f32>(), len);
                layout::gather_f32_into(&shape, &strides, data, &mut target);
            } else {
                let data = std::slice::from_raw_parts(bytes.as_ptr().cast::<u16>(), len);
                layout::gather_half_into(&shape, &strides, data, &mut target);
            }
        }
        *copied.borrow_mut() = true;
    });
    // SAFETY: the handler is called synchronously, before this returns.
    unsafe { array.getBytesWithHandler(&handler) };
    drop(handler);
    if copied.into_inner() {
        Ok(())
    } else {
        Err(format!("the output {name} could not be read"))
    }
}
