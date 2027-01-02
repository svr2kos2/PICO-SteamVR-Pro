use super::*;
use std::sync::mpsc;

fn wait_idle(control: &Control, target: Target) -> Status {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if !control.state.lock().unwrap().worker_active {
            return control.status(Some(target));
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(1));
    }
}

const TARGET: Target = Target {
    nonce: [7; 16],
    missing: 7,
    service_bound: None,
    power_allowlisted: Some(false),
    arms: Some(true),
    mask_enabled: Some(false),
    can_open_by_app: Some(true),
};

#[test]
fn accessibility_enable_strips_arm_flags_confirms_and_scopes_to_nonce() {
    let control = Arc::new(Control::default());
    assert!(
        control
            .start_accessibility_with(
                Target {
                    nonce: [0; 16],
                    ..TARGET
                },
                |_, _| unreachable!(),
            )
            .is_err()
    );
    let calls: Arc<Mutex<Vec<u8>>> = Arc::default();
    let calls_ref = Arc::clone(&calls);
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let release_ref = Arc::clone(&release_rx);
    control
        .start_accessibility_with(TARGET, move |nonce, missing| {
            assert_eq!(nonce, TARGET.nonce);
            calls_ref.lock().unwrap().push(missing);
            started_tx.send(()).unwrap();
            release_ref
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(2))
                .unwrap();
            Ok(())
        })
        .unwrap();
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    let busy = control.status(Some(TARGET));
    assert!(busy.busy && !busy.can_configure && !busy.arm_sync_busy);
    assert!(
        control
            .start_accessibility_with(TARGET, |_, _| unreachable!())
            .is_err()
    );
    release_tx.send(()).unwrap();

    let sent = wait_idle(&control, TARGET);
    assert_eq!(
        *calls.lock().unwrap(),
        vec![adb::ACCESSIBILITY | adb::POWER_ALLOWLIST]
    );
    assert!(sent.can_configure && !sent.busy && sent.error.is_none());
    assert!(sent.message.unwrap().contains("等待"));

    // The grant alone does not confirm the power exception. Arm bits are unrelated.
    let granted = Target {
        missing: 6,
        ..TARGET
    };
    assert!(
        control
            .status(Some(granted))
            .message
            .unwrap()
            .contains("等待")
    );
    let confirmed = control.status(Some(Target {
        power_allowlisted: Some(true),
        ..granted
    }));
    assert!(confirmed.error.is_none() && confirmed.message.unwrap().contains("确认"));

    // Other nonce does not inherit status.
    let other = control.status(Some(Target {
        nonce: [9; 16],
        missing: 1,
        ..TARGET
    }));
    assert!(other.error.is_none() && other.message.is_none());

    // Confirmation timeout becomes retryable error.
    control.state.lock().unwrap().last_manual = Some(Ok(Instant::now() - CONFIRMATION));
    let expired = control.status(Some(TARGET));
    assert!(expired.error.unwrap().contains("尚未确认") && expired.can_configure);
    let partial = control.status(Some(granted));
    assert!(partial.error.unwrap().contains("电池优化白名单") && partial.can_configure);

    // Failures surface message.
    control
        .start_accessibility_with(TARGET, |_, _| {
            Err(Failure::NoDevice("没有调试连接。".into()))
        })
        .unwrap();
    let failed = wait_idle(&control, TARGET);
    assert_eq!(failed.error.as_deref(), Some("没有调试连接。"));
    assert!(failed.can_configure);
}

#[test]
fn input_setup_repairs_only_the_missing_setting_and_tolerates_unavailable_power_status() {
    for (accessibility, power_allowlisted, expected) in [
        (false, None, adb::ACCESSIBILITY | adb::POWER_ALLOWLIST),
        (false, Some(true), adb::ACCESSIBILITY),
        (true, Some(false), adb::POWER_ALLOWLIST),
        (true, Some(true), 0),
        (true, None, 0),
    ] {
        let target = Target {
            missing: if accessibility { 6 } else { 7 },
            power_allowlisted,
            ..TARGET
        };
        assert_eq!(target.input_flags(), expected);
    }
    let control = Arc::new(Control::default());
    let granted = Target {
        missing: 6,
        ..TARGET
    };
    control
        .start_accessibility_with(granted, |_, flags| {
            assert_eq!(flags, adb::POWER_ALLOWLIST);
            Ok(())
        })
        .unwrap();
    assert!(
        wait_idle(&control, granted)
            .message
            .unwrap()
            .contains("等待")
    );
    let unreported = control.status(Some(Target {
        power_allowlisted: None,
        ..granted
    }));
    assert!(unreported.message.unwrap().contains("未回报"));
    assert!(unreported.error.is_none());
}

