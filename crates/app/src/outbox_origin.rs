//! Which of the outbox's commands came from a gesture of the User, and
//! which from the app's own logic (`fades_engine::journal::Origin`): a set
//! recording keeps it, so that a played-back set can tell the User's moves
//! from the app's. Spans are opened around the handling of a gesture (a
//! controller's event, the drawing pass, the keyboard); what is pushed
//! outside them is the app's.

use fades_engine::journal::Origin;

#[derive(Debug, Default)]
pub(crate) struct Gestures {
    /// Closed spans of outbox indices, `[start, end)`, in order.
    spans: Vec<(usize, usize)>,
    /// Where the open span starts, and how deep the openings nest.
    open: Option<usize>,
    depth: u32,
}

impl Gestures {
    /// A gesture's handling starts, the outbox being `at` long.
    pub(crate) fn begin(&mut self, at: usize) {
        if self.depth == 0 {
            self.open = Some(at);
        }
        self.depth += 1;
    }

    /// A gesture's handling ends, the outbox being `at` long.
    pub(crate) fn end(&mut self, at: usize) {
        self.depth = self.depth.saturating_sub(1);
        if self.depth == 0
            && let Some(start) = self.open.take()
            && at > start
        {
            self.spans.push((start, at));
        }
    }

    /// The outbox was cut back to `len` commands.
    pub(crate) fn truncate(&mut self, len: usize) {
        self.spans.retain_mut(|(start, end)| {
            *end = (*end).min(len);
            *start < *end
        });
        if let Some(start) = &mut self.open {
            *start = (*start).min(len);
        }
    }

    /// The origin of each of the outbox's `len` commands, which are taken
    /// from it now; a span still open carries on from the new start.
    pub(crate) fn take(&mut self, len: usize) -> Vec<Origin> {
        let mut origins = vec![Origin::App; len];
        let open = self.open.map(|start| (start, len));
        for (start, end) in self.spans.drain(..).chain(open) {
            for origin in origins.iter_mut().take(end.min(len)).skip(start) {
                *origin = Origin::Gesture;
            }
        }
        if self.open.is_some() {
            self.open = Some(0);
        }
        origins
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const G: Origin = Origin::Gesture;
    const A: Origin = Origin::App;

    #[test]
    fn commands_inside_a_span_are_gestures_the_rest_the_apps() {
        let mut g = Gestures::default();
        g.begin(1);
        g.end(3);
        assert_eq!(g.take(4), [A, G, G, A]);
        assert_eq!(g.take(2), [A, A], "taken spans are forgotten");
    }

    #[test]
    fn nested_spans_close_with_the_outermost() {
        let mut g = Gestures::default();
        g.begin(0);
        g.begin(1);
        g.end(2);
        g.end(3);
        assert_eq!(g.take(4), [G, G, G, A]);
    }

    #[test]
    fn a_cut_outbox_cuts_its_spans() {
        let mut g = Gestures::default();
        g.begin(1);
        g.end(4);
        g.truncate(2);
        assert_eq!(g.take(3), [A, G, A]);
    }

    #[test]
    fn a_span_open_at_a_flush_carries_on_after_it() {
        let mut g = Gestures::default();
        g.begin(2);
        assert_eq!(g.take(3), [A, A, G]);
        g.end(2);
        assert_eq!(g.take(3), [G, G, A]);
    }

    #[test]
    fn an_empty_span_marks_nothing() {
        let mut g = Gestures::default();
        g.begin(2);
        g.end(2);
        assert_eq!(g.take(3), [A, A, A]);
    }
}
