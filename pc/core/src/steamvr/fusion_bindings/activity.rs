//! Both editor windows log the same upload notifications, but only the
//! originating window logs "Saving binding". The notifications can arrive
//! in a batch before Steam has finished uploading the last draft.
use super::{Duration, Instant, Selection, SystemTime};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

pub(super) fn upload_file(config: &Path) -> Option<PathBuf> {
    use windows_sys::{Win32::System::Registry::*, core::w};
    let mut user = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: fixed, NUL-terminated key names and a DWORD-sized output.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Valve\Steam\ActiveProcess"),
            w!("ActiveUser"),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&raw mut user).cast(),
            &mut size,
        )
    };
    if status != 0 || user == 0 {
        return None;
    }
    Some(
        config
            .parent()?
            .join("userdata")
            .join(user.to_string())
            .join("250820/remote/binding_config.json"),
    )
}

#[derive(Default)]
struct Tail {
    offset: u64,
    partial: Vec<u8>,
}

impl Tail {
    fn read(&mut self, path: &Path, mut line: impl FnMut(&str)) -> io::Result<()> {
        let size = match fs::metadata(path) {
            Ok(m) => m.len(),
            Err(e) if e.kind() == io::ErrorKind::NotFound && self.offset == 0 => return Ok(()),
            Err(e) => return Err(e),
        };
        if size < self.offset {
            *self = Self::default();
        }
        if size == self.offset {
            return Ok(());
        }
        let mut file = File::open(path)?;
        file.seek(SeekFrom::Start(self.offset))?;
        let n = file.take(256 * 1024).read_to_end(&mut self.partial)?;
        self.offset += n as u64;
        let mut consumed = 0;
        for raw in self.partial.split_inclusive(|b| *b == b'\n') {
            if !raw.ends_with(b"\n") {
                break;
            }
            consumed += raw.len();
            if let Ok(text) = std::str::from_utf8(raw) {
                line(text.trim_end());
            }
        }
        self.partial.drain(..consumed);
        if self.partial.len() > 256 * 1024 {
            self.partial.clear();
        }
        if self.offset < size {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    }
}

#[derive(Default)]
struct Editor {
    started: u64,
    pending: u64,
    completed: u64,
    last: Option<(String, SystemTime)>,
}

impl Editor {
    fn feed(&mut self, line: &str, since: SystemTime) {
        if line.starts_with("| Saving binding ") {
            self.started += 1;
            self.last = line
                .rsplit_once(" for app '")
                .and_then(|(_, app)| app.strip_suffix("'."))
                .map(|app| (app.to_owned(), since));
        } else if line.starts_with("| OnPendingFileSaved:") {
            self.pending += 1;
        } else if line.starts_with("| OnWorkshopUploadComplete:") {
            self.completed += 1;
        }
    }
}

#[derive(Default)]
struct Uploads {
    started: u64,
    finished: u64,
    latest: Option<u64>,
    success: Option<u64>,
}

impl Uploads {
    fn feed(&mut self, line: &str) {
        let Some((_, event)) = line.split_once("[AppID 250820] Upload ") else {
            return;
        };
        if let Some(start) = event.strip_prefix("starting for workshop item ") {
            self.started += 1;
            self.latest = start
                .split_whitespace()
                .next()
                .and_then(|id| id.parse().ok());
        } else if let Some(end) = event.strip_prefix("finished for workshop item ") {
            self.finished += 1;
            self.success = end.strip_suffix(" : OK").and_then(|id| id.parse().ok());
        }
    }
}

#[derive(Default)]
pub(super) struct Saves {
    editors: [Editor; 2],
    tails: [Tail; 2],
    logs: PathBuf,
    workshop: PathBuf,
    steam: Tail,
    uploads: Uploads,
    checked: Option<SystemTime>,
    changed: Option<Instant>,
    unreadable: bool,
}

impl Saves {
    pub(super) fn new(logs: PathBuf, config: &Path) -> Self {
        let workshop = config.with_file_name("logs").join("workshop_log.txt");
        // Steam's log spans multiple runs. Ignore all earlier sessions.
        let offset = fs::metadata(&workshop).map_or(0, |m| m.len());
        Self {
            logs,
            workshop,
            steam: Tail {
                offset,
                ..Tail::default()
            },
            ..Self::default()
        }
    }

