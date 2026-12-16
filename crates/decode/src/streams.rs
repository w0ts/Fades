//! Decodes the audio tracks of one file, each on its own thread, while the
//! file is read once: one reader hands every packet to its track's decoder.
//! Each decoder sees the same packets in the same order as a single-threaded
//! loop would, so the output is the same.

use std::sync::mpsc::{SyncSender, sync_channel};

use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatReader;
use symphonia::core::packet::Packet;

use crate::{Error, Pieces, Progress, Track, append_as_stereo};

/// How many packets the reader may run ahead of a decoder.
const PACKETS_AHEAD: usize = 256;

struct Stream {
    /// The stream's place among those decoded (for `Progress`).
    index: usize,
    params: AudioCodecParameters,
    decoder: Box<dyn AudioDecoder>,
    sample_rate: Option<u32>,
    /// The length the file states, in frames.
    frames: Option<u64>,
}

/// What a decoder made of its track: the rate it found and the stereo data.
type Decoded = (Option<u32>, Vec<f32>);

/// How reading the file ended.
enum End {
    Complete,
    /// The file broke off: what was decoded until then is kept.
    Truncated(SymphoniaError),
}

pub(crate) fn decode_tracks(
    format: &mut dyn FormatReader,
    ids: &[u32],
    progress: &dyn Progress,
) -> Result<Vec<Track>, Error> {
    let codecs = symphonia::default::get_codecs();
    let streams = ids
        .iter()
        .enumerate()
        .map(|(index, &id)| Stream::open(format, index, id, codecs))
        .collect::<Result<Vec<_>, _>>()?;
    let mut packets = Packets {
        format,
        ids,
        end: None,
    };
    let decoded = if streams.len() == 1 && packets.format.tracks().len() == 1 {
        // Nothing to skip: reading and decoding on one thread is quicker.
        streams
            .into_iter()
            .map(|s| s.decode_all(packets.by_ref().map(|(_, p)| p), codecs, progress))
            .collect()
    } else {
        decode_in_parallel(streams, &mut packets, codecs, progress)
    };
    let end = packets.end.unwrap_or(Ok(End::Complete));
    let end = end?;
    let decoded = decoded.into_iter().collect::<Result<Vec<_>, _>>()?;
    if let End::Truncated(e) = end
        && decoded.iter().all(|(_, stereo)| stereo.is_empty())
    {
        return Err(e.into());
    }
    decoded.into_iter().map(into_track).collect()
}

fn into_track((sample_rate, stereo): Decoded) -> Result<Track, Error> {
    let sample_rate = sample_rate.ok_or(Error::Empty)?;
    if stereo.is_empty() || sample_rate == 0 {
        return Err(Error::Empty);
    }
    Ok(Track::from_stereo(sample_rate, stereo))
}

/// Every packet of the tracks `ids`, with the index of its track; `end`
/// says how reading stopped.
struct Packets<'a> {
    format: &'a mut dyn FormatReader,
    ids: &'a [u32],
    end: Option<Result<End, Error>>,
}

impl Iterator for Packets<'_> {
    type Item = (usize, Packet);

    fn next(&mut self) -> Option<Self::Item> {
        while self.end.is_none() {
            match self.format.next_packet() {
                Ok(Some(packet)) => {
                    if let Some(at) = self.ids.iter().position(|&id| id == packet.track_id) {
                        return Some((at, packet));
                    }
                }
                Ok(None) => self.end = Some(Ok(End::Complete)),
                Err(e @ SymphoniaError::IoError(_)) => self.end = Some(Ok(End::Truncated(e))),
                Err(e) => self.end = Some(Err(e.into())),
            }
        }
        None
    }
}

/// One thread per track; this thread reads the file and hands each packet
/// to its track's decoder.
fn decode_in_parallel(
    streams: Vec<Stream>,
    packets: &mut Packets,
    codecs: &'static CodecRegistry,
    progress: &dyn Progress,
) -> Vec<Result<Decoded, Error>> {
    std::thread::scope(|scope| {
        let (senders, workers): (Vec<SyncSender<Packet>>, Vec<_>) = streams
            .into_iter()
            .map(|stream| {
                let (tx, rx) = sync_channel(PACKETS_AHEAD);
                (
                    tx,
                    scope.spawn(move || stream.decode_all(rx, codecs, progress)),
                )
            })
            .unzip();
        for (at, packet) in packets {
            // A decoder that stopped on an error is reported when joined.
            drop(senders[at].send(packet));
        }
        drop(senders);
        workers
            .into_iter()
            .map(|w| w.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
            .collect()
    })
}

fn new_decoder(
    codecs: &CodecRegistry,
    params: &AudioCodecParameters,
) -> Result<Box<dyn AudioDecoder>, Error> {
    codecs
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| Error::Unsupported(e.to_string()))
}

/// The length a file states, unless it is longer than any recording: room is
/// made by it (here, and for the decks), and a damaged header can state
/// anything. The samples tell the length then.
fn believable_length(frames: Option<u64>, rate: Option<u32>) -> Option<u64> {
    const LONGEST_S: u64 = 24 * 3600;
    let rate = rate.unwrap_or(48_000);
    frames.filter(|&f| f <= LONGEST_S * u64::from(rate))
}

