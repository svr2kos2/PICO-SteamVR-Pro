use super::{Pipeline, Source, routing::Controls};
use psvrp_channel::input::HandWriter;
use psvrp_channel::input::RouteWriter;
use psvrp_protocol::{Gaze, Hands, Pose};
use std::{
    io,
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

struct Sample {
    hands: Box<Hands>,
    pose: Pose,
    gaze: Gaze,
    received: Instant,
}
#[derive(Default)]
struct Pending {
    sample: Option<Sample>,
    reset: bool,
    stop: bool,
}

/// A single latest sample, never an unbounded queue of stale gestures.
/// The mailbox is unlocked during recognition and pipeline replacement.
pub struct HandWorker {
    pending: Arc<(Mutex<Pending>, Condvar)>,
    worker: Option<JoinHandle<()>>,
    pub sources: Vec<Source>,
    pub controls: Arc<Mutex<Controls>>,
}
impl HandWorker {
    pub fn start(pipeline: Arc<Mutex<Pipeline>>) -> io::Result<Self> {
        let mut driver = HandWriter::driver()?;
        let mut lock = pipeline.lock().unwrap();
        let sources = lock.graph.sources.clone();
        let mut routes = RouteWriter::driver(
            &sources
                .iter()
                .map(|s| s.component.clone())
                .collect::<Vec<_>>(),
        )?;
        let controls = Arc::new(Mutex::new(Controls::default()));
        let changes = Arc::clone(&controls);
        let worker_pipeline = pipeline.clone();
        let pending = Arc::new((
            Mutex::new(Pending {
                reset: true,
                ..Pending::default()
            }),
            Condvar::new(),
        ));
        let queue = pending.clone();
        let worker = thread::Builder::new()
            .name("psvrp-hands".into())
            .spawn(move || {
                loop {
                    let mut batch = queue.0.lock().unwrap();
                    while !batch.stop && !batch.reset && batch.sample.is_none() {
                        batch = queue.1.wait(batch).unwrap();
                    }
                    if batch.stop {
                        break;
                    }
                    let reset = std::mem::take(&mut batch.reset);
                    let sample = batch.sample.take();
                    drop(batch);
                    let mut route = worker_pipeline.lock().unwrap();
                    if reset {
                        route.reset();
                        routes.publish(0, &[], [0; 2]);
                        driver.clear();
                    }
                    if let Some(s) = sample {
                        let actions = route.recognize(&s.hands, &s.pose);
                        let queue = queue.0.lock().unwrap();
                        if !queue.reset
                            && !queue.stop
                            && s.received.elapsed() < Duration::from_millis(90)
                        {
                            routes.publish(s.pose.id, &actions.signals, actions.pinches);
                            driver.publish(&s.hands, &s.pose, &s.gaze);
                            changes
                                .lock()
                                .unwrap()
                                .update(actions.controls, actions.steps);
                        } else {
                            routes.publish(0, &[], [0; 2]);
                            driver.clear();
                            route.reset();
                        }
                    }
                }
                let mut p = worker_pipeline.lock().unwrap();
                p.reset();
                p.graph.attach(None);
            })?;
        lock.graph.attach(Some(sources.clone()));
        Ok(Self {
            sources,
            controls,
            pending,
            worker: Some(worker),
        })
    }
    pub fn submit(&self, hands: Box<Hands>, pose: Pose, gaze: Gaze) {
        let mut pending = self.pending.0.lock().unwrap();
        pending.sample = Some(Sample {
            hands,
            pose,
            gaze,
            received: Instant::now(),
        });
        self.pending.1.notify_one();
    }
    pub fn reset(&self) {
        let mut pending = self.pending.0.lock().unwrap();
        self.controls.lock().unwrap().suspend();
        pending.sample = None;
        pending.reset = true;
        self.pending.1.notify_one();
    }
}
impl Drop for HandWorker {
    fn drop(&mut self) {
        self.pending.0.lock().unwrap().stop = true;
        self.pending.1.notify_one();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
