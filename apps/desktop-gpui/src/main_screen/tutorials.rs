//! Full-window help, kept in the same navigation history as the vault.
use super::*;
use crate::share_ui::button;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Guide {
    section: usize,
    expanded: Option<usize>,
}

use crate::language::{code, tr};
type Topic = (&'static str, &'static str);
struct Section {
    name: &'static str,
    path: &'static str,
    topics: &'static [Topic],
    picture: Picture,
}
struct Picture {
    load: fn() -> Arc<Image>,
    size: (f32, f32),
    // Center of each control as a fraction of the screenshot height.
    points: &'static [(f32, &'static str, &'static str)],
}

macro_rules! screenshot {
    ($name:literal) => {{
        macro_rules! localized {
            ($lang:literal) => {{
                static ASSET: std::sync::LazyLock<Arc<Image>> = std::sync::LazyLock::new(|| {
                    Arc::new(Image::from_bytes(
                        ImageFormat::Png,
                        include_bytes!(concat!("../../assets/guides/", $name, "-", $lang, ".png"))
                            .to_vec(),
                    ))
                });
                ASSET.clone()
            }};
        }
        match code() {
            "fr" => localized!("fr"),
            "de" => localized!("de"),
            "it" => localized!("it"),
            "es" => localized!("es"),
            "pt" => localized!("pt"),
            _ => localized!("en"),
        }
    }};
}

