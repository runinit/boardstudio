// BoardStudio patch: skip pairs of unchanged, previously unmarked Case offset segments.
use crate::core::edge_data::OverlayEdgeData;
use crate::core::integer::OverlayInt;
use crate::core::solver::{Solver, Strategy};
use crate::geom::x_segment::XSegment;
use crate::segm::segment::Segment;
use crate::segm::winding::WindingCount;
use crate::split::fragment::Fragment;
use crate::split::grid_layout::{BorderVSegment, FragmentBuffer, GridLayout};
use crate::split::line_mark::LineMark;
use crate::split::snap_radius::SnapRadius;
use crate::split::solver::SplitSolver;
use alloc::vec::Vec;

struct UnmarkedSegments<I: OverlayInt> {
    endpoints: Vec<XSegment<I>>,
    mask: Vec<bool>,
    rescan_positions: Vec<usize>,
}

impl<I: OverlayInt> UnmarkedSegments<I> {
    fn remember<C: WindingCount, D: OverlayEdgeData<C>>(
        &mut self,
        segments: &[Segment<C, I, D>],
        marks: &[LineMark<I>],
    ) {
        self.mask.clear();
        self.mask.resize(segments.len(), true);
        let mut unmarked = segments.len();
        for mark in marks {
            unmarked -= usize::from(core::mem::replace(&mut self.mask[mark.index], false));
        }
        self.endpoints.clear();
        if unmarked >= 2 {
            self.endpoints.reserve(unmarked);
            self.endpoints.extend(
                segments
                    .iter()
                    .zip(&self.mask)
                    .filter_map(|(segment, &unmarked)| unmarked.then_some(segment.x_segment)),
            );
        }
    }

    fn remap<C: WindingCount, D: OverlayEdgeData<C>>(&mut self, segments: &[Segment<C, I, D>]) {
        self.mask.clear();
        if self.endpoints.is_empty() || segments.len() <= 2 {
            return;
        }
        // apply() sorts and merges by both endpoints. Compare exact geometry because
        // splitting and merging can remove edges and change every subsequent index.
        let mut previous = self.endpoints.iter().peekable();
        self.mask.extend(segments.iter().map(|segment| {
            let edge = &segment.x_segment;
            while previous.peek().is_some_and(|prior| *prior < edge) {
                previous.next();
            }
            previous.peek().is_some_and(|prior| *prior == edge)
        }));
    }
}

