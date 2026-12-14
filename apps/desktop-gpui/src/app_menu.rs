//! The application menu and its shortcuts, as `build_and_set_app_menu` of the shipped app lists
//! them. An entry of the shipped menu whose screen this window does not have yet is left out.

use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::*;
use vault_core::ItemKind;

use crate::look::ZoomStep;
use crate::main_screen::{LockVault, OpenSettings};

/// What an entry of the menu, or its shortcut, asks of the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuCommand {
    About,
    Settings,
    Shortcuts,
    Lock,
    Hide,
    HideOthers,
    ShowAll,
    Quit,
    NewItem,
    NewKind(ItemKind),
    NewVault,
    Import,
    OpenDataFolder,
    CloseWindow,
    CopyPassword,
    CopyTotp,
    CopyUsername,
    FocusSearch,
    EditItem,
    ToggleFavorite,
    ToggleArchive,
    DeleteItem,
    Zoom(ZoomStep),
    Fullscreen,
    Account(String),
    AddAccount,
    ManageAccounts,
    Minimize,
    ZoomWindow,
    ShowWindow,
    ReportIssue,
}

impl MenuCommand {
    /// True for what works on the lock screen too, as `handleMenuAction` of the web build has it.
    /// Anything else answers "Déverrouillez LocalVault pour effectuer cette action." there.
    pub fn works_locked(&self) -> bool {
        matches!(
            self,
            Self::Lock
                | Self::Hide
                | Self::HideOthers
                | Self::ShowAll
                | Self::Quit
                | Self::OpenDataFolder
                | Self::CloseWindow
                | Self::Zoom(_)
                | Self::Fullscreen
                | Self::Account(_)
                | Self::Minimize
                | Self::ZoomWindow
                | Self::ShowWindow
                | Self::ReportIssue
        )
    }
}

pub const LOCKED_SETTINGS: &str = "Déverrouillez LocalVault pour accéder aux paramètres.";
pub const LOCKED_ACTION: &str = "Déverrouillez LocalVault pour effectuer cette action.";
pub const ISSUES_URL: &str = "https://github.com/Soflutionltd/localvault/issues/new";

/// An account of this computer, as the menu "Comptes" lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuAccount {
    pub id: String,
    pub name: String,
    pub unlocked: bool,
}

impl MenuAccount {
    fn label(&self) -> String {
        if self.unlocked { self.name.clone() } else { format!("{} (verrouillé)", self.name) }
    }
}

/// Shows an account from the menu "Comptes".
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = localvault_menu, no_json)]
pub struct ShowAccount {
    pub id: String,
}

/// A new entry of one kind, from "Nouvel élément par catégorie".
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = localvault_menu, no_json)]
pub struct NewOfKind {
    pub kind: &'static str,
}

/// The kinds of "Nouvel élément par catégorie" this window has an editor for, with the name the
/// shipped menu gives each.
pub const NEW_KINDS: [(&str, &str, ItemKind); 7] = [
    ("login", "Identifiant", ItemKind::Login),
    ("note", "Note sécurisée", ItemKind::SecureNote),
    ("card", "Carte bancaire", ItemKind::Card),
    ("identity", "Identité", ItemKind::Identity),
    ("ssh_key", "Clé SSH", ItemKind::Ssh),
    ("api_credential", "Identifiant API", ItemKind::Api),
    ("wifi", "Routeur Wi-Fi", ItemKind::Wifi),
];

macro_rules! menu_actions {
    ($( $action:ident => $command:expr ),* $(,)?) => {
        actions!(localvault_menu, [$($action),*]);

        /// Hears every entry of the menu wherever the keyboard is, and hands what it asks to `run`.
        pub fn listen(cx: &mut App, run: impl Fn(MenuCommand, &mut App) + Clone + 'static) {
            $({
                let run = run.clone();
                cx.on_action(move |_: &$action, cx| run($command, cx));
            })*
            let (lock, settings, account, kind) = (run.clone(), run.clone(), run.clone(), run);
            cx.on_action(move |_: &LockVault, cx| lock(MenuCommand::Lock, cx));
            cx.on_action(move |_: &OpenSettings, cx| settings(MenuCommand::Settings, cx));
            cx.on_action(move |action: &ShowAccount, cx| account(MenuCommand::Account(action.id.clone()), cx));
            cx.on_action(move |action: &NewOfKind, cx| {
                if let Some((_, _, item_kind)) = NEW_KINDS.iter().find(|(id, _, _)| *id == action.kind) {
                    kind(MenuCommand::NewKind(*item_kind), cx);
                }
            });
        }
    };
}

