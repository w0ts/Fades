/* -*- c-basic-offset: 4 indent-tabs-mode: nil -*-  vi:set ts=8 sts=4 sw=4: */

/*
    Rubber Band Library
    An audio time-stretching and pitch-shifting library.
    Copyright 2007-2024 Particular Programs Ltd.

    This program is free software; you can redistribute it and/or
    modify it under the terms of the GNU General Public License as
    published by the Free Software Foundation; either version 2 of the
    License, or (at your option) any later version.  See the file
    COPYING included with this distribution for more information.

    Alternatively, if you have a valid commercial licence for the
    Rubber Band Library obtained by agreement with the copyright
    holders, you may redistribute and/or modify it under the terms
    described in that licence.

    If you wish to distribute code using the Rubber Band Library
    under terms other than those of the GNU General Public License,
    you must obtain a valid commercial licence before doing so.
*/

#ifndef RUBBERBAND_PHASE_ADVANCE_H
#define RUBBERBAND_PHASE_ADVANCE_H

#include "Guide.h"

#include "../common/Log.h"
#include "../common/mathmisc.h"
#include "../common/Profiler.h"

#include <sstream>
#include <functional>
#include <algorithm> // FADES PATCH 9

namespace RubberBand
{

class GuidedPhaseAdvance
{
public:
    struct Parameters {
        int fftSize;
        double sampleRate;
        int channels;
        bool singleWindowMode;
        Parameters(int _fftSize, double _sampleRate, int _channels,
                   bool _singleWindow) :
            fftSize(_fftSize), sampleRate(_sampleRate), channels(_channels),
            singleWindowMode(_singleWindow) { }
    };
    
    GuidedPhaseAdvance(Parameters parameters, Log log) :
        m_parameters(parameters),
        m_log(log),
        m_binCount(parameters.fftSize / 2 + 1),
        m_peakPicker(m_binCount),
        m_reported(false) {
        int ch = m_parameters.channels;
        m_currentPeaks = allocate_and_zero_channels<int>(ch, m_binCount);
        m_prevPeaks = allocate_and_zero_channels<int>(ch, m_binCount);
        m_greatestChannel = allocate_and_zero<int>(m_binCount);
        m_prevInPhase = allocate_and_zero_channels<process_t>(ch, m_binCount);
        m_prevOutPhase = allocate_and_zero_channels<process_t>(ch, m_binCount);
        m_unlocked = allocate_and_zero_channels<process_t>(ch, m_binCount);
        // FADES PATCH 7: each bin's frequency, worked out once with the
        // expression advance() used per bin and per call
        m_binFrequency = allocate_and_zero<process_t>(m_binCount);
        m_lockFrom = allocate_and_zero<int>(ch); // FADES PATCH 9
        m_lockTo = allocate_and_zero<int>(ch);
        for (int i = 0; i < m_binCount; ++i) {
            m_binFrequency[i] = frequencyForBin
                (i, m_parameters.fftSize, m_parameters.sampleRate);
        }

        for (int c = 0; c < ch; ++c) {
            for (int i = 0; i < m_binCount; ++i) {
                m_prevPeaks[c][i] = i;
            }
        }
    }

    ~GuidedPhaseAdvance() {
        int ch = m_parameters.channels;
        deallocate_channels(m_currentPeaks, ch);
        deallocate_channels(m_prevPeaks, ch);
        deallocate(m_greatestChannel);
        deallocate_channels(m_prevInPhase, ch);
        deallocate_channels(m_prevOutPhase, ch);
        deallocate_channels(m_unlocked, ch);
        deallocate(m_binFrequency); // FADES PATCH 7
        deallocate(m_lockFrom); // FADES PATCH 9
        deallocate(m_lockTo);
    }

    void reset() {
        int ch = m_parameters.channels;
        v_zero_channels(m_prevPeaks, ch, m_binCount);
        v_zero_channels(m_prevInPhase, ch, m_binCount);
        v_zero_channels(m_prevOutPhase, ch, m_binCount);
    }
    