impl<I> SplitSolver<I>
where
    I: OverlayInt,
{
    pub(super) fn fragment_split<C: WindingCount, D: OverlayEdgeData<C>>(
        &mut self,
        snap_radius: SnapRadius,
        segments: &mut Vec<Segment<C, I, D>>,
        solver: &Solver,
        store: &mut D::Store,
    ) -> bool {
        let layout =
            if let Some(layout) = GridLayout::new(segments.iter().map(|it| it.x_segment), segments.len()) {
                layout
            } else {
                return self.tree_split(snap_radius, segments, solver, store);
            };

        let mut reusable_buffer = Vec::new();
        let mut buffer = FragmentBuffer::new(layout);
        let parallel = cfg!(feature = "allow_multithreading") && solver.multithreading.is_some();
        let mut unmarked =
            (solver.strategy == Strategy::FragPrune && !parallel).then(|| UnmarkedSegments {
                endpoints: Vec::new(),
                mask: Vec::new(),
                rescan_positions: Vec::new(),
            });

        let mut need_to_fix = true;
        let mut any_intersection = false;

        let mut snap_radius = snap_radius;

        while need_to_fix && segments.len() > 2 {
            self.marks.clear();

            buffer.init_fragment_buffer(segments.iter().map(|it| it.x_segment));
            for (i, segment) in segments.iter().enumerate() {
                buffer.add_segment(i, segment.x_segment);
            }

            need_to_fix = self.process(
                snap_radius.radius_squared::<I>(),
                &mut buffer,
                solver,
                unmarked.as_mut(),
            );

            #[cfg(debug_assertions)]
            debug_assert!(buffer.is_on_border_sorted());
            let mut j = 0;
            while j < buffer.on_border.len() {
                let j0 = j;
                let x = buffer.on_border[j].x;
                j += 1;
                while j < buffer.on_border.len() && x == buffer.on_border[j].x {
                    j += 1;
                }

                // Segments ending at the border are stored in the left group.
                // on_border contains only borders with a positive group index.
                let index = buffer.layout.index(x) - 1;
                if let Some(fragments) = buffer.groups.get(index) {
                    self.on_border_split(x, fragments, &mut buffer.on_border[j0..j]);
                }
            }

            if self.marks.is_empty() {
                return any_intersection;
            }

            any_intersection = true;
            buffer.clear();

            // Include border marks. Only a rounded intersection schedules another pass.
            let mut next_pass = unmarked.as_mut().filter(|_| need_to_fix);
            if let Some(state) = next_pass.as_deref_mut() {
                state.remember(segments, &self.marks);
            }
            self.apply(segments, &mut reusable_buffer, solver, store);
            if let Some(state) = next_pass {
                state.remap(segments);
            }

            snap_radius.increment();
        }

        any_intersection
    }

    #[inline]
    fn process(
        &mut self,
        radius_squared: I::WideUInt,
        buffer: &mut FragmentBuffer<I>,
        _solver: &Solver,
        unmarked: Option<&mut UnmarkedSegments<I>>,
    ) -> bool {
        #[cfg(feature = "allow_multithreading")]
        {
            if _solver.multithreading.is_some() {
                return self.parallel_split(radius_squared, buffer);
            }
        }

        self.serial_split(radius_squared, buffer, unmarked)
    }

    #[inline]
    fn serial_split(
        &mut self,
        radius_squared: I::WideUInt,
        buffer: &mut FragmentBuffer<I>,
        mut unmarked: Option<&mut UnmarkedSegments<I>>,
    ) -> bool {
        let mut is_any_round = false;
        for group in buffer.groups.iter_mut() {
            if group.is_empty() {
                continue;
            }
            let any_round = Self::bin_split(
                radius_squared,
                group,
                &mut self.marks,
                unmarked.as_deref_mut(),
            );
            is_any_round = is_any_round || any_round;
        }
        is_any_round
    }

    #[cfg(feature = "allow_multithreading")]
    fn parallel_split(&mut self, radius_squared: I::WideUInt, buffer: &mut FragmentBuffer<I>) -> bool {
        use rayon::iter::IntoParallelRefMutIterator;
        use rayon::iter::ParallelIterator;

        struct TaskResult<I: OverlayInt> {
            any_round: bool,
            marks: Vec<LineMark<I>>,
        }

        debug_assert!(!buffer.groups.is_empty(), "groups.len() >= 1");
        let marks_capacity = self.marks.capacity() / buffer.groups.len();

        let results: Vec<TaskResult<I>> = buffer
            .groups
            .par_iter_mut()
            .map(|group| {
                let mut marks = Vec::with_capacity(marks_capacity);
                let any_round = Self::bin_split(radius_squared, group, &mut marks, None);
                TaskResult { any_round, marks }
            })
            .collect();

        let mut is_any_round = false;
        let mut size = 0;
        for result in results.iter() {
            is_any_round = is_any_round || result.any_round;
            size += result.marks.len();
        }

        if size == 0 {
            return false;
        }

        if self.marks.capacity() < size {
            let additional = size - self.marks.capacity();
            self.marks.reserve(additional);
        }

        for mut result in results.into_iter() {
            self.marks.append(&mut result.marks);
        }

        is_any_round
    }

    fn bin_split(
        radius_squared: I::WideUInt,
        fragments: &mut [Fragment<I>],
        marks: &mut Vec<LineMark<I>>,
        unmarked: Option<&mut UnmarkedSegments<I>>,
    ) -> bool {
        if fragments.len() < 2 {
            return false;
        }

        fragments.sort_unstable_by_key(|a| a.rect.min_y);

        let mut any_round = false;
        if let Some(state) = unmarked.filter(|state| {
            !state.mask.is_empty()
                && fragments
                    .iter()
                    .filter(|f| state.mask[f.index])
                    .nth(1)
                    .is_some()
        }) {
            let mask = &state.mask;
            let rescan = &mut state.rescan_positions;
            rescan.clear();
            rescan.extend(
                fragments
                    .iter()
                    .enumerate()
                    .filter_map(|(i, fragment)| (!mask[fragment.index]).then_some(i)),
            );
            if rescan.is_empty() {
                return false;
            }
            let mut next_rescan = 0;
            for (i, fragment) in fragments.iter().enumerate().take(fragments.len() - 1) {
                if mask[fragment.index] {
                    // The fixed column layout and exact endpoints give the same pair
                    // eligibility as last pass. Only a proper crossing depends on the
                    // snap radius, and that always marks at least one of the two edges.
                    any_round |= Self::scan_following(
                        fragment,
                        rescan[next_rescan..].iter().map(|&j| &fragments[j]),
                        radius_squared,
                        marks,
                    );
                } else {
                    next_rescan += 1;
                    any_round |= Self::scan_following(
                        fragment,
                        fragments[i + 1..].iter(),
                        radius_squared,
                        marks,
                    );
                }
            }
        } else {
            for (i, fragment) in fragments.iter().enumerate().take(fragments.len() - 1) {
                any_round |= Self::scan_following(
                    fragment,
                    fragments[i + 1..].iter(),
                    radius_squared,
                    marks,
                );
            }
        }

        any_round
    }

    #[inline]
    fn scan_following<'a>(
        fi: &Fragment<I>,
        following: impl Iterator<Item = &'a Fragment<I>>,
        radius_squared: I::WideUInt,
        marks: &mut Vec<LineMark<I>>,
    ) -> bool
    where
        I: 'a,
    {
        let mut any_round = false;
        for fj in following {
            if fi.rect.max_y < fj.rect.min_y {
                break;
            }
            if !fi.rect.is_intersect_border_include(&fj.rect) {
                continue;
            }
            // Keep the original operand order for deterministic rounding and tie breaking.
            any_round |= if fi.x_segment < fj.x_segment {
                Self::cross_fragments(fi, fj, radius_squared, marks)
            } else {
                Self::cross_fragments(fj, fi, radius_squared, marks)
            };
        }
        any_round
    }

    fn on_border_split(
        &mut self,
        border_x: I,
        fragments: &[Fragment<I>],
        vertical_segments: &mut [BorderVSegment<I>],
    ) {
        let mut points = Vec::new();
        for fragment in fragments.iter() {
            if fragment.x_segment.b.x == border_x {
                points.push(fragment.x_segment.b)
            }
        }

        if points.is_empty() {
            return;
        }

        points.sort_unstable_by_key(|p0| p0.y);
        vertical_segments.sort_by_key(|s0| s0.y_range.min);

        let mut i = 0;
        for s in vertical_segments.iter() {
            while i < points.len() && points[i].y <= s.y_range.min {
                i += 1;
            }
            let mut j = i;
            while j < points.len() && points[j].y < s.y_range.max {
                self.marks.push(LineMark {
                    index: s.id,
                    point: points[j],
                });
                j += 1;
            }
        }
    }

    fn cross_fragments(
        fi: &Fragment<I>,
        fj: &Fragment<I>,
        radius_squared: I::WideUInt,
        marks: &mut Vec<LineMark<I>>,
    ) -> bool {
        // Fragments select candidate pairs; marks belong to the complete segments.
        // Repeated marks from different columns are deduplicated in apply().
        Self::cross(
            fi.index,
            fj.index,
            &fi.x_segment,
            &fj.x_segment,
            marks,
            radius_squared,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::UnmarkedSegments;
    use crate::core::solver::Solver;
    use crate::geom::x_segment::XSegment;
    use crate::segm::boolean::ShapeCountBoolean;
    use crate::segm::segment::Segment;
    use crate::split::grid_layout::{FragmentBuffer, GridLayout};
    use crate::split::solver::SplitSolver;
    use alloc::vec::Vec;
    use i_float::int::point::IntPoint;

    #[test]
    fn collinear_overlap_starts_in_a_later_column() {
        for (start, end, far_end) in [(80, 100, 150), (180, 300, 400)] {
            for slope in [-1, 0, 1] {
                let segment = |a, b, count| Segment {
                    x_segment: XSegment { a, b },
                    count: ShapeCountBoolean { subj: count, clip: 0 },
                    data: (),
                };
                let point = |x| IntPoint::new(x, slope * x);
                let padding = [
                    segment(IntPoint::new(0, 1000), IntPoint::new(far_end, 1000), 1),
                    segment(IntPoint::new(0, 2000), IntPoint::new(far_end, 2000), 1),
                ];
                let mut input = alloc::vec![
                    segment(point(0), point(end), 1),
                    segment(point(start), point(far_end), 1)
                ];
                input.extend(padding.iter().copied());
                input.sort_unstable();
                let layout = GridLayout::new(input.iter().map(|s| s.x_segment), input.len()).unwrap();
                assert!(layout.index(start) > layout.index(0));
                let mut expected = alloc::vec![
                    segment(point(0), point(start), 1),
                    segment(point(start), point(end), 2),
                    segment(point(end), point(far_end), 1),
                ];
                expected.extend(padding);
                expected.sort_unstable();
                let expected: Vec<_> = expected.iter().map(|s| (s.x_segment, s.count)).collect();
                for solver in [Solver::LIST, Solver::TREE, Solver::FRAG] {
                    let mut actual = input.clone();
                    SplitSolver::new().split_segments(&mut actual, &solver);
                    let actual: Vec<_> = actual.iter().map(|s| (s.x_segment, s.count)).collect();
                    assert_eq!(
                        actual, expected,
                        "{:?}, slope={slope}, start={start}",
                        solver.strategy
                    );
                }
            }
        }
    }

    #[test]
    fn fragments_can_report_a_crossing_outside_their_column() {
        let edges = [
            XSegment {
                a: IntPoint::new(0, 0),
                b: IntPoint::new(100, 1),
            },
            XSegment {
                a: IntPoint::new(0, 1),
                b: IntPoint::new(100, 0),
            },
        ];
        let layout = GridLayout::new(edges.iter().copied(), 4).unwrap();
        assert_eq!(layout.pos(1), 32);
        let mut buffer = FragmentBuffer::new(layout);
        for (index, edge) in edges.into_iter().enumerate() {
            buffer.add_segment(index, edge);
        }
        let mut marks = Vec::new();
        // The first column's enclosures overlap, but the rounded crossing at
        // (50, 1) is in a later column. Marks belong to the complete segments.
        assert!(SplitSolver::<i32>::bin_split(
            1,
            &mut buffer.groups[0],
            &mut marks,
            None,
        ));
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[0].index, 0);
        assert_eq!(marks[1].index, 1);
        for mark in marks {
            assert_eq!(mark.point, IntPoint::new(50, 1));
        }
    }

    #[test]
    fn pruning_preserves_raw_marks_on_the_next_precision_pass() {
        let edges = [
            [0, 0, 100, 1],
            [0, 1, 100, 0],
            [0, 1, 100, 1],
            [0, 1, 100, 3],
        ]
        .map(|[ax, ay, bx, by]| Segment::subject(IntPoint::new(ax, ay), IntPoint::new(bx, by)));
        let scan = |splitter: &mut SplitSolver<i32>,
                    input: &[Segment<ShapeCountBoolean, i32>],
                    radius_squared,
                    state| {
            let layout = GridLayout::new(edges.iter().map(|s| s.x_segment), edges.len()).unwrap();
            let mut buffer = FragmentBuffer::new(layout);
            for (index, segment) in input.iter().enumerate() {
                buffer.add_segment(index, segment.x_segment);
            }
            splitter.marks.clear();
            splitter.serial_split(radius_squared, &mut buffer, state)
        };
        let mut segments = edges.to_vec();
        let mut splitter = SplitSolver::new();
        assert!(scan(&mut splitter, &segments, 1, None));

        let mut state = UnmarkedSegments {
            endpoints: Vec::new(),
            mask: Vec::new(),
            rescan_positions: Vec::new(),
        };
        state.remember(&segments, &splitter.marks);
        assert_eq!(state.endpoints, [edges[2].x_segment, edges[3].x_segment]);
        splitter.apply(&mut segments, &mut Vec::new(), &Solver::FRAG, &mut ());
        state.remap(&segments);

        let stock_rounded = scan(&mut splitter, &segments, 2, None);
        let stock_marks = splitter.marks.clone();
        // Rounding introduces horizontal overlap with the previously unmarked third
        // edge. Both halves meet it in multiple columns and issue repeated marks.
        let third = segments
            .iter()
            .position(|s| s.x_segment == edges[2].x_segment)
            .unwrap();
        assert!(
            stock_marks
                .iter()
                .filter(|mark| mark.index == third && mark.point == IntPoint::new(50, 1))
                .count()
                > 1
        );
        assert_eq!(
            scan(&mut splitter, &segments, 2, Some(&mut state)),
            stock_rounded
        );
        assert!(splitter.marks == stock_marks);
    }

    // Exercise the complete splitter so the tests include selection of the border's
    // neighboring group, not just on_border_split with an already selected group.
    fn assert_border_split(edges: &[[i32; 4]], expected_verticals: &[[i32; 4]]) {
        // Keep the x range at [0, 8]. With 4..15 edges the column width is 4.
        // These isolated edges do not intersect the geometry under test.
        let padding = [[0, 100, 8, 100], [0, 102, 8, 102]];
        for dx in [-11, 0, 7] {
            let segment = |&[ax, ay, bx, by]: &[i32; 4]| Segment {
                x_segment: XSegment {
                    a: IntPoint::new(ax + dx, ay),
                    b: IntPoint::new(bx + dx, by),
                },
                count: ShapeCountBoolean::SUBJ_DIRECT,
                data: (),
            };
            let mut input: Vec<_> = edges.iter().chain(&padding).map(segment).collect();
            input.sort_unstable();
            let layout = GridLayout::new(input.iter().map(|s| s.x_segment), input.len()).unwrap();
            assert_eq!(layout.pos(1), dx + 4);
            assert_eq!(layout.pos(2), dx + 8);

            let mut expected: Vec<_> = edges
                .iter()
                .filter(|e| e[0] != e[2])
                .chain(expected_verticals)
                .chain(&padding)
                .map(segment)
                .collect();
            expected.sort_unstable();
            let expected: Vec<_> = expected.iter().map(|s| (s.x_segment, s.count)).collect();

            for solver in [Solver::LIST, Solver::TREE, Solver::FRAG] {
                for multithreading in [None, solver.multithreading] {
                    let solver = Solver {
                        multithreading,
                        ..solver
                    };
                    let mut actual = input.clone();
                    SplitSolver::new().split_segments(&mut actual, &solver);
                    let actual: Vec<_> = actual.iter().map(|s| (s.x_segment, s.count)).collect();
                    assert_eq!(
                        actual,
                        expected,
                        "strategy={:?}, dx={dx}, multithreading={}",
                        solver.strategy,
                        multithreading.is_some(),
                    );
                }
            }
        }
    }

    #[test]
    fn border_horizontal_endpoint_from_left() {
        // Cover both the first internal border and the rightmost border, where
        // the right group contains only the vertical segment.
        for x in [4, 8] {
            assert_border_split(&[[x, 0, x, 6], [0, 3, x, 3]], &[[x, 0, x, 3], [x, 3, x, 6]]);
        }
    }

    #[test]
    fn border_sloped_endpoints_at_same_point() {
        // Rising and falling edges create duplicate marks at (4, 3).
        assert_border_split(
            &[[4, 0, 4, 6], [0, 0, 4, 3], [0, 6, 4, 3]],
            &[[4, 0, 4, 3], [4, 3, 4, 6]],
        );
    }

    #[test]
    fn border_multiple_points_and_verticals() {
        assert_border_split(
            &[
                [4, 0, 4, 3],
                [4, 5, 4, 8],
                [0, 1, 4, 1],
                [0, 2, 4, 2],
                [0, 6, 4, 6],
                [0, 7, 4, 7],
            ],
            &[
                [4, 0, 4, 1],
                [4, 1, 4, 2],
                [4, 2, 4, 3],
                [4, 5, 4, 6],
                [4, 6, 4, 7],
                [4, 7, 4, 8],
            ],
        );
    }

    #[test]
    fn border_multiple_columns() {
        assert_border_split(
            &[[4, 0, 4, 6], [8, 0, 8, 6], [0, 1, 4, 1], [6, 3, 8, 3]],
            &[[4, 0, 4, 1], [4, 1, 4, 6], [8, 0, 8, 3], [8, 3, 8, 6]],
        );
    }

    #[test]
    fn border_shared_ends_and_outside_points_do_not_split() {
        assert_border_split(
            &[
                [4, 0, 4, 6],
                [0, -1, 4, -1],
                [0, 0, 4, 0],
                [0, 6, 4, 6],
                [0, 7, 4, 7],
            ],
            &[[4, 0, 4, 6]],
        );
    }

    #[test]
    fn border_endpoint_from_right() {
        // This contact is handled inside the right group by bin_split.
        assert_border_split(&[[4, 0, 4, 6], [4, 3, 8, 3]], &[[4, 0, 4, 3], [4, 3, 4, 6]]);
    }

    #[test]
    fn border_first_column_has_no_left_neighbor() {
        assert_border_split(&[[0, 0, 0, 6], [0, 3, 8, 3]], &[[0, 0, 0, 3], [0, 3, 0, 6]]);
    }
}