#[test]
fn manual_accessibility_queues_behind_active_probe_without_busy_error() {
    let control = Arc::new(Control::default());
    let log: Arc<Mutex<Vec<u8>>> = Arc::default();
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));

    let log_ref = Arc::clone(&log);
    let release_ref = Arc::clone(&release_rx);
    control.poll_arms_with(TARGET, move |_, missing| {
        let mut guard = log_ref.lock().unwrap();
        let first = guard.is_empty();
        guard.push(missing);
        drop(guard);
        if first {
            started_tx.send(()).unwrap();
            release_ref
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(2))
                .unwrap();
        }
        Ok(())
    });
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();

    // Background probe must NOT block or disable manual Accessibility button.
    let status = control.status(Some(TARGET));
    assert!(status.can_configure && !status.busy && !status.arm_sync_busy);

    // Clicking manual Accessibility queues cleanly and runs immediately after the probe.
    control
        .start_accessibility_with(TARGET, move |_, _| unreachable!())
        .unwrap();
    // The active worker will run the input setup after the arm-only probe.
    assert!(control.status(Some(TARGET)).busy);
    release_tx.send(()).unwrap();
    let finished = wait_idle(&control, TARGET);
    assert!(!finished.busy && finished.error.is_none());
    assert_eq!(
        *log.lock().unwrap(),
        vec![6, adb::ACCESSIBILITY | adb::POWER_ALLOWLIST]
    );
}

const ON: Target = Target {
    missing: 0,
    mask_enabled: Some(true),
    can_open_by_app: Some(false),
    ..TARGET
};
const OFF: Target = Target {
    missing: 0,
    arms: Some(false),
    mask_enabled: Some(false),
    ..ON
};
const DISABLED: Target = Target { arms: None, ..ON };

#[test]
fn rebind_requires_an_explicit_granted_unbound_report_and_a_new_binding_ack() {
    let control = Arc::new(Control::default());
    let stalled = Target {
        service_bound: Some(false),
        ..DISABLED
    };
    let bound = Target {
        service_bound: Some(true),
        ..stalled
    };
    let revoked = Target {
        missing: adb::ACCESSIBILITY,
        ..stalled
    };
    for t in [
        DISABLED,
        bound,
        revoked,
        Target {
            nonce: [0; 16],
            ..stalled
        },
    ] {
        assert!(
            control
                .start_manual(t, adb::REBIND, |_, _| unreachable!())
                .is_err()
        );
    }
    control.poll_arms_with(stalled, |_, _| unreachable!());
    assert!(!control.status(Some(stalled)).busy);
    control
        .start_manual(stalled, adb::REBIND, |nonce, action| {
            assert_eq!(nonce, DISABLED.nonce);
            assert_eq!(action, adb::REBIND);
            Ok(())
        })
        .unwrap();
    let pending = wait_idle(&control, stalled);
    assert!(pending.busy && pending.rebind && !pending.can_configure);
    assert!(pending.message.unwrap().contains("等待"));
    assert!(
        control
            .start_manual(stalled, adb::REBIND, |_, _| unreachable!())
            .is_err()
    );
    assert!(
        control
            .start_accessibility_with(revoked, |_, _| unreachable!())
            .is_err()
    );
    // A transient loss of grant during the reset does not retrigger setup.
    control.poll_arms_with(revoked, |_, _| unreachable!());
    control.poll_arms_with(
        Target {
            nonce: [9; 16],
            ..bound
        },
        |_, _| unreachable!(),
    );
    assert!(control.status(Some(stalled)).busy);
    control.poll_arms_with(bound, |_, _| unreachable!());
    let ok = control.status(Some(bound));
    assert!(!ok.busy && ok.rebind && ok.message.unwrap().contains("已确认"));
    control.poll_arms_with(stalled, |_, _| unreachable!());
    assert!(!control.status(Some(stalled)).rebind);
}