    fn counts(&self) -> ([(u64, u64, u64); 2], u64, u64, bool) {
        (
            self.editors
                .each_ref()
                .map(|e| (e.started, e.pending, e.completed)),
            self.uploads.started,
            self.uploads.finished,
            self.unreadable,
        )
    }

    pub(super) fn poll(&mut self, now: Instant) -> bool {
        let before = self.counts();
        let wall = SystemTime::now();
        let since = self.checked.replace(wall).unwrap_or(wall);
        self.unreadable = false;
        for (i, file) in [
            "vrwebhelper_controllerbinding_desktop.txt",
            "vrwebhelper_controllerbinding.txt",
        ]
        .iter()
        .enumerate()
        {
            self.unreadable |= self.tails[i]
                .read(&self.logs.join(file), |line| {
                    self.editors[i].feed(line, since)
                })
                .is_err();
        }
        self.unreadable |= self
            .steam
            .read(&self.workshop, |line| self.uploads.feed(line))
            .is_err();
        let changed = before != self.counts();
        if changed {
            self.changed = Some(now);
        }
        changed
    }

    fn starts(&self) -> u64 {
        self.editors.iter().map(|e| e.started).sum()
    }

    pub(super) fn busy(&self) -> bool {
        self.uploads.started > self.uploads.finished
            || self.editors.iter().any(|e| e.pending > e.completed)
            || self.starts() > self.editors.iter().map(|e| e.completed).max().unwrap_or(0)
    }

    pub(super) fn confirmed(&self, app: &str, selection: &Selection, now: Instant) -> bool {
        let (Selection::Saved(uri, Some(stamp)) | Selection::Draft(uri, Some(stamp))) = selection
        else {
            return false;
        };
        if self.unreadable
            || self.busy()
            || !self
                .changed
                .is_some_and(|t| now.duration_since(t) < Duration::from_secs(30))
        {
            return false;
        }
        let Some((key, since)) = self
            .editors
            .iter()
            .filter_map(|e| e.last.as_ref())
            .max_by_key(|(_, t)| *t)
        else {
            return false;
        };
        if key != app
            || stamp < since
            || !self
                .editors
                .iter()
                .any(|e| e.pending == self.starts() && e.completed == e.pending)
        {
            return false;
        }
        // binding_config.json is shared by every app and controller. Only
        // consume a draft when this session's latest upload identifies it.
        let u = &self.uploads;
        if u.started == 0 {
            return matches!(selection, Selection::Saved(..));
        }
        u.started == self.starts()
            && u.finished == u.started
            && u.latest == u.success
            && u.success
                .is_some_and(|id| *uri == format!("vr-input-workshop://{id}"))
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Choices, FALLBACK, Pending, SETTLE};
    use super::*;
    const APP: &str = "steam.app.12345";
    const URI: &str = "vr-input-workshop://42";
    const SAVE: &str = "| Saving binding test for app 'steam.app.12345'.";
    const PENDING: &str = "| OnPendingFileSaved: undefined. [object Object]";
    const DONE: &str = "| OnWorkshopUploadComplete:  [object Object]";
    const START: &str = "[AppID 250820] Upload starting for workshop item 42 by AppID 250820";
    const FINISH: &str = "[AppID 250820] Upload finished for workshop item 42 : OK";

