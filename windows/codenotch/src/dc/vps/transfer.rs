//! Drag-and-drop copies between the file panes: local ↔ VPS and VPS ↔ VPS, one `scp` per job,
//! run in the background and reported through a callback (the console shows them as a list).

use super::shell::{scp_args, scp_exe, spawn, Endpoint};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Child;
use std::sync::{Arc, Mutex};

/// One side of a copy as the console sends it: `host` empty for this machine.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Place {
    #[serde(default)]
    pub host: String,
    pub path: String,
}

impl Place {
    fn endpoint(&self) -> Endpoint {
        if self.host.is_empty() {
            Endpoint::Local(self.path.clone())
        } else {
            Endpoint::Remote { alias: self.host.clone(), path: self.path.clone() }
        }
    }
    fn label(&self) -> String {
        if self.host.is_empty() {
            self.path.clone()
        } else {
            format!("{}:{}", self.host, self.path)
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Job {
    pub id: u64,
    pub from: String,
    pub to: String,
    /// "running", "done", "failed" or "cancelled"
    pub status: String,
    pub error: String,
    pub started_ms: u64,
    pub ended_ms: u64,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Checks a copy before anything runs: real paths, a directory as the destination, no copying a
/// folder into itself.
pub fn validate(src: &Place, dst_dir: &Place) -> Result<(), String> {
    if src.path.trim().is_empty() || dst_dir.path.trim().is_empty() {
        return Err("both sides need a path".into());
    }
    if src.host.is_empty() && dst_dir.host.is_empty() {
        return Err("both sides are this machine: use Explorer".into());
    }
    if src.host == dst_dir.host {
        let s = src.path.trim_end_matches('/');
        let d = dst_dir.path.trim_end_matches('/');
        if d == s || d.starts_with(&format!("{s}/")) {
            return Err("cannot copy a folder into itself".into());
        }
        // Into the folder it is already in: scp would copy the file onto itself and truncate it
        let parent = match s.rfind('/') {
            Some(0) => "/",
            Some(i) => &s[..i],
            None => "",
        };
        if parent == if d.is_empty() { "/" } else { d } {
            return Err("it is already in that folder".into());
        }
    }
    if src.path.starts_with('-') || dst_dir.path.starts_with('-') {
        return Err("paths may not start with '-'".into());
    }
    Ok(())
}

/// The destination argument: into the directory, keeping the source's name.
pub fn dest_place(dst_dir: &Place) -> Place {
    let mut path = dst_dir.path.clone();
    if dst_dir.host.is_empty() {
        if !path.ends_with('\\') && !path.ends_with('/') {
            path.push('\\');
        }
    } else if !path.ends_with('/') {
        path.push('/');
    }
    Place { host: dst_dir.host.clone(), path }
}

type Notify = Arc<dyn Fn(&Job) + Send + Sync>;

#[derive(Default)]
pub struct Transfers {
    jobs: Mutex<Vec<Job>>,
    children: Mutex<HashMap<u64, Child>>,
    next: Mutex<u64>,
}

const KEEP_FINISHED: usize = 50;

impl Transfers {
    pub fn list(&self) -> Vec<Job> {
        self.jobs.lock().unwrap().clone()
    }

    fn update(&self, id: u64, f: impl FnOnce(&mut Job)) -> Option<Job> {
        let mut jobs = self.jobs.lock().unwrap();
        let j = jobs.iter_mut().find(|j| j.id == id)?;
        f(j);
        Some(j.clone())
    }

    /// Starts `scp src dst_dir/`; returns at once. `notify` hears every state change.
    pub fn start(self: &Arc<Self>, config: PathBuf, src: Place, dst_dir: Place, notify: Notify) -> Result<Job, String> {
        validate(&src, &dst_dir)?;
        let dst = dest_place(&dst_dir);
        let args = scp_args(&config, &src.endpoint(), &dst.endpoint());
        self.start_program(scp_exe(), args, src.label(), dst.label(), notify)
    }

    fn start_program(self: &Arc<Self>, program: PathBuf, args: Vec<String>, from: String, to: String, notify: Notify) -> Result<Job, String> {
        let id = {
            let mut n = self.next.lock().unwrap();
            *n += 1;
            *n
        };
        let job = Job { id, from, to, status: "running".into(), error: String::new(), started_ms: now_ms(), ended_ms: 0 };
        {
            let mut jobs = self.jobs.lock().unwrap();
            jobs.push(job.clone());
            // Forget the oldest finished jobs
            while jobs.len() > KEEP_FINISHED {
                match jobs.iter().position(|j| j.status != "running") {
                    Some(i) => {
                        jobs.remove(i);
                    }
                    None => break,
                }
            }
        }
        notify(&job);
        let child = match spawn(&program, &args, false) {
            Ok(c) => c,
            Err(e) => {
                let j = self.update(id, |j| {
                    j.status = "failed".into();
                    j.error = e.clone();
                    j.ended_ms = now_ms();
                });
                if let Some(j) = j {
                    notify(&j);
                }
                return Err(e);
            }
        };
        let stderr = child.stderr.is_some();
        self.children.lock().unwrap().insert(id, child);
        let me = self.clone();
        std::thread::spawn(move || {
            // Poll so a cancel can take the child out of the map and kill it meanwhile
            let mut err_text = String::new();
            let mut taken_stderr = if stderr { me.children.lock().unwrap().get_mut(&id).and_then(|c| c.stderr.take()) } else { None };
            let err_reader = std::thread::spawn(move || {
                let mut s = String::new();
                if let Some(e) = taken_stderr.as_mut() {
                    use std::io::Read;
                    let _ = e.read_to_string(&mut s);
                }
                s
            });
            let status = loop {
                let mut children = me.children.lock().unwrap();
                let Some(c) = children.get_mut(&id) else { break None };
                match c.try_wait() {
                    Ok(Some(s)) => {
                        children.remove(&id);
                        break Some(s.code());
                    }
                    Ok(None) => {}
                    Err(_) => {
                        children.remove(&id);
                        break Some(None);
                    }
                }
                drop(children);
                std::thread::sleep(std::time::Duration::from_millis(100));
            };
            err_text.push_str(&err_reader.join().unwrap_or_default());
            let line = err_text.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").chars().take(200).collect::<String>();
            let j = me.update(id, |j| {
                if j.status == "running" {
                    match status {
                        Some(Some(0)) => j.status = "done".into(),
                        _ => {
                            j.status = "failed".into();
                            j.error = if line.is_empty() { format!("exit {:?}", status.flatten()) } else { line };
                        }
                    }
                }
                j.ended_ms = now_ms();
            });
            if let Some(j) = j {
                notify(&j);
            }
        });
        Ok(job)
    }

    pub fn cancel(&self, id: u64) -> bool {
        let child = self.children.lock().unwrap().remove(&id);
        match child {
            Some(mut c) => {
                // Mark it first, so the watcher thread never reports the kill as a failure
                self.update(id, |j| {
                    j.status = "cancelled".into();
                    j.ended_ms = now_ms();
                });
                let _ = c.kill();
                let _ = c.wait();
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn local(p: &str) -> Place {
        Place { host: String::new(), path: p.into() }
    }
    fn remote(h: &str, p: &str) -> Place {
        Place { host: h.into(), path: p.into() }
    }

    #[test]
    fn validation_rules() {
        assert!(validate(&local("C:\\a.txt"), &remote("hk", "/srv")).is_ok());
        assert!(validate(&remote("a", "/x"), &remote("b", "/y")).is_ok());
        assert!(validate(&local("C:\\a"), &local("D:\\b")).is_err(), "local to local is Explorer's job");
        assert!(validate(&remote("hk", "/srv/app"), &remote("hk", "/srv/app/sub")).is_err());
        assert!(validate(&remote("hk", "/srv/app"), &remote("hk", "/srv/app2")).is_ok(), "a sibling with a common prefix is fine");
        assert!(validate(&remote("hk", "-rf"), &local("C:\\x")).is_err());
        assert!(validate(&remote("hk", ""), &local("C:\\x")).is_err());
        assert!(validate(&remote("hk", "/srv/a.txt"), &remote("hk", "/srv")).is_err(), "onto itself");
        assert!(validate(&remote("hk", "/srv/a.txt"), &remote("hk", "/srv/")).is_err(), "onto itself, trailing slash");
        assert!(validate(&remote("hk", "/a.txt"), &remote("hk", "/")).is_err(), "onto itself at the root");
        assert!(validate(&remote("hk", "/srv/a.txt"), &remote("hk2", "/srv")).is_ok(), "same path on another VPS");
    }

    #[test]
    fn destinations_are_directories() {
        assert_eq!(dest_place(&remote("hk", "/srv")).path, "/srv/");
        assert_eq!(dest_place(&remote("hk", "/srv/")).path, "/srv/");
        assert_eq!(dest_place(&local("D:\\in")).path, "D:\\in\\");
    }

    fn wait_for(t: &Transfers, id: u64) -> Job {
        let start = Instant::now();
        loop {
            let j = t.list().into_iter().find(|j| j.id == id).unwrap();
            if j.status != "running" {
                return j;
            }
            assert!(start.elapsed() < Duration::from_secs(15), "job never finished");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[cfg(windows)]
    #[test]
    fn jobs_report_success_failure_and_cancel() {
        let t = Arc::new(Transfers::default());
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let s2 = seen.clone();
        let notify: Notify = Arc::new(move |j: &Job| s2.lock().unwrap().push(format!("{}:{}", j.id, j.status)));
        let ok = t.start_program("cmd".into(), vec!["/C".into(), "exit 0".into()], "a".into(), "b".into(), notify.clone()).unwrap();
        assert_eq!(wait_for(&t, ok.id).status, "done");
        let bad = t.start_program("cmd".into(), vec!["/C".into(), "echo scp: /x: No such file 1>&2 & exit 1".into()], "a".into(), "b".into(), notify.clone()).unwrap();
        let j = wait_for(&t, bad.id);
        assert_eq!(j.status, "failed");
        assert!(j.error.contains("No such file"), "{}", j.error);
        let slow = t.start_program("ping".into(), vec!["-n".into(), "30".into(), "127.0.0.1".into()], "a".into(), "b".into(), notify.clone()).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert!(t.cancel(slow.id));
        assert_eq!(wait_for(&t, slow.id).status, "cancelled");
        assert!(!t.cancel(slow.id));
        let missing = t.start_program("definitely-not-a-program-xyz".into(), vec![], "a".into(), "b".into(), notify);
        assert!(missing.is_err());
        let log = seen.lock().unwrap().clone();
        assert!(log.contains(&format!("{}:running", ok.id)) && log.contains(&format!("{}:done", ok.id)));
    }
}

/// Real scp both ways: `AGENTISLAND_LIVE_VPS=<alias> cargo test -- --ignored live_transfer`.
/// Only a fresh folder under /tmp on the VPS and a temp folder here; both are removed.
#[cfg(test)]
mod live {
    use super::*;
    use crate::dc::vps::{config_file, ops, remote_op, vps_dir};
    use std::time::{Duration, Instant};

    fn wait(t: &Transfers, id: u64) -> Job {
        let start = Instant::now();
        loop {
            let j = t.list().into_iter().find(|j| j.id == id).unwrap();
            if j.status != "running" {
                return j;
            }
            assert!(start.elapsed() < Duration::from_secs(90), "transfer hung");
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    #[test]
    #[ignore]
    fn live_transfer_round_trip() {
        let Ok(alias) = std::env::var("AGENTISLAND_LIVE_VPS") else { return };
        let dir = vps_dir(None);
        let cfg = config_file(&dir);
        let pid = std::process::id();
        let local = std::env::temp_dir().join(format!("agentisland-xfer-{pid}"));
        let back = local.join("back");
        std::fs::create_dir_all(&back).unwrap();
        let name = "测试 文件 one.txt";
        let body = format!("hello from {pid}\n中文内容\n");
        std::fs::write(local.join(name), &body).unwrap();
        let remote_dir = format!("/tmp/agentisland-xfer-{pid}");
        remote_op(&dir, &alias, &ops::mkdir_cmd("/tmp", remote_dir.trim_start_matches("/tmp/")).unwrap()).unwrap();

        let t = Arc::new(Transfers::default());
        let quiet: Notify = Arc::new(|_| {});
        let up = t.start(cfg.clone(), Place { host: String::new(), path: local.join(name).to_string_lossy().into_owned() }, Place { host: alias.clone(), path: remote_dir.clone() }, quiet.clone()).unwrap();
        let j = wait(&t, up.id);
        assert_eq!(j.status, "done", "upload: {}", j.error);
        let down = t.start(cfg, Place { host: alias.clone(), path: format!("{remote_dir}/{name}") }, Place { host: String::new(), path: back.to_string_lossy().into_owned() }, quiet).unwrap();
        let j = wait(&t, down.id);
        assert_eq!(j.status, "done", "download: {}", j.error);
        assert_eq!(std::fs::read_to_string(back.join(name)).unwrap(), body);

        remote_op(&dir, &alias, &ops::remove_cmd(&remote_dir).unwrap()).unwrap();
        let _ = std::fs::remove_dir_all(&local);
    }

    /// VPS to VPS (`scp -3`, through this machine): also needs `AGENTISLAND_LIVE_VPS2=<other alias>`.
    #[test]
    #[ignore]
    fn live_transfer_between_vpses() {
        let (Ok(a), Ok(b)) = (std::env::var("AGENTISLAND_LIVE_VPS"), std::env::var("AGENTISLAND_LIVE_VPS2")) else { return };
        let dir = vps_dir(None);
        let pid = std::process::id();
        let folder = format!("agentisland-x3-{pid}");
        let base = format!("/tmp/{folder}");
        for h in [&a, &b] {
            remote_op(&dir, h, &ops::mkdir_cmd("/tmp", &folder).unwrap()).unwrap();
        }
        // A file to send: written on A with plain sh
        let write = format!("sh -c {}", crate::dc::vps::shell::sq(&format!("printf 'x3 %s\n' {pid} > {base}/f.txt")));
        remote_op(&dir, &a, &write).unwrap();
        let t = Arc::new(Transfers::default());
        let job = t.start(config_file(&dir), Place { host: a.clone(), path: format!("{base}/f.txt") }, Place { host: b.clone(), path: base.clone() }, Arc::new(|_| {})).unwrap();
        let j = wait(&t, job.id);
        assert_eq!(j.status, "done", "{}", j.error);
        let got = remote_op(&dir, &b, &ops::read_cmd(&format!("{base}/f.txt")).unwrap()).unwrap();
        assert_eq!(String::from_utf8_lossy(&got).trim(), format!("x3 {pid}"));
        for h in [&a, &b] {
            remote_op(&dir, h, &ops::remove_cmd(&base).unwrap()).unwrap();
        }
    }
}