#[test]
fn rebind_timeout_or_unavailable_adb_does_not_retry_or_leak_across_sessions() {
    let control = Arc::new(Control::default());
    let stalled = Target {
        service_bound: Some(false),
        ..DISABLED
    };
    control
        .start_manual(stalled, adb::REBIND, |_, _| Ok(()))
        .unwrap();
    wait_idle(&control, stalled);
    control.state.lock().unwrap().rebind = Some(Rebind::Waiting(Instant::now() - CONFIRMATION));
    let expired = control.status(Some(stalled));
    assert!(!expired.busy && expired.can_configure && expired.error.unwrap().contains("重新连接"));
    control
        .start_manual(stalled, adb::REBIND, |_, _| {
            Err(Failure::NoDevice("连接 ADB".into()))
        })
        .unwrap();
    let failed = wait_idle(&control, stalled);
    assert!(failed.can_configure && failed.error.as_deref() == Some("连接 ADB"));
    control.poll_arms_with(stalled, |_, _| unreachable!());
    let bound = Target {
        service_bound: Some(true),
        ..stalled
    };
    control.poll_arms_with(bound, |_, _| unreachable!());
    let restored = control.status(Some(bound));
    assert!(restored.error.is_none() && restored.message.is_none());
    control
        .start_manual(stalled, adb::REBIND, |_, _| Ok(()))
        .unwrap();
    assert!(wait_idle(&control, stalled).busy);
    control.disconnect();
    let next = control.status(Some(stalled));
    assert!(!next.rebind && next.error.is_none() && next.message.is_none());
}

#[test]
fn queued_rebind_is_cancelled_if_automatic_recovery_wins() {
    let control = Arc::new(Control::default());
    let stalled = Target {
        service_bound: Some(false),
        ..DISABLED
    };
    let (tx, rx) = mpsc::channel();
    let (go, release) = mpsc::channel();
    control
        .start_arm_sync_with(TARGET, false, move |_, flags| {
            assert_eq!(flags, adb::CAN_OPEN | adb::MASK_ON);
            tx.send(()).unwrap();
            release.recv().unwrap();
            Ok(())
        })
        .unwrap();
    rx.recv_timeout(Duration::from_secs(3)).unwrap();
    control
        .start_manual(stalled, adb::REBIND, |_, _| unreachable!())
        .unwrap();
    control.poll_arms_with(
        Target {
            service_bound: Some(true),
            ..TARGET
        },
        |_, _| unreachable!(),
    );
    go.send(()).unwrap();
    let finished = wait_idle(&control, TARGET);
    assert!(!finished.rebind && !finished.busy && finished.error.is_none());
}

#[test]
fn reverse_while_running_even_when_the_cached_report_matches() {
    let control = Arc::new(Control::default());
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let log = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&log);
    control
        .start_arm_sync_with(TARGET, true, move |nonce, flags| {
            assert_eq!(nonce, TARGET.nonce);
            observed.lock().unwrap().push(flags);
            if flags & adb::MASK_ON != 0 {
                started_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            }
            Ok(())
        })
        .unwrap();
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    let during = control.status(Some(TARGET));
    assert!(during.arm_sync_busy && !during.busy && during.can_configure);
    // The user turns off, on, then off again. XHI2 still says off.
    for target in [OFF, TARGET, OFF] {
        control
            .start_arm_sync_with(target, true, |_, _| unreachable!())
            .unwrap();
        control.poll_arms_with(target, |_, _| unreachable!());
    }
    release_tx.send(()).unwrap();
    let done = wait_idle(&control, OFF);
    assert_eq!(
        *log.lock().unwrap(),
        [adb::CAN_OPEN | adb::MASK_ON, adb::MASK_OFF]
    );
    assert!(!done.arm_sync_busy && done.arm_sync_pending && done.arm_sync_error.is_none());
    control.poll_arms_with(OFF, |_, _| unreachable!());
    assert!(control.status(Some(OFF)).arm_sync_pending);
    control.state.lock().unwrap().arms.sent = Some(Instant::now() - PROPERTY_REFRESH);
    control.poll_arms_with(OFF, |_, _| unreachable!());
    assert!(!control.status(Some(OFF)).arm_sync_pending);
}

#[test]
fn reverse_after_success_before_apk_confirmation_in_both_directions() {
    for (stale, reverse, expected) in [
        (TARGET, OFF, adb::MASK_OFF),
        (
            Target {
                missing: adb::MASK_OFF,
                arms: Some(false),
                ..ON
            },
            ON,
            adb::CAN_OPEN | adb::MASK_ON,
        ),
    ] {
        let control = Arc::new(Control::default());
        control.poll_arms_with(stale, |_, _| Ok(()));
        let sent = wait_idle(&control, stale);
        assert!(sent.arm_sync_pending && !sent.arm_sync_busy);
        let (tx, rx) = mpsc::channel();
        control
            .start_arm_sync_with(reverse, true, move |_, flags| {
                tx.send(flags).unwrap();
                Ok(())
            })
            .unwrap();
        let status = wait_idle(&control, reverse);
        assert_eq!(rx.try_recv().unwrap(), expected);
        assert!(status.arm_sync_pending);
    }
}

