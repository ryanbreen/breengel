//! The events of a window that its program has not read yet.

use std::collections::VecDeque;

use crate::window_abi::{event_kind as kind, WindowEvent};

/// The most events that wait. What comes after them is counted.
const ROOM: usize = 1024;

#[derive(Default)]
pub struct Queue {
    events: VecDeque<WindowEvent>,
    lost: u32,
}

impl Queue {
    pub fn is_empty(&self) -> bool {
        self.events.is_empty() && self.lost == 0
    }

    pub fn push(&mut self, event: WindowEvent) {
        // A move that nobody has read yet gives way to the newer one, and so does a size.
        let newest = matches!(event.kind, kind::POINTER_MOVE | kind::RESIZE_REQUESTED | kind::DRAG_OVER);
        let full = self.events.len() >= ROOM;
        match self.events.back_mut() {
            Some(last) if newest && last.kind == event.kind => *last = event,
            _ if full => self.lost += 1,
            _ => {
                self.tell_loss();
                self.events.push_back(event);
            }
        }
    }
    /// Say where events are missing, before the next one that comes.
    fn tell_loss(&mut self) {
        if self.lost > 0 {
            let lost = core::mem::take(&mut self.lost);
            self.events.push_back(WindowEvent { lost, ..WindowEvent::new(kind::OVERFLOW) });
        }
    }

    /// Put in the parts of one thing: all of them, or none.
    pub fn push_all(&mut self, parts: Vec<WindowEvent>) {
        if self.events.len() + parts.len() <= ROOM {
            self.tell_loss();
            self.events.extend(parts);
        } else {
            self.lost += parts.len() as u32;
        }
    }

    pub fn read(&mut self, out: &mut [WindowEvent]) -> usize {
        if self.events.len() < out.len() {
            self.tell_loss();
        }
        let count = out.len().min(self.events.len());
        for (to, event) in out.iter_mut().zip(self.events.drain(..count)) {
            *to = event;
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::more;
    use crate::window_abi::Plain;

    fn of(kind: u16, x: i32) -> WindowEvent {
        WindowEvent { kind, x, ..WindowEvent::ZERO }
    }
    fn all(queue: &mut Queue) -> Vec<(u16, i32, u32)> {
        let mut out = vec![WindowEvent::ZERO; 3 * ROOM];
        let count = queue.read(&mut out);
        out[..count].iter().map(|e| (e.kind, e.x, e.lost)).collect()
    }

    #[test]
    fn a_path_comes_whole_or_not_at_all() {
        let mut queue = Queue::default();
        for i in 0..ROOM as i32 - 2 {
            queue.push(of(kind::POINTER_BUTTON, i));
        }
        let path = |parts: i32| (0..parts).map(|i| of(more::kind::OPEN, i)).collect::<Vec<_>>();
        queue.push_all(path(3));
        queue.push_all(path(2));
        queue.push_all(path(1));
        let heard = all(&mut queue);
        assert_eq!(heard[ROOM - 2..], [(kind::OVERFLOW, 0, 3), (more::kind::OPEN, 0, 0), (more::kind::OPEN, 1, 0), (kind::OVERFLOW, 0, 1)]);
        assert!(queue.is_empty());
    }

    #[test]
    fn a_move_gives_way_to_the_next_also_where_there_is_no_room() {
        let mut queue = Queue::default();
        for i in 0..ROOM as i32 - 1 {
            queue.push(of(kind::POINTER_BUTTON, i));
        }
        queue.push(of(kind::POINTER_MOVE, 1));
        queue.push(of(kind::POINTER_MOVE, 2));
        queue.push(of(kind::POINTER_BUTTON, 3));
        let heard = all(&mut queue);
        assert_eq!(heard[ROOM - 1..], [(kind::POINTER_MOVE, 2, 0), (kind::OVERFLOW, 0, 1)]);
    }
}
