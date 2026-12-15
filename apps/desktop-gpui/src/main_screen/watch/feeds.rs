//! Public Watchtower lists. Cache only normalized domain names and incident dates.
//! Remote prose, markup, icons and documentation links never reach the UI.
use super::Source;
use crate::watchtower::Directory;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};

#[derive(Default, Serialize, Deserialize)]
pub(in crate::main_screen) struct Feed {
    pub at: u64,
    pub sites: HashMap<String, String>,
}

fn valid_domain(host: &str) -> bool {
    host.len() <= 253
        && host.contains('.')
        && host.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
        && host
            .rsplit('.')
            .next()
            .is_some_and(|s| s.bytes().any(|c| c.is_ascii_alphabetic()))
}

#[derive(Deserialize)]
struct Capabilities {
    #[serde(default)]
    methods: Vec<String>,
    passwordless: Option<String>,
    mfa: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Incident {
    domain: String,
    breach_date: String,
    is_verified: bool,
    is_fabricated: bool,
    is_retired: bool,
    is_spam_list: bool,
}

fn valid_date(date: &str) -> bool {
    date.len() == 10 && NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok()
}

const INVALID: &str = "données invalides ou incomplètes";
impl Feed {
    fn parse(source: Directory, body: &str, at: u64) -> Result<Self, String> {
        let mut sites = HashMap::<String, String>::new();
        match source {
            Directory::Incidents => {
                let rows: Vec<Incident> = serde_json::from_str(body).map_err(|_| INVALID)?;
                for row in rows {
                    if !row.is_verified
                        || row.is_fabricated
                        || row.is_retired
                        || row.is_spam_list
                        || row.domain.is_empty()
                    {
                        continue;
                    }
                    if !valid_domain(&row.domain) || !valid_date(&row.breach_date) {
                        continue;
                    }
                    let date = sites.entry(row.domain.to_ascii_lowercase()).or_default();
                    if row.breach_date > *date {
                        *date = row.breach_date;
                    }
                }
            }
            Directory::Totp | Directory::Passkeys => {
                let rows: HashMap<String, Capabilities> =
                    serde_json::from_str(body).map_err(|_| INVALID)?;
                for (host, row) in rows {
                    let supports = if source == Directory::Totp {
                        row.methods.iter().any(|m| m == "totp")
                    } else {
                        [row.mfa, row.passwordless]
                            .iter()
                            .flatten()
                            .any(|value| value == "allowed" || value == "required")
                    };
                    if supports && valid_domain(&host) {
                        sites.insert(host.to_ascii_lowercase(), String::new());
                    }
                }
            }
        }
        if sites.is_empty() {
            return Err(INVALID.into());
        }
        Ok(Self { at, sites })
    }

    fn path(source: Directory) -> std::path::PathBuf {
        vault_native_host::localvault_dir().join(match source {
            Directory::Totp => "watchtower-totp.json",
            Directory::Passkeys => "watchtower-passkeys.json",
            Directory::Incidents => "watchtower-incidents.json",
        })
    }

    pub fn load(source: Directory) -> Option<Self> {
        let file = std::fs::File::open(Self::path(source)).ok()?;
        let feed: Self = serde_json::from_reader(file.take(8_000_000)).ok()?;
        (feed.at > 0
            && feed.sites.len() >= 100
            && feed.sites.iter().all(|(host, value)| {
                valid_domain(host)
                    && if source == Directory::Incidents {
                        valid_date(value)
                    } else {
                        value.is_empty()
                    }
            }))
        .then_some(feed)
    }

    fn store(&self, source: Directory) -> Result<(), String> {
        let path = Self::path(source);
        let parent = path.parent().ok_or("dossier introuvable")?;
        let error = |_| "écriture du cache impossible";
        std::fs::create_dir_all(parent).map_err(error)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(error)?;
        serde_json::to_writer(&mut tmp, self).map_err(|_| INVALID)?;
        tmp.flush().map_err(error)?;
        tmp.persist(path).map_err(|_| "enregistrement impossible")?;
        Ok(())
    }