#[test]
fn missing_report_is_not_confirmation_and_retries_are_bounded() {
    let target = Target {
        missing: adb::ACCESSIBILITY,
        mask_enabled: None,
        can_open_by_app: None,
        ..TARGET
    };
    let control = Arc::new(Control::default());
    for _ in 0..MAX_ATTEMPTS {
        control.poll_arms_with(target, |_, flags| {
            assert_eq!(flags, adb::MASK_ON | adb::CAN_OPEN);
            Ok(())
        });
        let sent = wait_idle(&control, target);
        assert!(sent.arm_sync_pending && sent.arm_sync_error.is_none());
        control.poll_arms_with(target, |_, _| unreachable!());
        control.state.lock().unwrap().arms.sent = Some(Instant::now() - CONFIRMATION);
        let expired = control.status(Some(target));
        assert!(!expired.arm_sync_pending);
        assert_eq!(expired.arm_sync_error.as_deref(), Some(UNCONFIRMED));
        control.poll_arms_with(target, |_, _| unreachable!());
        control.state.lock().unwrap().arms.next_probe = Some(Instant::now());
    }
    control.poll_arms_with(target, |_, _| unreachable!());
    let stopped = wait_idle(&control, target);
    assert_eq!(stopped.arm_sync_error.as_deref(), Some(UNCONFIRMED));
    assert_eq!(control.state.lock().unwrap().arms.attempts, MAX_ATTEMPTS);
    control
        .start_arm_sync_with(target, true, |_, _| Ok(()))
        .unwrap();
    assert!(wait_idle(&control, target).arm_sync_pending);
    // A late confirmation during backoff must cancel the retry.
    control.state.lock().unwrap().arms.sent = Some(Instant::now() - CONFIRMATION);
    control.poll_arms_with(target, |_, _| unreachable!());
    control.poll_arms_with(ON, |_, _| unreachable!());
    let confirmed = wait_idle(&control, ON);
    assert!(!confirmed.arm_sync_pending && confirmed.arm_sync_error.is_none());
    assert_eq!(control.state.lock().unwrap().arms.attempts, 0);
}

#[test]
fn adb_reminder_requires_a_current_difference_and_a_failed_device_lookup() {
    let unknown = Target {
        missing: adb::ACCESSIBILITY,
        can_open_by_app: None,
        mask_enabled: None,
        ..ON
    };
    let empty_mask = Target {
        missing: adb::MASK_ON,
        mask_enabled: None,
        ..ON
    };
    let disable = Target {
        missing: adb::MASK_OFF,
        mask_enabled: Some(true),
        ..OFF
    };
    for (target, needs_adb) in [
        (TARGET, true),
        (empty_mask, true),
        (unknown, false),
        (disable, true),
    ] {
        let control = Arc::new(Control::default());
        assert!(!control.status(Some(target)).arm_sync_needs_adb);
        control.poll_arms_with(target, |_, _| Err(Failure::NoDevice("missing".into())));
        let status = wait_idle(&control, target);
        assert_eq!(status.arm_sync_needs_adb, needs_adb);
        assert!(status.arm_sync_error.is_none() && !status.arm_sync_pending);
        for other in [
            None,
            Some(ON),
            Some(OFF),
            Some(unknown),
            Some(DISABLED),
            Some(Target {
                nonce: [8; 16],
                ..target
            }),
        ] {
            assert!(!control.status(other).arm_sync_needs_adb);
        }
        control.state.lock().unwrap().arms.next_probe = Some(Instant::now());
        control.poll_arms_with(target, |_, _| Ok(()));
        let sent = wait_idle(&control, target);
        assert!(sent.arm_sync_pending && !sent.arm_sync_needs_adb);
        control.disconnect();
        assert!(!control.status(Some(target)).arm_sync_needs_adb);
    }
}

