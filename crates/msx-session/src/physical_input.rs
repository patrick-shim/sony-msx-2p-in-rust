//! Ordered host edges held long enough for guest keyboard scanning. These are
//! emulated-frame deadlines, independent of host scheduling and wall time.
use std::collections::VecDeque;

pub(crate) const MIN_KEY_FRAMES: u64 = 3;
const MAX_EDGES: usize = 256;
type Matrix = [[bool; 8]; 16];

#[derive(Clone, Copy)]
struct Edge {
    row: usize,
    column: usize,
    pressed: bool,
}
#[derive(Default)]
pub(crate) struct PhysicalInput {
    desired: Matrix,
    pressed_at: [[Option<u64>; 8]; 16],
    released_at: [[Option<u64>; 8]; 16],
    queue: VecDeque<Edge>,
}
impl PhysicalInput {
    pub fn clear(&mut self) {
        self.desired = [[false; 8]; 16];
        self.pressed_at = [[None; 8]; 16];
        self.released_at = [[None; 8]; 16];
        self.queue.clear();
    }
    pub fn edge(&mut self, row: u8, column: u8, pressed: bool) -> Result<(), &'static str> {
        let row = usize::from(row);
        let column = usize::from(column);
        if self.desired[row][column] == pressed {
            // Native auto-repeat key-down events must neither duplicate a tap
            // nor restart its minimum duration.
            return Ok(());
        }
        if self.queue.len() == MAX_EDGES {
            return Err("Physical keyboard queue is full; all input was released");
        }
        self.desired[row][column] = pressed;
        self.queue.push_back(Edge {
            row,
            column,
            pressed,
        });
        Ok(())
    }
    pub fn advance(&mut self, frame: u64, visible: &mut Matrix) -> bool {
        let mut changed = false;
        while let Some(edge) = self.queue.front().copied() {
            let previous = if edge.pressed {
                self.released_at[edge.row][edge.column]
            } else {
                self.pressed_at[edge.row][edge.column]
            };
            if previous.is_some_and(|previous| frame < previous.saturating_add(MIN_KEY_FRAMES)) {
                break;
            }
            self.queue.pop_front();
            visible[edge.row][edge.column] = edge.pressed;
            let changed_at = if edge.pressed {
                &mut self.pressed_at
            } else {
                &mut self.released_at
            };
            changed_at[edge.row][edge.column] = Some(frame);
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn consecutive_edges_have_a_minimum_visible_press_and_release_gap() {
        let mut input = PhysicalInput::default();
        let mut visible = [[false; 8]; 16];
        for pressed in [true, false, true, false] {
            input.edge(2, 6, pressed).unwrap();
        }
        assert!(input.advance(10, &mut visible));
        assert!(visible[2][6]);
        for _ in 0..100 {
            assert!(!input.advance(10, &mut visible));
        }
        assert!(!input.advance(12, &mut visible));
        assert!(input.advance(13, &mut visible));
        assert!(!visible[2][6]);
        assert!(!input.advance(15, &mut visible));
        assert!(input.advance(16, &mut visible));
        assert!(visible[2][6]);
        assert!(input.advance(19, &mut visible));
        assert!(!visible[2][6]);
    }
    #[test]
    fn shift_chords_and_later_unshifted_keys_keep_their_edge_order() {
        let mut input = PhysicalInput::default();
        let mut visible = [[false; 8]; 16];
        for (row, column, pressed) in [
            (6, 0, true),
            (2, 6, true),
            (2, 6, false),
            (6, 0, false),
            (2, 7, true),
            (2, 7, false),
        ] {
            input.edge(row, column, pressed).unwrap();
        }
        input.advance(0, &mut visible);
        assert!(visible[6][0] && visible[2][6]);
        assert!(!visible[2][7]);
        input.advance(3, &mut visible);
        assert!(!visible[6][0] && !visible[2][6] && visible[2][7]);
        input.advance(6, &mut visible);
        assert!(visible.iter().flatten().all(|pressed| !pressed));
    }
    #[test]
    fn repeated_down_events_do_not_extend_a_tap_and_clear_cancels_every_edge() {
        let mut input = PhysicalInput::default();
        let mut visible = [[false; 8]; 16];
        input.edge(2, 6, true).unwrap();
        input.advance(0, &mut visible);
        for _ in 0..30 {
            input.edge(2, 6, true).unwrap();
        }
        input.edge(2, 6, false).unwrap();
        input.advance(3, &mut visible);
        assert!(!visible[2][6]);
        input.edge(6, 0, true).unwrap();
        input.edge(6, 0, false).unwrap();
        input.advance(3, &mut visible);
        input.clear();
        visible = [[false; 8]; 16];
        assert!(!input.advance(100, &mut visible));
        assert!(visible.iter().flatten().all(|pressed| !pressed));
        assert_eq!(input.queue.len(), 0);
    }
    #[test]
    fn a_sustained_host_hold_does_not_expire_at_the_minimum_tap_length() {
        let mut input = PhysicalInput::default();
        let mut visible = [[false; 8]; 16];
        input.edge(6, 0, true).unwrap();
        input.advance(0, &mut visible);
        assert!(!input.advance(100, &mut visible));
        assert!(visible[6][0]);
        input.edge(6, 0, false).unwrap();
        assert!(input.advance(100, &mut visible));
        assert!(!visible[6][0]);
    }
    #[test]
    fn edge_backlog_is_bounded_and_rejects_before_altering_desired_state() {
        let mut input = PhysicalInput::default();
        for index in 0..MAX_EDGES {
            input.edge(2, 6, index % 2 == 0).unwrap();
        }
        assert_eq!(input.queue.len(), MAX_EDGES);
        assert!(input.edge(2, 6, true).is_err());
        assert!(!input.desired[2][6]);
        input.clear();
        input.edge(2, 6, true).unwrap();
        assert_eq!(input.queue.len(), 1);
    }
}