    #[test]
    fn bursts_from_either_editor_wait_for_both_completions() {
        let now = Instant::now();
        let stamp = SystemTime::now();
        let mut saves = Saves {
            changed: Some(now),
            ..Default::default()
        };
        let mut queue = Pending::default();
        let draft = Selection::Draft(URI.into(), Some(stamp));
        let choices = Choices::from([(APP.into(), draft.clone())]);
        queue.observe(choices.clone(), true, now);
        for i in 0..14 {
            saves.editors[i % 2].feed(SAVE, stamp);
            saves.uploads.feed(START);
            for editor in &mut saves.editors {
                editor.feed(PENDING, stamp);
                if i < 10 {
                    editor.feed(DONE, stamp);
                }
            }
            if i < 13 {
                saves.uploads.feed(FINISH);
            }
        }
        assert!(saves.busy());
        assert!(queue.ready(now + FALLBACK, &saves).is_none());
        for editor in &mut saves.editors {
            for _ in 0..4 {
                editor.feed(DONE, stamp);
            }
        }
        assert!(
            saves.busy(),
            "editor completion can precede the last actual upload"
        );
        saves.uploads.feed(FINISH);
        assert!(!saves.busy());
        assert!(saves.confirmed(APP, &draft, now));
        assert!(!saves.confirmed("different", &draft, now));
        assert!(!saves.confirmed(APP, &Selection::Draft("old".into(), Some(stamp)), now));
        assert!(!saves.confirmed(
            APP,
            &Selection::Draft(URI.into(), Some(SystemTime::UNIX_EPOCH)),
            now
        ));
        queue.observe(choices.clone(), true, now + FALLBACK);
        let due = now + FALLBACK + SETTLE;
        assert!(
            queue
                .ready(due - Duration::from_millis(1), &saves)
                .is_none()
        );
        let (app, revision) = queue.ready(due, &saves).unwrap();
        assert_eq!(revision, draft);
        queue.finish(app, revision);
        queue.observe(choices, true, due);
        assert!(queue.ready(due + FALLBACK, &saves).is_none());
        let next = Selection::Draft(URI.into(), Some(stamp + Duration::from_secs(1)));
        queue.observe(Choices::from([(APP.into(), next.clone())]), true, due);
        saves.editors[1].feed(SAVE, stamp + Duration::from_secs(1));
        assert!(saves.busy());
        assert!(queue.ready(due + SETTLE, &saves).is_none());
        saves.uploads.feed(START);
        saves.uploads.feed(FINISH);
        for editor in &mut saves.editors {
            editor.feed(PENDING, stamp);
            editor.feed(DONE, stamp);
        }
        assert_eq!(queue.ready(due + SETTLE, &saves).unwrap().1, next);
    }

    #[test]
    fn follow_only_new_uploads_and_complete_lines() -> io::Result<()> {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("psvrp-save-log-{}", std::process::id()));
        let logs = dir.join("logs");
        fs::create_dir_all(&logs)?;
        let steam = logs.join("workshop_log.txt");
        fs::write(&steam, format!("{START}\n"))?;
        let mut saves = Saves::new(logs.clone(), &dir.join("config"));
        let now = Instant::now();
        let desk = logs.join("vrwebhelper_controllerbinding_desktop.txt");
        fs::write(&desk, format!("{SAVE}\r\n{PENDING}\n{DONE}"))?;
        assert!(saves.poll(now));
        assert!(saves.busy());
        assert!(!saves.poll(now));
        File::options().append(true).open(&desk)?.write_all(b"\n")?;
        fs::write(&steam, format!("{START}\n{START}\n{FINISH}\n"))?;
        assert!(saves.poll(now));
        assert!(!saves.busy());
        let mut queue = Pending::default();
        let saved = Selection::Saved(URI.into(), Some(SystemTime::now()));
        queue.observe(Choices::from([(APP.into(), saved.clone())]), true, now);
        assert_eq!(queue.ready(now + SETTLE, &saves).unwrap().1, saved);
        fs::remove_dir_all(dir)
    }
}