#[test]
fn matching_apk_report_clears_missing_device_without_adb() {
    let control = Arc::new(Control::default());
    control.poll_arms_with(ON, |_, _| unreachable!());
    assert!(!wait_idle(&control, ON).arm_sync_needs_adb);
    control.poll_arms_with(TARGET, |_, _| Err(Failure::NoDevice("missing".into())));
    assert!(wait_idle(&control, TARGET).arm_sync_needs_adb);
    control.poll_arms_with(ON, |_, _| unreachable!());
    assert!(!wait_idle(&control, ON).arm_sync_needs_adb);
    control.poll_arms_with(TARGET, |_, _| Err(Failure::Auth("unauthorized".into())));
    let auth = wait_idle(&control, TARGET);
    assert!(!auth.arm_sync_needs_adb);
    assert_eq!(auth.arm_sync_error.as_deref(), Some("unauthorized"));
}

#[test]
fn latest_device_lookup_supersedes_an_earlier_auth_or_confirmation_error() {
    for previous in [Err(Failure::Auth("unauthorized".into())), Ok(())] {
        let control = Arc::new(Control::default());
        control.poll_arms_with(TARGET, move |_, _| previous.clone());
        wait_idle(&control, TARGET);
        {
            let mut state = control.state.lock().unwrap();
            if state.arms.sent.is_some() {
                state.arms.sent = Some(Instant::now() - PROBE_ERROR_COOLDOWN);
            }
            state.arms.next_probe = Some(Instant::now());
        }
        assert!(control.status(Some(TARGET)).arm_sync_error.is_some());
        control.poll_arms_with(TARGET, |_, _| Err(Failure::NoDevice("unplugged".into())));
        let status = wait_idle(&control, TARGET);
        assert!(status.arm_sync_needs_adb && status.arm_sync_error.is_none());
    }
}

#[test]
fn unplugged_probe_recovers_and_auth_failures_stop_until_explicit_retry() {
    let mut arms = Arms::default();
    let mut now = Instant::now();
    for _ in 0..MAX_ATTEMPTS + 1 {
        arms.update(TARGET, None, now);
        let job = arms.start().unwrap();
        assert!(!job.show_busy);
        arms.finish(job, Err(Failure::NoDevice("offline".into())), now);
        assert_eq!(arms.attempts, 0);
        assert!(arms.error.is_none());
        arms.update(TARGET, None, now);
        assert!(arms.queued.is_none());
        now += PROBE_NO_DEVICE_COOLDOWN;
    }
    for _ in 0..MAX_ATTEMPTS {
        arms.update(TARGET, None, now);
        let job = arms.start().unwrap();
        arms.finish(job, Err(Failure::Auth("auth".into())), now);
        assert_eq!(arms.error.as_deref(), Some("auth"));
        arms.update(TARGET, None, now);
        assert!(arms.queued.is_none());
        now += PROBE_ERROR_COOLDOWN;
    }
    arms.update(TARGET, None, now);
    assert!(arms.queued.is_none());
    arms.update(TARGET, Some(true), now);
    let job = arms.start().unwrap();
    assert!(job.show_busy);
    arms.finish(job, Ok(()), now);
    assert!(arms.error.is_none() && arms.sent.is_some());
}

#[test]
fn off_unknown_does_not_write_until_previously_enabled() {
    let mut arms = Arms::default();
    let now = Instant::now();
    let unknown_off = Target {
        mask_enabled: None,
        ..OFF
    };
    arms.update(unknown_off, Some(true), now);
    assert!(arms.queued.is_none());
    assert!(arms.error.is_none());
    arms.update(OFF, None, now);
    assert!(arms.error.is_none() && arms.queued.is_none());
    arms.update(TARGET, Some(true), now);
    let job = arms.start().unwrap();
    arms.finish(job, Ok(()), now);
    arms.update(ON, None, now + PROPERTY_REFRESH);
    assert!(arms.sent.is_none());
    arms.update(unknown_off, Some(true), now + PROPERTY_REFRESH);
    assert_eq!(arms.start().unwrap().flags, adb::MASK_OFF);
}

#[test]
fn disabled_restores_only_requested_sessions_once_and_retries_after_unplug() {
    let mut arms = Arms::default();
    let now = Instant::now();
    arms.update(ON, None, now);
    arms.update(DISABLED, Some(true), now);
    assert!(arms.queued.is_none());
    arms.update(TARGET, Some(true), now);
    arms.update(DISABLED, Some(true), now);
    assert!(
        arms.queued.is_none(),
        "a job that never started needs no restore"
    );

    arms.update(TARGET, Some(true), now);
    let active = arms.start().unwrap();
    arms.update(DISABLED, Some(true), now);
    arms.finish(active, Ok(()), now);
    assert!(arms.sent.is_none());
    let restore = arms.start().unwrap();
    assert_eq!(restore.flags, adb::RESTORE);
    arms.finish(restore, Err(Failure::NoDevice("offline".into())), now);
    assert!(arms.error.as_deref().unwrap().contains("断开串流"));
    arms.update(DISABLED, None, now);
    assert!(arms.queued.is_none());
    let later = now + PROBE_NO_DEVICE_COOLDOWN;
    arms.update(DISABLED, None, later);
    let retry = arms.start().unwrap();
    assert_eq!(retry.flags, adb::RESTORE);
    arms.finish(retry, Ok(()), later);
    arms.update(DISABLED, None, later + PROBE_ERROR_COOLDOWN);
    assert!(arms.queued.is_none() && arms.sent.is_none() && arms.error.is_none());
}

