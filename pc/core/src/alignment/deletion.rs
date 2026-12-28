//! A request is scoped to one installation and one connected stream. A lost
//! pose, a new room, or a disconnected headset is never evidence of deletion.
use super::*;

pub(super) struct Deletion {
    key: Key,
    id: u32,
    deadline: Instant,
    sent: bool,
    pub(super) bound: bool,
    result: Option<bool>,
}
impl Deletion {
    pub(super) fn removed_unbound(&self, key: Key) -> bool {
        !self.bound && self.key == key && self.result == Some(true)
    }
    pub(super) fn acknowledge(&mut self, r: &Report) {
        if !self.sent
            || self.result.is_some()
            || r.request != self.id
            || r.headset != self.key.headset
        {
            return;
        }
        match r.result {
            3 => self.result = Some(false),
            4 if r.get(self.key).is_none() => self.result = Some(true),
            _ => {}
        }
    }
}
impl State {
    pub(super) fn can_delete(&self) -> bool {
        self.manage_anchors
            && self.action.is_none()
            && self.deleting.is_none()
            && self.creating.is_none()
            && !self.status.can_cancel
            && self.status.phase != "applying"
    }
    pub(super) fn delete(&mut self, key: Key, bound: bool) -> Result<(), String> {
        if !self.can_delete() || self.current().and_then(|r| r.get(key)).is_none() {
            return Err("当前锚点不可删除，请检查头显连接和定位。".into());
        }
        // Dropping an unbound marker cannot affect the active transform.
        // A bound reference must always revoke the current lease first.
        if bound {
            self.invalidate();
        }
        self.deleting = Some(Deletion {
            key,
            bound,
            id: request_id(),
            deadline: Instant::now() + Duration::from_secs(25),
            sent: false,
            result: None,
        });
        Ok(())
    }
    pub(super) fn delete_packet(&mut self) -> Option<Vec<u8>> {
        let key = self.deleting.as_ref()?.key;
        let visible = self.current().is_some_and(|r| r.get(key).is_some());
        let op = self.deleting.as_mut()?;
        if op.sent || op.result.is_some() {
            return None;
        }
        if !visible || Instant::now() >= op.deadline {
            op.result = Some(false);
            return None;
        }
        let mut b = Vec::with_capacity(24);
        b.extend_from_slice(b"XAD1");
        b.extend_from_slice(&op.id.to_be_bytes());
        b.extend_from_slice(&key.anchor);
        op.sent = true;
        Some(b)
    }
}
impl Control {
    pub(super) fn poll_deletion(&self) {
        let mut state = self.state.lock().unwrap();
        let Some(op) = &state.deleting else { return };
        if op.result.is_none() && Instant::now() < op.deadline {
            return;
        }
        let key = op.key;
        state.delete_error = match op.result {
            Some(true) => {
                state.catalog.remove(key);
                None
            }
            Some(false) => Some("未能删除头显锚点。请检查空间权限和定位后重试。"),
            None => Some("等待头显确认超时，请重新连接核对锚点。"),
        };
        state.deleting = None;
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{entry, snapshot};
    use super::*;
    fn setup() -> (Control, Key, Report) {
        let report = snapshot(2);
        let k = report.visible[0].0;
        let c = Control::default();
        catalog::install_for_test(&c, &report, entry(k));
        c.report(report.clone());
        (c, k, report)
    }
    #[test]
    fn unbound_visible_anchor_can_be_deleted_but_only_on_negotiated_connection() {
        let (c, bound, mut r) = setup();
        let key = r.visible[1].0;
        let delete = || c.action(Action::Delete, Some(&key.target()), None);
        assert!(delete().is_err());
        c.state.lock().unwrap().manage_anchors = true;
        let status = c.status(true);
        assert!(status.anchors[1].can_delete && !status.anchors[1].saved);
        let before = c.state.lock().unwrap().epoch;
        delete().unwrap();
        assert!(c.state.lock().unwrap().accepts(before));
        assert!(delete().is_err());
        let packet = c.take_request().unwrap();
        assert_eq!(&packet[..4], b"XAD1");
        assert_eq!(packet[8..], key.anchor);
        assert!(c.take_request().is_none());
        r.request = u32::from_be_bytes(packet[4..8].try_into().unwrap());
        r.result = 4;
        r.visible.truncate(1);
        c.report(r);
        c.poll_deletion();
        assert!(c.state.lock().unwrap().accepts(before));
        let status = c.status(true);
        assert_eq!(status.anchors.len(), 1);
        assert_eq!(status.anchors[0].target, bound.target());
        assert!(status.anchors[0].saved);
    }
    #[test]
    fn saved_profile_only_removed_on_matching_confirmation() {
        let (c, key, mut r) = setup();
        c.state.lock().unwrap().manage_anchors = true;
        let delete = || {
            c.action(Action::Delete, Some(&key.target()), None).unwrap();
            let packet = c.take_request().unwrap();
            u32::from_be_bytes(packet[4..8].try_into().unwrap())
        };
        let before = c.state.lock().unwrap().epoch;
        r.request = delete();
        assert!(!c.state.lock().unwrap().accepts(before));
        r.result = 3;
        c.report(r.clone());
        c.poll_deletion();
        assert_eq!(c.status(true).saved, 1);
        assert_eq!(c.status(true).phase, "error");
        let next = delete();
        r.result = 4;
        c.report(r.clone());
        c.poll_deletion(); // Old response.
        r.request = next;
        c.report(r.clone());
        c.poll_deletion(); // UUID still present.
        r.visible.remove(0);
        let mut other = r.clone();
        other.headset = [5; 16];
        c.report(other);
        c.poll_deletion();
        assert_eq!(c.status(true).phase, "deleting");
        assert_eq!(c.status(true).saved, 1);
        c.report(r);
        c.poll_deletion();
        assert_eq!(c.status(true).saved, 0);
    }
}
