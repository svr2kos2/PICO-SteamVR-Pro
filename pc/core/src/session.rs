//! Per-connection frame handoff. Never recycle a queue across reconnects.
//! The slot has already been ACKed before any of this runs.
use psvrp_channel::Frame as Picture;
use psvrp_protocol::{Frame, Pose, VideoLayout};
use std::{
    collections::VecDeque,
    io,
    sync::mpsc::{self, Receiver, SyncSender, TrySendError},
};

const HISTORY: usize = 512;
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Enqueued,
    WaitingForIdr,
    UnknownPose,
    Congested,
}

// One FIFO ensures that a layout change can never overtake a queued picture.
pub enum Output {
    Frame(Frame),
    Change(VideoLayout),
}

pub struct Session {
    poses: VecDeque<(u64, u64)>,
    queue: SyncSender<Output>,
    next: u64,
    need_key: bool,
}
impl Session {
    /// The network worker takes the receiver. Dropping it invalidates late
    /// submissions, even if a subsequent session reuses the same pose ID.
    pub fn new() -> (Self, Receiver<Output>) {
        let (queue, rx) = mpsc::sync_channel(1);
        (
            Self {
                poses: VecDeque::with_capacity(HISTORY),
                queue,
                next: 1,
                need_key: true,
            },
            rx,
        )
    }
    pub fn track(&mut self, pose: Pose) -> io::Result<()> {
        pose.validate()?;
        if self.poses.back().is_some_and(|(id, _)| *id >= pose.id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "out-of-order POS1",
            ));
        }
        if self.poses.len() == HISTORY {
            self.poses.pop_front();
        }
        self.poses.push_back((pose.id, pose.sample_ns));
        Ok(())
    }
    /// Retry after the writer drains the old picture. Tracking must not block.
    pub fn change_layout(&mut self, layout: VideoLayout) -> io::Result<bool> {
        self.need_key = true;
        match self.queue.try_send(Output::Change(layout)) {
            Ok(()) => Ok(true),
            Err(TrySendError::Full(_)) => Ok(false),
            Err(TrySendError::Disconnected(_)) => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
    pub fn submit(&mut self, source: Picture, pc_us: u32) -> io::Result<Outcome> {
        if self.need_key && !source.keyframe {
            return Ok(Outcome::WaitingForIdr);
        }
        self.need_key = true;
        // Preserve the rendered pose. A driver may predict ahead of the last
        // sample, so use its values but the matching headset sample time.
        let Some(&(_, sample_ns)) = self
            .poses
            .iter()
            .rev()
            .find(|(id, _)| *id == source.pose_id)
        else {
            return Ok(Outcome::UnknownPose);
        };
        let frame = Frame {
            id: self.next,
            pose: Pose {
                id: source.pose_id,
                sample_ns,
                values: source.pose,
            },
            pc_us,
            encode_us: source.encode_us,
            focus_ns: source.focus_ns,
            focus: [source.left, source.right],
            opacity: 256,
            flags: (source.focus_flags << 1) | u32::from(source.live_depth),
            aux: source.aux,
            hevc: source.hevc,
        };
        match self.queue.try_send(Output::Frame(frame)) {
            Ok(()) => {
                self.need_key = false;
                self.next += 1;
                Ok(Outcome::Enqueued)
            }
            Err(TrySendError::Full(_)) => Ok(Outcome::Congested),
            Err(TrySendError::Disconnected(_)) => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn receive(rx: &Receiver<Output>) -> Frame {
        let Output::Frame(frame) = rx.try_recv().unwrap() else {
            panic!("expected picture")
        };
        frame
    }
    fn position(id: u64) -> Pose {
        Pose {
            id,
            sample_ns: 9_000_000 + id,
            values: [0., 1.65, 0., 0., 0., 0., 1., 0.064],
        }
    }
    fn picture(id: u64, keyframe: bool) -> Picture {
        Picture {
            seq: 2,
            pose_id: id,
            pose: position(id).values,
            tick_ms: 0,
            encode_us: 1200,
            quad_mode: 0,
            published_qpc: 0,
            copy_qpc: 0,
            submit_qpc: 0,
            focus_ns: 0,
            left: [1440, 1332],
            right: [1440, 1332],
            focus_flags: 0,
            live_depth: false,
            keyframe,
            aux: vec![].into(),
            hevc: vec![],
        }
    }
    #[test]
    fn stalled_network_never_waits_or_resumes_mid_gop() {
        let (mut session, rx) = Session::new();
        session.track(position(2)).unwrap();
        assert!(session.track(position(2)).is_err());
        assert!(session.track(position(1)).is_err());
        session.track(position(3)).unwrap();
        assert_eq!(
            session.submit(picture(2, false), 0).unwrap(),
            Outcome::WaitingForIdr
        );
        assert_eq!(
            session.submit(picture(2, true), 0).unwrap(),
            Outcome::Enqueued
        );
        assert_eq!(
            session.submit(picture(3, false), 0).unwrap(),
            Outcome::Congested
        );
        assert_eq!(receive(&rx).pose, position(2));
        assert_eq!(
            session.submit(picture(3, false), 0).unwrap(),
            Outcome::WaitingForIdr
        );
        assert_eq!(
            session.submit(picture(3, true), 0).unwrap(),
            Outcome::Enqueued
        );
        assert_eq!(receive(&rx).id, 2);
    }
    #[test]
    fn layout_follows_queued_frame_and_preserves_pose_history_and_sequence() {
        let (mut session, rx) = Session::new();
        session.track(position(7)).unwrap();
        session.submit(picture(7, true), 0).unwrap();
        let layout = VideoLayout::LEGEND_PLUS;
        assert!(!session.change_layout(layout).unwrap());
        assert_eq!(receive(&rx).id, 1);
        assert!(session.change_layout(layout).unwrap());
        assert!(matches!(rx.try_recv(), Ok(Output::Change(v)) if v == layout));
        assert_eq!(
            session.submit(picture(7, false), 0).unwrap(),
            Outcome::WaitingForIdr
        );
        assert_eq!(
            session.submit(picture(7, true), 0).unwrap(),
            Outcome::Enqueued
        );
        let next = receive(&rx);
        assert_eq!((next.id, next.pose), (2, position(7)));
    }
    #[test]
    fn old_frames_cannot_enter_a_reconnected_session() {
        let (mut old, rx) = Session::new();
        old.track(position(1)).unwrap();
        drop(rx);
        let (mut new, rx) = Session::new();
        new.track(position(1)).unwrap();
        assert_eq!(
            old.submit(picture(1, true), 0).unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
        assert!(rx.try_recv().is_err());
        for i in 2..=513 {
            new.track(position(i)).unwrap();
        }
        assert_eq!(
            new.submit(picture(1, true), 0).unwrap(),
            Outcome::UnknownPose
        );
        assert_eq!(
            new.submit(picture(513, false), 0).unwrap(),
            Outcome::WaitingForIdr
        );
        assert_eq!(
            new.submit(picture(513, true), 0).unwrap(),
            Outcome::Enqueued
        );
        assert_eq!(receive(&rx).id, 1);
    }
}
