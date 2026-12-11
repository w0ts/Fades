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
    compatible with the licence above): the R3 synthesis accumulator as
    a window that slides along a buffer twice its length. Moving the
    accumulator along by a hop no longer shifts all its values down: the
    window's start moves, and only once it reaches the end of the buffer
    are the live values moved back to the front. The values themselves
    are the same as with the shift, so the output does not change.
*/

#ifndef RUBBERBAND_FADES_SLIDING_BUFFER_H
#define RUBBERBAND_FADES_SLIDING_BUFFER_H

#include "FixedVector.h"
#include "VectorOps.h"

namespace RubberBand {

template <typename T>
class FadesSlidingBuffer
{
public:
    /** A window of n values, all zero, in a buffer of 2n. Allocates. */
    explicit FadesSlidingBuffer(int n) :
        m_n(n), m_start(0), m_buffer(2 * n, T()) { }

    /** The window's length. */
    int size() const { return m_n; }

    /** The window's first value; the window is size() values long. */
    T *data() { return m_buffer.data() + m_start; }
    const T *data() const { return m_buffer.data() + m_start; }

    /** Drops the first hop values and appends hop zeros: what moving
        the values down by hop and zeroing the last hop did. 0 <= hop <= n. */
    void advance(int hop) {
        const int capacity = 2 * m_n;
        if (m_start + hop + m_n > capacity) {
            v_move(m_buffer.data(), m_buffer.data() + m_start + hop, m_n - hop);
            m_start = 0;
        } else {
            m_start += hop;
        }
        v_zero(m_buffer.data() + m_start + m_n - hop, hop);
    }

    /** All zero again, the window at the front. */
    void reset() {
        v_zero(m_buffer.data(), 2 * m_n);
        m_start = 0;
    }

private:
    int m_n;
    int m_start;
    FixedVector<T> m_buffer;

    FadesSlidingBuffer(const FadesSlidingBuffer &) =delete;
    FadesSlidingBuffer &operator=(const FadesSlidingBuffer &) =delete;
};

}

#endif