menu_actions! {
    About => MenuCommand::About,
    Shortcuts => MenuCommand::Shortcuts,
    Hide => MenuCommand::Hide,
    HideOthers => MenuCommand::HideOthers,
    ShowAll => MenuCommand::ShowAll,
    Quit => MenuCommand::Quit,
    NewItem => MenuCommand::NewItem,
    NewVault => MenuCommand::NewVault,
    Import => MenuCommand::Import,
    OpenDataFolder => MenuCommand::OpenDataFolder,
    CloseWindow => MenuCommand::CloseWindow,
    CopyPassword => MenuCommand::CopyPassword,
    CopyTotp => MenuCommand::CopyTotp,
    CopyUsername => MenuCommand::CopyUsername,
    FocusSearch => MenuCommand::FocusSearch,
    EditItem => MenuCommand::EditItem,
    ToggleFavorite => MenuCommand::ToggleFavorite,
    ToggleArchive => MenuCommand::ToggleArchive,
    DeleteItem => MenuCommand::DeleteItem,
    ZoomIn => MenuCommand::Zoom(ZoomStep::In),
    ZoomOut => MenuCommand::Zoom(ZoomStep::Out),
    ZoomReset => MenuCommand::Zoom(ZoomStep::Reset),
    Fullscreen => MenuCommand::Fullscreen,
    AddAccount => MenuCommand::AddAccount,
    ManageAccounts => MenuCommand::ManageAccounts,
    Minimize => MenuCommand::Minimize,
    ZoomWindow => MenuCommand::ZoomWindow,
    ShowWindow => MenuCommand::ShowWindow,
    ReportIssue => MenuCommand::ReportIssue,
}

/// The shortcuts of the shipped menu: Cmd on a Mac, Ctrl elsewhere.
pub fn key_bindings() -> Vec<KeyBinding> {
    // Static GPUI bindings require an explicit modifier. Only dynamic bindings resolve "secondary".
    macro_rules! shortcut {
        ($keys:literal, $action:expr) => {{
            let keys = if cfg!(target_os = "macos") { concat!("cmd-", $keys) } else { concat!("ctrl-", $keys) };
            KeyBinding::new(keys, $action, None)
        }};
    }
    vec![
        shortcut!(",", OpenSettings),
        shortcut!("shift-l", LockVault),
        shortcut!("q", Quit),
        shortcut!("n", NewItem),
        shortcut!("shift-n", NewVault),
        shortcut!("shift-i", Import),
        shortcut!("w", CloseWindow),
        shortcut!("shift-c", CopyPassword),
        shortcut!("shift-o", CopyTotp),
        shortcut!("shift-u", CopyUsername),
        shortcut!("f", FocusSearch),
        shortcut!("e", EditItem),
        shortcut!("d", ToggleFavorite),
        shortcut!("=", ZoomIn),
        shortcut!("-", ZoomOut),
        shortcut!("0", ZoomReset),
        shortcut!("/", Shortcuts),
    ]
}