fn marker(index: usize) -> Div {
    div()
        .size(px(23.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(rgb(accent_color()))
        .text_color(rgb(0xffffff))
        .text_size(px(13.))
        .font_weight(FontWeight::BOLD)
        .child((index + 1).to_string())
}

impl Picture {
    fn render(&self) -> Div {
        let (width, height) = self.size;
        let mut photo = div()
            .relative()
            .flex_none()
            .w(px(width + 50.))
            .h(px(height))
            .child(img((self.load)()).w(px(width)).h(px(height)));
        let mut notes = div()
            .flex_1()
            .min_w(px(245.))
            .flex()
            .flex_col()
            .gap(px(16.));
        for (i, &(y, title, detail)) in self.points.iter().enumerate() {
            photo = photo.child(
                div()
                    .absolute()
                    .left(px(width + 4.))
                    .top(px(y * height - 12.))
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .text_color(rgb(accent_color()))
                    .text_size(px(20.))
                    .child("←")
                    .child(marker(i)),
            );
            notes = notes.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(9.))
                    .child(
                        div()
                            .text_size(px(14.))
                            .text_color(rgb(accent_color()))
                            .font_weight(FontWeight::BOLD)
                            .child(format!("{:02}", i + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(tr(title)))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .text_color(rgb(secondary_color()))
                                    .line_height(relative(1.42))
                                    .child(tr(detail)),
                            ),
                    ),
            );
        }
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .gap(px(18.))
            .items_center()
            .rounded(px(16.))
            .p(px(18.))
            .bg(rgb(surface_color()))
            .child(photo)
            .child(notes)
    }
}
const SECTIONS: &[Section] = &[
    Section {
        name: "Getting started",
        path: paths::GRID,
        topics: &[
            (
                "New login",
                "Choose New item, then Login. Select the destination vault. Enter the website, username and password, save and reopen the item to check it.",
            ),
            (
                "Documents",
                "Create a Document, choose a vault and save the title. Attach the file, then find it under Documents in the category list.",
            ),
            (
                "Photos and videos",
                "Drop files into Photos and videos, up to 25 MB each. Check the vault and its members before encrypting. Verify each copy before deleting originals.",
            ),
            (
                "Find an item",
                "Search by title, domain or username. If an item is missing, check the account and clear the category and collection filters.",
            ),
            (
                "Chrome",
                "Open Help and install the browser extension. Confirm in Chrome, pin LocalVault and keep the desktop app unlocked to see suggestions.",
            ),
            (
                "iPhone",
                "Take the tour and scan the download QR code. Choose the iPhone pairing action, scan the second code in LocalVault on your phone and approve only your device.",
            ),
        ],
        picture: Picture {
            load: || screenshot!("vaults"),
            size: (231., 362.),
            points: &[
                (
                    0.07,
                    "Select an account",
                    "In the sidebar, select your organization. General is hidden in personal accounts and in All accounts.",
                ),
                (
                    0.65,
                    "Explore General",
                    "Find items from the shared vaults you can access. Personal stays separate. Search here to limit results to this view.",
                ),
                (
                    0.94,
                    "Open a vault",
                    "An item in Restaurant also appears in General. Editing it in either view updates the same item.",
                ),
            ],
        },
    },
    Section {
        name: "Import",
        path: paths::ARCHIVE,
        topics: &[
            (
                "Chrome",
                "In Google Password Manager, export a CSV from Settings. Choose Chrome in Import, check the preview and destination, then confirm. Delete the unencrypted CSV afterwards.",
            ),
            (
                "Safari",
                "On Mac, unlock Passwords and export from the File menu. Choose Safari in Import. Verify the destination and imported items, then delete the CSV and empty the Trash.",
            ),
            (
                "Google Authenticator",
                "Export accounts on your phone. Keep LocalVault’s own code separate. Import each QR image privately, test the codes and delete the images on both devices.",
            ),
            (
                "1Password",
                "Export a .1pux file from 1Password. Select it in Import, verify the destination and attachments and delete the unencrypted archive. Passkeys may need separate transfer.",
            ),
            (
                "Firefox · CSV",
                "In Firefox open about:logins and export logins from the menu. Choose the CSV in LocalVault, check the columns and confirm. Delete the file after checking the result.",
            ),
            (
                "Missing vault",
                "Check the active account and your permission to add items. Choose a real destination vault. General is a combined view.",
            ),
        ],
        picture: Picture {
            load: || screenshot!("sources"),
            size: (460., 144.),
            points: &[
                (
                    0.17,
                    "Choose a source",
                    "Select your browser or password manager. Check the preview and destination vault before confirming.",
                ),
                (
                    0.50,
                    "Other sources",
                    "Use Other sources for a CSV or ZIP. Select Passkeys for a CXF file.",
                ),
                (
                    0.83,
                    "Google Authenticator",
                    "Select Google Authenticator for a transfer QR code. Check each code before deleting the original.",
                ),
            ],
        },
    },
    Section {
        name: "Sharing",
        path: paths::USERS,
        topics: &[
            (
                "What can each role see?",
                "Owners and administrators invited to General also get future shared vaults. Edit, Read only and Autofill only apply to existing shared vaults. For limited access, invite to a specific vault from its sharing menu.",
            ),
            (
                "No email draft?",
                "Copy the message into a new email, check the address and use Show file to attach the invitation. Sending the text alone is not enough.",
            ),
            (
                "Accept an invitation",
                "Open the .localvault attachment, check the sender and sign in or register with the invited address. Send your request and call the sender to confirm the 12-digit invitation code. Never share your password or 2FA code.",
            ),
            (
                "Confirm access",
                "Before approving a request, verify the person by phone using a known number. Compare the invitation code, email, vault and role. If anything differs, stop.",
            ),
            (
                "Copy an item",
                "Open the item and choose Add also to. Check the destination account, vault and members before confirming. The original stays in its vault.",
            ),
        ],
        picture: Picture {
            load: || screenshot!("invite"),
            size: (460., 248.),
            points: &[
                (
                    0.35,
                    "Email address",
                    "In Settings → Organization, enter the address the recipient will use for LocalVault.",
                ),
                (
                    0.55,
                    "Choose access",
                    "Select a single vault to limit access. General includes all shared vaults. Check the role before continuing.",
                ),
                (
                    0.89,
                    "Send the invitation",
                    "Prepare the invitation and confirm your identity. Check the recipient and the .localvault attachment in the draft, then send it.",
                ),
            ],
        },
    },
    Section {
        name: "Security",
        path: paths::SHIELD,
        topics: &[
            (
                "Two-factor authentication",
                "At registration, scan the QR code with a separate authenticator and confirm with its temporary code. Keep access to it when LocalVault is locked.",
            ),
            (
                "Protect an export",
                "Use a private local folder. Never email exports. Verify the imported items and codes before deleting export files and QR images, including copies in the Trash.",
            ),
        ],
        picture: Picture {
            load: || screenshot!("security"),
            size: (460., 135.),
            points: &[
                (
                    0.15,
                    "Unlock this Mac",
                    "On a compatible Mac, sign in once with your password and 2FA. Enable Touch ID under Settings → Security and confirm on your Mac.",
                ),
                (
                    0.87,
                    "Password fallback",
                    "Set how often LocalVault should require your password. Keep it available for each account if biometrics fail.",
                ),
            ],
        },
    },
    Section {
        name: "Language",
        path: paths::GRID,
        topics: &[],
        picture: Picture {
            load: || screenshot!("language"),
            size: (300., 254.),
            points: &[
                (
                    0.22,
                    "Automatic detection",
                    "Open Settings → General. Automatic follows the computer’s language at startup. English is used if no supported language is found.",
                ),
                (
                    0.57,
                    "Manual choice",
                    "Choose a language for this device. To follow the computer again, select Automatic.",
                ),
            ],
        },
    },
];

