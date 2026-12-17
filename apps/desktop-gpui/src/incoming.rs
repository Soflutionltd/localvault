//! Desktop URL and file associations. Keep at most one pending request of
//! each kind while locked. The user must still select a login or accept a share.
use super::*;
use localvault_gpui::otpauth_link::{is_link, parse_otpauth_link};

#[derive(Default)]
pub(super) struct Incoming {
    link: Option<Zeroizing<String>>,
    invitation: Option<PathBuf>,
}

fn invitation_path(raw: &str) -> Option<PathBuf> {
    let path = if raw.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:")) {
        let url = url::Url::parse(raw).ok()?;
        if url.host_str().is_some() || url.query().is_some() || url.fragment().is_some() {
            return None;
        }
        url.to_file_path().ok()?
    } else {
        PathBuf::from(raw)
    };
    (path.is_absolute() && !raw.starts_with("//") && !raw.starts_with("\\\\")
        && path.extension()?.to_str()?.eq_ignore_ascii_case("localvault")).then_some(path)
}

impl Incoming {
    fn push(&mut self, value: Zeroizing<String>) {
        if is_link(&value) {
            self.link = Some(value);
        } else if let Some(path) = invitation_path(&value) {
            self.invitation = Some(path);
        }
    }

    fn has_request(&self) -> bool {
        self.link.is_some() || self.invitation.is_some()
    }
}

pub(super) fn send(target: &async_channel::Sender<Incoming>, values: impl IntoIterator<Item = String>) {
    let mut incoming = Incoming::default();
    for value in values {
        incoming.push(Zeroizing::new(value));
    }
    if incoming.has_request() {
        let _ = target.try_send(incoming);
    }
}

impl UnlockScreen {
    pub(super) fn receive_external(&mut self, requests: async_channel::Receiver<Incoming>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(incoming) = requests.recv().await {
                if this.update_in(cx, |this, window, cx| {
                    this.show_window(window, cx);
                    if incoming.link.is_some() {
                        this.incoming.link = incoming.link;
                    }
                    if incoming.invitation.is_some() {
                        this.incoming.invitation = incoming.invitation;
                    }
                    this.deliver_external(window, cx);
                }).is_err() {
                    break;
                }
            }
        }).detach();
    }

    pub(super) fn deliver_external(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.phase, Phase::Locked { .. }) && !matches!(self.target, Target::Demo(_))
            && let Some(path) = self.incoming.invitation.take() {
            self.show_window(window, cx);
            return self.receive_invite(path, window, cx);
        }
        let Phase::Open(screen) = &self.phase else { return };
        if let Some(raw) = self.incoming.link.take() {
            screen.update(cx, |screen, cx| match parse_otpauth_link(&raw) {
                Ok(link) => screen.receive_otp_link(link, window, cx),
                Err(message) => screen.say(message, cx),
            });
        }
        if let Some(path) = self.incoming.invitation.take() {
            screen.read(cx).center().clone().update(cx, |center, cx| center.open_invitation(path, window, cx));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Incoming, invitation_path};
    use zeroize::Zeroizing;

    #[test]
    fn only_a_local_invitation_can_be_opened() {
        assert!(invitation_path("https://exemple.fr/partage.localvault").is_none());
        assert!(invitation_path("file://exemple.fr/partage.localvault").is_none());
        assert!(invitation_path("partage.localvault").is_none());
        let path = std::env::temp_dir().join("Mon dossier").join("partage.LocalVault");
        let url = url::Url::from_file_path(&path).unwrap();
        assert_eq!(invitation_path(url.as_str()), Some(path.clone()));
        assert!(invitation_path(path.with_extension("txt").to_str().unwrap()).is_none());
        let mut incoming = Incoming::default();
        incoming.push(Zeroizing::new("--demo".into()));
        assert!(!incoming.has_request());
        incoming.push(Zeroizing::new(url.into()));
        incoming.push(Zeroizing::new("otpauth://totp/Exemple".into()));
        assert_eq!(incoming.invitation, Some(path));
        assert!(incoming.link.is_some());
    }
}
