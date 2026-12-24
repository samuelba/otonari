//! Dragging a row of a list to another place.

/// How close to the edge of the screen a list starts to scroll.
const EDGE: f32 = 56.0;
/// In pixels per second, right at the edge.
const FASTEST: f32 = 900.0;

/// The row that the dragged one would be put in front of, or how many there are for the end. `rows`
/// has the top and the height of each while nothing is dragged, and row `from` is held with its top
/// at `top`. Another row makes room once half of it is covered.
pub fn landing(rows: impl IntoIterator<Item = (f32, f32)>, from: usize, top: f32) -> usize {
    let rows: Vec<_> = rows.into_iter().collect();
    let Some((_, height)) = rows.get(from) else {
        return from;
    };
    let bottom = top + height;
    let middles = || rows.iter().map(|(top, height)| top + height / 2.0);
    let above = middles().take(from).position(|middle| top < middle);
    let below = middles()
        .skip(from + 1)
        .take_while(|middle| bottom > *middle);
    match (above, below.count()) {
        (Some(before), _) => before,
        (None, 0) => from,
        (None, passed) => from + 1 + passed,
    }
}

/// Which way `row` makes room, in heights of the dragged row, which is not moved here.
pub fn aside(row: usize, from: usize, before: usize) -> i8 {
    if from < row && row < before {
        -1
    } else {
        i8::from(before <= row && row < from)
    }
}

/// How fast a list scrolls while the pointer drags at `y` and the list is seen from `top` to
/// `bottom`. Negative is up.
pub fn edge_speed(y: f32, top: f32, bottom: f32) -> f32 {
    let edge = EDGE.min((bottom - top) / 4.0).max(1.0);
    let up = ((top + edge - y) / edge).clamp(0.0, 1.0);
    let down = ((y - bottom + edge) / edge).clamp(0.0, 1.0);
    (down - up) * FASTEST
}

#[cfg(test)]
#[allow(clippy::float_cmp)] // these are exact
mod tests {
    use super::*;

    const ROWS: [(f32, f32); 4] = [(0.0, 10.0), (10.0, 10.0), (20.0, 10.0), (30.0, 10.0)];

    #[test]
    fn a_row_lands_where_it_covers_half_of_another() {
        for (from, top, before) in [
            (1, 10.0, 1),
            (1, 14.0, 1),
            (1, 16.0, 3),
            (1, 26.0, 4),
            (1, 99.0, 4),
            (1, 6.0, 1),
            (1, 4.0, 0),
            (3, -50.0, 0),
            (3, 14.0, 1),
            (0, 0.0, 0),
        ] {
            assert_eq!(landing(ROWS, from, top), before, "{from} at {top}");
        }
        assert_eq!(landing([], 0, 5.0), 0);
    }

    #[test]
    fn the_rows_between_make_room() {
        let all = |from, before| [0, 1, 2, 3].map(|row| aside(row, from, before));
        assert_eq!(all(0, 3), [0, -1, -1, 0]);
        assert_eq!(all(3, 1), [0, 1, 1, 0]);
        assert_eq!(all(2, 2), [0; 4]);
    }

    #[test]
    fn a_list_scrolls_only_at_its_edges() {
        assert_eq!(edge_speed(300.0, 0.0, 600.0), 0.0);
        assert_eq!(edge_speed(-20.0, 0.0, 600.0), -FASTEST);
        assert_eq!(edge_speed(600.0, 0.0, 600.0), FASTEST);
        let slow = edge_speed(570.0, 0.0, 600.0);
        assert!(slow > 0.0 && slow < FASTEST);
    }
}