    void advance(process_t *const *outPhase,
                 const process_t *const *mag,
                 const process_t *const *phase,
                 const process_t *const *prevMag,
                 const Guide::Configuration &configuration,
                 const Guide::Guidance *const *guidance,
                 bool usingMidSide,
                 int inhop,
                 int outhop) {

        Profiler profiler("GuidedPhaseAdvance::advance");
        
        int myFftBand = 0;
        int bandi = 0;
        for (const auto &fband : guidance[0]->fftBands) {
            if (fband.fftSize == m_parameters.fftSize) {
                myFftBand = bandi;
                break;
            }
            ++bandi;
        }

        int bs = m_parameters.fftSize / 2 + 1;
        int channels = m_parameters.channels;
        double ratio = double(outhop) / double(inhop);

        int lowest = configuration.fftBandLimits[myFftBand].b0min;
        int highest = configuration.fftBandLimits[myFftBand].b1max;
        
        if (m_log.getDebugLevel() > 0 && !m_reported) {
            m_log.log(1, "PhaseAdvance: for fftSize and bins",
                      m_parameters.fftSize, bs);
            m_log.log(1, "PhaseAdvance: channels", channels);
            m_log.log(1, "PhaseAdvance: widest bin range for this size",
                      lowest, highest);
            m_log.log(1, "PhaseAdvance: widest freq range for this size",
                      configuration.fftBandLimits[myFftBand].f0min,
                      configuration.fftBandLimits[myFftBand].f1max);
            m_log.log(1, "PhaseAdvance: initial inhop and outhop",
                      inhop, outhop);
            m_log.log(1, "PhaseAdvance: initial ratio", ratio);
            m_reported = true;
        }
        
        for (int c = 0; c < channels; ++c) {
            for (int i = lowest; i <= highest; ++i) {
                m_currentPeaks[c][i] = i;
            }
            for (int i = 0; i < guidance[c]->phaseLockBandCount; ++i) {
                const auto &band = guidance[c]->phaseLockBands[i];
                int startBin = binForFrequency
                    (band.f0, m_parameters.fftSize, m_parameters.sampleRate);
                int endBin = binForFrequency
                    (band.f1, m_parameters.fftSize, m_parameters.sampleRate);
                if (startBin > highest || endBin < lowest) continue;
                if (endBin > highest) endBin = highest;
                int count = endBin - startBin + 1;
                if (count < 1) continue;
                m_peakPicker.findNearestAndNextPeaks(mag[c],
                                                     startBin, count,
                                                     band.p, m_currentPeaks[c],
                                                     nullptr);
            }
            m_peakPicker.findNearestAndNextPeaks(prevMag[c],
                                                 lowest, highest - lowest + 1,
                                                 1, m_prevPeaks[c],
                                                 nullptr);
        }

        if (channels > 1) {
            for (int i = lowest; i <= highest; ++i) {
                int gc = 0;
                float gmag = mag[0][i];
                for (int c = 1; c < channels; ++c) {
                    if (mag[c][i] > gmag) {
                        gmag = mag[c][i];
                        gc = c;
                    }
                }
                m_greatestChannel[i] = gc;
            }
        } else {
            v_zero(m_greatestChannel, bs);
        }

        process_t omegaFactor = 2.0 * M_PI * process_t(inhop) /
            process_t(m_parameters.fftSize);
        for (int c = 0; c < channels; ++c) {
            for (int i = lowest; i <= highest; ++i) {
                process_t omega = omegaFactor * process_t(i);
                process_t expected = m_prevInPhase[c][i] + omega;
                process_t error = princarg(phase[c][i] - expected);
                process_t advance = ratio * (omega + error);
                m_unlocked[c][i] = m_prevOutPhase[c][i] + advance;
            }
        }

        // FADES PATCH 9: the bins are taken in runs over which every
        // range test below has the same answer (a bin's frequency grows
        // with the bin, so each range is a run of bins, found with the
        // same comparisons as inRange() on the same frequencies). Each run
        // then does one kind of work, the same as before bin by bin.
        for (int c = 0; c < channels; ++c) {
            binsInRange(guidance[c]->channelLock, lowest, highest,
                        m_lockFrom[c], m_lockTo[c]);
        }
        for (int c = 0; c < channels; ++c) {
            const Guide::Guidance *g = guidance[c];
            int resetFrom, resetTo, kickFrom, kickTo, msFrom, msTo, highFrom, highTo;
            binsInRange(g->phaseReset, lowest, highest, resetFrom, resetTo);
            binsInRange(g->kick, lowest, highest, kickFrom, kickTo);
            if (usingMidSide && channels == 2 && c == 0) {
                binsInRange(guidance[1]->phaseReset, lowest, highest, msFrom, msTo);
            } else {
                msFrom = msTo = lowest;
            }
            binsInRange(g->highUnlocked, lowest, highest, highFrom, highTo);
            const int bounds[10] = { resetFrom, resetTo, kickFrom, kickTo,
                                     msFrom, msTo, highFrom, highTo,
                                     m_lockFrom[c], m_lockTo[c] };
            const process_t *fb = m_binFrequency;
            int phaseLockBand = 0;
            int i = lowest;
            while (i <= highest) {
                process_t f = fb[i];
                while (f > g->phaseLockBands[phaseLockBand].f1 &&
                       phaseLockBand + 1 < g->phaseLockBandCount) {
                    ++phaseLockBand;
                }
                // The run ends where the band or a range test changes.
                int end = highest + 1;
                if (phaseLockBand + 1 < g->phaseLockBandCount) {
                    const process_t f1 = g->phaseLockBands[phaseLockBand].f1;
                    end = int(std::partition_point(fb + i + 1, fb + end,
                        [f1](process_t f) { return !(f > f1); }) - fb);
                }
                for (int k = 0; k < 10; ++k) {
                    if (bounds[k] > i && bounds[k] < end) end = bounds[k];
                }
                auto in = [i](int from, int to) { return i >= from && i < to; };
                if (in(resetFrom, resetTo) || in(kickFrom, kickTo) ||
                    in(msFrom, msTo)) {
                    for (int j = i; j < end; ++j) {
                        process_t ph = phase[c][j];
                        outPhase[c][j] = princarg(ph);
                    }
                } else if (inhop == outhop || in(highFrom, highTo)) {
                    for (int j = i; j < end; ++j) {
                        process_t ph = m_unlocked[c][j];
                        outPhase[c][j] = princarg(ph);
                    }
                } else {
                    const bool locked = in(m_lockFrom[c], m_lockTo[c]);
                    const process_t beta =
                        process_t(g->phaseLockBands[phaseLockBand].beta);
                    for (int j = i; j < end; ++j) {
                        int peak = m_currentPeaks[c][j];
                        int prevPeak = m_prevPeaks[c][peak];
                        int peakCh = c;
                        if (locked) {
                            int other = m_greatestChannel[j];
                            if (other != c &&
                                j >= m_lockFrom[other] && j < m_lockTo[other]) {
                                int otherPeak = m_currentPeaks[other][j];
                                int otherPrevPeak = m_prevPeaks[other][otherPeak];
                                if (otherPrevPeak == prevPeak) {
                                    peakCh = other;
                                }
                            }
                        }
                        process_t peakAdvance =
                            m_unlocked[peakCh][peak] - m_prevOutPhase[peakCh][peak];
                        process_t peakNew =
                            m_prevOutPhase[peakCh][prevPeak] + peakAdvance;
                        process_t diff =
                            process_t(phase[c][j]) - process_t(phase[peakCh][peak]);
                        process_t ph = peakNew + beta * diff;
                        outPhase[c][j] = princarg(ph);
                    }
                }
                i = end;
            }
        }
                
        for (int c = 0; c < channels; ++c) {
            for (int i = lowest; i <= highest; ++i) {
                m_prevInPhase[c][i] = phase[c][i];
            }
            for (int i = lowest; i <= highest; ++i) {
                m_prevOutPhase[c][i] = outPhase[c][i];
            }
        }
    }

