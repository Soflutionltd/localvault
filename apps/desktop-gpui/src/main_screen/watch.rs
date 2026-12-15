//! Schedule only explicitly authorized work while a real account screen exists.
//! A sender belongs to the screen. Dropping it cancels the HTTP operation.
mod feeds;
use super::*;
use crate::watchtower::Directory;
use feeds::Feed;
pub(super) use feeds::Feeds;
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

const DAY: u64 = 86400;
const RETRY: u64 = 3600;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Source {
    Passwords,
    Incidents,
    Totp,
    Passkeys,
}
use Source::*;
const SOURCES: [Source; 4] = [Passwords, Incidents, Totp, Passkeys];

impl Source {
    fn directory(self) -> Option<Directory> {
        match self {
            Passwords => None,
            Incidents => Some(Directory::Incidents),
            Totp => Some(Directory::Totp),
            Passkeys => Some(Directory::Passkeys),
        }
    }
    fn label(self) -> &'static str {
        match self {
            Passwords => "Mots de passe",
            Incidents => "Fuites de données des sites",
            Totp => "Annuaire 2FA",
            Passkeys => "Clés d’accès",
        }
    }
    fn enabled(self, settings: &Settings) -> bool {
        match self {
            Passwords => settings.hibp_breach_check_enabled,
            Incidents => settings.watchtower_site_breaches,
            Totp => settings.tfa_directory_auto_refresh,
            Passkeys => settings.watchtower_passkeys,
        }
    }
    fn period(self) -> u64 {
        match self {
            Passwords | Incidents => DAY,
            Totp | Passkeys => 7 * DAY,
        }
    }
}

