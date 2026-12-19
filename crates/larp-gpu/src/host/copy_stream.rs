//! Bypass the copy-span planner when uploads are already disjoint.

use super::{CopySpan, FastMap, Reuse, copy_spans};

pub(super) struct Upload {
    pub(super) to: usize,
    pub(super) from: usize,
    pub(super) at: u64,
    pub(super) offset: u64,
    pub(super) len: u64,
    pub(super) class: usize,
}

pub(super) enum Plan {
    Direct(usize),
    SmallSpans(smallvec::SmallVec<[CopySpan; 7]>),
    Spans(Vec<CopySpan>),
}

/// The common case is grouped by destination, with increasing offsets.
fn linear(n: usize, upload: &impl Fn(usize) -> Upload) -> bool {
    let mut previous = None;
    for index in 0..n {
        let c = upload(index);
        let Some(end) = c.at.checked_add(c.len) else { return false };
        if c.len == 0 || previous.is_some_and(|(to, end)| c.to < to || (c.to == to && c.at < end)) {
            return false;
        }
        previous = Some((c.to, end));
    }
    true
}

/// Also accept interleaved uploads when each destination is ordered on its
/// own. Keep the number of comparisons per upload bounded.
fn interleaved(n: usize, upload: &impl Fn(usize) -> Upload) -> bool {
    let mut ends = [(0usize, 0u64); 8];
    let mut used = 0;
    for index in 0..n {
        let c = upload(index);
        let Some(end) = c.at.checked_add(c.len) else { return false };
        if c.len == 0 {
            return false;
        }
        if let Some((_, last)) = ends[..used].iter_mut().find(|(to, _)| *to == c.to) {
            if c.at < *last {
                return false;
            }
            *last = end;
        } else {
            if used == ends.len() {
                return false;
            }
            ends[used] = (c.to, end);
            used += 1;
        }
    }
    true
}

/// Resolve tiny unordered batches without allocating the general planner's
/// sorted input, output and heap. At most four uploads can be active, so
/// a fixed local array can find the latest one without heap operations.
fn small_spans(n: usize, upload: &impl Fn(usize) -> Upload) -> Option<smallvec::SmallVec<[CopySpan; 7]>> {
    let mut ranges = [(0, 0, 0, 0); 4];
    let mut used = 0;
    for i in 0..n {
        let c = upload(i);
        if c.len != 0 {
            ranges[used] = (c.to, c.at, i, c.at.checked_add(c.len)?);
            used += 1;
        }
    }
    let ranges = &mut ranges[..used];
    ranges.sort_unstable();
    let mut spans = smallvec::SmallVec::<[CopySpan; 7]>::new();
    for buffer in ranges.chunk_by(|a, b| a.0 == b.0) {
        let mut next = 0;
        let mut at = buffer[0].1;
        loop {
            while next < buffer.len() && buffer[next].1 <= at {
                next += 1;
            }
            let mut chosen = None;
            for &(_, _, i, end) in &buffer[..next] {
                if end > at && chosen.is_none_or(|(previous, _)| i > previous) {
                    chosen = Some((i, end));
                }
            }
            let boundary = buffer.get(next).map(|range| range.1);
            let Some((copy, end)) = chosen else {
                let Some(from) = boundary else { break };
                at = from;
                continue;
            };
            let to = boundary.map_or(end, |from| from.min(end));
            if let Some(last) = spans.last_mut()
                && last.copy == copy && last.to == at
            {
                last.to = to;
            } else {
                spans.push(CopySpan { copy, from: at, to });
            }
            at = to;
        }
    }
    Some(spans)
}

/// Streaming chunks can arrive interleaved across many destinations. Track
/// each destination end: monotonically increasing disjoint ranges need no sort.
fn ordered_destinations(n: usize, upload: &impl Fn(usize) -> Upload) -> bool {
    thread_local! {
        static ENDS: std::cell::Cell<FastMap<usize, u64>> = std::cell::Cell::new(FastMap::default());
    }
    let mut ends = ENDS.take();
    let ordered = (0..n).all(|i| {
        let c = upload(i);
        let Some(end) = c.at.checked_add(c.len) else { return false };
        if c.len == 0 {
            return false;
        }
        let previous = ends.entry(c.to).or_insert(0);
        if c.at < *previous {
            return false;
        }
        *previous = end;
        true
    });
    ends.reuse();
    ENDS.set(ends);
    ordered
}

