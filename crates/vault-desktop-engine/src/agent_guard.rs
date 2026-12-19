//! One counter per unlocked or agent-readable account. Each read is admitted
//! under the same mutex, including reads from different MCP clients.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
const WINDOW: Duration = Duration::from_secs(300);

#[derive(Default)]
struct Window {
    items: HashMap<Uuid, Instant>,
    alerted: Option<Instant>,
}

impl Window {
    fn observe(&mut self, now: Instant, id: Uuid, threshold: usize, auto_lock: bool) -> bool {
        self.items
            .retain(|_, at| now.saturating_duration_since(*at) <= WINDOW);
        self.items.insert(id, now);
        if self.items.len() < threshold
            || (!auto_lock
                && self
                    .alerted
                    .is_some_and(|at| now.saturating_duration_since(at) <= WINDOW))
        {
            return false;
        }
        self.alerted = Some(now);
        true
    }
}

#[derive(Default)]
pub(super) struct Guard {
    windows: Mutex<HashMap<String, Window>>,
    suspended: AtomicBool,
    alert: AtomicBool,
    marker: Option<PathBuf>,
}

impl Guard {
    pub(super) fn persistent(marker: PathBuf) -> Self {
        Self {
            suspended: AtomicBool::new(marker.try_exists().unwrap_or(true)),
            marker: Some(marker),
            ..Self::default()
        }
    }

    pub(super) fn take_alert(&self) -> bool {
        self.alert.swap(false, Ordering::AcqRel)
    }

    fn resume(&self) -> Result<(), String> {
        let mut windows = self.windows.lock().unwrap_or_else(|e| e.into_inner());
        if !self.suspended.load(Ordering::Acquire) {
            return Ok(());
        }
        if let Some(path) = &self.marker {
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err.to_string()),
            }
        }
        windows.clear();
        self.suspended.store(false, Ordering::Release);
        Ok(())
    }

    fn observe(
        &self,
        account: &str,
        id: Uuid,
        threshold: usize,
        auto_lock: bool,
    ) -> Result<bool, String> {
        let mut windows = self.windows.lock().unwrap_or_else(|e| e.into_inner());
        if self.suspended.load(Ordering::Acquire) {
            return Err("Agent access suspended".into());
        }
        let burst = windows.entry(account.to_owned()).or_default().observe(
            Instant::now(),
            id,
            threshold,
            auto_lock,
        );
        if burst {
            self.alert.store(true, Ordering::Release);
            if auto_lock {
                self.suspended.store(true, Ordering::Release);
                if let Some(path) = &self.marker {
                    settings::save_to_path(&true, path)?;
                }
            }
        }
        Ok(burst)
    }
}

impl AppState {
    pub(super) fn agent_lock_reply(&self, cmd: &str, id: &Value) -> Option<Value> {
        if !self.agents_suspended() || matches!(cmd, "ping" | "hello" | "version" | "lock") {
            return None;
        }
        if cmd == "status" {
            return Some(json!({"id":id,"ok":true,"unlocked":false,"touch_id_available":false}));
        }
        Some(
            json!({"id":id,"ok":false,"locked":true,"unlocked":false,"error":"Agent read limit reached. Unlock LocalVault to resume."}),
        )
    }

    pub fn agents_suspended(&self) -> bool {
        self.agent_guard.suspended.load(Ordering::Acquire)
    }

    // Read settings before taking the session or store lock (same order as the journal).
    pub(super) fn agent_limits(&self) -> (usize, bool) {
        let settings = self.settings.lock().unwrap_or_else(|e| e.into_inner());
        (settings.agent_read_threshold, settings.agent_auto_lock)
    }

    pub(super) fn observe_agent_read(
        &self,
        account: &str,
        id: Uuid,
        (threshold, lock): (usize, bool),
    ) -> Result<Option<&'static str>, String> {
        let alert = self.agent_guard.observe(account, id, threshold, lock)?;
        Ok(alert.then_some(if lock { "locked" } else { "alert" }))
    }

    pub(super) fn record_agent_read(
        &self,
        account: &str,
        store: &Store,
        action: &str,
        item: &Item,
        limits: (usize, bool),
    ) -> Result<(), String> {
        let alert = self.observe_agent_read(account, item.id, limits)?;
        ui(store.record_activity(
            "agent",
            &item.title,
            action,
            Some(item.id),
            Some(item.vault_id),
        ))?;
        if let Some(reason) = alert {
            ui(store.record_activity("agent_alert", "Unusual agent activity", reason, None, None))?;
        }
        Ok(())
    }

    pub(super) fn resume_agents(&self) -> Result<(), String> {
        self.agent_guard.resume()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn agent_burst_counts_distinct_reads_only_and_respects_the_cooldown() {
        let mut window = Window::default();
        let now = Instant::now();
        let ids: Vec<_> = (0..12).map(|_| Uuid::new_v4()).collect();
        for &id in &ids[..9] {
            assert!(!window.observe(now, id, 10, false));
            assert!(!window.observe(now, id, 10, false));
        }
        assert!(window.observe(now, ids[9], 10, false));
        assert!(!window.observe(now, ids[10], 10, false));
        let later = now + WINDOW + Duration::from_millis(1);
        assert!(!window.observe(later, ids[11], 10, false));
        for &id in &ids[..8] {
            assert!(!window.observe(later, id, 10, false))
        }
        assert!(window.observe(later, ids[8], 10, false));
    }
    #[test]
    fn alert_only_at_one_hundred_keeps_the_account_available() {
        let guard = Guard::default();
        for index in 1..=125 {
            let item = Uuid::new_v4();
            assert_eq!(guard.observe("account", item, 100, false).unwrap(), index == 100);
            assert_eq!(guard.take_alert(), index == 100);
            assert!(!guard.observe("account", item, 100, false).unwrap());
            assert!(!guard.suspended.load(Ordering::Acquire));
        }
    }

    #[test]
    fn simultaneous_reads_cannot_bypass_lock_or_restart() {
        let path = std::env::temp_dir().join(format!("lv-guard-{}.json", Uuid::new_v4()));
        let guard = Guard::persistent(path.clone());
        assert!(!guard.observe("other", Uuid::new_v4(), 5, true).unwrap());
        std::thread::scope(|scope| {
            let workers: Vec<_> = (0..16)
                .map(|_| scope.spawn(|| guard.observe("account", Uuid::new_v4(), 5, true)))
                .collect();
            let reads: Vec<_> = workers
                .into_iter()
                .filter_map(|task| task.join().unwrap().ok())
                .collect();
            assert_eq!(reads.len(), 5);
            assert_eq!(reads.into_iter().filter(|v| *v).count(), 1);
        });
        let restarted = Guard::persistent(path);
        assert!(restarted.observe("other", Uuid::new_v4(), 5, true).is_err());
        restarted.resume().unwrap();
        assert!(
            !restarted
                .observe("account", Uuid::new_v4(), 5, true)
                .unwrap()
        );
    }
}