#[test]
fn reconnect_discards_old_queue_and_prioritizes_new_accessibility() {
    let control = Arc::new(Control::default());
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (tx, rx) = mpsc::channel();
    control.poll_arms_with(TARGET, move |nonce, flags| {
        tx.send((nonce, flags)).unwrap();
        if nonce == TARGET.nonce {
            started_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            return Err(Failure::Other("stale".into()));
        }
        Ok(())
    });
    started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    control
        .start_accessibility_with(TARGET, |_, _| unreachable!())
        .unwrap();
    control
        .start_arm_sync_with(OFF, true, |_, _| unreachable!())
        .unwrap();
    control.disconnect();
    let idle = control.status(None);
    assert!(!idle.busy && !idle.arm_sync_busy && !idle.arm_sync_pending);
    let next = Target {
        nonce: [8; 16],
        ..TARGET
    };
    control
        .start_arm_sync_with(next, false, |_, _| unreachable!())
        .unwrap();
    control
        .start_accessibility_with(next, |_, _| unreachable!())
        .unwrap();
    control.poll_arms_with(OFF, |_, _| unreachable!());
    release_tx.send(()).unwrap();
    let done = wait_idle(&control, next);
    assert_eq!(
        rx.try_iter().collect::<Vec<_>>(),
        [
            (TARGET.nonce, 6),
            (next.nonce, adb::ACCESSIBILITY | adb::POWER_ALLOWLIST),
            (next.nonce, 6)
        ]
    );
    assert!(done.arm_sync_pending && done.arm_sync_error.is_none() && done.error.is_none());
    assert!(!control.status(Some(TARGET)).arm_sync_pending);
    control.disconnect();
    assert!(!control.status(None).arm_sync_pending);
}

#[test]
fn failed_preflight_needs_no_rollback_but_partial_writes_do() {
    let now = Instant::now();
    for failure in [
        Failure::NoDevice("offline".into()),
        Failure::Auth("unauthorized".into()),
    ] {
        let mut arms = Arms::default();
        arms.update(TARGET, None, now);
        let job = arms.start().unwrap();
        arms.update(DISABLED, Some(true), now);
        arms.finish(job, Err(failure), now);
        arms.update(DISABLED, None, now + PROBE_ERROR_COOLDOWN);
        assert!(arms.queued.is_none() && arms.error.is_none());
    }
    let mut arms = Arms::default();
    arms.update(TARGET, None, now);
    let job = arms.start().unwrap();
    arms.finish(job, Err(Failure::Other("partial".into())), now);
    arms.update(DISABLED, Some(true), now);
    assert_eq!(arms.start().unwrap().flags, adb::RESTORE);
}

#[test]
fn immediate_reactivation_cannot_rely_on_a_pre_restore_sample() {
    let now = Instant::now();
    let mut arms = Arms::default();
    arms.update(TARGET, None, now);
    let job = arms.start().unwrap();
    arms.finish(job, Ok(()), now);
    let later = now + PROPERTY_REFRESH;
    arms.update(ON, None, later);
    arms.update(DISABLED, Some(true), later);
    let restore = arms.start().unwrap();
    arms.finish(restore, Ok(()), later);
    assert!(arms.sent.is_none());
    arms.update(DISABLED, None, later);
    assert!(arms.queued.is_none());
    for target in [
        ON,
        Target {
            missing: adb::MASK_ON,
            mask_enabled: Some(false),
            ..ON
        },
    ] {
        arms.update(target, Some(true), later);
        let job = arms.start().unwrap();
        assert_eq!(job.flags, adb::CAN_OPEN | adb::MASK_ON);
        arms.finish(job, Ok(()), later);
        arms.update(DISABLED, Some(true), later);
        let job = arms.start().unwrap();
        arms.finish(job, Ok(()), later);
    }
}