pub(super) fn prepare(n: usize, upload: impl Fn(usize) -> Upload) -> Plan {
    if linear(n, &upload) || (n >= 16 && interleaved(n, &upload)) || (n > 4 && ordered_destinations(n, &upload)) {
        Plan::Direct(n)
    } else if n <= 4 && let Some(spans) = small_spans(n, &upload) {
        Plan::SmallSpans(spans)
    } else {
        Plan::Spans(copy_spans((0..n).map(|i| {
            let c = upload(i);
            (c.to, c.at, c.len)
        })))
    }
}

impl Plan {
    pub(super) fn is_empty(&self) -> bool {
        match self {
            Self::Direct(n) => *n == 0,
            Self::SmallSpans(spans) => spans.is_empty(),
            Self::Spans(spans) => spans.is_empty(),
        }
    }

    /// Emit (upload index, destination offset, source offset, length).
    pub(super) fn emit(
        &self,
        upload: impl Fn(usize) -> Upload,
        copy: impl FnMut(usize, u64, u64, u64),
    ) {
        match self {
            Self::Direct(n) => emit(
                (0..*n).map(|i| (i, upload(i))),
                copy,
            ),
            Self::SmallSpans(spans) => emit_spans(spans, upload, copy),
            Self::Spans(spans) => emit_spans(spans, upload, copy),
        }
    }
}

fn emit_spans(
    spans: &[CopySpan],
    upload: impl Fn(usize) -> Upload,
    copy: impl FnMut(usize, u64, u64, u64),
) {
    emit(spans.iter().map(|span| {
        let mut c = upload(span.copy);
        c.offset += span.from - c.at;
        c.at = span.from;
        c.len = span.to - span.from;
        (span.copy, c)
    }), copy);
}