/// The menu bar, with the accounts of this computer under "Comptes".
pub fn menus(accounts: &[MenuAccount]) -> Vec<Menu> {
    let entry = |name: &'static str, action: Box<dyn Action>| MenuItem::Action {
        name: name.into(),
        action,
        os_action: None,
        checked: false,
        disabled: false,
    };
    let mut account_entries: Vec<MenuItem> = accounts
        .iter()
        .map(|account| MenuItem::action(account.label(), ShowAccount { id: account.id.clone() }))
        .collect();
    account_entries.extend([
        MenuItem::separator(),
        entry("Ajouter un compte…", Box::new(AddAccount)),
        entry("Gérer les comptes…", Box::new(ManageAccounts)),
    ]);
    vec![
        Menu::new("LocalVault").items([
            entry("À propos de LocalVault", Box::new(About)),
            MenuItem::separator(),
            entry("Paramètres…", Box::new(OpenSettings)),
            MenuItem::separator(),
            entry("Verrouiller LocalVault", Box::new(LockVault)),
            MenuItem::separator(),
            entry("Masquer LocalVault", Box::new(Hide)),
            entry("Masquer les autres", Box::new(HideOthers)),
            entry("Tout afficher", Box::new(ShowAll)),
            MenuItem::separator(),
            entry("Quitter LocalVault", Box::new(Quit)),
        ]),
        Menu::new("Fichier").items([
            entry("Nouvel élément…", Box::new(NewItem)),
            MenuItem::submenu(Menu::new("Nouvel élément par catégorie").items(
                NEW_KINDS.iter().map(|(kind, name, _)| MenuItem::action(*name, NewOfKind { kind })),
            )),
            entry("Nouveau coffre…", Box::new(NewVault)),
            MenuItem::separator(),
            entry("Importer des mots de passe…", Box::new(Import)),
            MenuItem::separator(),
            entry("Ouvrir le dossier de données", Box::new(OpenDataFolder)),
            entry("Fermer la fenêtre", Box::new(CloseWindow)),
        ]),
        Menu::new("Modifier").items([
            MenuItem::os_action("Annuler", Undo, OsAction::Undo),
            MenuItem::os_action("Rétablir", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Couper", Cut, OsAction::Cut),
            MenuItem::os_action("Copier", Copy, OsAction::Copy),
            MenuItem::os_action("Coller", Paste, OsAction::Paste),
            MenuItem::os_action("Tout sélectionner", SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            entry("Copier le mot de passe", Box::new(CopyPassword)),
            entry("Copier le code 2FA", Box::new(CopyTotp)),
            entry("Copier l'identifiant", Box::new(CopyUsername)),
            MenuItem::separator(),
            entry("Rechercher", Box::new(FocusSearch)),
        ]),
        Menu::new("Élément").items([
            entry("Modifier l'élément", Box::new(EditItem)),
            entry("Ajouter / retirer des favoris", Box::new(ToggleFavorite)),
            MenuItem::separator(),
            entry("Archiver / désarchiver", Box::new(ToggleArchive)),
            entry("Placer dans la corbeille", Box::new(DeleteItem)),
        ]),
        Menu::new("Afficher").items([
            entry("Agrandir l'interface", Box::new(ZoomIn)),
            entry("Réduire l'interface", Box::new(ZoomOut)),
            entry("Taille réelle", Box::new(ZoomReset)),
            MenuItem::separator(),
            entry("Mode plein écran", Box::new(Fullscreen)),
        ]),
        Menu::new("Comptes").items(account_entries),
        Menu::new("Fenêtre").items([
            entry("Réduire", Box::new(Minimize)),
            entry("Zoom", Box::new(ZoomWindow)),
            MenuItem::separator(),
            entry("Afficher LocalVault", Box::new(ShowWindow)),
        ]),
        Menu::new("Aide").items([
            entry("Raccourcis clavier", Box::new(Shortcuts)),
            entry("Signaler un problème sur GitHub", Box::new(ReportIssue)),
            entry("Ouvrir le dossier ~/.localvault", Box::new(OpenDataFolder)),
        ]),
    ]
}

#[cfg(test)]
mod tests {
    use super::{Menu, MenuAccount, MenuCommand, MenuItem, NEW_KINDS, ZoomStep, key_bindings, menus};

    fn names(menu: &Menu) -> Vec<String> {
        menu.items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Action { name, .. } => Some(name.to_string()),
                MenuItem::Submenu(menu) => Some(menu.name.to_string()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_menu_bar_reads_like_the_shipped_one_and_lists_the_accounts() {
        let accounts = [
            MenuAccount { id: "primary".into(), name: "Camille Martin".into(), unlocked: true },
            MenuAccount { id: "acc-2".into(), name: "Atelier".into(), unlocked: false },
        ];
        let bar = menus(&accounts);
        let titles: Vec<String> = bar.iter().map(|menu| menu.name.to_string()).collect();
        assert_eq!(titles, ["LocalVault", "Fichier", "Modifier", "Élément", "Afficher", "Comptes", "Fenêtre", "Aide"]);
        assert_eq!(names(&bar[5]), ["Camille Martin", "Atelier (verrouillé)", "Ajouter un compte…", "Gérer les comptes…"]);
        assert_eq!(names(&bar[0]).last().map(String::as_str), Some("Quitter LocalVault"));
        let MenuItem::Submenu(kinds) = &bar[1].items[1] else { panic!("the kinds are a submenu") };
        assert_eq!(names(kinds).len(), NEW_KINDS.len());
    }

    #[test]
    fn a_locked_window_only_answers_what_needs_no_account() {
        assert!(MenuCommand::Zoom(ZoomStep::In).works_locked());
        assert!(MenuCommand::Account("acc-2".into()).works_locked());
        assert!(MenuCommand::Quit.works_locked());
        assert!(!MenuCommand::NewItem.works_locked());
        assert!(!MenuCommand::Settings.works_locked());
        assert!(!MenuCommand::CopyPassword.works_locked());
    }

    #[test]
    fn the_shortcuts_of_the_shipped_app_are_bound() {
        let mac = cfg!(target_os = "macos");
        let bound = key_bindings();
        assert_eq!(bound.len(), 17);
        // ⌘F and ⌘N of `app.js`.
        for letter in ["f", "n"] {
            assert!(bound.iter().any(|binding| {
                let [key] = binding.keystrokes() else { return false };
                let modifiers = key.modifiers();
                key.key() == letter && modifiers.platform == mac && modifiers.control != mac && !modifiers.shift && !modifiers.alt
            }));
        }
    }
}