    pub async fn update(source: Directory, previous: usize) -> Result<Self, String> {
        let raw = crate::watchtower::download_directory(source).await?;
        let feed = Self::parse(source, &raw, super::now())?;
        // Never replace a complete cache with a truncated or nearly empty response.
        if feed.sites.len() < 100 || feed.sites.len() < previous / 2 {
            return Err(INVALID.into());
        }
        feed.store(source)?;
        Ok(feed)
    }

    pub fn incident(&self, urls: &[String]) -> Option<String> {
        urls.iter()
            .filter_map(|url| {
                let host = vault_core::normalize_host(url)?;
                let mut candidate = host.as_str();
                let mut latest = self.sites.get(candidate);
                while let Some((_, parent)) = candidate.split_once('.') {
                    if !parent.contains('.') {
                        break;
                    }
                    latest = latest.max(self.sites.get(parent));
                    candidate = parent;
                }
                latest.cloned()
            })
            .max()
    }
}

#[derive(Default)]
pub(in crate::main_screen) struct Feeds {
    pub totp: Feed,
    pub passkeys: Feed,
    pub incidents: Feed,
}

impl Feeds {
    pub(super) fn feed_mut(&mut self, source: Source) -> &mut Feed {
        match source {
            Source::Totp => &mut self.totp,
            Source::Passkeys => &mut self.passkeys,
            Source::Incidents => &mut self.incidents,
            Source::Passwords => unreachable!("passwords have no public cache"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_keep_capabilities_and_canonical_domains() {
        let body = r#"{"example.org":{"methods":["totp"],"documentation":"https://untrusted.invalid"},"disabled.org":{"methods":["sms"]},"fake.org/path":{"methods":["totp"]}}"#;
        let feed = Feed::parse(Directory::Totp, body, 8).unwrap();
        assert_eq!(
            feed.sites,
            HashMap::from([("example.org".into(), String::new())])
        );
        assert!(Feed::parse(Directory::Passkeys, body, 8).is_err());
        assert!(Feed::parse(Directory::Incidents, "<html>", 8).is_err());
        let keys = Feed::parse(
            Directory::Passkeys,
            r#"{"new.example":{"mfa":"allowed"}}"#,
            10,
        )
        .unwrap();
        assert!(
            vault_core::tfa_directory::lookup_passkey_with_overlay(
                "login.new.example",
                Some(&keys.sites)
            )
            .is_some()
        );
        assert!(vault_core::lookup_passkey_support("login.new.example").is_none());
    }
    #[test]
    fn incident_dates_are_verified_and_domains_are_not_substrings() {
        let rows = serde_json::json!([("2023-02-02",true),("2024-01-03",true),("2025-01-01",false)].map(|(date,verified)| serde_json::json!({
            "Domain":"example.org","BreachDate":date,"IsVerified":verified,"IsFabricated":false,"IsRetired":false,"IsSpamList":false
        })));
        let feed = Feed::parse(Directory::Incidents, &rows.to_string(), 1).unwrap();
        assert_eq!(
            feed.incident(&["https://www.example.org/x".into()])
                .as_deref(),
            Some("2024-01-03")
        );
        assert!(
            feed.incident(&["notexample.org".into(), "example.org.attacker.com".into()])
                .is_none()
        );
    }

    #[test]
    #[ignore = "Requires public directory samples, never connects to the network"]
    fn public_samples() {
        let folder = std::path::PathBuf::from(std::env::var_os("LV_PUBLIC_SAMPLES").unwrap());
        for (file, source) in [
            ("totp.json", Directory::Totp),
            ("supported.json", Directory::Passkeys),
            ("breaches", Directory::Incidents),
        ] {
            let feed = Feed::parse(
                source,
                &std::fs::read_to_string(folder.join(file)).unwrap(),
                1,
            )
            .unwrap();
            assert!(feed.sites.len() >= 100);
            println!("{file} {} domains", feed.sites.len());
        }
    }
}
