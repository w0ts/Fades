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

#ifndef RUBBERBAND_PEAK_H
#define RUBBERBAND_PEAK_H

#include <vector>
#include <algorithm>

namespace RubberBand
{

template <typename T, typename GreaterThan = std::greater<T>>
class Peak
{
public:
    /** Peak picker for array of length n. This allocates on
        construction an internal buffer for temporary values, to be
        used within the peak-picking functions, so that it does not
        have to allocate when used. It does not have persistent state.
    */
    Peak(int n) :
        m_n(n),
        m_locations(n, 0),
        m_good(n, 1) { }

    /** Find the nearest peak to each bin, and optionally the next
        highest peak above each bin, within an array v, where a peak
        is a value greater than the p nearest neighbours on each
        side. The array must have length n where n is the size passed
        the the constructor.
    */
    void findNearestAndNextPeaks(const T *v,
                                 int p,
                                 int *nearest,
                                 int *next = nullptr)
    {
        findNearestAndNextPeaks(v, 0, m_n, p, nearest, next);
    }

    /** As above but consider only the range of size rangeCount from
        index rangeStart. Write rangeCount results into nearest and
        optionally next, starting to write at index rangeStart - so
        these arrays must have the full length even if rangeCount is
        shorter. Leave the rest of nearest and/or next unmodified.
    */
    void findNearestAndNextPeaks(const T *v,
                                 int rangeStart,
                                 int rangeCount,
                                 int p,
                                 int *nearest,
                                 int *next = nullptr)
    {
        int nPeaks = 0;
        int n = rangeStart + rangeCount;
        GreaterThan greater;

        // FADES PATCH 3: the same test for every bin (greater than the p
        // bins on the left, not less than the p on the right, cut to the
        // range), made one distance at a time over the whole range, so the
        // compiler runs it as vector code with no data-dependent branches.
        int *const good = m_good.data(); // good[i - rangeStart], sized in the constructor
        const int off = rangeStart;
        const int lo = rangeStart + p; // [lo, hi) have all their neighbours
        const int hi = n - p;
        if (p >= 1 && p <= 6 && lo < hi) {
            // Edges: the test cut to the range, bin by bin.
            auto edge = [&](int i) {
                int g = 1;
                for (int d = 1; d <= p; ++d) {
                    if (i - d >= rangeStart) g &= int(greater(v[i], v[i - d]));
                    if (i + d < n) g &= int(!greater(v[i + d], v[i]));
                }
                good[i - off] = g;
            };
            for (int i = rangeStart; i < lo; ++i) edge(i);
            for (int i = hi; i < n; ++i) edge(i);
            switch (p) {
            case 1: interior<1>(v, good - off, lo, hi); break;
            case 2: interior<2>(v, good - off, lo, hi); break;
            case 3: interior<3>(v, good - off, lo, hi); break;
            case 4: interior<4>(v, good - off, lo, hi); break;
            case 5: interior<5>(v, good - off, lo, hi); break;
            default: interior<6>(v, good - off, lo, hi); break;
            }
        } else {
            std::fill(good, good + (rangeCount > 0 ? rangeCount : 0), 1);
            for (int d = 1; d <= p; ++d) {
                for (int i = rangeStart + d; i < n; ++i) {
                    good[i - off] &= int(greater(v[i], v[i - d]));
                }
                for (int i = rangeStart; i < n - d; ++i) {
                    good[i - off] &= int(!greater(v[i + d], v[i]));
                }
            }
        }
        if (!next && nearest) {
            // FADES PATCH 8: the nearest peak of every bin in two scans with
            // no data-dependent branches (the run-by-run fill of patch 3
            // mispredicted on every short run): the last peak at or before
            // each bin, then, going back, the first at or after it, and the
            // nearer of the two (the later one on a tie). Before the first
            // peak that peak, after the last that one, with no peak the bin
            // itself: what the loop below works out.
            int *const before = m_locations.data(); // before[i - rangeStart]
            int last = -1;
            for (int i = rangeStart; i < n; ++i) {
                last = good[i - off] ? i : last;
                before[i - off] = last;
            }
            int after = -1;
            for (int i = n - 1; i >= rangeStart; --i) {
                after = good[i - off] ? i : after;
                const int b = before[i - off];
                const int between = (after - i <= i - b) ? after : b;
                const int onlyAfter = after < 0 ? i : after;
                nearest[i] = b < 0 ? onlyAfter : (after < 0 ? b : between);
            }
            return;
        }

        for (int i = rangeStart; i < n; ++i) {
            m_locations[nPeaks] = i;
            nPeaks += good[i - off];
        }

        int pp = rangeStart - 1;
        for (int i = rangeStart, j = 0; i < n; ++i) {
            int np = i;
            if (j < nPeaks) {
                np = m_locations[j];
            } else if (nPeaks > 0) {
                np = m_locations[nPeaks-1];
            }
            if (next) {
                if (pp == i || j >= nPeaks) {
                    next[i] = i;
                } else {
                    next[i] = np;
                }
            }
            if (nearest) {
                if (j == 0) {
                    nearest[i] = np;
                } else {
                    if (np - i <= i - pp) {
                        nearest[i] = np;
                    } else {
                        nearest[i] = pp;
                    }
                }
            }
            while (j < nPeaks && m_locations[j] <= i) {
                pp = np;
                ++j;
            }
        }
    }

protected:
    // FADES PATCH 3: the peak test of bins whose p neighbours on each side
    // all lie in the range, with p known at compile time so that the
    // compiler unrolls it and vectorises across the bins.
    template <int P>
    static void interior(const T *v, int *goodAt, int lo, int hi) {
        GreaterThan greater;
        for (int i = lo; i < hi; ++i) {
            const T x = v[i];
            int g = 1;
            for (int d = 1; d <= P; ++d) {
                g &= int(greater(x, v[i - d])) & int(!greater(v[i + d], x));
            }
            goodAt[i] = g;
        }
    }

    int m_n;
    std::vector<int> m_locations;
    std::vector<int> m_good; // FADES PATCH 3 (scratch)
};


}

#endif
