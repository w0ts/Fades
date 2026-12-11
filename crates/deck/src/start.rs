//! Starting one layer's keylock stretcher at a place: priming it, and (Fine)
//! working out its first output ahead, or (Light, a layer coming back beside
//! layers that play) stretching up to the playhead unheard. The deck does it
//! in place (`fine_keylock`, `parking`) and the preparer off the audio
//! thread (`prepare`) with these same functions, so a prepared start is the
//! in-place one, bit for bit.

use fades_stretch::Stretcher;

use crate::resample::Kernel;
use crate::seam::Seam;
use crate::{Layers, Loop};

/// Output frames a Fine start works out ahead: a chunk of the deck's render.
pub(crate) const WARM_FRAMES: usize = crate::SUB_BLOCK;

/// How a layer is read while it starts.
#[derive(Clone, Copy)]
pub(crate) struct Reading<'a> {
    pub layers: Layers<'a>,
    pub layer: usize,
    pub kernel: &'a Kernel,
    /// Source frames per output frame at tempo 1.
    pub step: f64,
}

/// Primes `stretcher` so its next output frame is `target`, at `tempo`,
/// reading the priming input into `buf`. Returns where its input goes on.
pub(crate) fn prime(
    stretcher: &mut Stretcher,
    reading: Reading<'_>,
    target: f64,
    tempo: f64,
    buf: &mut [f32],
) -> f64 {
    let Reading {
        layers,
        layer,
        kernel,
        step,
    } = reading;
    let mut pos = target + stretcher.prime_lead(tempo) * step;
    let frames = stretcher.input_latency();
    let (frames_buf, _) = buf.as_chunks_mut::<2>();
    for frame in &mut frames_buf[..frames] {
        *frame = kernel.sample(|k| layers.frame(layer, k), pos, step);
        pos += step;
    }
    stretcher.prime(&buf[..2 * frames], tempo);
    pos
}

/// Fine: works out `stretcher`'s output ahead at `speed` (up to `frames`
/// frames, or one step with `None`), reading from `read` round `looping`
/// (the playhead at `playhead`) through `seam`. Returns where its input
/// goes on.
pub(crate) fn warm(
    stretcher: &mut Stretcher,
    reading: Reading<'_>,
    seam: &mut Seam,
    (looping, playhead, read): (Loop, f64, f64),
    speed: f64,
    frames: Option<usize>,
) -> f64 {
    let Reading {
        layers,
        layer,
        kernel,
        step,
    } = reading;
    let mut read = seam.enter(looping, playhead, read);
    let sample = |at| kernel.sample(|k| layers.frame(layer, k), at, step);
    let feed = |input: &mut [[f32; 2]]| {
        read = seam.read(sample, looping, read, step, input);
    };
    match frames {
        Some(frames) => stretcher.warm(frames, speed, feed),
        None => stretcher.warm_step(speed, feed),
    }
    read
}

/// Light, just primed with its output latency as unclocked lead: stretches
/// that latency unheard (`output` takes it), reading from `read` at
/// `tempo`, so its first output is the sound at the playhead. `input` holds
/// a chunk's input. Returns where its input goes on.
pub(crate) fn warm_light(
    stretcher: &mut Stretcher,
    reading: Reading<'_>,
    read: f64,
    tempo: f64,
    (input, output): (&mut [f32], &mut [f32]),
) -> f64 {
    let Reading {
        layers,
        layer,
        kernel,
        step,
    } = reading;
    let mut pos = read;
    let (mut left, mut carry) = (stretcher.output_latency(), 0.0);
    while left > 0 {
        let n = left.min(crate::SUB_BLOCK);
        let wanted = n as f64 * tempo + carry;
        let n_in = (wanted.floor() as usize).min(input.len() / 2);
        carry = wanted - n_in as f64;
        let (frames, _) = input.as_chunks_mut::<2>();
        for frame in &mut frames[..n_in] {
            *frame = kernel.sample(|k| layers.frame(layer, k), pos, step);
            pos += step;
        }
        stretcher.process(&input[..2 * n_in], &mut output[..2 * n]);
        left -= n;
    }
    pos
}

/// Light: where a layer coming back is primed so that, once `warm_light`
/// has stretched its output latency, it plays the sound at `playhead` in
/// step with the layers playing (`playing_read`: where one of them reads,
/// if any), with input and output latencies `latencies` and source frames
/// `step` per output frame at tempo 1.
pub(crate) fn light_return_place(
    playhead: f64,
    playing_read: Option<f64>,
    (input_latency, output_latency): (usize, usize),
    tempo: f64,
    step: f64,
) -> f64 {
    let lead = output_latency as f64 * tempo * step;
    match playing_read {
        // Where the stretcher will have read when it has caught up: the
        // layers playing read there too.
        Some(read) => read - input_latency as f64 * step - 2.0 * lead,
        None => playhead - lead,
    }
}
