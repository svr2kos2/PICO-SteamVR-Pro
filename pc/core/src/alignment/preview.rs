//! A one-shot request for the current stream. Preview leaves the active
//! alignment alone until the headset disconnects for standby.
use super::*;

pub(super) struct Preview {
    pub(super) key: Key,
    deadline: Instant,
    sent: bool,
}

impl State {
    pub(super) fn preview_pending(&self) -> bool {
        self.preview
            .as_ref()
            .is_some_and(|p| Instant::now() < p.deadline)
    }

    pub(super) fn can_preview(&self) -> bool {
        self.preview_supported
            && self.can_manage()
            && self
                .current()
                .is_some_and(|r| r.multi && r.state == 1 && r.result != 1)
    }

    fn preview_target(&self, key: Key) -> bool {
        self.can_preview()
            && self.catalog.entry(key).is_some()
            && self
                .current()
                .is_some_and(|r| r.headset == key.headset && r.get(key).is_some())
    }

    pub(super) fn queue_preview(&mut self, key: Key) -> Result<(), String> {
        if !self.preview_target(key) {
            return Err("暂时无法预览这个锚点，请检查头显连接和定位。".into());
        }
        self.preview = Some(Preview {
            key,
            deadline: Instant::now() + MAX_AGE,
            sent: false,
        });
        Ok(())
    }

    pub(super) fn preview_packet(&mut self) -> Option<Vec<u8>> {
        if !self.preview_pending() {
            self.preview = None;
            return None;
        }
        if self.preview.as_ref()?.sent {
            return None;
        }
        let mut op = self.preview.take()?;
        // A delayed video frame must never interrupt a different room or
        // trigger a suspended request after this anchor went out of view.
        if !self.preview_target(op.key) {
            return None;
        }
        let mut packet = b"XAP1".to_vec();
        packet.extend(op.key.anchor);
        // There is no acknowledgement. Give the headset time to enter
        // standby, then allow a new click if it declined the request.
        op.sent = true;
        op.deadline = Instant::now() + Duration::from_secs(3);
        self.preview = Some(op);
        Some(packet)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{entry, snapshot};
    use super::*;

    fn setup(preview: bool) -> (Arc<Control>, Session, Report) {
        let c = Arc::new(Control::default());
        let session = c.start(None, Policy::Fixed, preview, true);
        let mut r = snapshot(2);
        r.visible[1].0.anchor = std::array::from_fn(|i| i as u8);
        catalog::install_for_test(&c, &r, entry(r.visible[0].0));
        c.report(r.clone());
        (c, session, r)
    }

    #[test]
    fn preview_is_one_shot_and_does_not_require_a_station_or_binding() {
        let (c, _session, r) = setup(true);
        let selected = r.visible[0].0;
        let key = r.visible[1].0;
        let epoch = {
            let mut state = c.state.lock().unwrap();
            state.status.applied = true;
            state.status.selected = Some(selected);
            state.epoch
        };
        let status = c.status(true);
        assert_eq!(status.valid_stations, 0);
        assert!(status.anchors[0].selected && !status.anchors[1].saved);
        assert!(status.anchors.iter().all(|a| a.can_preview));
        let target = key.target();
        let preview = || c.action(Action::Preview, Some(&target), None);
        preview().unwrap();
        assert!(preview().is_err());
        assert!(c.action(Action::Delete, Some(&target), None).is_err());
        assert_eq!(c.status(true).phase, "previewing");
        let packet = c.take_request().unwrap();
        assert_eq!(&packet[..4], b"XAP1");
        assert_eq!(packet[4..], key.anchor);
        assert!(c.take_request().is_none() && preview().is_err());
        assert!(c.state.lock().unwrap().accepts(epoch));
        assert!(c.status(true).anchors[0].selected);
        c.state.lock().unwrap().preview.as_mut().unwrap().deadline = Instant::now();
        assert!(c.take_request().is_none());
        assert!(c.status(true).anchors[1].can_preview);
    }

    #[test]
    fn preview_requires_an_authorized_fresh_idle_catalog_and_exact_target() {
        let (legacy, _session, r) = setup(false);
        let key = r.visible[0].0;
        let target = key.target();
        assert!(!legacy.status(true).anchors[0].can_preview);
        assert!(legacy.action(Action::Preview, Some(&target), None).is_err());
        let (c, _session, mut r) = setup(true);
        let preview = || c.action(Action::Preview, Some(&target), None);
        let other = Key {
            headset: [7; 16],
            ..key
        };
        assert!(
            c.action(Action::Preview, Some(&other.target()), None)
                .is_err()
        );
        assert!(c.action(Action::Preview, None, None).is_err());
        assert!(c.action(Action::Preview, Some(&target), Some("a")).is_err());
        c.state.lock().unwrap().last.as_mut().unwrap().1 -= MAX_AGE;
        assert!(!c.status(true).anchors[0].can_preview && preview().is_err());
        r.visible.remove(0);
        c.report(r.clone());
        assert!(!c.status(true).anchors[0].can_preview && preview().is_err());
        r.visible.insert(0, (key, rooms::ID));
        c.report(r.clone());
        c.state.lock().unwrap().status.can_cancel = true;
        assert!(preview().is_err());
        c.state.lock().unwrap().status.can_cancel = false;
        c.action(Action::Rename, Some(&target), Some("客厅"))
            .unwrap();
        assert!(preview().is_err());
        assert_eq!(&c.take_request().unwrap()[..4], b"XAW1");
        assert!(c.take_request().is_none());
    }

    #[test]
    fn queued_preview_never_survives_reference_loss_stall_or_disconnect() {
        for event in ["hidden", "recenter", "other", "stall", "age", "disconnect"] {
            let (c, session, mut r) = setup(true);
            let key = r.visible[1].0;
            c.action(Action::Preview, Some(&key.target()), None)
                .unwrap();
            match event {
                "hidden" => {
                    let mut hidden = r.clone();
                    hidden.visible.pop();
                    c.report(hidden);
                    c.report(r);
                }
                "recenter" => {
                    r.generation += 1;
                    c.report(r);
                }
                "other" => {
                    r.headset = [7; 16];
                    c.report(r);
                }
                "stall" => {
                    c.state.lock().unwrap().preview.as_mut().unwrap().deadline = Instant::now()
                }
                "age" => c.state.lock().unwrap().last.as_mut().unwrap().1 -= MAX_AGE,
                _ => {
                    session.disconnect();
                    assert!(c.status(true).cached);
                    assert!(c.status(true).anchors.iter().all(|a| !a.can_preview));
                    assert!(
                        c.action(Action::Preview, Some(&key.target()), None)
                            .is_err()
                    );
                }
            }
            assert!(c.take_request().is_none(), "{event}");
        }
    }
}
