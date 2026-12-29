//! Anchor transport policy is negotiated per socket. The driver's correction
//! permit is independent and must be revoked before waiting for the wire.
use super::Control;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Policy {
    #[default]
    Unavailable,
    Fixed,
    Live(bool),
}

impl Policy {
    pub fn available(self) -> bool {
        self != Self::Unavailable
    }

    pub fn offer(self) -> u8 {
        match self {
            Self::Unavailable => 0,
            Self::Fixed | Self::Live(true) => 1,
            Self::Live(false) => 2,
        }
    }
}

#[derive(Default)]
pub(super) struct SpatialSync {
    policy: Policy,
    suspended: bool,
    pending: Option<bool>,
    // Preserve a falling edge even if two clicks fit between video frames.
    // The OFF acknowledgement fences every pose from the previous run.
    stop_required: bool,
}

impl SpatialSync {
    pub fn new(policy: Policy, enabled: bool) -> Self {
        let mut link = Self {
            policy,
            ..Self::default()
        };
        link.set(enabled);
        link
    }

    fn set(&mut self, enabled: bool) {
        self.suspended = !enabled;
        if !enabled && (self.policy == Policy::Live(true) || self.pending == Some(true)) {
            self.stop_required = true;
        }
    }

    pub fn changing(&self) -> bool {
        matches!(self.policy, Policy::Live(on) if on == self.suspended)
            || self.pending.is_some()
            || self.stop_required
    }

    pub fn enabled(&self) -> bool {
        !self.suspended
    }

    pub fn receiving(&self) -> bool {
        !self.suspended && !self.changing()
    }

    // A first inventory already in flight before OFF is still valid. After
    // the OFF barrier, no inventory is expected until ON is acknowledged.
    pub fn expects_catalog(&self) -> bool {
        self.policy != Policy::Live(false)
    }

    pub fn off_message(&self) -> &'static str {
        if self.policy == Policy::Fixed {
            "已撤销对齐。旧版头显仍在同步锚点，重新连接后停止同步。"
        } else if self.changing() {
            "正在停止头显锚点同步。"
        } else {
            ""
        }
    }

    pub fn next_packet(&mut self) -> Option<Vec<u8>> {
        if !self.changing() || self.pending.is_some() {
            return None;
        }
        let enable = !self.stop_required && !self.suspended;
        self.pending = Some(enable);
        let mut packet = b"XAS1".to_vec();
        packet.extend(u32::from(enable).to_be_bytes());
        Some(packet)
    }

    fn confirm(&mut self, enabled: bool) -> bool {
        if self.pending != Some(enabled) {
            return false;
        }
        self.pending = None;
        self.policy = Policy::Live(enabled);
        if !enabled {
            self.stop_required = false;
        }
        true
    }
}

impl Control {
    pub fn check_switch(&self) -> Result<(), String> {
        let s = self.state.lock().unwrap();
        if !s.disconnected {
            if s.manual.is_some() {
                return Err("请先结束手动校准。".into());
            }
            if s.action.is_some()
                || s.creating.is_some()
                || s.deleting.is_some()
                || s.preview_pending()
                || s.catalog.writing()
                || s.status.can_cancel
            {
                return Err("请先完成或取消当前锚点操作。".into());
            }
        }
        Ok(())
    }

    pub fn switch(&self, enabled: bool) {
        let mut s = self.state.lock().unwrap();
        if s.disconnected {
            return;
        }
        s.sync.set(enabled);
        s.invalidate();
        s.last = None;
        s.head_m = None;
        s.delete_error = None;
        s.status.selected = None;
        s.status.can_pause = false;
        s.status.can_resume = false;
        s.status.position_error_mm = None;
        s.status.angle_error_deg = None;
        if s.permit.is_some() {
            s.status.set("waiting", "等待头显完成空间定位。");
        }
        if enabled && s.manage_anchors && !s.catalog.downloaded() {
            s.catalog.start();
        }
    }