fn emit(
    mut uploads: impl Iterator<Item = (usize, Upload)>,
    mut copy: impl FnMut(usize, u64, u64, u64),
) {
    let Some((mut first, mut current)) = uploads.next() else { return };
    for (index, next) in uploads {
        if (current.to, current.from, current.class) == (next.to, next.from, next.class)
            && current.at.checked_add(current.len) == Some(next.at)
            && current.offset.checked_add(current.len) == Some(next.offset)
            && let Some(length) = current.len.checked_add(next.len)
        {
            current.len = length;
        } else {
            copy(first, current.at, current.offset, current.len);
            first = index;
            current = next;
        }
    }
    copy(first, current.at, current.offset, current.len);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nexus_copy_stream_skips_sort_for_many_independent_objects() {
        let info = |i| Upload { to: 256 - i, from: 1000, at: 0, offset: i as u64 * 4, len: 4, class: 0 };
        for count in [5, 17, 128] {
            let plan = prepare(count, info);
            assert!(matches!(plan, Plan::Direct(n) if n == count));
            let mut emitted = Vec::new();
            plan.emit(info, |i, at, offset, len| emitted.push((i, at, offset, len)));
            assert_eq!(emitted, (0..count).map(|i| (i, 0, i as u64 * 4, 4)).collect::<Vec<_>>());
        }
        // Duplicate destination at the same offset still needs last-writer
        // handling, and a later call must not see keys from this batch.
        let overlap = |i| Upload { to: if i == 9 { 256 } else { 256 - i }, ..info(i) };
        assert!(!matches!(prepare(10, overlap), Plan::Direct(_)));
        assert!(matches!(prepare(10, info), Plan::Direct(10)));
    }

    #[test]
    fn nexus_many_interleaved_uploads_keep_every_byte_and_detect_overlap() {
        let info = |i| Upload {
            to: i % 17, from: 100, at: (i / 17 * 8) as u64,
            offset: (i * 8) as u64, len: 8, class: 0,
        };
        let plan = prepare(153, info);
        assert!(matches!(plan, Plan::Direct(153)));
        let capture = |plan: Plan| {
            let mut bytes = std::collections::BTreeMap::new();
            plan.emit(info, |i, at, offset, len| {
                for byte in 0..len {
                    bytes.insert((info(i).to, at + byte), offset + byte);
                }
            });
            bytes
        };
        let expected = copy_spans((0..153).map(|i| {
            let c = info(i);
            (c.to, c.at, c.len)
        }));
        assert_eq!(capture(plan), capture(Plan::Spans(expected)));
        let overlap = |i| {
            let mut c = info(i);
            if i == 152 { c.at -= 1; }
            c
        };
        assert!(matches!(prepare(153, overlap), Plan::Spans(_)));
        assert!(matches!(prepare(153, info), Plan::Direct(153)));
    }

    #[test]
    fn direct_uploads_fold_only_matching_adjacent_ranges() {
        let info = |index| Upload {
            to: 0,
            from: 1,
            at: (index * 4) as u64,
            offset: (index * 4) as u64,
            len: 4,
            class: usize::from(index == 2),
        };
        let plan = prepare(3, info);
        assert!(matches!(plan, Plan::Direct(3)));
        let mut sent = Vec::new();
        plan.emit(info, |index, at, offset, len| sent.push((index, at, offset, len)));
        assert_eq!(sent, [(0, 0, 0, 8), (2, 8, 8, 4)]);
    }

    #[test]
    fn nexus_small_copy_planner_matches_last_writer_across_overlaps_and_buffers() {
        let mut state = 11u32;
        let mut bits = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            state >> 16
        };
        let mut exercised = 0;
        for _ in 0..4096 {
            let input: [(usize, u64, u64); 4] = std::array::from_fn(|_| {
                ((bits() % 3) as usize, u64::from(bits() % 20), u64::from(bits() % 16))
            });
            let upload = |index: usize| {
                let (to, at, len) = input[index];
                Upload { to, from: index % 2, at, offset: index as u64 * 32, len, class: 0 }
            };
            let plan = prepare(input.len(), upload);
            if let Plan::SmallSpans(ref spans) = plan {
                exercised += 1;
                assert!(!spans.spilled());
                let expected = copy_spans(input.into_iter());
                let key = |s: &CopySpan| (s.copy, s.from, s.to);
                assert!(spans.iter().map(key).eq(expected.iter().map(key)));
                let capture = |plan: Plan| {
                    let mut out = Vec::new();
                    plan.emit(upload, |i, at, offset, len| out.push((i, at, offset, len)));
                    out
                };
                assert_eq!(capture(plan), capture(Plan::Spans(expected)));
            }
        }
        assert!(exercised > 1000);
    }

    #[test]
    fn nexus_small_copy_planner_fits_the_seven_span_worst_case() {
        let input = [(0, 0, 8), (0, 1, 1), (0, 3, 1), (0, 5, 1)];
        let info = |index: usize| {
            let (to, at, len) = input[index];
            Upload { to, from: index, at, offset: 0, len, class: 0 }
        };
        let Plan::SmallSpans(spans) = prepare(input.len(), info) else { panic!("expected inline plan") };
        assert_eq!(spans.len(), 7);
        assert!(!spans.spilled());
        assert_eq!(spans.iter().map(|s| s.copy).collect::<Vec<_>>(), [0, 1, 0, 2, 0, 3, 0]);
    }

    #[test]
    fn interleaved_uploads_need_disjoint_preordered_destinations() {
        let info = |index: usize| Upload {
            to: index % 2,
            from: 2,
            at: (index / 2 * 4) as u64,
            offset: (index * 4) as u64,
            len: 4,
            class: 0,
        };
        assert!(matches!(prepare(16, info), Plan::Direct(16)));
        let overlapping = |index| {
            let mut c = info(index);
            if index == 14 {
                c.at -= 2;
            }
            c
        };
        let plan = prepare(16, overlapping);
        assert!(matches!(plan, Plan::Spans(_)));
        let mut sent = Vec::new();
        plan.emit(overlapping, |index, at, offset, len| {
            if index == 12 || index == 14 {
                sent.push((index, at, offset, len));
            }
        });
        assert_eq!(sent, [(12, 24, 48, 2), (14, 26, 56, 4)]);
    }
}