#[derive(Default)]
struct Status {
    enabled: bool,
    at: u64,
    retry: u64,
    error: Option<String>,
    active: Option<(Uuid, oneshot::Sender<()>)>,
}
impl Status {
    fn due(&self, source: Source, time: u64, manual: bool, auto: bool) -> bool {
        self.enabled
            && self.active.is_none()
            && (manual
                || (auto
                    && (self.retry <= time || self.retry > time + RETRY)
                    && (self.at == 0 || self.at > time || time - self.at >= source.period())))
    }
    fn begin(&mut self, request: Uuid) -> oneshot::Receiver<()> {
        let (sender, receiver) = oneshot::channel();
        self.active = Some((request, sender));
        self.error = None;
        receiver
    }
    fn finish(&mut self, result: Result<u64, String>) {
        self.active = None;
        match result {
            Ok(time) => {
                self.at = time;
                self.retry = 0;
                self.error = None;
            }
            Err(error) => {
                self.retry = now() + RETRY;
                self.error = Some(error);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Watch {
    withdrawn: HashSet<&'static str>,
    auto: bool,
    notify: bool,
    statuses: [Status; 4],
    pub feeds: Feeds,
    timer: Option<Task<()>>,
    pub(super) notice: Option<SharedString>,
}

// Per-account encrypted local records. The version of the entry, not its
// password or fingerprint, binds a past result to the item.
#[derive(Default, Serialize, Deserialize)]
struct Record {
    at: u64,
    revisions: HashMap<Uuid, Revision>,
    hits: HashMap<Uuid, u64>,
    incidents: HashMap<Uuid, String>,
}
impl Record {
    fn read(store: &Store) -> Self {
        store
            .watchtower_state()
            .ok()
            .flatten()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self, store: &Store) -> bool {
        serde_json::to_vec(self).is_ok_and(|bytes| store.save_watchtower_state(&bytes).is_ok())
    }
}

impl Watch {
    // A previous async save may finish after another source has been turned
    // off. Keep the veto until disk agrees, even if the settings pane closed.
    pub(super) fn withdraw(&mut self, key: &'static str, settings: &mut Settings) {
        self.withdrawn.insert(key);
        self.respect_withdrawals(settings);
    }

    pub(super) fn respect_withdrawals(&mut self, settings: &mut Settings) {
        self.withdrawn.retain(|&key| {
            let switch = match key {
                "watchtower_auto_refresh" => &mut settings.watchtower_auto_refresh,
                "watchtower_site_breaches" => &mut settings.watchtower_site_breaches,
                "watchtower_passkeys" => &mut settings.watchtower_passkeys,
                "watchtower_notify" => &mut settings.watchtower_notify,
                "hibp_breach_check_enabled" => &mut settings.hibp_breach_check_enabled,
                "tfa_directory_auto_refresh" => &mut settings.tfa_directory_auto_refresh,
                _ => return false,
            };
            std::mem::take(switch)
        });
    }

    fn status(&self, source: Source) -> &Status {
        &self.statuses[source as usize]
    }
    fn status_mut(&mut self, source: Source) -> &mut Status {
        &mut self.statuses[source as usize]
    }
    #[cfg(test)]
    pub(super) fn password_check_recorded(&self) -> bool {
        self.status(Passwords).at != 0
    }
    pub fn passwords_enabled(&self) -> bool {
        self.status(Passwords).enabled
    }
    pub fn incidents_enabled(&self) -> bool {
        self.status(Incidents).enabled
    }
    pub fn incidents_available(&self) -> bool {
        self.feeds.incidents.at != 0
    }
    pub fn reset_passwords(&mut self) {
        let enabled = self.status(Passwords).enabled;
        self.statuses[Passwords as usize] = Status {
            enabled,
            ..Default::default()
        };
    }

    fn configure(&mut self, settings: &Settings) {
        self.auto = settings.watchtower_auto_refresh;
        self.notify = settings.watchtower_notify;
        if !self.notify {
            self.notice = None;
        }
        for source in SOURCES {
            let enabled = source.enabled(settings);
            if enabled == self.status(source).enabled {
                continue;
            }
            self.notice = None;
            let mut at = 0;
            if let Some(directory) = source.directory() {
                let feed = if enabled {
                    Feed::load(directory).unwrap_or_default()
                } else {
                    Feed::default()
                };
                at = feed.at;
                *self.feeds.feed_mut(source) = feed;
            }
            self.statuses[source as usize] = Status {
                enabled,
                at,
                ..Default::default()
            };
        }
    }

    pub fn summary(&self) -> Vec<String> {
        SOURCES
            .into_iter()
            .filter(|s| self.status(*s).enabled)
            .map(|s| {
                let status = self.status(s);
                let last = i64::try_from(status.at)
                    .ok()
                    .filter(|&n| n > 0)
                    .and_then(|n| Local.timestamp_opt(n, 0).single())
                    .map(|date| date.format("%d/%m/%Y à %H h %M").to_string())
                    .unwrap_or_else(|| "jamais".to_owned());
                let suffix = if status.active.is_some() {
                    " · en cours…".into()
                } else if let Some(error) = &status.error {
                    format!(" · échec ({error})")
                } else {
                    String::new()
                };
                format!("{} · {last}{suffix}", s.label())
            })
            .collect()
    }
}

impl MainScreen {
    fn watch_accounts(&self, mut visit: impl FnMut(&Store, Option<&str>)) {
        visit(&self.vault.store(), None);
        if self.all_accounts {
            for id in self.sessions.keys() {
                if let Some(v) = self.session(id) {
                    visit(&v.store(), Some(id));
                }
            }
        }
    }

    pub(super) fn restore_checks(&mut self) {
        if self.leaks == Leaks::Off {
            return;
        }
        let mut revisions = HashMap::new();
        let mut hits = HashMap::new();
        let mut last = u64::MAX;
        self.watch_accounts(|store, source| {
            let state = Record::read(store);
            last = last.min(state.at);
            for (id, revision) in state.revisions {
                if self.origins.items.get(&id).map(String::as_str) != source {
                    continue;
                }
                revisions.insert(id, revision);
                if let Some(n) = state.hits.get(&id) {
                    hits.insert(id, *n);
                }
            }
        });
        if last == u64::MAX {
            last = 0;
        }
        self.watch.status_mut(Passwords).at = last;
        self.checked_revisions = revisions;
        self.breached = hits;
        self.leaks = if last != 0 {
            Leaks::Checked
        } else {
            Leaks::Ready
        };
    }

    // Partition a combined report by the same source mapping as the list.
    fn persist_checks(&mut self, source: Source, cx: &mut Context<Self>) {
        let mut new = 0;
        let mut ok = true;
        self.watch_accounts(|store, owner| {
            let owns = |id: &Uuid| self.origins.items.get(id).map(String::as_str) == owner;
            let mut state = Record::read(store);
            if source == Passwords {
                let hits: HashMap<_, _> = self
                    .breached
                    .iter()
                    .filter(|(id, _)| owns(id))
                    .map(|(&id, &n)| (id, n))
                    .collect();
                new += hits
                    .keys()
                    .filter(|id| !state.hits.contains_key(id))
                    .count();
                state.at = self.watch.status(Passwords).at;
                state.hits = hits;
                state.revisions = self
                    .checked_revisions
                    .iter()
                    .filter(|(id, _)| owns(id))
                    .map(|(&id, &r)| (id, r))
                    .collect();
            } else {
                let incidents: HashMap<_, _> = self
                    .audit
                    .incidents
                    .iter()
                    .filter(|(id, _)| owns(id))
                    .map(|(&id, date)| (id, date.clone()))
                    .collect();
                new += incidents
                    .iter()
                    .filter(|(id, date)| state.incidents.get(id).is_none_or(|old| old < *date))
                    .count();
                state.incidents = incidents;
            }
            ok &= state.save(store);
        });
        if !ok {
            self.watch.status_mut(source).error = Some("historique local non enregistré".into());
        } else if new > 0 && self.watch.notify {
            let alert = if new == 1 {
                "nouvelle alerte"
            } else {
                "nouvelles alertes"
            };
            let message: SharedString =
                format!("Watchtower · {} · {new} {alert}", source.label()).into();
            self.watch.notice = Some(message.clone());
            self.show_toast(message, cx);
        }
    }

    pub(super) fn watch_status(&self, cx: &mut Context<Self>) {
        if let Some((page, _)) = &self.settings {
            let summary = self.watch.summary();
            let busy = self.watch.statuses.iter().any(|s| s.active.is_some());
            let notice = self.watch.notice.clone();
            page.update(cx, |page, cx| page.watch_status(summary, busy, notice, cx));
        }
    }

    pub(super) fn configure_watch(&mut self, settings: &Settings, cx: &mut Context<Self>) {
        if self.engine.is_none() || self.account_id.is_none() {
            return;
        }
        if self.watch.auto == settings.watchtower_auto_refresh
            && self.watch.notify == settings.watchtower_notify
            && SOURCES
                .iter()
                .all(|&s| self.watch.status(s).enabled == s.enabled(settings))
        {
            return;
        }
        let auto_stopped = self.watch.auto && !settings.watchtower_auto_refresh;
        let passwords_changed =
            self.watch.status(Passwords).enabled != settings.hibp_breach_check_enabled;
        if auto_stopped {
            for status in &mut self.watch.statuses {
                status.active = None;
            }
            if self.leaks == Leaks::Checking {
                self.leaks = Leaks::Ready;
                self.leak_request = None;
            }
        }
        self.watch.configure(settings);
        self.set_leak_check(settings.hibp_breach_check_enabled, cx);
        if passwords_changed && settings.hibp_breach_check_enabled {
            self.restore_checks();
        }
        self.reload(cx);
        if self.watch.auto && !cfg!(test) && self.watch.timer.is_none() {
            self.watch.timer = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_secs(300))
                        .await;
                    if this
                        .update(cx, |screen, cx| screen.watch_refresh(false, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        } else if !self.watch.auto {
            self.watch.timer = None;
        }
        self.watch_refresh(false, cx);
    }

    pub(super) fn watch_refresh(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.engine.is_none() || self.account_id.is_none() {
            return;
        }
        if manual {
            self.watch.notice = None;
        }
        let time = now();
        for source in SOURCES {
            if !self
                .watch
                .status(source)
                .due(source, time, manual, self.watch.auto && !cfg!(test))
            {
                continue;
            }
            let Some(directory) = source.directory() else {
                self.check_leaks(cx);
                continue;
            };
            let request = Uuid::new_v4();
            let cancelled = self.watch.status_mut(source).begin(request);
            let previous = self.watch.feeds.feed_mut(source).sites.len();
            cx.spawn(async move |this, cx| {
                let result = cx
                    .background_spawn(async move {
                        crate::vault::runtime()?.block_on(async {
                            tokio::select! {
                                biased;
                                _ = cancelled => Err("annulé".into()),
                                result = Feed::update(directory,previous) => result
                            }
                        })
                    })
                    .await;
                this.update(cx, |screen, cx| {
                    if screen.watch.status(source).active.as_ref().map(|p| p.0) != Some(request) {
                        return;
                    }
                    match result {
                        Ok(feed) => {
                            screen.watch.status_mut(source).finish(Ok(feed.at));
                            *screen.watch.feeds.feed_mut(source) = feed;
                            screen.reload(cx);
                            if source == Incidents {
                                screen.persist_checks(source, cx);
                            }
                        }
                        Err(error) => screen.watch.status_mut(source).finish(Err(error)),
                    }
                    screen.watch_status(cx);
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        self.watch_status(cx);
        cx.notify();
    }

    pub(super) fn begin_passwords(&mut self, request: Uuid) -> oneshot::Receiver<()> {
        self.watch.notice = None;
        self.watch.status_mut(Passwords).begin(request)
    }
    pub(super) fn passwords_done(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        if error.is_none() && self.leaks != Leaks::Checked {
            // The account or one of its entries changed during the request.
            // Never stamp a superseded result as a successful daily check.
            self.watch.reset_passwords();
            self.watch_status(cx);
            return;
        }
        let result = error.map_or_else(|| Ok(now()), Err);
        self.watch.status_mut(Passwords).finish(result);
        if self.leaks == Leaks::Checked && self.watch.passwords_enabled() {
            self.persist_checks(Passwords, cx);
        }
        self.watch_status(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{DAY, Record, SOURCES, Settings, Source::*, Status, Uuid, Watch, now, oneshot};
    #[test]
    fn opt_out_survives_an_earlier_save_completing_late() {
        let mut watch = Watch::default();
        let stale = || Settings {
            hibp_breach_check_enabled: true,
            watchtower_site_breaches: true,
            ..Settings::default()
        };
        watch.withdraw("hibp_breach_check_enabled", &mut stale());
        let mut settings = stale();
        watch.withdraw("watchtower_site_breaches", &mut settings);
        assert!(!settings.hibp_breach_check_enabled && !settings.watchtower_site_breaches);
        let mut first = stale();
        first.hibp_breach_check_enabled = false;
        watch.respect_withdrawals(&mut first);
        assert!(!first.watchtower_site_breaches);
        watch.respect_withdrawals(&mut Settings::default());
        assert!(watch.withdrawn.is_empty());
    }

    #[test]
    fn offline_default_and_independent_clocks() {
        let settings = Settings::default();
        let mut watch = Watch::default();
        watch.configure(&settings);
        assert!(watch.summary().is_empty());
        for source in SOURCES {
            let mut s = Status::default();
            assert!(!s.due(source, DAY, true, true));
            s.enabled = true;
            assert!(s.due(source, DAY, true, false));
            assert!(!s.due(source, DAY, false, false));
            s.finish(Ok(1000));
            let period = if matches!(source, Totp | Passkeys) {
                7 * DAY
            } else {
                DAY
            };
            assert!(!s.due(source, 999 + period, false, true));
            assert!(s.due(source, 1000 + period, false, true));
            let mut cancelled = s.begin(Uuid::new_v4());
            assert!(!s.due(source, 1000 + period, true, true));
            s.finish(Err("offline".into()));
            assert_eq!(
                cancelled.try_recv(),
                Err(oneshot::error::TryRecvError::Closed)
            );
            assert_eq!(s.at, 1000);
            assert!(!s.due(source, now(), false, true));
            assert!(s.due(source, now(), true, false));
        }
    }

    #[test]
    fn withdrawing_consent_or_dropping_the_screen_closes_the_worker() {
        let mut watch = Watch::default();
        watch.status_mut(Totp).enabled = true;
        let mut cancelled = watch.status_mut(Totp).begin(Uuid::new_v4());
        watch.configure(&Settings::default());
        assert_eq!(
            cancelled.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        );
        let mut password = watch.status_mut(Passwords).begin(Uuid::new_v4());
        drop(watch);
        assert_eq!(
            password.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        );
    }

    #[test]
    fn cache_is_bound_to_the_unlocked_store_and_contains_no_plaintext() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.db");
        let store = crate::demo::open_demo_vault(&path, "demo pass").unwrap();
        let id = Uuid::new_v4();
        let mut state = Record::default();
        state.hits.insert(id, 42);
        state.incidents.insert(id, "2026-03-19".into());
        assert!(state.save(&store));
        drop(store);
        let store = crate::demo::open_demo_vault(&path, "demo pass").unwrap();
        assert_eq!(Record::read(&store).hits.get(&id), Some(&42));
        drop(store);
        let bytes = std::fs::read(path).unwrap();
        let marker = id.to_string();
        assert!(!bytes.windows(36).any(|p| p == marker.as_bytes()));
    }

    #[gpui_kit::test]
    fn repeat_checks_do_not_repeat_alerts_or_save_password_material(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use super::{Leaks, MainScreen, Snapshot};
        use gpui_kit::AppContext as _;
        cx.update(gpui_kit::component::init);
        let dir = tempfile::tempdir().unwrap();
        let store =
            crate::demo::open_demo_vault(&dir.path().join("vault.db"), "synthetic").unwrap();
        let items = store.list_all_items().unwrap();
        let revisions: std::collections::HashMap<_, _> = items
            .iter()
            .filter_map(|item| Some((item.id, super::password_revision(item)?)))
            .collect();
        let id = *revisions.keys().next().unwrap();
        let snapshot = Snapshot::read(store).unwrap();
        let mut screen = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| MainScreen::new(snapshot, window, cx));
            screen = Some(view.clone());
            gpui_kit::component::Root::new(view, window, cx)
        });
        screen.unwrap().update(cx, |screen, cx| {
            screen.watch.notify = true;
            screen.watch.status_mut(Passwords).enabled = true;
            for expected in [true, false] {
                let request = Uuid::new_v4();
                let _cancel = screen.begin_passwords(request);
                screen.leak_request = Some(request);
                screen.leaks = Leaks::Checking;
                screen.finish_check(request, revisions.clone(), Ok([(id, 3)].into()), cx);
                assert!(screen.leaks == Leaks::Checked);
                assert_eq!(screen.watch.notice.is_some(), expected);
            }
            let bytes = screen.vault.store().watchtower_state().unwrap().unwrap();
            let text = std::str::from_utf8(&bytes).unwrap();
            let entry = items.iter().find(|i| i.id == id).unwrap();
            let (prefix, suffix) = vault_core::hibp_prefix_and_suffix(&entry.password);
            assert!(!text.contains(entry.password.as_str()));
            assert!(!text.contains(&format!("{prefix}{suffix}")));
            screen.breached.clear();
            screen.restore_checks();
            assert_eq!(screen.breached.get(&id), Some(&3));
            screen.audit.incidents.insert(id, "2024-06-07".into());
            screen.persist_checks(Incidents, cx);
            assert!(screen.watch.notice.take().is_some());
            screen.persist_checks(Incidents, cx);
            assert!(screen.watch.notice.is_none());
            screen.audit.incidents.insert(id, "2025-03-07".into());
            screen.persist_checks(Incidents, cx);
            assert!(screen.watch.notice.is_some());
            assert_eq!(Record::read(&screen.vault.store()).hits.get(&id), Some(&3));
        });
    }
}
