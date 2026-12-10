/* -*- c-basic-offset: 4 indent-tabs-mode: nil -*-  vi:set ts=8 sts=4 sw=4: */

/*
    Rubber Band Library (Fades patch set, see FADES-PATCHES.md)
    An audio time-stretching and pitch-shifting library.
    Copyright 2007-2024 Particular Programs Ltd.

    This program is free software; you can redistribute it and/or
    modify it under the terms of the GNU General Public License as
    published by the Free Software Foundation; either version 2 of the
    License, or (at your option) any later version.  See the file
    COPYING included with this distribution for more information.

    This file is an addition of the Fades project (GPL-3.0-or-later,
    compatible with the licence above): exact replacements for the
    median filters of the R3 bin classifier. A median is a selection, so
    any correct method gives the same value as MovingMedian: these use
    sorting networks (verified by the 0-1 principle) on whole rows of
    bins at once, which the compiler turns into min/max vector code.
*/

#ifndef RUBBERBAND_FADES_MEDIAN_H
#define RUBBERBAND_FADES_MEDIAN_H

#include <algorithm>
#include <vector>

namespace RubberBand {

namespace fades_median {

// A compare-exchange: afterwards a <= b. Both are plain selects, so the
// result is exact for any values that are not NaN.
#define FADES_CE(a, b) { T lo_ = (b) < (a) ? (b) : (a); T hi_ = (b) < (a) ? (a) : (b); (a) = lo_; (b) = hi_; }

/** The median (5th smallest) of nine values, in place. 19 exchanges. */
template <typename T>
inline T median9(T p0, T p1, T p2, T p3, T p4, T p5, T p6, T p7, T p8)
{
    FADES_CE(p1, p2); FADES_CE(p4, p5); FADES_CE(p7, p8);
    FADES_CE(p0, p1); FADES_CE(p3, p4); FADES_CE(p6, p7);
    FADES_CE(p1, p2); FADES_CE(p4, p5); FADES_CE(p7, p8);
    FADES_CE(p0, p3); FADES_CE(p5, p8); FADES_CE(p4, p7);
    FADES_CE(p3, p6); FADES_CE(p1, p4); FADES_CE(p2, p5);
    FADES_CE(p4, p7); FADES_CE(p4, p2); FADES_CE(p6, p4);
    FADES_CE(p4, p2);
    return p4;
}

/** The lower median (5th smallest, index 4) of ten values. 26 exchanges. */
template <typename T>
inline T median10(T p0, T p1, T p2, T p3, T p4, T p5, T p6, T p7, T p8, T p9)
{
    FADES_CE(p0, p8); FADES_CE(p1, p9); FADES_CE(p2, p7); FADES_CE(p3, p5);
    FADES_CE(p4, p6); FADES_CE(p0, p2); FADES_CE(p1, p4); FADES_CE(p5, p8);
    FADES_CE(p7, p9); FADES_CE(p0, p3); FADES_CE(p2, p4); FADES_CE(p5, p7);
    FADES_CE(p6, p9); FADES_CE(p0, p1); FADES_CE(p3, p6); FADES_CE(p8, p9);
    FADES_CE(p1, p5); FADES_CE(p2, p3); FADES_CE(p4, p8); FADES_CE(p6, p7);
    FADES_CE(p1, p2); FADES_CE(p3, p5); FADES_CE(p4, p6);
    FADES_CE(p2, p3); FADES_CE(p4, p5);
    FADES_CE(p3, p4);
    return p4;
}

#undef FADES_CE

/** The median ((m-1)/2 of the sorted values) of m <= 16 values, by insertion. */
template <typename T>
inline T median_small(const T *v, int m)
{
    T s[16];
    for (int i = 0; i < m; ++i) {
        T x = v[i];
        int j = i;
        while (j > 0 && s[j - 1] > x) {
            s[j] = s[j - 1];
            --j;
        }
        s[j] = x;
    }
    return s[(m - 1) / 2];
}

}

/**
 * The horizontal filters of the bin classifier: one median of the last
 * nine values per bin, for all bins at once. Same output as a
 * MovingMedianStack of length 9 (also while it is still filling).
 */
template <typename T>
class MedianRows9
{
    static constexpr int SIZE = 9;

public:
    MedianRows9(int bins) :
        m_bins(bins),
        m_rows(size_t(bins) * SIZE, T()),
        m_fill(0),
        m_head(0)
    { }

    void reset() {
        m_fill = 0;
        m_head = 0;
    }

    /** Push one value per bin and write each bin's median to out. */
    void pushAndGet(const T *const mag, T *const out) {
        const int n = m_bins;
        T *const row = m_rows.data() + size_t(m_head) * n;
        for (int i = 0; i < n; ++i) {
            T v = mag[i];
            row[i] = (v != v) ? T() : v; // as MovingMedian: NaN counts as 0
        }
        if (m_fill < SIZE) ++m_fill;
        m_head = (m_head + 1) % SIZE;
        if (m_fill < SIZE) {
            // Rows 0..m_fill-1 hold the values so far (the head has not wrapped).
            for (int i = 0; i < n; ++i) {
                T v[SIZE];
                for (int k = 0; k < m_fill; ++k) v[k] = m_rows[size_t(k) * n + i];
                out[i] = fades_median::median_small(v, m_fill);
            }
            return;
        }
        const T *const r = m_rows.data();
        const T *const r0 = r, *const r1 = r + n, *const r2 = r + 2 * n,
            *const r3 = r + 3 * n, *const r4 = r + 4 * n, *const r5 = r + 5 * n,
            *const r6 = r + 6 * n, *const r7 = r + 7 * n, *const r8 = r + 8 * n;
        for (int i = 0; i < n; ++i) {
            out[i] = fades_median::median9<T>(r0[i], r1[i], r2[i], r3[i], r4[i],
                                              r5[i], r6[i], r7[i], r8[i]);
        }
    }

private:
    int m_bins;
    std::vector<T> m_rows;
    int m_fill;
    int m_head;
};

/**
 * The vertical filter of the bin classifier: the median of a window of ten
 * values across the bins, as MovingMedian<T>::filter with a length of 10
 * (the window of output i covers bins i-4 .. i+5, cut to the array; a
 * median of m values is the one at (m-1)/2 of their sorted order).
 * `in` must hold no NaN (the caller maps those to 0) and must not overlap `out`.
 */
template <typename T>
void medianFilter10(const T *const in, T *const out, const int n)
{
    constexpr int LEN = 10;
    auto edge = [&](int i) {
        int lo = std::max(0, i - 4);
        int hi = std::min(n - 1, i + 5);
        out[i] = fades_median::median_small(in + lo, hi - lo + 1);
    };
    if (n < LEN + 2) {
        for (int i = 0; i < n; ++i) edge(i);
        return;
    }
    for (int i = 0; i < 4; ++i) edge(i);
    for (int i = 4; i <= n - 6; ++i) {
        const T *w = in + i - 4;
        out[i] = fades_median::median10<T>(w[0], w[1], w[2], w[3], w[4],
                                           w[5], w[6], w[7], w[8], w[9]);
    }
    for (int i = n - 5; i < n; ++i) edge(i);
}

}

#endif