impl Stream {
    fn open(
        format: &dyn FormatReader,
        index: usize,
        id: u32,
        codecs: &CodecRegistry,
    ) -> Result<Self, Error> {
        let track = format.tracks().iter().find(|t| t.id == id);
        let params = track
            .and_then(|t| t.codec_params.as_ref())
            .and_then(|p| p.audio())
            .ok_or_else(|| Error::Unsupported("track has no audio codec parameters".into()))?
            .clone();
        let decoder = new_decoder(codecs, &params)?;
        Ok(Self {
            index,
            sample_rate: params.sample_rate,
            frames: believable_length(track.and_then(|t| t.num_frames), params.sample_rate),
            params,
            decoder,
        })
    }

    /// Decodes `packet` into `samples` (interleaved, all its channels) and
    /// says the rate and channel count of what it holds; `None` when the
    /// packet gave nothing (a damaged one is skipped).
    fn decode_packet(
        &mut self,
        packet: &Packet,
        codecs: &CodecRegistry,
        samples: &mut Vec<f32>,
    ) -> Result<Option<(u32, usize)>, Error> {
        let buffer = match self.decoder.decode(packet) {
            Ok(buffer) => buffer,
            Err(SymphoniaError::DecodeError(_)) => return Ok(None),
            Err(SymphoniaError::ResetRequired) => {
                self.decoder = new_decoder(codecs, &self.params)?;
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };
        let spec = buffer.spec();
        let rate = *self.sample_rate.get_or_insert(spec.rate());
        let channels = spec.channels().count();
        if channels == 0 {
            return Ok(None);
        }
        buffer.copy_to_vec_interleaved(samples);
        Ok(Some((rate, channels)))
    }

    fn decode_all(
        mut self,
        packets: impl IntoIterator<Item = Packet>,
        codecs: &CodecRegistry,
        progress: &dyn Progress,
    ) -> Result<Decoded, Error> {
        let expected = self.frames.and_then(|f| usize::try_from(f).ok());
        let mut stereo = Vec::new();
        // The length is only what the file says: when there is no such room
        // the samples make theirs as they come.
        if let Some(samples) = expected.and_then(|f| f.checked_mul(2)) {
            drop(stereo.try_reserve_exact(samples));
        }
        let mut packet_samples: Vec<f32> = Vec::new();
        for packet in packets {
            let Some((rate, channels)) =
                self.decode_packet(&packet, codecs, &mut packet_samples)?
            else {
                continue;
            };
            let first = stereo.is_empty();
            append_as_stereo(&mut stereo, &packet_samples, channels);
            if stereo.is_empty() {
                continue;
            }
            if first {
                progress.start(self.index, rate, self.frames);
            }
            progress.decoded(self.index, &stereo);
        }
        Ok((self.sample_rate, stereo))
    }

    /// Decodes without keeping anything: `sink` hears each packet's stereo
    /// samples once. Returns whether any sound came.
    fn decode_pieces(
        mut self,
        packets: impl IntoIterator<Item = Packet>,
        codecs: &CodecRegistry,
        sink: &mut dyn Pieces,
    ) -> Result<bool, Error> {
        let mut packet_samples: Vec<f32> = Vec::new();
        let mut stereo: Vec<f32> = Vec::new();
        let mut started = false;
        for packet in packets {
            let Some((rate, channels)) =
                self.decode_packet(&packet, codecs, &mut packet_samples)?
            else {
                continue;
            };
            stereo.clear();
            append_as_stereo(&mut stereo, &packet_samples, channels);
            if stereo.is_empty() {
                continue;
            }
            if !std::mem::replace(&mut started, true) {
                sink.start(rate, self.frames);
            }
            sink.piece(&stereo);
        }
        Ok(started)
    }
}

/// Decodes the audio track `id` of `format` in pieces (see [`Pieces`]); the
/// track is never held whole. A file that breaks off keeps what was heard.
pub(crate) fn decode_in_pieces(
    format: &mut dyn FormatReader,
    id: u32,
    sink: &mut dyn Pieces,
) -> Result<(), Error> {
    let codecs = symphonia::default::get_codecs();
    let stream = Stream::open(format, 0, id, codecs)?;
    let ids = [id];
    let mut packets = Packets {
        format,
        ids: &ids,
        end: None,
    };
    let heard = stream.decode_pieces(packets.by_ref().map(|(_, p)| p), codecs, sink)?;
    match packets.end.unwrap_or(Ok(End::Complete))? {
        End::Truncated(e) if !heard => Err(e.into()),
        _ if !heard => Err(Error::Empty),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_no_recording_has_is_not_believed() {
        let rate = Some(48_000);
        assert_eq!(believable_length(Some(48_000), rate), Some(48_000));
        assert_eq!(
            believable_length(Some(12 * 3600 * 48_000), None),
            Some(12 * 3600 * 48_000)
        );
        for frames in [(1 << 36) - 1, 1 << 40, u64::MAX] {
            assert_eq!(believable_length(Some(frames), rate), None, "{frames}");
        }
        assert_eq!(believable_length(None, rate), None);
    }
}