    void setDebugLevel(int debugLevel) {
        m_log.setDebugLevel(debugLevel);
    }
    
protected:
    Parameters m_parameters;
    Log m_log;
    int m_binCount;
    Peak<process_t> m_peakPicker;
    int **m_currentPeaks;
    int **m_prevPeaks;
    int *m_greatestChannel;
    process_t **m_prevInPhase;
    process_t **m_prevOutPhase;
    process_t **m_unlocked;
    process_t *m_binFrequency; // FADES PATCH 7
    int *m_lockFrom; // FADES PATCH 9: each channel's channelLock bins
    int *m_lockTo;
    bool m_reported;

    bool inRange(process_t f, const Guide::Range &r) {
        return r.present && f >= r.f0 && f < r.f1;
    }

    // FADES PATCH 9: the bins of [lowest, highest] whose frequency is
    // inRange(r), as [from, to): a run, because the bin frequencies grow
    // with the bin. Empty runs come out as from == to.
    void binsInRange(const Guide::Range &r, int lowest, int highest,
                     int &from, int &to) const {
        from = to = lowest;
        if (!r.present) return;
        const process_t *first = m_binFrequency + lowest;
        const process_t *last = m_binFrequency + highest + 1;
        const double f0 = r.f0, f1 = r.f1;
        // The first bin with f >= f0, and the first with !(f < f1)
        from = int(std::partition_point(first, last, [f0](process_t f) {
            return !(f >= f0); }) - m_binFrequency);
        to = int(std::partition_point(first, last, [f1](process_t f) {
            return f < f1; }) - m_binFrequency);
        if (to < from) to = from;
    }

    GuidedPhaseAdvance(const GuidedPhaseAdvance &) =delete;
    GuidedPhaseAdvance &operator=(const GuidedPhaseAdvance &) =delete;
};

}

#endif
