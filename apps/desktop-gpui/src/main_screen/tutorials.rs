//! Full-window help, kept in the same navigation history as the vault.
use super::*;
use crate::share_ui::button;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Guide {
    section: usize,
    expanded: Option<usize>,
}

type Topic = (&'static str, &'static [&'static str]);
struct Section {
    name: &'static str,
    path: &'static str,
    topics: &'static [Topic],
}

const SECTIONS: &[Section] = &[
    Section { name: "Premiers pas", path: paths::GRID, topics: &[
        ("Comment enregistrer mon premier identifiant ?", &[
            "Cliquez sur « Nouvel élément » et choisissez la catégorie des identifiants.",
            "Choisissez Personnel pour un accès privé. Saisissez un titre, le site, votre nom d’utilisateur et le mot de passe.",
            "Enregistrez la fiche. Pour la retrouver, tapez le début du nom du site dans la barre de recherche.",
        ]),
        ("Comment conserver un fichier dans mon coffre ?", &[
            "Cliquez sur « Nouvel élément » puis sur « Document ». Choisissez le coffre de destination et donnez un titre à la fiche.",
            "Enregistrez la fiche, puis sélectionnez le fichier à joindre. Si vous avez fermé la fenêtre de sélection, cliquez sur « Joindre un fichier » dans la fiche.",
            "Pour retrouver la fiche, ouvrez « Toutes les catégories » et sélectionnez « Documents ».",
        ]),
        ("Comment protéger des photos et des vidéos ?", &[
            "Dans « Toutes les catégories », sélectionnez « Photos et vidéos ». Glissez les fichiers depuis votre ordinateur dans la zone de dépôt ou cliquez sur « Choisir des fichiers ».",
            "Vérifiez les noms et le coffre de destination. Dans un coffre partagé, les personnes autorisées pourront consulter ces fichiers. Cliquez sur « Chiffrer et enregistrer ».",
            "Chaque fichier de 25 Mo maximum est conservé dans sa propre fiche. Les originaux restent sur votre ordinateur. Vérifiez la copie chiffrée avant de supprimer un original.",
        ]),
        ("Comment retrouver une fiche ?", &[
            "Saisissez quelques lettres du titre, du domaine ou du nom d’utilisateur. Par exemple, « insta » retrouve Instagram.",
            "Si une fiche manque, vérifiez le compte actif, le coffre et le menu « Toutes les catégories ». Effacez le filtre de liste si nécessaire.",
            "Les flèches à côté de la recherche permettent de revenir à une vue précédente puis de repartir en avant.",
        ]),
        ("Comment installer l’extension Chrome ?", &[
            "Cliquez sur « Revoir la visite » en haut de cette page, puis sur « Installer l’extension Chrome ».",
            "Confirmez l’ajout dans Chrome. Dans le menu des extensions, épinglez LocalVault pour le garder à portée de clic.",
            "Gardez LocalVault ouvert et déverrouillé sur cet ordinateur pour accéder à vos fiches.",
        ]),
        ("Comment associer mon iPhone ?", &[
            "Dans « Revoir la visite », scannez le code QR pour télécharger l’application sur l’iPhone.",
            "Cliquez sur « Associer mon iPhone ». Après la vérification éventuelle, scannez le second code QR depuis LocalVault sur l’iPhone.",
            "Vérifiez que la demande correspond bien à votre appareil avant de l’approuver.",
        ]),
    ]},
    Section { name: "Importer", path: paths::ARCHIVE, topics: &[
        ("Comment importer depuis Google Chrome ?", &[
            "Cliquez sur « Importer mes mots de passe » puis choisissez Chrome. Vérifiez le profil affiché dans Chrome.",
            "Dans le gestionnaire de mots de passe, ouvrez les paramètres et choisissez de télécharger le fichier d’export. Confirmez sur votre ordinateur.",
            "Revenez dans LocalVault. Choisissez le fichier CSV, vérifiez l’aperçu et le coffre, puis confirmez. Supprimez le fichier après vérification, car il contient les mots de passe en clair.",
        ]),
        ("Où trouver mes mots de passe Safari ?", &[
            "Choisissez Safari dans l’import. Sur Mac, déverrouillez l’application Mots de passe.",
            "Dans Fichier, choisissez d’exporter tous les mots de passe vers un fichier. Enregistrez le CSV dans Téléchargements.",
            "Revenez dans LocalVault, vérifiez la destination et confirmez. Après contrôle, supprimez le CSV et videz la corbeille.",
        ]),
        ("Comment transférer Google Authenticator ?", &[
            "Sur le téléphone, ouvrez le menu de Google Authenticator, puis « Transférer des comptes » et « Exporter des comptes ». Gardez le code de LocalVault dans votre application externe.",
            "Choisissez Google Authenticator dans LocalVault. Si le téléphone autorise les captures, transférez l’image du code QR directement sur votre ordinateur et ouvrez-la dans l’import. Ne la partagez avec personne.",
            "Vérifiez les comptes avant de les ajouter à Personnel. Répétez pour chaque code QR, testez les nouveaux codes et supprimez les images sur les deux appareils.",
        ]),
        ("Comment reprendre mes données 1Password ?", &[
            "Sélectionnez 1Password puis exportez votre compte au format .1pux dans le menu Fichier de 1Password.",
            "Choisissez l’archive dans LocalVault. Pour tout garder privé, sélectionnez un seul coffre et choisissez Personnel.",
            "Vérifiez les fiches et les pièces jointes avant de supprimer l’archive non chiffrée. Les clés d’accès peuvent nécessiter un transfert séparé.",
        ]),
        ("Comment utiliser Firefox ou un autre fichier CSV ?", &[
            "Dans Firefox, ouvrez about:logins puis le menu « … » pour exporter vos identifiants. Dans un autre gestionnaire, choisissez l’export CSV.",
            "Ouvrez l’import LocalVault, choisissez la source et sélectionnez le fichier. Contrôlez l’aperçu avant de confirmer puis supprimez le fichier en clair.",
        ]),
        ("Pourquoi un coffre manque-t-il dans les destinations ?", &[
            "Vérifiez le compte actif. Seuls les coffres où vous avez le droit d’ajouter des fiches apparaissent.",
            "Pour des identifiants privés, conservez Personnel. Dans un coffre partagé, vérifiez qui aura accès aux fiches avant de confirmer.",
            "Si vous avez reçu une invitation, vous pouvez lancer l’import ici à tout moment. Pour modifier vos droits, contactez la personne qui gère le coffre.",
        ]),
    ]},
    Section { name: "Partager", path: paths::USERS, topics: &[
        ("Quelle différence entre Personnel et un coffre partagé ?", &[
            "Personnel est réservé à votre compte. Gardez-y les éléments dont vous êtes le seul utilisateur.",
            "Pour travailler à plusieurs, créez un coffre avec le bouton + à côté de Coffres. Donnez-lui un nom qui indique son usage.",
        ]),
        ("Comment inviter une personne ?", &[
            "Dans le menu du coffre, choisissez « Partager » ou « Gérer le partage ». Indiquez l’adresse e-mail de la personne.",
            "Vérifiez le coffre et les droits proposés. Accordez uniquement les accès nécessaires à son travail.",
            "Confirmez l’invitation. Vérifiez le brouillon et la pièce jointe avant l’envoi. Si rien ne s’ouvre, copiez le message dans un nouvel e-mail. Cliquez sur « Afficher le fichier », puis glissez-le dans votre e-mail.",
            "Après sa réponse, vérifiez son identité avant d’approuver la demande d’accès.",
        ]),
        ("Comment accepter une invitation ?", &[
            "Installez LocalVault et ouvrez le fichier d’invitation reçu. Vérifiez l’adresse proposée avant de poursuivre.",
            "À l’inscription, choisissez Personnel ou Organisation. Pour une invitation de propriétaire, Organisation est présélectionné. Définissez un mot de passe et validez votre code 2FA.",
            "Cliquez sur « Envoyer ma demande » et attendez sa validation. Le coffre partagé apparaît une fois l’accès accordé et synchronisé.",
        ]),
        ("Comment copier une fiche dans un autre coffre ?", &[
            "Ouvrez la fiche, puis cliquez sur « Ajouter aussi à… ».",
            "Vérifiez le compte, le coffre destinataire et ses membres avant de confirmer. L’original reste dans son coffre.",
        ]),
    ]},
    Section { name: "Sécurité", path: paths::SHIELD, topics: &[
        #[cfg(target_os = "macos")]
        ("Pourquoi mon mot de passe est-il demandé avant Touch ID ?", &[
            "À la première connexion sur ce Mac, saisissez votre adresse e-mail et votre mot de passe, puis le code à six chiffres de votre application d’authentification.",
            "Ouvrez Réglages puis Sécurité et activez Touch ID sur un Mac compatible. Validez la demande de macOS.",
            "Gardez votre mot de passe en lieu sûr. Chaque compte doit être déverrouillé séparément.",
        ]),
        ("Où conserver le deuxième facteur de LocalVault ?", &[
            "Lors de l’inscription, scannez le code QR avec une autre application d’authentification.",
            "Saisissez le code temporaire affiché pour confirmer. Gardez ce deuxième facteur accessible même quand LocalVault est verrouillé.",
        ]),
        ("Comment protéger un export ?", &[
            "Enregistrez les exports dans un dossier privé sur cet appareil. Évitez les espaces partagés et les envois par e-mail.",
            "Après l’import, ouvrez quelques fiches et vérifiez les codes. Gardez vos données d’origine jusqu’à la fin des contrôles.",
            "Supprimez les fichiers d’export et les images de codes QR, y compris les copies dans la corbeille ou les photos supprimées.",
        ]),
    ]},
];

impl MainScreen {
    pub(super) fn open_tutorials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy_with_form(cx) { return }
        self.popover = None;
        self.remember_place(cx);
        self.close_entry(cx);
        self.tutorials = Some(Guide::default());
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn tutorial_page(&self, guide: Guide, cx: &mut Context<Self>) -> Div {
        let section = &SECTIONS[guide.section];
        let toolbar = div().flex().flex_none().items_center().gap(px(18.)).px(px(20.)).h(px(58.))
            .bg(rgb(surface_color())).border_b_1().border_color(neutral_tint(BORDER_ALPHA))
            .child(self.arrows(cx))
            .child(div().flex_1().text_color(rgb(secondary_color())).child("Aide   /   Tutoriels"))
            .child(button("review-tour", "Revoir la visite", ButtonTone::Ghost, false)
                .on_click(cx.listener(|this, _, w, cx| {
                    this.navigate(false, w, cx);
                    this.start_welcome(false, w, cx);
                })))
            .child(button("exit-guide", "Retour au coffre", ButtonTone::Secondary, false)
                .on_click(cx.listener(|this, _, w, cx| this.navigate(false, w, cx))));
        let mut menu = div().flex().flex_col().flex_none().w(px(200.)).gap(px(5.));
        for (index, group) in SECTIONS.iter().enumerate() {
            let active = guide.section == index;
            menu = menu.child(div().id(("guide-section", index)).flex().items_center().gap(px(11.)).cursor_pointer()
                .rounded(px(10.)).py(px(11.)).px(px(14.)).hover(|d| d.bg(neutral_tint(HOVER_ALPHA)))
                .when(active, |d| d.bg(rgba_hex(accent_color(), 0.1)).text_color(rgb(accent_color())).font_weight(FontWeight::SEMIBOLD))
                .child(icon(group.path, 17., if active { accent_color() } else { secondary_color() })).child(group.name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tutorials = Some(Guide { section: index, expanded: None });
                    cx.notify();
                })));
        }
        let mut contents = div().flex_1().min_w_0().flex().flex_col().gap(px(12.))
            .child(div().flex().items_center().justify_between().min_h(px(40.))
                .child(div().text_size(px(21.)).font_weight(FontWeight::BOLD).child(section.name))
                .when(guide.section == 1, |d| d.child(button("from-guide", "Importer mes mots de passe", ButtonTone::Primary, true)
                    .on_click(cx.listener(|this, _, w, cx| this.show_import(None, w, cx))))));
        for (index, &(question, steps)) in section.topics.iter().enumerate() {
            let open = guide.expanded == Some(index);
            let mut item = div().flex_none().rounded(px(13.)).border_1().border_color(neutral_tint(BORDER_ALPHA))
                .bg(rgb(surface_color())).overflow_hidden().child(
                    div().id(("guide-topic", index)).flex().items_center().gap(px(12.)).py(px(16.)).px(px(20.)).cursor_pointer()
                        .hover(|d| d.bg(rgba_hex(accent_color(), 0.045)))
                        .child(div().flex_1().min_w_0().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(question))
                        .child(icon(if open { paths::CHEVRON_DOWN } else { paths::CHEVRON_RIGHT }, 15., accent_color()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(state) = &mut this.tutorials { state.expanded = (!open).then_some(index) }
                            cx.notify();
                        })));
            if open {
                for (n, &step) in steps.iter().enumerate() {
                    item = item.child(div().flex().items_start().gap(px(12.)).px(px(20.)).pb(px(17.))
                        .child(div().size(px(23.)).flex_none().flex().items_center().justify_center().rounded_full()
                            .bg(rgba_hex(accent_color(), 0.1)).text_color(rgb(accent_color())).text_size(px(13.)).child((n+1).to_string()))
                        .child(div().flex_1().min_w_0().line_height(relative(1.55)).child(step)));
                }
            }
            contents = contents.child(item);
        }
        div().size_full().flex().flex_col().bg(rgb(detail_color())).child(toolbar)
            .child(div().id("guide-scroll").flex_1().min_h_0().overflow_y_scroll().child(
                div().mx_auto().w_full().max_w(px(990.)).px(px(36.)).py(px(42.))
                    .child(div().text_size(px(34.)).font_weight(FontWeight::BOLD).child("Tutoriels"))
                    .child(div().text_color(rgb(secondary_color())).text_size(px(16.)).mt(px(4.)).mb(px(32.))
                        .child("Choisissez une rubrique, puis ouvrez une question pour suivre les étapes."))
                    .child(div().flex().gap(px(36.)).child(menu).child(contents))))
    }
}
