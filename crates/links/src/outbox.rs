//! Messages waiting for one link's socket.
//!
//! A Wi-Fi stall can hold the socket for much longer than a fast mouse takes to
//! fill a queue. Only the total of late movement matters, so it merges instead
//! of closing the link. Keys, buttons and their order are never merged.
use super::{Packet, transfer::Upload, wire::Message};
use std::{collections::VecDeque, sync::Mutex};
use tokio::sync::Notify;

pub const CAPACITY: usize = 128;
/// Below this, every movement goes out as it was, to preserve the path. The
/// other half stays free for keys and buttons.
const MERGE_FROM: usize = CAPACITY / 2;

#[derive(Default)]
pub struct Outbox {
    queue: Mutex<VecDeque<Message>>,
    /// Goes out only while the queue is empty.
    upload: Mutex<Option<Upload>>,
    ready: Notify,
}

impl Outbox {
    /// Returns false if the queue is full. The message is lost.
    pub fn push(&self, message: Message) -> bool {
        let mut queue = self.queue.lock().unwrap();
        if queue.len() >= MERGE_FROM
            && let Some(last) = queue.back_mut()
            && merge(last, &message)
        {
            return true;
        }
        if queue.len() >= CAPACITY {
            return false;
        }
        queue.push_back(message);
        self.ready.notify_one();
        true
    }

    pub fn len(&self) -> usize {
        self.queue.lock().unwrap().len()
    }

    /// Returns false while another transfer is under way.
    pub fn upload(&self, upload: Upload) -> bool {
        let mut current = self.upload.lock().unwrap();
        if current.is_some() {
            return false;
        }
        *current = Some(upload);
        self.ready.notify_one();
        true
    }

    pub fn acknowledge(&self) {
        if let Some(upload) = &mut *self.upload.lock().unwrap() {
            upload.acknowledge();
            self.ready.notify_one();
        }
    }

    /// Only manual transfers need a delivery notification.
    pub fn finish_upload(&self) -> bool {
        self.upload
            .lock()
            .unwrap()
            .take()
            .is_some_and(|upload| upload.counter.is_none())
    }

    /// For a single consumer. Dropping the future loses no message.
    pub async fn next(&self) -> Message {
        loop {
            let message = self.queue.lock().unwrap().pop_front();
            let message = message.or_else(|| self.upload.lock().unwrap().as_mut()?.next());
            if let Some(message) = message {
                return message;
            }
            self.ready.notified().await;
        }
    }
}

/// Add `next` to `last` if both are movement, or both scrolling, for the same
/// focus.
fn merge(last: &mut Message, next: &Message) -> bool {
    let (Message::Data(last), Message::Data(next)) = (last, next) else {
        return false;
    };
    let ((counter, x, y), (other, dx, dy)) = match (last, next) {
        (
            Packet::Motion { counter, dx, dy },
            Packet::Motion {
                counter: other,
                dx: x,
                dy: y,
            },
        )
        | (
            Packet::Scroll { counter, dx, dy },
            Packet::Scroll {
                counter: other,
                dx: x,
                dy: y,
            },
        ) => ((counter, dx, dy), (other, x, y)),
        _ => return false,
    };
    let (Some(sum_x), Some(sum_y)) = (x.checked_add(*dx), y.checked_add(*dy)) else {
        return false;
    };
    if counter != other {
        return false;
    }
    (*x, *y) = (sum_x, sum_y);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn motion(counter: u64, dx: i32) -> Message {
        Message::Data(Packet::Motion { counter, dx, dy: 1 })
    }

    fn click(down: bool) -> Message {
        Message::Data(Packet::Key {
            counter: 1,
            code: 272,
            down,
        })
    }

    async fn drain(outbox: &Outbox) -> Vec<Packet> {
        let mut packets = vec![];
        while outbox.len() > 0 {
            if let Message::Data(packet) = outbox.next().await {
                packets.push(packet);
            }
        }
        packets
    }

    #[tokio::test]
    async fn a_stall_merges_movement_around_clicks_without_losing_distance() {
        let outbox = Outbox::default();
        for _ in 0..5000 {
            assert!(outbox.push(motion(1, 2)));
        }
        assert!(outbox.push(click(true)));
        for _ in 0..5000 {
            assert!(outbox.push(motion(1, -3)));
        }
        assert!(outbox.push(click(false)));
        let packets = drain(&outbox).await;
        assert!(packets.len() <= MERGE_FROM + 3);
        let press = packets
            .iter()
            .position(|p| matches!(p, Packet::Key { down: true, .. }))
            .unwrap();
        assert!(matches!(
            packets.last(),
            Some(Packet::Key { down: false, .. })
        ));
        let total = |packets: &[Packet]| {
            packets.iter().fold((0, 0), |(x, y), p| match p {
                Packet::Motion { dx, dy, .. } => (x + dx, y + dy),
                _ => (x, y),
            })
        };
        assert_eq!(total(&packets[..press]), (10_000, 5000));
        assert_eq!(total(&packets[press..]), (-15_000, 5000));
    }

    #[tokio::test]
    async fn short_queues_keep_the_path_and_handoffs_stay_apart() {
        let outbox = Outbox::default();
        for _ in 0..MERGE_FROM {
            assert!(outbox.push(motion(1, 1)));
        }
        assert_eq!(outbox.len(), MERGE_FROM);
        assert!(outbox.push(motion(2, 1)));
        assert!(outbox.push(motion(2, 1)));
        let packets = drain(&outbox).await;
        assert_eq!(packets.len(), MERGE_FROM + 1);
        assert_eq!(
            packets.last(),
            Some(&Packet::Motion {
                counter: 2,
                dx: 2,
                dy: 2
            })
        );
    }

    #[test]
    fn a_full_queue_still_refuses_keys() {
        let outbox = Outbox::default();
        assert!((0..CAPACITY).all(|i| outbox.push(click(i % 2 == 0))));
        assert!(!outbox.push(click(false)));
    }
}