    pub fn confirm_switch(&self, enabled: bool) -> bool {
        self.state.lock().unwrap().sync.confirm(enabled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alignment::{
        Action, catalog,
        tests::{entry, snapshot},
    };
    use std::sync::Arc;

    #[test]
    fn floor_reference_outlives_switch_but_not_connection() {
        let c = Arc::new(Control::default());
        let r = snapshot(1);
        let key = r.visible[0].0;
        let session = c.start(None, Policy::Live(true), true, true);
        catalog::install_for_test(&c, &r, entry(key));
        c.floor_update(1, 0.25);
        c.switch(false);
        assert!(c.take_request().is_some() && c.confirm_switch(false));
        c.floor_update(3, -0.125);
        c.switch(true);
        assert!(c.take_request().is_some() && c.confirm_switch(true));
        let mut next = r.clone();
        next.generation = 3;
        c.report_at(next, [0.; 3]);
        assert_eq!(
            c.state
                .lock()
                .unwrap()
                .current()
                .unwrap()
                .get(key)
                .unwrap()
                .0[7],
            -0.125
        );
        session.disconnect();
        c.floor_update(4, 2.);
        drop(session);
        let _reconnected = c.start(None, Policy::Live(true), true, true);
        catalog::install_for_test(&c, &r, entry(key));
        c.report_at(r, [0.; 3]);
        let state = c.state.lock().unwrap();
        assert_eq!(state.current().unwrap().get(key).unwrap().0[7], 0.);
        assert!(state.floor_generation.is_none());
    }

    #[test]
    fn rapid_clicks_never_reuse_the_previous_pose_or_skip_the_off_barrier() {
        let c = Arc::new(Control::default());
        let _session = c.start(None, Policy::Live(false), true, false);
        let report = snapshot(1);
        let key = report.visible[0].0;
        assert!(c.take_request().is_none());
        assert!(!c.confirm_switch(true));
        c.switch(true);
        assert_eq!(c.take_request().unwrap(), b"XAS1\0\0\0\x01");
        catalog::install_for_test(&c, &report, entry(key));
        assert!(!c.state.lock().unwrap().catalog.downloaded());
        assert!(!c.confirm_switch(false));
        assert!(c.confirm_switch(true));
        catalog::install_for_test(&c, &report, entry(key));
        c.report_at(report.clone(), [0.; 3]);
        let previous = {
            let mut s = c.state.lock().unwrap();
            s.status.applied = true;
            s.status.selected = Some(key);
            s.status.can_add = true;
            assert!(s.accepts(s.epoch));
            s.epoch
        };
        assert!(c.status(true).anchors[0].selected);
        c.switch(false);
        assert!(!c.status(false).applied);
        assert!(!c.state.lock().unwrap().accepts(previous));
        assert!(c.action(Action::Add, None, None).is_err());
        c.switch(true);
        assert_eq!(c.take_request().unwrap(), b"XAS1\0\0\0\0");
        c.report_at(report.clone(), [0.; 3]);
        assert!(c.state.lock().unwrap().last.is_none());
        assert!(c.take_request().is_none());
        assert!(c.confirm_switch(false));
        assert_eq!(c.take_request().unwrap(), b"XAS1\0\0\0\x01");
        assert!(c.confirm_switch(true));
        assert!(!c.status(true).anchors[0].visible);
        c.report_at(report, [1.; 3]);
        assert!(c.status(true).anchors[0].visible);
        assert_eq!(c.state.lock().unwrap().head_m, Some([1.; 3]));
        assert!(!c.status(true).anchors[0].selected);
        assert!(c.take_request().is_none());
        assert_eq!(c.status(true).phase, "blocked"); // No driver in this fixture.
    }

    #[test]
    fn reconcile_edits_during_handshake_and_while_waiting_for_ack() {
        let mut s = SpatialSync::new(Policy::Live(false), true);
        assert!(!s.receiving());
        assert_eq!(s.next_packet().unwrap()[7], 1);
        s.set(false);
        assert!(s.next_packet().is_none());
        assert!(s.confirm(true));
        assert!(!s.receiving());
        assert_eq!(s.next_packet().unwrap()[7], 0);
        assert!(s.confirm(false));
        assert!(!s.receiving());
        assert!(s.next_packet().is_none());
        let mut s = SpatialSync::new(Policy::Live(true), false);
        assert_eq!(s.next_packet().unwrap()[7], 0);
        assert!(s.confirm(false));
        assert!(!s.confirm(false));
    }

    #[test]
    fn fixed_client_drops_poses_locally_without_writing_unknown_packets() {
        let c = Arc::new(Control::default());
        let session = c.start(None, Policy::Fixed, false, true);
        let r = snapshot(1);
        catalog::install_for_test(&c, &r, entry(r.visible[0].0));
        c.switch(false);
        c.report_at(r.clone(), [0.; 3]);
        assert!(c.status(false).message.contains("旧版头显"));
        assert!(c.take_request().is_none());
        c.switch(true);
        assert!(!c.status(true).anchors[0].visible);
        c.report_at(r, [0.; 3]);
        assert!(c.status(true).anchors[0].visible);
        assert!(c.take_request().is_none());
        c.switch(false);
        session.disconnect();
        assert!(c.status(false).message.is_empty());
    }
}