impl MainScreen {
    pub(super) fn open_tutorials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy_with_form(cx) {
            return;
        }
        self.popover = None;
        self.remember_place(cx);
        self.close_entry(cx);
        self.tutorials = Some(Guide {
            section: if self.offers_general() { 2 } else { 0 },
            expanded: None,
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn tutorial_page(&self, guide: Guide, cx: &mut Context<Self>) -> Div {
        let section = &SECTIONS[guide.section];
        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(14.))
            // The transparent Mac title bar shares this row with the native window controls.
            .pl(px(if cfg!(target_os = "macos") { 92. } else { 24. }))
            .pr(px(24.))
            .h(px(58.))
            .child(self.arrows(cx).debug_selector(|| "guide-navigation".into()))
            .child(
                div()
                    .id("guide-title")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                    .text_color(rgb(secondary_color()))
                    .child(format!("{}   /   {}", tr("Help"), tr("Tutorials"))),
            )
            .child(
                button(
                    "review-tour",
                    tr("Revoir la visite"),
                    ButtonTone::Ghost,
                    false,
                )
                .debug_selector(|| "review-tour".into())
                .on_click(cx.listener(|this, _, w, cx| {
                    this.navigate(false, w, cx);
                    this.start_welcome(false, w, cx);
                })),
            )
            .child(
                button(
                    "exit-guide",
                    tr("Retour au coffre"),
                    ButtonTone::Secondary,
                    false,
                )
                .debug_selector(|| "exit-guide".into())
                .on_click(cx.listener(|this, _, w, cx| this.navigate(false, w, cx))),
            );
        let mut menu = div().flex().flex_col().flex_none().w(px(200.)).gap(px(5.));
        for (index, group) in SECTIONS.iter().enumerate() {
            let active = guide.section == index;
            menu = menu.child(
                div()
                    .id(("guide-section", index))
                    .flex()
                    .items_center()
                    .gap(px(11.))
                    .cursor_pointer()
                    .rounded(px(10.))
                    .py(px(11.))
                    .px(px(14.))
                    .hover(|d| d.bg(neutral_tint(HOVER_ALPHA)))
                    .when(active, |d| {
                        d.bg(rgba_hex(accent_color(), 0.1))
                            .text_color(rgb(accent_color()))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(icon(
                        group.path,
                        17.,
                        if active {
                            accent_color()
                        } else {
                            secondary_color()
                        },
                    ))
                    .child(tr(group.name))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tutorials = Some(Guide {
                            section: index,
                            expanded: None,
                        });
                        cx.notify();
                    })),
            );
        }
        let mut contents = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .min_h(px(40.))
                    .child(
                        div()
                            .text_size(px(21.))
                            .font_weight(FontWeight::BOLD)
                            .child(tr(section.name)),
                    )
                    .when(guide.section == 1, |d| {
                        d.child(
                            button(
                                "from-guide",
                                tr("Importer mes mots de passe"),
                                ButtonTone::Primary,
                                true,
                            )
                            .on_click(cx.listener(|this, _, w, cx| this.show_import(None, w, cx))),
                        )
                    }),
            );
        contents = contents.child(section.picture.render());
        for (index, &(question, answer)) in section.topics.iter().enumerate() {
            let open = guide.expanded == Some(index);
            let mut item = div()
                .flex_none()
                .rounded(px(13.))
                .border_1()
                .border_color(neutral_tint(BORDER_ALPHA))
                .bg(rgb(surface_color()))
                .overflow_hidden()
                .child(
                    div()
                        .id(("guide-topic", index))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .py(px(16.))
                        .px(px(20.))
                        .cursor_pointer()
                        .hover(|d| d.bg(rgba_hex(accent_color(), 0.045)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(16.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(tr(question)),
                        )
                        .child(icon(
                            if open {
                                paths::CHEVRON_DOWN
                            } else {
                                paths::CHEVRON_RIGHT
                            },
                            15.,
                            accent_color(),
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(state) = &mut this.tutorials {
                                state.expanded = (!open).then_some(index)
                            }
                            cx.notify();
                        })),
                );
            if open {
                item = item.child(
                    div()
                        .px(px(20.))
                        .pb(px(17.))
                        .line_height(relative(1.55))
                        .child(tr(answer)),
                );
            }
            contents = contents.child(item);
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(detail_color()))
            .child(toolbar)
            .child(
                div()
                    .id(("guide-scroll", guide.section))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .mx_auto()
                            .w_full()
                            .max_w(px(1240.))
                            .px(px(24.))
                            .py(px(26.))
                            .child(div().flex().gap(px(22.)).child(menu).child(contents)),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::SECTIONS;

    #[cfg(debug_assertions)]
    #[gpui_kit::test]
    fn tutorial_navigation_clears_the_window_controls(cx: &mut gpui_kit::TestAppContext) {
        use super::{MainScreen, Snapshot};
        use gpui_kit::{component, px, size, AppContext as _, Modifiers};

        cx.update(component::init);
        let folder = tempfile::tempdir().unwrap();
        let store = crate::demo::open_demo_vault(&folder.path().join("vault.db"), "example-only-demo").unwrap();
        let snapshot = Snapshot::read(store).unwrap();
        let mut view = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let screen = cx.new(|cx| MainScreen::new(snapshot, window, cx));
            view = Some(screen.clone());
            component::Root::new(screen, window, cx)
        });
        let screen = view.unwrap();
        screen.update_in(cx, |screen, window, cx| screen.open_tutorials(window, cx));
        for (width, height) in [(1140., 760.), (900., 560.)] {
            cx.simulate_resize(size(px(width), px(height)));
            cx.run_until_parked();
            let arrows = cx.debug_bounds("guide-navigation").unwrap();
            let tour = cx.debug_bounds("review-tour").unwrap();
            let exit = cx.debug_bounds("exit-guide").unwrap();
            assert!(arrows.left() >= px(if cfg!(target_os = "macos") { 88. } else { 24. }));
            assert!(arrows.right() < tour.left() && tour.right() < exit.left());
            assert!(exit.right() <= px(width - 20.));
            assert_eq!(arrows.center().y, exit.center().y);
        }
        let exit = cx.debug_bounds("exit-guide").unwrap();
        cx.simulate_click(exit.center(), Modifiers::none());
        cx.run_until_parked();
        assert!(screen.read_with(cx, |screen, _| screen.tutorials.is_none()));
    }

    #[test]
    fn every_guide_has_localized_steps_and_valid_callouts() {
        for section in SECTIONS {
            let known = |key| {
                assert!(
                    crate::language::has_translation(key),
                    "missing translation for {key}"
                )
            };
            known(section.name);
            for &(title, answer) in section.topics {
                if !matches!(
                    title,
                    "Chrome"
                        | "iPhone"
                        | "Google Authenticator"
                        | "Safari"
                        | "Firefox · CSV"
                        | "1Password"
                ) {
                    known(title);
                }
                known(answer);
            }
            let mut previous = 0.;
            for &(position, title, detail) in section.picture.points {
                assert!(position > previous && position < 1.);
                previous = position;
                if title != "Google Authenticator" {
                    known(title);
                }
                known(detail);
            }
        }
    }
}
